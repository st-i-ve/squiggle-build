//! Several devices and a server in memory, with everything going wrong that can go wrong.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use notes_sync::client::{Fail, Remote};
use notes_sync::engine::{Engine, Host, Incoming, Local, Outcome, Report};
use notes_sync::merge::{is_gone, rebase};
use notes_sync::proto::{By, Change, Changes, Item, Put, PutReply};
use notes_sync::{Key, Kind, new_uid};
use serde_json::{Value, json};

/// The same numbers every time, so that a failure can be repeated.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.next(n) == 0
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        let path = std::env::temp_dir().join(format!("notes-sync-test-{}", new_uid()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- the server ----

#[derive(Default)]
struct Server {
    name: String,
    seq: u64,
    items: HashMap<Key, (u64, u64, Value)>,
    pushes: HashMap<String, u64>,
}

/// One device's connection.
struct Line {
    server: Rc<RefCell<Server>>,
    /// One request in so many gets lost, or its answer does. 0: none.
    loses: usize,
    dice: Dice,
    lose_next_put_reply: bool,
    /// What was asked, each time.
    asked: Vec<&'static str>,
    files: HashSet<String>,
    /// How many things are in one question at most.
    batch: usize,
}

impl Line {
    fn new(server: &Rc<RefCell<Server>>, seed: u64) -> Line {
        Line { server: server.clone(), loses: 0, dice: Dice(seed), lose_next_put_reply: false,
            asked: Vec::new(), files: HashSet::new(), batch: 5 }
    }

    fn lost(&mut self) -> Result<(), Fail> {
        if self.loses > 0 && self.dice.one_in(self.loses) {
            return Err(Fail::Offline("lost".into()));
        }
        Ok(())
    }
}

impl Remote for Line {
    fn changes(&mut self, after: u64) -> Result<Changes, Fail> {
        self.lost()?;
        let server = self.server.borrow();
        let mut items: Vec<(u64, Change)> = server
            .items
            .iter()
            .filter(|(_, (_, seq, _))| *seq > after)
            .map(|(key, (version, seq, value))| {
                let gone = value.get("gone").and_then(Value::as_u64);
                (*seq, Change { kind: key.kind, id: key.id.clone(), version: *version, gone })
            })
            .collect();
        items.sort_by_key(|(seq, _)| *seq);
        let more = items.len() > 7;
        items.truncate(7);
        let next = items.last().map_or(after, |(seq, _)| *seq);
        let items = items.into_iter().map(|(_, change)| change).collect();
        Ok(Changes { server: server.name.clone(), next, more, items })
    }

    fn get(&mut self, key: &Key) -> Result<Option<Item>, Fail> {
        self.lost()?;
        let server = self.server.borrow();
        let item = server.items.get(key).map(|(version, _, value)| Item {
            version: *version,
            value: value.clone(),
            by: By::default(),
        });
        Ok(item)
    }

    fn put(&mut self, key: &Key, put: &Put) -> Result<PutReply, Fail> {
        self.lost()?;
        let reply = {
            let mut server = self.server.borrow_mut();
            if server.name != put.server {
                return Err(Fail::OtherServer);
            }
            let version = server.items.get(key).map_or(0, |item| item.0);
            if let Some(version) = server.pushes.get(&put.push) {
                PutReply::Accepted(*version)
            } else if version != put.base {
                PutReply::Stale(version)
            } else {
                server.seq += 1;
                let seq = server.seq;
                server.items.insert(key.clone(), (version + 1, seq, put.value.clone()));
                server.pushes.insert(put.push.clone(), version + 1);
                PutReply::Accepted(version + 1)
            }
        };
        if std::mem::take(&mut self.lose_next_put_reply) {
            return Err(Fail::Offline("reply lost".into()));
        }
        self.lost()?;
        Ok(reply)
    }

    /// Like the real one: some at a time, and an answer that gets lost is lost for all of them.
    fn put_all(&mut self, puts: &[(Key, Put)]) -> Vec<Result<PutReply, Fail>> {
        let mut out: Vec<Result<PutReply, Fail>> = Vec::new();
        for some in puts.chunks(self.batch) {
            self.asked.push("put");
            let loses = std::mem::take(&mut self.loses);
            let replies: Vec<_> = some.iter().map(|(key, put)| self.put(key, put)).collect();
            self.loses = loses;
            let failed = replies.iter().find_map(|r| r.as_ref().err().filter(|f| f.stops_all()));
            if let Err(fail) = failed.map_or_else(|| self.lost(), |fail| Err(fail.clone())) {
                out.resize(puts.len(), Err(fail));
                return out;
            }
            out.extend(replies);
        }
        out
    }

    fn get_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Fail>> {
        self.asked.push("get");
        if let Err(fail) = self.lost() {
            return vec![Err(fail); keys.len()];
        }
        let loses = std::mem::take(&mut self.loses);
        // Never more than there is room for in one answer.
        let items = keys.iter().take(self.batch).map(|key| self.get(key)).collect();
        self.loses = loses;
        items
    }

    fn missing(&mut self, names: &[String]) -> Result<Vec<String>, Fail> {
        self.asked.push("missing");
        self.lost()?;
        Ok(names.iter().filter(|name| !self.files.contains(*name)).cloned().collect())
    }

    fn send_file(&mut self, name: &str, _: &Path) -> Result<(), Fail> {
        self.lost()?;
        self.files.insert(name.into());
        Ok(())
    }

    fn fetch_file(&mut self, _: &str, _: &Path) -> Result<bool, Fail> {
        Ok(false)
    }
}

// ---- a device ----

/// Notes as the app has them: page contents with their token, and the list with one token.
#[derive(Clone, Debug, Default)]
struct Notes {
    pages: BTreeMap<String, (String, Value)>,
    metas: BTreeMap<String, Value>,
    list_token: String,
    deleted: HashSet<String>,
}

struct App {
    /// What is typed goes here first.
    memory: Notes,
    disk: Notes,
    files: PathBuf,
    dice: Dice,
    /// Whether saving after a merge can be late or refused.
    moody: bool,
    late: bool,
}

impl App {
    fn save(&mut self) {
        self.disk = self.memory.clone();
    }

    fn value(&self, key: &Key) -> Option<&Value> {
        match key.kind {
            Kind::Page => self.memory.pages.get(&key.id).map(|page| &page.1),
            Kind::Meta => self.memory.metas.get(&key.id),
        }
    }
}

impl Host for App {
    fn keys(&mut self) -> io::Result<Vec<(Key, u64)>> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let stamp = |value: Option<&Value>| {
            let mut hash = DefaultHasher::new();
            value.map(Value::to_string).hash(&mut hash);
            hash.finish()
        };
        let mut out = Vec::new();
        for (id, meta) in &self.disk.metas {
            out.push((Key::meta(id), stamp(Some(meta))));
            out.push((Key::page(id), stamp(self.disk.pages.get(id).map(|page| &page.1))));
        }
        Ok(out)
    }

    fn deleted(&mut self) -> io::Result<HashSet<String>> {
        Ok(self.disk.deleted.clone())
    }

    fn read(&mut self, key: &Key) -> io::Result<Option<Local>> {
        let page = self.disk.pages.get(&key.id);
        let meta = self.disk.metas.get(&key.id);
        Ok(match key.kind {
            Kind::Page => page.map(|p| Local { token: p.0.clone(), value: p.1.clone() }),
            Kind::Meta => {
                meta.map(|m| Local { token: self.disk.list_token.clone(), value: m.clone() })
            }
        })
    }

    fn put(&mut self, token: &str, batch: &[Incoming]) -> Outcome {
        if self.moody && self.dice.one_in(6) {
            return Outcome::NotNow;
        }
        for Incoming { key, was, now } in batch {
            let mut now = now.clone();
            if let Some(mine) = self.value(key)
                && !is_gone(&now)
            {
                now = rebase(key.kind, was.as_ref(), mine, &now).unwrap();
            }
            if key.kind == Kind::Page {
                self.memory.pages.insert(key.id.clone(), (token.into(), now));
                continue;
            }
            self.memory.list_token = token.into();
            if is_gone(&now) {
                self.memory.metas.remove(&key.id);
                self.memory.pages.remove(&key.id);
                self.memory.deleted.insert(key.id.clone());
            } else {
                self.memory.deleted.remove(&key.id);
                self.memory.metas.insert(key.id.clone(), now);
            }
        }
        if self.late || self.moody && self.dice.one_in(6) {
            return Outcome::Unsaved;
        }
        self.save();
        Outcome::Saved
    }

    fn files(&self) -> &Path {
        &self.files
    }

    fn arrived(&mut self, _: &[String]) {}
}

struct Device {
    folder: Folder,
    app: App,
    engine: Engine,
    line: Line,
}

impl Device {
    fn new(server: &Rc<RefCell<Server>>, seed: u64) -> Device {
        let folder = Folder::new();
        let app = App {
            memory: Notes::default(),
            disk: Notes::default(),
            files: folder.0.join("files"),
            dice: Dice(seed * 7 + 1),
            moody: false,
            late: false,
        };
        let engine = Engine::open(&folder.0, "test");
        Device { folder, app, engine, line: Line::new(server, seed * 11 + 5) }
    }

    fn round(&mut self) -> Result<Report, Fail> {
        self.engine.round(&mut self.app, &mut self.line)
    }

    /// The power goes out.
    fn crash(&mut self) {
        self.app.memory = self.app.disk.clone();
        self.engine = Engine::open(&self.folder.0, "test");
    }

    fn add_page(&mut self, title: &str, blocks: Value) -> String {
        let id = new_uid();
        self.app.memory.pages.insert(id.clone(), (String::new(), json!({ "blocks": blocks })));
        let meta = json!({ "title": title, "trashed": false, "place": 1 });
        self.app.memory.metas.insert(id.clone(), meta);
        id
    }

    fn page(&mut self, id: &str) -> &mut Value {
        &mut self.app.memory.pages.get_mut(id).unwrap().1
    }

    fn type_into(&mut self, id: &str, block: usize, text: &str) {
        self.page(id)["blocks"][block]["text"] = json!([{ "t": text }]);
    }

    fn text(&self, id: &str) -> Vec<String> {
        let page = &self.app.memory.pages[id].1;
        let blocks = page["blocks"].as_array().unwrap();
        blocks.iter().map(|b| b["text"][0]["t"].as_str().unwrap_or("").to_string()).collect()
    }

    fn sync(&mut self) {
        self.app.save();
        let report = self.round().unwrap();
        assert_eq!(report, Report::default());
    }
}

fn server() -> Rc<RefCell<Server>> {
    Rc::new(RefCell::new(Server { name: new_uid(), ..Server::default() }))
}

fn block(text: &str) -> Value {
    json!({ "id": new_uid(), "type": "p", "text": [{ "t": text }] })
}

/// Two devices that both have one page.
fn pair(text: &str) -> (Rc<RefCell<Server>>, Device, Device, String) {
    let server = server();
    let (mut a, mut b) = (Device::new(&server, 1), Device::new(&server, 2));
    let id = a.add_page("Page", json!([block(text), block("end")]));
    a.sync();
    b.sync();
    assert_eq!(b.text(&id), [text, "end"]);
    (server, a, b, id)
}

#[test]
fn a_lost_reply_does_not_double_anything() {
    let (_, mut a, mut b, id) = pair("start");
    a.type_into(&id, 0, "start hel");
    a.app.save();
    a.line.lose_next_put_reply = true;
    assert!(a.round().is_err());
    // Goes on typing, and the program is started again.
    a.type_into(&id, 0, "start hello");
    a.app.save();
    a.crash();
    a.sync();
    b.sync();
    assert_eq!(b.text(&id), ["start hello", "end"]);
    assert_eq!(a.text(&id), b.text(&id));
}

#[test]
fn typing_goes_on_while_a_merge_arrives() {
    let (_, mut a, mut b, id) = pair("one");
    b.type_into(&id, 1, "end from b");
    b.sync();
    a.type_into(&id, 0, "one saved");
    a.app.save();
    a.type_into(&id, 0, "one saved and not saved");
    a.round().unwrap();
    assert_eq!(a.text(&id), ["one saved and not saved", "end from b"]);
    a.sync();
    b.sync();
    assert_eq!(a.text(&id), b.text(&id));
}

#[test]
fn a_crash_between_merging_and_saving() {
    for saved in [false, true] {
        let (_, mut a, mut b, id) = pair("one");
        b.type_into(&id, 0, "one apple");
        b.sync();
        a.type_into(&id, 0, "one pear");
        a.app.save();
        // The merge reaches the disk, or not, and the engine never hears about it.
        a.app.moody = true;
        while a.app.memory.pages[&id].0.is_empty() {
            a.round().unwrap();
        }
        if saved {
            a.app.save();
        }
        a.crash();
        a.app.moody = false;
        a.sync();
        b.sync();
        assert_eq!(a.text(&id)[0].matches("pear").count(), 1, "{:?}", a.text(&id));
        assert_eq!(a.text(&id)[0].matches("apple").count(), 1, "{:?}", a.text(&id));
        assert_eq!(a.text(&id), b.text(&id));
    }
}

#[test]
fn another_server_or_an_old_backup() {
    let (server, mut a, mut b, id) = pair("one");
    let backup = {
        let server = server.borrow();
        (server.seq, server.items.clone())
    };
    a.type_into(&id, 0, "one after the backup");
    a.sync();
    b.sync();
    {
        let mut server = server.borrow_mut();
        (server.seq, server.items) = backup;
        server.pushes.clear();
        server.name = new_uid();
    }
    b.type_into(&id, 1, "end offline");
    a.sync();
    b.sync();
    a.sync();
    assert_eq!(a.text(&id), ["one after the backup", "end offline"]);
    assert_eq!(a.text(&id), b.text(&id));
}

#[test]
fn deleted_for_good() {
    let (_, mut a, mut b, id) = pair("one");
    let delete = |device: &mut Device| {
        device.app.memory.metas.remove(&id);
        device.app.memory.pages.remove(&id);
        device.app.memory.deleted.insert(id.clone());
    };
    // Nobody else touched it: it goes everywhere.
    let mut c = Device::new(&a.line.server.clone(), 3);
    delete(&mut a);
    a.sync();
    b.sync();
    c.sync();
    assert!(b.app.disk.metas.is_empty() && b.app.disk.pages.is_empty());
    assert!(c.app.disk.metas.is_empty() && c.app.disk.pages.is_empty());

    // Edited on another device meanwhile: it is back in the Trash there and here.
    let (_, mut a, mut b, id) = pair("one");
    a.app.memory.metas.remove(&id);
    a.app.memory.pages.remove(&id);
    a.app.memory.deleted.insert(id.clone());
    b.type_into(&id, 0, "one more thing");
    a.sync();
    b.sync();
    for _ in 0..3 {
        a.app.save();
        a.round().unwrap();
        b.round().unwrap();
    }
    for device in [&a, &b] {
        assert_eq!(device.text(&id)[0], "one more thing");
        assert_eq!(device.app.disk.metas[&id]["trashed"], true);
        assert!(device.app.disk.metas[&id].get("gone").is_none());
    }
}

/// The same with a new title instead of new text.
#[test]
fn a_new_title_brings_a_deleted_page_back() {
    for deleter_first in [true, false] {
        let (_, mut a, mut b, id) = pair("one");
        a.app.memory.metas.remove(&id);
        a.app.memory.pages.remove(&id);
        a.app.memory.deleted.insert(id.clone());
        b.app.memory.metas.get_mut(&id).unwrap()["title"] = "Renamed".into();
        a.app.save();
        b.app.save();
        for _ in 0..4 {
            let order = if deleter_first { [&mut a, &mut b] } else { [&mut b, &mut a] };
            for device in order {
                device.round().unwrap();
                device.app.save();
            }
        }
        for device in [&a, &b] {
            assert_eq!(device.app.disk.metas[&id]["title"], "Renamed", "{deleter_first}");
            assert_eq!(device.app.disk.metas[&id]["trashed"], true);
            assert_eq!(device.text(&id)[0], "one");
        }
    }
}

#[test]
fn records_that_are_saved_late() {
    let (_, mut a, mut b, id) = pair("one");
    let other = a.add_page("Other", json!([block("two")]));
    a.sync();
    b.sync();
    a.app.memory.metas.get_mut(&id).unwrap()["title"] = "New".into();
    a.sync();
    b.app.late = true;
    b.round().unwrap();
    // Before the first record is saved, another one comes.
    a.app.memory.metas.get_mut(&other).unwrap()["title"] = "New, too".into();
    a.sync();
    b.app.late = false;
    b.round().unwrap();
    b.app.save();
    b.round().unwrap();
    b.app.save();
    assert_eq!(b.round().unwrap(), Report::default());
    assert_eq!(a.app.disk.metas, b.app.disk.metas);
}

#[test]
fn many_pages_need_few_questions() {
    let server = server();
    let (mut a, mut b) = (Device::new(&server, 1), Device::new(&server, 2));
    for device in [&mut a, &mut b] {
        device.line.batch = 200;
    }
    for i in 0..1000 {
        a.add_page(&format!("Page {i}"), json!([block(&format!("text {i}"))]));
    }
    a.sync();
    assert!(a.line.asked.len() <= 12, "{:?}", a.line.asked);
    b.sync();
    assert!(b.line.asked.len() <= 12, "{:?}", b.line.asked);
    assert_eq!(a.app.disk.metas, b.app.disk.metas);
    assert!(a.app.disk.pages.iter().all(|(id, page)| b.app.disk.pages[id].1 == page.1));
    a.line.asked.clear();
    a.sync();
    assert!(a.line.asked.is_empty(), "nothing is new");
}

/// Also when the one above has a picture that has to be sent first.
#[test]
fn a_page_is_never_sent_before_the_one_it_is_in() {
    let server = server();
    let mut a = Device::new(&server, 1);
    let mut above: Option<String> = None;
    let mut ids = Vec::new();
    std::fs::create_dir_all(&a.app.files).unwrap();
    for i in 0..30 {
        let id = a.add_page(&format!("Page {i}"), json!([block("text")]));
        let meta = a.app.memory.metas.get_mut(&id).unwrap();
        if let Some(above) = &above {
            meta["parent"] = above.as_str().into();
        }
        if i % 7 == 2 {
            let name = format!("{}{}.png", new_uid(), new_uid());
            std::fs::write(a.app.files.join(&name), "picture").unwrap();
            meta["icon"] = format!("picture:{name}").into();
        }
        above = Some(id.clone());
        ids.push(id);
    }
    a.sync();
    assert_eq!(a.line.files.len(), 4);
    let server = server.borrow();
    let order: Vec<u64> = ids.iter().map(|id| server.items[&Key::meta(id)].1).collect();
    assert!(order.is_sorted(), "{order:?}");
}

/// Every round that breaks off still gets some of it there, and nothing goes twice.
#[test]
fn what_arrived_counts_although_the_line_broke() {
    let server = server();
    let mut a = Device::new(&server, 1);
    for i in 0..40 {
        a.add_page(&format!("Page {i}"), json!([block("text")]));
    }
    a.app.save();
    a.line.loses = 4;
    let mut rounds = 0;
    while a.round().is_err() {
        rounds += 1;
        assert!(rounds < 200, "it has to get on");
    }
    a.line.loses = 0;
    a.sync();
    let server = server.borrow();
    assert_eq!(server.items.len(), 80);
    assert!(server.items.values().all(|(version, ..)| *version == 1), "nothing came twice");
}

// ---- everything at once ----

/// Every word that is typed is different, so that a lost one is noticed.
struct Writer {
    dice: Dice,
    count: usize,
    /// Words that somebody deleted or typed over. Those may be gone.
    deleted: BTreeSet<String>,
}

fn words(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => {
            let words = text.split(|c: char| !c.is_alphanumeric());
            out.extend(words.filter(|w| w.starts_with("zz")).map(String::from));
        }
        Value::Array(list) => list.iter().for_each(|value| words(value, out)),
        Value::Object(map) => map.values().for_each(|value| words(value, out)),
        _ => {}
    }
}

impl Writer {
    fn word(&mut self) -> String {
        self.count += 1;
        format!("zz{}", self.count)
    }

    fn drop_words(&mut self, value: &Value) {
        words(value, &mut self.deleted);
    }

    fn new_block(&mut self) -> Value {
        let word = self.word();
        match self.dice.next(6) {
            0 => json!({ "id": new_uid(), "type": "table", "data": { "header": true,
                "columns": [{ "id": new_uid() }, { "id": new_uid() }],
                "rows": [{ "id": new_uid(), "cells": [word, ""] },
                         { "id": new_uid(), "cells": ["", ""] }] } }),
            1 => json!({ "id": new_uid(), "type": "database", "data": { "name": word,
                "properties": [{ "id": 1, "name": "Name", "type": "title" },
                               { "id": 2, "name": "Note", "type": "text" }],
                "rows": [], "views": [{ "type": "table" }, { "type": "board" }] } }),
            2 => json!({ "id": new_uid(), "type": "todo", "done": false, "text": [{ "t": word }] }),
            _ => block(&word),
        }
    }

    /// Something a person could do.
    fn act(&mut self, device: &mut Device) {
        let ids: Vec<String> = device.app.memory.pages.keys().cloned().collect();
        if ids.is_empty() || (ids.len() < 4 && self.dice.one_in(15)) {
            let blocks = json!([self.new_block(), self.new_block()]);
            let title = self.word();
            device.add_page(&title, blocks);
            return;
        }
        let id = ids[self.dice.next(ids.len())].clone();
        if self.dice.one_in(12) {
            let word = self.word();
            let Some(meta) = device.app.memory.metas.get_mut(&id) else { return };
            match self.dice.next(3) {
                0 => meta["title"] = format!("{} {word}", meta["title"].as_str().unwrap()).into(),
                1 => meta["place"] = self.dice.next(1000).into(),
                _ => meta["trashed"] = self.dice.one_in(2).into(),
            }
            return;
        }
        let word = self.word();
        let page = device.page(&id);
        let blocks = page["blocks"].as_array_mut().unwrap();
        let at = self.dice.next(blocks.len().max(1));
        if blocks.is_empty() || self.dice.one_in(5) {
            let new = self.new_block();
            blocks.insert(at.min(blocks.len()), new);
            return;
        }
        match self.dice.next(10) {
            0 => {
                let gone = blocks.remove(at);
                self.drop_words(&gone);
            }
            1 | 2 => {
                let block = blocks.remove(at);
                let to = self.dice.next(blocks.len() + 1);
                blocks.insert(to, block);
            }
            _ => self.edit(&mut blocks[at], word),
        }
    }

    fn edit(&mut self, block: &mut Value, word: String) {
        match block["type"].as_str().unwrap() {
            "table" => self.edit_table(&mut block["data"], word),
            "database" => {
                let rows = block["data"]["rows"].as_array_mut().unwrap();
                let at = self.dice.next(rows.len() + 1);
                if at == rows.len() {
                    // Few numbers on purpose, so that two devices pick the same one.
                    let id = 100 + self.dice.next(40);
                    if rows.iter().all(|row| row["id"] != id) {
                        rows.push(json!({ "id": id, "cells": { "1": word } }));
                    }
                } else if self.dice.one_in(8) {
                    let gone = rows.remove(at);
                    self.drop_words(&gone);
                } else {
                    let column = ["1", "2"][self.dice.next(2)];
                    let old = rows[at]["cells"][column].as_str().unwrap_or("").to_string();
                    rows[at]["cells"][column] = self.change(&old, word).into();
                }
            }
            _ => {
                let old = block["text"][0]["t"].as_str().unwrap_or("").to_string();
                block["text"] = json!([{ "t": self.change(&old, word) }]);
                if block["type"] == "todo" {
                    block["done"] = self.dice.one_in(2).into();
                }
            }
        }
    }

    fn change(&mut self, old: &str, word: String) -> String {
        let mut all: Vec<String> = old.split(' ').map(String::from).collect();
        let at = self.dice.next(all.len());
        if self.dice.one_in(3) {
            words(&all[at].as_str().into(), &mut self.deleted);
            all[at] = word;
        } else {
            all.insert(at + self.dice.next(2), word);
        }
        all.join(" ").trim().to_string()
    }

    fn edit_table(&mut self, data: &mut Value, word: String) {
        // Two devices can each delete a different one of the last two rows or columns. The app
        // opens what is left as a table with one empty cell, see `Table::from_value`.
        if data["columns"].as_array().unwrap().is_empty() {
            data["columns"] = json!([{ "id": new_uid() }]);
            for row in data["rows"].as_array_mut().unwrap() {
                row["cells"] = json!([""]);
            }
        }
        if data["rows"].as_array().unwrap().is_empty() {
            let cells = vec![""; data["columns"].as_array().unwrap().len()];
            data["rows"] = json!([{ "id": new_uid(), "cells": cells }]);
        }
        let width = data["columns"].as_array().unwrap().len();
        let height = data["rows"].as_array().unwrap().len();
        match self.dice.next(8) {
            0 => {
                let at = self.dice.next(width + 1);
                data["columns"].as_array_mut().unwrap().insert(at, json!({ "id": new_uid() }));
                for row in data["rows"].as_array_mut().unwrap() {
                    row["cells"].as_array_mut().unwrap().insert(at, "".into());
                }
            }
            1 => {
                let cells = vec![""; width];
                let at = self.dice.next(height + 1);
                let row = json!({ "id": new_uid(), "cells": cells });
                data["rows"].as_array_mut().unwrap().insert(at, row);
            }
            2 if width > 1 => {
                let at = self.dice.next(width);
                data["columns"].as_array_mut().unwrap().remove(at);
                for row in data["rows"].as_array_mut().unwrap() {
                    let gone = row["cells"].as_array_mut().unwrap().remove(at);
                    self.drop_words(&gone);
                }
            }
            3 if height > 1 => {
                let at = self.dice.next(height);
                let gone = data["rows"].as_array_mut().unwrap().remove(at);
                self.drop_words(&gone);
            }
            _ => {
                let (x, y) = (self.dice.next(width), self.dice.next(height));
                let old = data["rows"][y]["cells"][x].as_str().unwrap().to_string();
                data["rows"][y]["cells"][x] = self.change(&old, word).into();
            }
        }
    }
}

fn storm(seed: u64) {
    storm_watching(seed, None);
}

/// `watch`: a word whose way through the devices is printed.
fn storm_watching(seed: u64, watch: Option<&str>) {
    // Ids decide the order of pages, so they have to be the same as well.
    notes_model::library::repeat_uids(seed + 1);
    let mut seen = Vec::new();
    let server = server();
    let mut devices: Vec<Device> = (1..=3).map(|n| Device::new(&server, seed * 10 + n)).collect();
    let mut writer =
        Writer { dice: Dice(seed * 1000 + 17), count: 0, deleted: BTreeSet::new() };
    let mut typed = BTreeSet::new();
    let mut offline = [false; 3];
    for device in &mut devices {
        device.app.moody = true;
        device.line.loses = 8;
    }
    for step in 0..300 {
        let n = writer.dice.next(3);
        let what = writer.dice.next(20);
        follow(watch, step, n, what, &devices, &server, &mut seen);
        let device = &mut devices[n];
        match what {
            0..=9 => writer.act(device),
            10..=12 => {
                device.app.save();
                for (_, value) in device.app.disk.pages.values() {
                    words(value, &mut typed);
                }
                device.app.disk.metas.values().for_each(|meta| words(meta, &mut typed));
            }
            13 => device.crash(),
            14 => offline[n] = !offline[n],
            _ if !offline[n] => {
                let _ = device.round();
            }
            _ => {}
        }
    }

    // Everybody comes back and the network works.
    for device in &mut devices {
        device.app.save();
        for (_, value) in device.app.disk.pages.values() {
            words(value, &mut typed);
        }
        device.app.disk.metas.values().for_each(|meta| words(meta, &mut typed));
        device.app.moody = false;
        device.line.loses = 0;
    }
    let mut quiet = 0;
    for turn in 0.. {
        assert!(turn < 30, "seed {seed}: the devices never agree");
        let before = server.borrow().seq;
        let mut waiting = 0;
        for n in 0..devices.len() {
            follow(watch, 1000 + turn, n, 99, &devices, &server, &mut seen);
            let device = &mut devices[n];
            let report = device.round().unwrap();
            assert!(report.problems.is_empty(), "seed {seed}: {:?}", report.problems);
            waiting += report.waiting;
        }
        quiet = if waiting == 0 && server.borrow().seq == before { quiet + 1 } else { 0 };
        if quiet == 2 {
            break;
        }
    }

    let contents = |device: &Device| {
        let pages: BTreeMap<String, Value> =
            device.app.disk.pages.iter().map(|(id, page)| (id.clone(), page.1.clone())).collect();
        (pages, device.app.disk.metas.clone())
    };
    let first = contents(&devices[0]);
    for device in &devices[1..] {
        assert_eq!(contents(device), first, "seed {seed}");
    }
    for (key, (_, _, value)) in &server.borrow().items {
        let here = if key.kind == Kind::Page { &first.0[&key.id] } else { &first.1[&key.id] };
        assert_eq!(value, here, "seed {seed}");
    }
    let mut left = BTreeSet::new();
    first.0.values().chain(first.1.values()).for_each(|value| words(value, &mut left));
    let lost: Vec<&String> =
        typed.iter().filter(|w| !left.contains(*w) && !writer.deleted.contains(*w)).collect();
    assert!(lost.is_empty(), "seed {seed} lost {lost:?}");
}

/// Prints what holds the word whenever that changes.
fn follow(
    watch: Option<&str>,
    step: usize,
    n: usize,
    what: usize,
    devices: &[Device],
    server: &Rc<RefCell<Server>>,
    seen: &mut Vec<String>,
) {
    let Some(word) = watch else { return };
    let holds = |value: &Value| {
        let mut found = BTreeSet::new();
        words(value, &mut found);
        found.contains(word)
    };
    let part = |page: &Value| -> String {
        if !holds(page) {
            return "-".into();
        }
        let blocks = page["blocks"].as_array().cloned().unwrap_or_default();
        blocks.iter().filter(|b| holds(b)).map(|b| b.to_string()).collect::<Vec<_>>().join(" + ")
    };
    let notes = |notes: &Notes| -> String {
        let pages = notes.pages.iter().filter(|(_, p)| holds(&p.1)).map(|(id, p)| format!("{} {}", &id[..4], part(&p.1)));
        let metas = notes.metas.iter().filter(|(_, m)| holds(m)).map(|(id, m)| format!("{} {m}", &id[..4]));
        pages.chain(metas).collect::<Vec<_>>().join(" | ")
    };
    let mut now = Vec::new();
    for device in devices {
        now.push(notes(&device.app.memory));
        now.push(notes(&device.app.disk));
    }
    let server = server.borrow();
    let mut items: Vec<String> = server.items.iter().filter(|(_, i)| holds(&i.2)).map(|(k, i)| format!("{} v{} {}", &k.id[..4], i.0, part(&i.2))).collect();
    items.sort();
    now.push(items.join(" | "));
    if seen.is_empty() {
        *seen = vec![String::new(); 7];
    }
    for (i, (old, new)) in seen.iter().zip(&now).enumerate() {
        if old != new {
            println!("before step {step} (next: device {n} does {what}): {}{} {new}", ["memory", "disk"][i % 2], i / 2);
        }
    }
    *seen = now;
}

/// Looks for a storm that goes wrong and shows what happened to the first word that was lost:
/// `FROM=1 TO=10000 cargo test --release --test engine hunt -- --ignored --nocapture`
#[test]
#[ignore = "takes long"]
fn hunt() {
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    let mut found = 0;
    for seed in number("FROM")..=number("TO") {
        if seed % 250 == 0 {
            println!("AT {seed}");
        }
        let Err(error) = std::panic::catch_unwind(|| storm(seed)) else { continue };
        let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
        found += 1;
        println!("SEED {seed}: {}", text.chars().take(300).collect::<String>());
        if let Some(word) = text.split('"').nth(1).filter(|word| found <= 3 && word.starts_with("zz")) {
            let _ = std::panic::catch_unwind(|| storm_watching(seed, Some(word)));
        }
    }
    println!("FOUND {found}");
}

#[test]
fn storms() {
    for seed in 1..=150 {
        storm(seed);
    }
}
