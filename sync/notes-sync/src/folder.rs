//! The app's folder as a `Host`: `library.json`, `pages/<uid>.json` and `files/`.
//!
//! It reads files, and writes those of pages that are not open. What the app has in memory, the
//! page list and the open pages, only the app itself may change: that goes through `Live`.

use std::collections::{HashSet, hash_map::DefaultHasher};
use notes_model::os::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use notes_model::os::SystemTime;

use serde_json::{Map, Value, json};

use crate::engine::{Host, Incoming, Local, Outcome};
use crate::proto::{Key, Kind};
use crate::{files, is_uid};

/// The uids of the pages that the app has open. Whoever reads or writes a file of the notes holds
/// the lock meanwhile.
pub type OpenPages = Arc<Mutex<HashSet<String>>>;

/// The running app.
pub trait Live {
    /// Like `Host::put`, for meta records or for one open page. For each: take what is in memory
    /// now, `merge::rebase` it, and save it with the token.
    fn put(&mut self, token: &str, batch: &[Incoming]) -> Outcome;
    /// The file of a page that is not open has changed.
    fn written(&mut self, _page: &str) {}
    fn arrived(&mut self, names: &[String]);
    fn progress(&mut self, _done: usize, _of: usize) {}
}

pub struct Folder<L> {
    dir: PathBuf,
    files: PathBuf,
    open: OpenPages,
    pub live: L,
    list: Map<String, Value>,
    /// See `stamp`.
    turn: u64,
}

impl<L: Live> Folder<L> {
    pub fn new(dir: &Path, open: OpenPages, live: L) -> Self {
        Folder {
            dir: dir.into(),
            files: dir.join("files"),
            open,
            live,
            list: Map::new(),
            turn: 0,
        }
    }

    fn page_path(&self, id: &str) -> PathBuf {
        self.dir.join("pages").join(format!("{id}.json"))
    }

    fn read_list(&mut self) -> io::Result<()> {
        let path = self.dir.join("library.json");
        let json = {
            let _held = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            read_object(&path)?
        };
        let list = json.unwrap_or_default();
        if !list.is_empty() && list.get("version") != Some(&json!(2)) {
            return Err(io::Error::other("library.json is of another version"));
        }
        self.list = list;
        Ok(())
    }

    fn pages(&self) -> impl Iterator<Item = &Value> {
        let pages = self.list.get("pages").and_then(Value::as_array).into_iter().flatten();
        pages.filter(|page| page["uid"].as_str().is_some_and(is_uid))
    }

    /// Changes whenever the file does. A file that is only just written may change again within
    /// the same tick of the clock, so for a moment it counts as new every time.
    fn stamp(&mut self, path: &Path) -> u64 {
        let Ok(about) = fs::metadata(path) else { return 0 };
        let time = about.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let settled = time.elapsed().is_ok_and(|age| age > Duration::from_secs(2));
        if !settled {
            self.turn += 1;
        }
        let mut hash = DefaultHasher::new();
        (time, about.len(), if settled { 0 } else { self.turn }).hash(&mut hash);
        hash.finish()
    }
}

/// What is synced of an entry in the page list.
pub fn meta_value(
    title: &str,
    icon: Option<&str>,
    parent: Option<&str>,
    trashed: bool,
    place: i64,
) -> Value {
    let mut out = json!({ "title": title, "trashed": trashed, "place": place });
    if let Some(icon) = icon {
        out["icon"] = icon.into();
    }
    if let Some(parent) = parent {
        out["parent"] = parent.into();
    }
    out
}

/// What is synced of a page file: all of it, but for the title, which is in the page list, and
/// the token. Returns the token, too.
pub fn page_value(mut file: Map<String, Value>) -> (Value, String) {
    file.remove("title");
    let token = file.remove("sync").and_then(|t| t.as_str().map(String::from)).unwrap_or_default();
    (Value::Object(file), token)
}

/// The other way round.
pub fn page_file(value: &Value, title: Value, token: &str) -> Value {
    let mut file = value.clone();
    file["title"] = if title.is_string() { title } else { "".into() };
    file["sync"] = token.into();
    if !file["blocks"].is_array() {
        file["blocks"] = json!([]);
    }
    file
}

/// `Ok(None)`: there is no such file.
fn read_object(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    match fs::read(path) {
        Ok(bytes) => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            serde_json::from_slice(bytes).map(Some).map_err(|_| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                io::Error::other(format!("{name} is damaged"))
            })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl<L: Live> Host for Folder<L> {
    fn keys(&mut self) -> io::Result<Vec<(Key, u64)>> {
        self.read_list()?;
        let ids: Vec<String> =
            self.pages().filter_map(|p| Some(p["uid"].as_str()?.to_string())).collect();
        let mut out = Vec::with_capacity(ids.len() * 2);
        for id in ids {
            let meta = Key::meta(&id);
            if let Some(here) = self.read(&meta)? {
                let mut hash = DefaultHasher::new();
                here.value.to_string().hash(&mut hash);
                out.push((meta, hash.finish()));
            }
            let stamp = self.stamp(&self.page_path(&id));
            out.push((Key::page(&id), stamp));
        }
        Ok(out)
    }

    fn deleted(&mut self) -> io::Result<HashSet<String>> {
        let names = self.list.get("deleted").and_then(Value::as_array).into_iter().flatten();
        Ok(names.filter_map(Value::as_str).filter(|n| is_uid(n)).map(String::from).collect())
    }

    fn read(&mut self, key: &Key) -> io::Result<Option<Local>> {
        if key.kind == Kind::Page {
            let path = self.page_path(&key.id);
            let _held = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(file) = read_object(&path)? else { return Ok(None) };
            let (value, token) = page_value(file);
            return Ok(Some(Local { token, value }));
        }
        let Some(page) = self.pages().find(|page| page["uid"] == key.id.as_str()) else {
            return Ok(None);
        };
        let value = meta_value(
            page["title"].as_str().unwrap_or_default(),
            page["icon"].as_str(),
            page["parent"].as_str(),
            page["trashed"] == true,
            page["place"].as_i64().unwrap_or(0),
        );
        let token = self.list.get("sync").and_then(Value::as_str).unwrap_or_default().to_string();
        Ok(Some(Local { token, value }))
    }

    fn put(&mut self, token: &str, batch: &[Incoming]) -> Outcome {
        let [Incoming { key: Key { kind: Kind::Page, id }, was, now }] = batch else {
            let outcome = self.live.put(token, batch);
            if outcome == Outcome::Saved && self.read_list().is_err() {
                return Outcome::Unsaved;
            }
            return outcome;
        };
        let open = self.open.clone();
        let held = open.lock().unwrap_or_else(PoisonError::into_inner);
        if held.contains(id) {
            drop(held);
            return self.live.put(token, batch);
        }
        // Not open, so while we hold the lock nobody else changes the file.
        let path = self.page_path(id);
        let Ok(old) = read_object(&path) else { return Outcome::NotNow };
        let title = old.as_ref().and_then(|old| old.get("title")).cloned().unwrap_or_default();
        if old.map(|old| page_value(old).0).as_ref() != was.as_ref() {
            return Outcome::NotNow;
        }
        match files::write(&path, &page_file(now, title, token).to_string()) {
            Ok(()) => {
                drop(held);
                self.live.written(id);
                Outcome::Saved
            }
            Err(_) => Outcome::NotNow,
        }
    }

    fn files(&self) -> &Path {
        &self.files
    }

    fn arrived(&mut self, names: &[String]) {
        self.live.arrived(names);
    }

    fn progress(&mut self, done: usize, of: usize) {
        self.live.progress(done, of);
    }
}
