//! The real server on this machine, with the real client and the app's folder.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use notes_server::http::{check_address, serve};
use notes_server::store::{Bad, Limits, Store, now};
use notes_sync::client::{Client, Door, Fail, Remote};
use notes_sync::engine::{Engine, Incoming, Outcome, Report};
use notes_sync::folder::{Folder, Live, OpenPages, meta_value};
use notes_sync::merge::is_gone;
use notes_sync::handshake::{Inside, May};
use notes_sync::proto::{Put, PutReply};
use notes_sync::{Key, files, new_uid};
use serde_json::{Value, json};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let path = std::env::temp_dir().join(format!("notes-server-test-{}", new_uid()));
        std::fs::create_dir_all(&path).unwrap();
        Dir(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Starts a server that runs until the test ends. Returns its address.
fn start(store: Store) -> String {
    let (tell, told) = channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tell.send(listener.local_addr().unwrap().to_string()).unwrap();
            serve(listener, store, notes_server::web::Site::default(), std::future::pending()).await.unwrap();
        });
    });
    told.recv().unwrap()
}

fn page(text: &str) -> Value {
    json!({ "blocks": [{ "id": new_uid(), "type": "p", "text": [{ "t": text }] }] })
}

fn put(server: &str, base: u64, via: &str, value: Value) -> Put {
    Put { server: server.into(), push: new_uid(), base, via: via.into(), value }
}

#[test]
fn addresses() {
    let check = |text: &str| check_address(text.parse().unwrap(), false);
    assert!(check("127.0.0.1:1").is_ok() && check("100.90.1.2:8484").is_ok());
    assert!(check("0.0.0.0:8484").is_err() && check("[::]:8484").is_err());
    assert!(check("20.1.2.3:8484").is_err());
    assert!(check_address("0.0.0.0:8484".parse().unwrap(), true).is_ok());
}

#[test]
fn tokens() {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits::default()).unwrap();
    let token = store.add_device("PC", false).unwrap();
    let reader = store.add_device("Reader", true).unwrap();
    assert!(store.add_device("PC", false).is_err());
    let admin = Store::open(&dir.0, Limits::default()).unwrap();
    let address = start(store);

    let wrong = Client::new(&address, "notes_wrong").unwrap().pages();
    assert!(matches!(wrong, Err(Fail::Denied(_))));
    let mut client = Client::new(&address, &token).unwrap();
    let hello = client.hello().unwrap();
    assert_eq!((hello.device.as_str(), hello.read_only), ("PC", false));

    let mut reader = Client::new(&address, &reader).unwrap();
    let key = Key::page(&new_uid());
    let no = reader.put(&key, &put(&hello.server, 0, "app", page("x")));
    assert!(matches!(no, Err(Fail::Denied(_))));
    assert!(reader.pages().unwrap().is_empty());

    admin.revoke("PC").unwrap();
    assert!(matches!(client.pages(), Err(Fail::Denied(_))));
    let on_disk = std::fs::read(dir.0.join("notes.db")).unwrap();
    let wal = std::fs::read(dir.0.join("notes.db-wal")).unwrap_or_default();
    let has = |bytes: &[u8]| bytes.windows(token.len()).any(|part| part == token.as_bytes());
    assert!(!has(&on_disk) && !has(&wal), "the token itself is stored nowhere");
}

#[test]
fn an_account() {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits::default()).unwrap();
    let pc = store.add_device("PC", false).unwrap();
    let reader = store.add_device("Reader", true).unwrap();
    let address = start(store);
    let door = Door::new(&address).unwrap();
    let (email, old, new) = ("robin@example.com", "a long password", "another password");
    let denied = |result: Result<Inside, Fail>| matches!(result, Err(Fail::Denied(_)));

    assert!(!door.has_account().unwrap());
    assert!(door.log_in(email, old, Some("Phone")).is_err());
    assert!(door.set_account(May::Code("AAAA-BBBB-CCCC"), email, old, b"").is_err());
    assert!(door.set_account(May::Device("notes_wrong"), email, old, b"").is_err());
    assert!(door.set_account(May::Device(&reader), email, old, b"").is_err());
    door.set_account(May::Device(&pc), email, old, b"my things").unwrap();
    assert!(door.has_account().unwrap());
    // The token of a device is not enough to take the account over.
    assert!(door.set_account(May::Device(&pc), email, new, b"").is_err());

    let phone = door.log_in(email, old, Some("Phone")).unwrap();
    assert_eq!(phone.luggage, b"my things");
    assert_eq!(Client::new(&address, &phone.token).unwrap().hello().unwrap().device, "Phone");
    let second = door.log_in(email, old, Some("Phone")).unwrap();
    assert_eq!(Client::new(&address, &second.token).unwrap().hello().unwrap().device, "Phone 2");
    assert!(denied(door.log_in(email, new, Some("Thief"))));
    assert!(denied(door.log_in("sam@example.com", old, Some("Thief"))));

    // Another password. What was sealed with the old one is sealed again.
    let leave = door.log_in(email, old, None).unwrap();
    assert!(Client::new(&address, &leave.token).unwrap().hello().is_err());
    door.set_account(May::Changes(&leave.token), email, new, &leave.luggage).unwrap();
    assert!(door.set_account(May::Changes(&leave.token), email, old, b"").is_err());
    assert!(denied(door.log_in(email, old, Some("Tablet"))));
    assert_eq!(door.log_in(email, new, Some("Tablet")).unwrap().luggage, b"my things");
    assert!(Client::new(&address, &phone.token).unwrap().hello().is_ok());

    // Nothing that the server keeps has the password or what was sealed.
    let kept = std::fs::read(dir.0.join("notes.db")).unwrap();
    let kept = [kept, std::fs::read(dir.0.join("notes.db-wal")).unwrap_or_default()].concat();
    for secret in [old, new, "my things", &phone.token] {
        assert!(!kept.windows(secret.len()).any(|part| part == secret.as_bytes()), "{secret}");
    }

    // Too many wrong ones. Who is connected goes on.
    for _ in 0..5 {
        assert!(denied(door.log_in(email, old, Some("Thief"))));
    }
    let wait = door.log_in(email, new, Some("Tablet")).err().unwrap();
    assert!(wait.to_string().starts_with("Too many tries"), "{wait}");
    assert!(Client::new(&address, &phone.token).unwrap().hello().is_ok());
}

#[test]
fn a_new_server() {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits::default()).unwrap();
    let old = store.new_code().unwrap();
    let code = store.new_code().unwrap();
    assert_eq!(code.len(), 14);
    let door = Door::new(&start(store)).unwrap();
    assert!(door.set_account(May::Code(&old), "robin@example.com", "a long password", b"").is_err());
    let typed = code.to_lowercase().replace('-', " ");
    door.set_account(May::Code(&typed), "robin@example.com", "a long password", b"").unwrap();
    assert!(door.set_account(May::Code(&code), "sam@example.com", "a long password", b"").is_err());
    door.log_in("robin@example.com", "a long password", Some("PC")).unwrap();

    // A forgotten password: the one who has the server starts over, and the devices stay.
    let store = Store::open(&dir.0, Limits::default()).unwrap();
    store.remove_account().unwrap();
    assert!(!door.has_account().unwrap());
    let code = store.new_code().unwrap();
    door.set_account(May::Code(&code), "robin@example.com", "a new password", b"").unwrap();
    door.log_in("robin@example.com", "a new password", Some("PC")).unwrap();
}

#[test]
fn versions() {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits { page: 5000, ..Limits::default() }).unwrap();
    let token = store.add_device("PC", false).unwrap();
    let mut client = Client::new(&start(store), &token).unwrap();
    let server = client.hello().unwrap().server;
    let key = Key::page(&new_uid());

    let first = put(&server, 0, "app", page("one"));
    assert_eq!(client.put(&key, &first).unwrap(), PutReply::Accepted(1));
    // The same push again, and a second one from the same version.
    assert_eq!(client.put(&key, &first).unwrap(), PutReply::Accepted(1));
    let late = client.put(&key, &put(&server, 0, "app", page("two"))).unwrap();
    assert_eq!(late, PutReply::Stale(1));
    let by_claude = client.put(&key, &put(&server, 1, "notes", page("claude"))).unwrap();
    assert_eq!(by_claude, PutReply::Accepted(2));

    let history = client.history(&key).unwrap();
    let list: Vec<(u64, &str)> = history.iter().map(|p| (p.version, p.by.via.as_str())).collect();
    assert_eq!(list, [(2, "notes"), (1, "app")]);
    let old = client.past(&key, 1).unwrap().unwrap();
    assert_eq!(old.value, first.value);
    assert!(client.past(&key, 9).unwrap().is_none());

    assert_eq!(client.put(&key, &put(&server, 2, "app", page(&"x".repeat(6000)))), Err(Fail::TooBig));
    assert!(matches!(client.put(&key, &put(&server, 2, "app", json!(5))), Err(Fail::Other(_))));
    assert_eq!(client.put(&key, &put(&new_uid(), 2, "app", page("x"))), Err(Fail::OtherServer));
}

#[test]
fn search_and_clean_up() {
    let dir = Dir::new();
    let mut store = Store::open(&dir.0, Limits::default()).unwrap();
    store.add_device("PC", false).unwrap();
    let device = store.devices().unwrap().remove(0);
    let server = store.hello(&device).server;
    let mut add = |title: &str, text: &str, extra: Value| {
        let id = new_uid();
        let mut meta = json!({ "title": title, "trashed": false, "place": 1 });
        meta.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let content = put(&server, 0, "app", page(text));
        store.put(&device, &Key::page(&id), &content).unwrap();
        store.put(&device, &Key::meta(&id), &put(&server, 0, "app", meta)).unwrap();
        id
    };
    let plan = add("Plan", "buy red fleece", json!({}));
    let nested = add("Nested", "fleece", json!({ "trashed": true }));
    add("Deep", "fleece", json!({ "parent": nested }));
    let gone = add("Old", "fleece secret", json!({ "gone": 1 }));

    let found = store.search("FLEECE red").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((&found[0].page, found[0].line.as_str()), (&plan, "buy red fleece"));
    assert_eq!(store.search("plan").unwrap()[0].block, "");
    assert_eq!(store.pages().unwrap().len(), 3);

    // One picture is the icon of a page, the other one is nowhere.
    let [icon, stray] = ["a", "b"].map(|letter| format!("{}.png", letter.repeat(64)));
    for name in [&icon, &stray] {
        let part = dir.0.join("part");
        std::fs::write(&part, b"picture").unwrap();
        store.add_file(name, &part, 7).unwrap();
    }
    let looks = json!({ "title": "Looks", "trashed": false, "place": 1, "icon": format!("picture:{icon}") });
    store.put(&device, &Key::meta(&new_uid()), &put(&server, 0, "app", looks)).unwrap();

    store.clean_up().unwrap();
    assert!(!store.get(&Key::page(&gone), None).unwrap().unwrap().value.is_null());
    store.clean_up_at(now() + 40 * 24 * 60 * 60).unwrap();
    assert!(store.file_path(&icon).is_some_and(|path| path.exists()));
    assert!(!store.file_path(&stray).is_some_and(|path| path.exists()));
    assert!(store.get(&Key::page(&gone), None).unwrap().unwrap().value.is_null());
    assert!(store.get(&Key::page(&plan), None).unwrap().unwrap().value["blocks"].is_array());
}

#[test]
fn a_backup_is_a_new_server() {
    let (dir, copy) = (Dir::new(), Dir::new());
    let mut store = Store::open(&dir.0, Limits::default()).unwrap();
    store.add_device("PC", false).unwrap();
    let device = store.devices().unwrap().remove(0);
    let server = store.hello(&device).server;
    let key = Key::page(&new_uid());
    store.put(&device, &key, &put(&server, 0, "app", page("kept"))).unwrap();
    let to = copy.0.join("backup");
    store.backup(&to).unwrap();
    assert!(matches!(store.backup(&to), Err(Bad::Request(_))));
    let restored = Store::open(&to, Limits::default()).unwrap();
    assert_ne!(restored.hello(&device).server, server);
    assert!(restored.get(&key, None).unwrap().is_some());
    assert_eq!(restored.devices().unwrap().len(), 1);
}

// ---- the app's folder ----

/// Changes library.json directly, as the app would with no page open.
struct List(PathBuf);

impl Live for List {
    fn put(&mut self, token: &str, batch: &[Incoming]) -> Outcome {
        let mut list = read(&self.0);
        for Incoming { key, now, .. } in batch {
            let pages = list["pages"].as_array_mut().unwrap();
            pages.retain(|page| page["uid"] != key.id.as_str());
            if is_gone(now) {
                list["deleted"].as_array_mut().unwrap().push(key.id.clone().into());
                continue;
            }
            let mut page = now.clone();
            page["uid"] = key.id.clone().into();
            pages.push(page);
        }
        list["sync"] = token.into();
        files::write(&self.0, &list.to_string()).unwrap();
        Outcome::Saved
    }

    fn arrived(&mut self, _: &[String]) {}
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

struct Pc {
    dir: Dir,
    folder: Folder<List>,
    engine: Engine,
    client: Client,
}

impl Pc {
    fn new(address: &str, token: &str) -> Pc {
        let dir = Dir::new();
        let list = json!({ "version": 2, "pages": [], "deleted": [] });
        files::write(&dir.0.join("library.json"), &list.to_string()).unwrap();
        std::fs::create_dir_all(dir.0.join("pages")).unwrap();
        std::fs::create_dir_all(dir.0.join("files")).unwrap();
        let live = List(dir.0.join("library.json"));
        let folder = Folder::new(&dir.0, OpenPages::default(), live);
        let engine = Engine::open(&dir.0.join("sync"), "app");
        Pc { folder, engine, client: Client::new(address, token).unwrap(), dir }
    }

    fn sync(&mut self) -> Report {
        self.engine.round(&mut self.folder, &mut self.client).unwrap()
    }

    fn page_path(&self, id: &str) -> PathBuf {
        self.dir.0.join("pages").join(format!("{id}.json"))
    }

    fn add(&self, title: &str, blocks: Value) -> String {
        let id = new_uid();
        let file = json!({ "title": title, "blocks": blocks, "tags": ["kept"] });
        files::write(&self.page_path(&id), &file.to_string()).unwrap();
        let path = self.dir.0.join("library.json");
        let mut list = read(&path);
        let mut page = meta_value(title, None, None, false, 5);
        page["uid"] = id.clone().into();
        list["pages"].as_array_mut().unwrap().push(page);
        files::write(&path, &list.to_string()).unwrap();
        id
    }
}

#[test]
fn two_folders() {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits { file: 100_000, ..Limits::default() }).unwrap();
    let tokens = [store.add_device("a", false).unwrap(), store.add_device("b", false).unwrap()];
    let address = start(store);
    let (mut a, mut b) = (Pc::new(&address, &tokens[0]), Pc::new(&address, &tokens[1]));

    // A page of an older version: no ids, and a picture called 1.png.
    std::fs::write(a.dir.0.join("files/1.png"), b"not really a picture").unwrap();
    let id = a.add("Fleece", json!([
        { "type": "p", "text": [{ "t": "hello" }] },
        { "type": "image", "data": { "file": "1.png", "name": "cat.png" } }]));
    // And a picture as its icon.
    let small = a.dir.0.join("files/small.png");
    std::fs::write(&small, b"small").unwrap();
    let icon = files::name_of(&small).unwrap();
    std::fs::rename(&small, small.with_file_name(&icon)).unwrap();
    let path = a.dir.0.join("library.json");
    let mut list = read(&path);
    list["pages"][0]["icon"] = format!("picture:{icon}").into();
    files::write(&path, &list.to_string()).unwrap();
    assert_eq!(a.sync(), Report::default());
    assert_eq!(b.sync(), Report::default());
    let there = read(&b.page_path(&id));
    assert_eq!(std::fs::read(b.dir.0.join("files").join(&icon)).unwrap(), b"small");
    assert_eq!(there["blocks"][0]["text"][0]["t"], "hello");
    assert_eq!(there["tags"], json!(["kept"]));
    let picture = there["blocks"][1]["data"]["file"].as_str().unwrap();
    assert!(files::is_name(picture) && picture.ends_with(".png"));
    assert_eq!(std::fs::read(b.dir.0.join("files").join(picture)).unwrap(), b"not really a picture");
    assert_eq!(read(&b.dir.0.join("library.json"))["pages"][0]["title"], "Fleece");

    // Both edit it.
    let edit = |pc: &Pc, block: usize, text: &str| {
        let mut file = read(&pc.page_path(&id));
        file["blocks"][block]["text"] = json!([{ "t": text }]);
        files::write(&pc.page_path(&id), &file.to_string()).unwrap();
    };
    edit(&a, 0, "hello from a");
    edit(&b, 0, "well hello");
    a.sync();
    b.sync();
    a.sync();
    let texts: HashMap<&str, String> = [("a", &a), ("b", &b)]
        .map(|(name, pc)| (name, read(&pc.page_path(&id))["blocks"][0]["text"].to_string()))
        .into();
    assert_eq!(texts["a"], texts["b"]);
    assert_eq!(texts["a"], json!([{ "t": "well hello from a" }]).to_string());

    // Too big a file stays here, and the page still goes.
    std::fs::write(a.dir.0.join("files/2.bin"), vec![7u8; 200_000]).unwrap();
    let big = a.add("Big", json!([{ "type": "file", "data": { "file": "2.bin", "name": "x" } }]));
    let report = a.sync();
    assert!(report.problems[0].contains("too big"), "{report:?}");
    b.sync();
    assert!(b.page_path(&big).exists());
    assert!(!b.dir.0.join("files").read_dir().unwrap().any(|f| {
        f.unwrap().metadata().unwrap().len() == 200_000
    }));
}

#[test]
fn many_at_once() {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits { page: 20_000, ..Limits::default() }).unwrap();
    let token = store.add_device("PC", false).unwrap();
    let reader = store.add_device("Reader", true).unwrap();
    let address = start(store);
    let mut client = Client::new(&address, &token).unwrap();
    let server = client.hello().unwrap().server;
    assert!(client.hello().unwrap().batch > 1);

    let mut puts: Vec<(Key, Put)> = (0..450)
        .map(|i| (Key::page(&new_uid()), put(&server, 0, "app", page(&format!("text {i}")))))
        .collect();
    puts[3].1.value = json!(5); // Not a page.
    puts[4].1.base = 7; // Of a version that never was.
    puts[5].1.value = page(&"x".repeat(30_000));
    let replies = client.put_all(&puts);
    assert_eq!(replies.len(), 450);
    assert!(matches!(replies[3], Err(Fail::Other(_))));
    assert_eq!(replies[4], Ok(PutReply::Stale(0)));
    assert_eq!(replies[5], Err(Fail::TooBig));
    let fine = |i: &usize| ![3, 4, 5].contains(i);
    assert!((0..450).filter(fine).all(|i| replies[i] == Ok(PutReply::Accepted(1))));
    // They are there in the order in which they were sent.
    let changes = client.changes(0).unwrap();
    let there: Vec<&str> = changes.items.iter().map(|change| change.id.as_str()).collect();
    let sent: Vec<&str> = (0..450).filter(fine).map(|i| puts[i].0.id.as_str()).collect();
    assert_eq!(there, sent);
    // Sent again as they are, they count once.
    assert_eq!(client.put_all(&puts), replies);
    assert_eq!(client.changes(0).unwrap().next, changes.next);

    let keys: Vec<Key> = puts.iter().map(|(key, _)| key.clone()).collect();
    let mut got = Vec::new();
    while got.len() < keys.len() {
        let some = client.get_all(&keys[got.len()..]);
        assert!(!some.is_empty());
        got.extend(some);
    }
    for (i, item) in got.into_iter().enumerate() {
        let value = item.unwrap().map(|item| item.value);
        assert_eq!(value, fine(&i).then(|| puts[i].1.value.clone()));
    }

    let mut other = puts[..3].to_vec();
    other.iter_mut().for_each(|(_, put)| put.server = new_uid());
    assert!(client.put_all(&other).iter().all(|reply| *reply == Err(Fail::OtherServer)));
    let mut reader = Client::new(&address, &reader).unwrap();
    let no = reader.put_all(&puts[..3]);
    assert!(no.len() == 3 && no.iter().all(|reply| matches!(reply, Err(Fail::Denied(_)))));
}

#[test]
fn files_side_by_side() {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits { file: 100_000, ..Limits::default() }).unwrap();
    let token = store.add_device("PC", false).unwrap();
    let address = start(store);
    let mut client = Client::new(&address, &token).unwrap();
    let here = Dir::new();
    let mut jobs = Vec::new();
    for i in 0..40usize {
        let path = here.0.join(format!("{i}.png"));
        std::fs::write(&path, format!("{i} ").repeat(1000 + i * 100)).unwrap();
        jobs.push((files::name_of(&path).unwrap(), path));
    }
    let large = here.0.join("large.png");
    std::fs::write(&large, vec![1; 200_000]).unwrap();
    jobs.push((files::name_of(&large).unwrap(), large));
    jobs.push((files::name_of(&jobs[0].1).unwrap(), here.0.join("nowhere.png")));
    let results = client.send_files(&jobs);
    assert!(results[..40].iter().all(Result::is_ok), "{results:?}");
    assert_eq!(results[40], Err(Fail::TooBig));
    assert!(matches!(results[41], Err(Fail::Other(_))));

    let there = Dir::new();
    let mut wanted: Vec<(String, PathBuf)> =
        jobs[..40].iter().map(|(name, _)| (name.clone(), there.0.join(name))).collect();
    let nowhere = format!("{}{}.png", new_uid(), new_uid());
    wanted.push((nowhere.clone(), there.0.join(&nowhere)));
    let results = client.fetch_files(&wanted);
    assert!(results[..40].iter().all(|result| *result == Ok(true)), "{results:?}");
    assert_eq!(results[40], Ok(false));
    for ((_, from), (_, to)) in jobs.iter().zip(&wanted).take(40) {
        assert_eq!(std::fs::read(from).unwrap(), std::fs::read(to).unwrap());
    }
    assert_eq!(std::fs::read_dir(&there.0).unwrap().count(), 40, "nothing half done is left");

    let mut wrong = Client::new(&address, "notes_wrong").unwrap();
    assert!(wrong.send_files(&jobs).iter().all(|result| matches!(result, Err(Fail::Denied(_)))));
}

// ---- a server far away ----

/// A line to the server on which everything takes `delay` in each direction. With `old`, the
/// server looks like one of before 0.2, which takes one thing at a time.
fn far(server: &str, delay: Duration, old: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = server.to_string();
    std::thread::spawn(move || {
        for here in listener.incoming() {
            let here = here.unwrap();
            let there = TcpStream::connect(&server).unwrap();
            carry(here.try_clone().unwrap(), there.try_clone().unwrap(), delay, false);
            carry(there, here, delay, old);
        }
    });
    address
}

fn carry(mut from: TcpStream, mut to: TcpStream, delay: Duration, old: bool) {
    let (send, sent) = channel::<(Instant, Vec<u8>)>();
    to.set_nodelay(true).unwrap();
    std::thread::spawn(move || {
        let mut part = vec![0; 64 * 1024];
        while let Ok(size @ 1..) = from.read(&mut part) {
            let mut bytes = part[..size].to_vec();
            if old && let Some(at) = bytes.windows(8).position(|some| some == b"\"batch\":") {
                bytes[at + 1] = b'x';
            }
            if send.send((Instant::now() + delay, bytes)).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        for (when, bytes) in sent {
            std::thread::sleep(when.saturating_duration_since(Instant::now()));
            if to.write_all(&bytes).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    });
}

/// Pages with text, one in eight with a picture. Returns how long they take to the server and
/// from there to another PC.
fn time_far(pages: usize, old: bool) -> [Duration; 2] {
    let dir = Dir::new();
    let store = Store::open(&dir.0, Limits::default()).unwrap();
    let tokens = [store.add_device("a", false).unwrap(), store.add_device("b", false).unwrap()];
    // As far as the real one.
    let address = far(&start(store), Duration::from_millis(65), old);
    let (mut a, mut b) = (Pc::new(&address, &tokens[0]), Pc::new(&address, &tokens[1]));
    assert_eq!(a.client.hello().unwrap().batch == 0, old);
    let mut list = Vec::new();
    for i in 0..pages {
        let id = new_uid();
        let text = format!("This is line {i}. ").repeat(100);
        let mut blocks = json!([{ "id": new_uid(), "type": "p", "text": [{ "t": text }] }]);
        if i % 8 == 0 {
            let path = a.dir.0.join("files/new.png");
            std::fs::write(&path, format!("{i} ").repeat(50_000)).unwrap();
            let name = files::name_of(&path).unwrap();
            std::fs::rename(&path, path.with_file_name(&name)).unwrap();
            let picture = json!({ "id": new_uid(), "type": "image", "data": { "file": name } });
            blocks.as_array_mut().unwrap().push(picture);
        }
        let file = json!({ "title": "x", "blocks": blocks });
        files::write(&a.page_path(&id), &file.to_string()).unwrap();
        let mut page = meta_value(&format!("Page {i}"), None, None, false, i as i64);
        page["uid"] = id.into();
        list.push(page);
    }
    let all = json!({ "version": 2, "pages": list, "deleted": [] });
    files::write(&a.dir.0.join("library.json"), &all.to_string()).unwrap();

    let times = [&mut a, &mut b].map(|pc| {
        let began = Instant::now();
        assert_eq!(pc.sync(), Report::default());
        began.elapsed()
    });
    let count = |pc: &Pc, folder: &str| pc.dir.0.join(folder).read_dir().unwrap().count();
    assert_eq!(count(&b, "pages"), pages);
    assert_eq!(count(&b, "files"), pages.div_ceil(8));
    // Straight to the terminal: how long it took is worth reading when it is fine, too.
    let said = format!("{pages} pages, one by one: {old}, there and back: {times:?}\n");
    std::io::stderr().write_all(said.as_bytes()).unwrap();
    times
}

#[test]
fn far_away() {
    let [there, back] = time_far(600, false);
    assert!(there < Duration::from_secs(20) && back < Duration::from_secs(20));
}

#[test]
fn an_older_server_gets_them_one_by_one() {
    time_far(40, true);
}
