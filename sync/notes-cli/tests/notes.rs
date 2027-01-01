//! The commands against a real server on this machine.

use std::path::PathBuf;
use std::sync::mpsc::channel;

use notes_cli::markdown::show;
use notes_cli::{Notes, when};
use notes_server::http::serve;
use notes_server::store::{Limits, Store};
use notes_sync::client::{Client, Remote};
use notes_sync::proto::Put;
use notes_sync::{Key, new_uid};
use serde_json::{Value, json};

struct Server {
    folder: PathBuf,
    address: String,
    token: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn start() -> Server {
    let folder = std::env::temp_dir().join(format!("notes-cli-test-{}", new_uid()));
    let store = Store::open(&folder, Limits::default()).unwrap();
    let token = store.add_device("claude", false).unwrap();
    let (tell, told) = channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tell.send(listener.local_addr().unwrap().to_string()).unwrap();
            serve(listener, store, notes_server::web::Site::default(), std::future::pending()).await.unwrap();
        });
    });
    Server { folder, address: told.recv().unwrap(), token }
}

impl Server {
    fn client(&self) -> Client {
        Client::new(&self.address, &self.token).unwrap()
    }

    /// The app changes something meanwhile.
    fn app(&self, id: &str, change: impl FnOnce(&mut Value)) {
        let mut client = self.client();
        let item = client.get(&Key::page(id)).unwrap().unwrap();
        let mut value = item.value;
        change(&mut value);
        let server = client.hello().unwrap().server;
        let put = Put { server, push: new_uid(), base: item.version, via: "app".into(), value };
        client.put(&Key::page(id), &put).unwrap();
    }
}

fn lines(notes: &mut Notes, page: &str) -> Vec<(String, String)> {
    let page = notes.page(page, None).unwrap();
    show(&page.value).into_iter().map(|shown| (shown.reference, shown.markdown)).collect()
}

#[test]
fn pages_and_blocks() {
    let server = start();
    let mut notes = Notes::new(server.client());
    assert_eq!(notes.status().unwrap(), ("claude".to_string(), false));
    let id = notes.create("Farm", None, "# Plan\n- [ ] buy fleece\n- roses").unwrap();
    let nested = notes.create("Roses", Some("farm"), "").unwrap();
    let list = notes.list(false).unwrap();
    assert_eq!(list.iter().map(|e| (e.title.as_str(), e.depth)).collect::<Vec<_>>(), [("Farm", 0), ("Roses", 1)]);

    let page = lines(&mut notes, "Farm");
    assert_eq!(page.iter().map(|line| line.1.as_str()).collect::<Vec<_>>(), ["# Plan", "- [ ] buy fleece", "- roses"]);
    assert_eq!(notes.search("fleece").unwrap()[0].page, id);

    let ticked = notes.tick(&id, &page[1].0, true).unwrap();
    assert_eq!(ticked[0].markdown, "- [x] buy fleece");
    // What was read before the tick is old now.
    assert!(notes.edit(&id, &page[1].0, "- [ ] sell").unwrap_err().contains("changed since"));
    let edited = notes.edit(&id, &ticked[0].reference, "- [x] buy *two* fleeces").unwrap();
    assert_eq!(edited[0].markdown, "- [x] buy *two* fleeces");
    assert_eq!(edited[0].id, ticked[0].id);

    // The app changes another block and the same block.
    server.app(&id, |page| page["blocks"][0]["text"] = json!([{ "t": "Big plan" }]));
    notes.edit(&id, &page[2].0, "- red roses").unwrap();
    server.app(&id, |page| page["blocks"][2]["text"] = json!([{ "t": "white roses" }]));
    let now = lines(&mut notes, &id);
    assert_eq!((now[0].1.as_str(), now[2].1.as_str()), ("# Big plan", "- white roses"));
    assert!(notes.edit(&id, "ffffff@123456", "x").is_err() && notes.edit(&id, "", "x").is_err());

    let added = notes.append(&id, Some(&now[0].0), "one\n\ntwo").unwrap();
    assert_eq!(added.len(), 2);
    let now = lines(&mut notes, &id);
    assert_eq!((now[1].1.as_str(), now[2].1.as_str(), now.len()), ("one", "two", 5));

    // Versions of this program are marked, and can come back.
    let history = notes.history(&id).unwrap();
    assert!(history.iter().any(|past| past.by.via == "notes") && history.iter().any(|past| past.by.via == "app"));
    let first = history.last().unwrap().version;
    notes.revert(&id, first).unwrap();
    assert_eq!(lines(&mut notes, &id).len(), 3);

    notes.trash("Farm").unwrap();
    assert!(notes.list(false).unwrap().is_empty());
    assert_eq!(notes.list(true).unwrap().len(), 2);
    assert!(notes.page("Farm", None).is_err(), "only by its id");
    notes.restore(&nested).unwrap();
    assert_eq!(notes.list(false).unwrap()[0].title, "Roses");
    notes.rename(&nested, "Red roses").unwrap();
    assert_eq!(notes.list(false).unwrap()[0].title, "Red roses");
}

#[test]
fn rows() {
    let server = start();
    let mut notes = Notes::new(server.client());
    let id = notes.create("Tasks", None, "| Name | Price |\n| --- | --- |\n| Rose | 5 |").unwrap();
    let board = json!({ "id": new_uid(), "type": "database", "data": notes_model::database::new_data() });
    server.app(&id, |page| page["blocks"].as_array_mut().unwrap().push(board));
    let blocks = notes.page(&id, None).unwrap().value["blocks"].clone();
    let table = blocks[0]["id"].as_str().unwrap().to_string();
    let board = blocks[1]["id"].as_str().unwrap().to_string();

    let row = notes.row(&id, &table, None, &["price=7".into(), "Name=Lily".into()]).unwrap();
    assert!(lines(&mut notes, &id)[0].1.contains(&format!("| {row} | Lily | 7 |")));
    let new = notes.row(&id, &table, Some(&row), &["2=8".into()]).unwrap();
    assert!(lines(&mut notes, &id)[0].1.contains(&format!("| {new} | Lily | 8 |")));
    assert!(notes.row(&id, &table, Some(&row), &["2=9".into()]).unwrap_err().contains("changed since"));
    assert!(notes.row(&id, &table, None, &["Colour=red".into()]).unwrap_err().contains("no column"));

    let db = notes_model::database::Database::read(&blocks[1]["data"]);
    let title = db.properties[0].name.clone();
    let row = notes.row(&id, &board, None, &[format!("{title}=Buy = fleece")]).unwrap();
    assert!(lines(&mut notes, &id)[1].1.contains(&format!("| {row} | Buy = fleece |")));
    let new = notes.row(&id, &board, Some(&row), &[format!("{title}=Sold")]).unwrap();
    assert!(new != row && lines(&mut notes, &id)[1].1.contains("| Sold |"));
}

#[test]
fn dates() {
    assert_eq!(when(0), "1970-01-01 00:00");
    assert_eq!(when(951_827_696), "2000-02-29 12:34");
    assert_eq!(when(1_798_304_700), "2026-12-26 17:05");
}
