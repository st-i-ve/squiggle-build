//! Everything the server keeps: `notes.db` (SQLite) and `files/`, in one folder.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notes_sync::handshake::{self, Visitor, Wrong};
use notes_sync::proto::{
    AccountFinish, AccountStart, Answered, By, Challenge, Change, Changes, Found, Hello, Item, Key, Kind, LoggedIn,
    LoginFinish, LoginStart, PageMeta, Past, Put, PutReply, Sent,
    Taken, Wanted,
};
use notes_sync::{files, is_uid, new_uid, plain};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

const DAY: i64 = 24 * 60 * 60;
/// While one device keeps typing, one version of this many seconds is kept.
const KEEP_EVERY: i64 = 10 * 60;
/// After this long, one version per day is kept.
const KEEP_ALL: i64 = 90 * DAY;
/// Pages deleted for good, and attachments that nothing uses, go after this long.
const GONE_AFTER: i64 = 30 * DAY;
const MOST_CHANGES: i64 = 1000;
const MOST_FOUND: usize = 50;
/// Pages and records in one request, and about how much of them in one answer.
const MOST_AT_ONCE: usize = 200;
const MOST_ANSWERED: usize = 4 * 1024 * 1024;

/// After so many logins that were begun and not finished there is a wait, and a longer one after
/// each more. Only the one who asks sees that a password is wrong, and then does not go on.
const FREE_TRIES: u32 = 5;
const FIRST_WAIT: Duration = Duration::from_secs(30);
const LONGEST_WAIT: Duration = Duration::from_secs(15 * 60);
/// So long the one who asks may take for the answer.
const AT_THE_DOOR: Duration = Duration::from_secs(120);
/// Leave to change the account is good for this long, and for once.
const CHANGES: Duration = Duration::from_secs(300);
/// The code of a new server, in seconds.
const CODE_FOR: i64 = 24 * 60 * 60;
/// What fits into the luggage, in hex.
const MOST_LUGGAGE: usize = 256 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub page: u64,
    pub file: u64,
    /// All attachments together.
    pub files: u64,
}

impl Default for Limits {
    fn default() -> Self {
        const MB: u64 = 1024 * 1024;
        Limits { page: 8 * MB, file: 200 * MB, files: 20 * 1024 * MB }
    }
}

/// Why something was refused. The text is for people.
#[derive(Debug)]
pub enum Bad {
    Token,
    /// The email or the password.
    Login,
    /// Too many tries: wait this many seconds.
    Wait(u64),
    ReadOnly,
    Missing,
    OtherServer,
    TooBig(String),
    Request(String),
    Broken(String),
}

impl From<rusqlite::Error> for Bad {
    fn from(error: rusqlite::Error) -> Self {
        Bad::Broken(format!("database: {error}"))
    }
}

impl From<Wrong> for Bad {
    fn from(_: Wrong) -> Self {
        Bad::Request("Not understood".into())
    }
}

impl From<io::Error> for Bad {
    fn from(error: io::Error) -> Self {
        Bad::Broken(format!("files: {error}"))
    }
}

impl std::fmt::Display for Bad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Bad::Wait(seconds) = self {
            let time = match seconds.div_ceil(60) {
                0 | 1 => format!("{} seconds", (*seconds).max(1)),
                minutes => format!("{minutes} minutes"),
            };
            return write!(f, "Too many tries. Try again in {time}");
        }
        f.write_str(match self {
            Bad::Wait(_) => "",
            Bad::Login => "Wrong email or password",
            Bad::Token => "The token is wrong or was revoked",
            Bad::ReadOnly => "This token may only read",
            Bad::Missing => "There is no such thing on the server",
            Bad::OtherServer => "The server's data was replaced",
            Bad::TooBig(why) | Bad::Request(why) | Bad::Broken(why) => why,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub read_only: bool,
    pub created: i64,
    pub seen: i64,
    pub revoked: bool,
}

pub struct Store {
    db: Connection,
    dir: PathBuf,
    server: String,
    pub limits: Limits,
    /// Logins that were begun since the last one that worked, and until when nobody may try again.
    tries: u32,
    closed: Option<Instant>,
    /// Those who still have to prove that they know the password, by a name of their own.
    door: HashMap<String, (Visitor, String, Instant)>,
    /// Who may change the account once.
    changes: HashMap<String, Instant>,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64)
}

/// Only for the user the server runs as.
fn private_folder(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

impl Store {
    pub fn open(dir: &Path, limits: Limits) -> Result<Store, Bad> {
        private_folder(&dir.join("files"))?;
        let db = Connection::open(dir.join("notes.db"))?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > 1 {
            return Err(Bad::Broken("the data is from a newer version of this server".into()));
        }
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        db.execute_batch(
            "PRAGMA synchronous = FULL;
             BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS info (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS devices (
                 name TEXT PRIMARY KEY, hash TEXT NOT NULL UNIQUE, read_only INTEGER NOT NULL,
                 created INTEGER NOT NULL, seen INTEGER NOT NULL DEFAULT 0,
                 revoked INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS items (
                 kind TEXT NOT NULL, id TEXT NOT NULL, version INTEGER NOT NULL,
                 seq INTEGER NOT NULL UNIQUE, value TEXT NOT NULL,
                 device TEXT NOT NULL, via TEXT NOT NULL, at INTEGER NOT NULL,
                 PRIMARY KEY (kind, id));
             CREATE TABLE IF NOT EXISTS history (
                 kind TEXT NOT NULL, id TEXT NOT NULL, version INTEGER NOT NULL,
                 value TEXT NOT NULL,
                 device TEXT NOT NULL, via TEXT NOT NULL, at INTEGER NOT NULL,
                 PRIMARY KEY (kind, id, version));
             CREATE TABLE IF NOT EXISTS pushes (
                 push TEXT PRIMARY KEY, version INTEGER NOT NULL) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS files (
                 name TEXT PRIMARY KEY, size INTEGER NOT NULL, at INTEGER NOT NULL);
             PRAGMA user_version = 1;
             COMMIT;",
        )?;
        // A backup has no number, so data that was restored gets a new one: see DESIGN.md.
        db.execute(
            "INSERT OR IGNORE INTO info (key, value) VALUES ('server', ?1)",
            [new_uid()],
        )?;
        let server =
            db.query_row("SELECT value FROM info WHERE key = 'server'", [], |row| row.get(0))?;
        Ok(Store { db, dir: dir.into(), server, limits, tries: 0, closed: None, door: HashMap::new(), changes: HashMap::new() })
    }

    pub fn check(&self) -> Result<(), Bad> {
        self.db.query_row("SELECT count(*) FROM info", [], |_| Ok(()))?;
        Ok(())
    }

    // ---- devices ----

    /// Returns the token. It is not kept and cannot be shown again.
    pub fn add_device(&self, name: &str, read_only: bool) -> Result<String, Bad> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 || name.contains(char::is_control) {
            return Err(Bad::Request("Give the device a name of up to 60 characters".into()));
        }
        let taken = self.db.query_row("SELECT 1 FROM devices WHERE name = ?1", [name], |_| Ok(()));
        if taken.optional()?.is_some() {
            return Err(Bad::Request(format!("There is already a device called {name}")));
        }
        let token = format!("notes_{}{}", new_uid(), new_uid());
        self.db.execute(
            "INSERT INTO devices (name, hash, read_only, created) VALUES (?1, ?2, ?3, ?4)",
            params![name, files::hash_text(&token), read_only, now()],
        )?;
        Ok(token)
    }

    pub fn devices(&self) -> Result<Vec<Device>, Bad> {
        let sql = "SELECT name, read_only, created, seen, revoked FROM devices ORDER BY created";
        let mut query = self.db.prepare(sql)?;
        let devices = query.query_map([], read_device)?.collect::<Result<_, _>>()?;
        Ok(devices)
    }

    pub fn revoke(&self, name: &str) -> Result<(), Bad> {
        match self.db.execute("UPDATE devices SET revoked = 1 WHERE name = ?1", [name])? {
            0 => Err(Bad::Request(format!("There is no device called {name}"))),
            _ => Ok(()),
        }
    }

    pub fn device(&self, token: &str) -> Result<Device, Bad> {
        let sql = "SELECT name, read_only, created, seen, revoked FROM devices WHERE hash = ?1";
        let device = self.db.query_row(sql, [files::hash_text(token)], read_device).optional()?;
        let device = device.filter(|device| !device.revoked).ok_or(Bad::Token)?;
        // Once an hour is enough to see which devices are still in use.
        if now() - device.seen > 60 * 60 {
            self.db.execute(
                "UPDATE devices SET seen = ?1 WHERE name = ?2",
                params![now(), device.name],
            )?;
        }
        Ok(device)
    }

    // ---- the account ----

    fn info(&self, key: &str) -> Result<Option<String>, Bad> {
        let sql = "SELECT value FROM info WHERE key = ?1";
        Ok(self.db.query_row(sql, [key], |row| row.get(0)).optional()?)
    }

    fn set_info(&self, key: &str, value: &str) -> Result<(), Bad> {
        self.db.execute("INSERT OR REPLACE INTO info (key, value) VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    fn remove_info(&self, key: &str) -> Result<(), Bad> {
        self.db.execute("DELETE FROM info WHERE key = ?1", [key])?;
        Ok(())
    }

    /// The server's part of every handshake. Made once.
    fn keys(&self) -> Result<String, Bad> {
        if let Some(keys) = self.info("keys")? {
            return Ok(keys);
        }
        // Another process can do the same right now: the first one counts.
        self.db.execute("INSERT OR IGNORE INTO info (key, value) VALUES ('keys', ?1)", [handshake::new_keys()])?;
        self.info("keys")?.ok_or_else(|| Bad::Broken("the keys were not kept".into()))
    }

    fn account(&self) -> Result<Option<Value>, Bad> {
        Ok(self.info("account")?.and_then(|json| serde_json::from_str(&json).ok()))
    }

    pub fn account_email(&self) -> Result<Option<String>, Bad> {
        Ok(self.account()?.and_then(|account| account["email"].as_str().map(String::from)))
    }

    /// The way back in when the password is forgotten. The notes stay, and so do the devices.
    pub fn remove_account(&self) -> Result<(), Bad> {
        self.remove_info("account")
    }

    /// Whoever knows it may make the account, as long as there is none.
    pub fn new_code(&self) -> Result<String, Bad> {
        // Without letters and digits that look alike.
        const SIGNS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let code: String = new_uid().as_bytes().chunks(2).take(12).map(|pair| {
            let number = pair.iter().fold(0, |sum, c| sum * 16 + (*c as char).to_digit(16).unwrap_or(0));
            SIGNS[number as usize % 32] as char
        }).collect();
        let kept = json!({ "hash": files::hash_text(&code), "until": now() + CODE_FOR });
        self.set_info("code", &kept.to_string())?;
        Ok(format!("{}-{}-{}", &code[..4], &code[4..8], &code[8..]))
    }

    fn is_code(&self, typed: &str) -> Result<bool, Bad> {
        let Some(kept) = self.info("code")?.and_then(|json| serde_json::from_str::<Value>(&json).ok()) else {
            return Ok(false);
        };
        let code: String = typed.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_uppercase();
        Ok(kept["until"].as_i64() > Some(now()) && kept["hash"] == files::hash_text(&code).as_str())
    }

    /// Counts a try before it is known how it ends.
    fn count_try(&mut self) -> Result<(), Bad> {
        if let Some(left) = self.closed.and_then(|until| until.checked_duration_since(Instant::now())) {
            return Err(Bad::Wait(left.as_secs() + 1));
        }
        self.tries += 1;
        if let Some(times) = self.tries.checked_sub(FREE_TRIES) {
            self.closed = Some(Instant::now() + (FIRST_WAIT * 2u32.pow(times.min(5))).min(LONGEST_WAIT));
        }
        Ok(())
    }

    fn worked(&mut self) {
        (self.tries, self.closed) = (0, None);
    }

    pub fn start_login(&mut self, asked: &LoginStart) -> Result<Challenge, Bad> {
        let Some(account) = self.account()? else { return Err(Bad::Missing) };
        self.count_try()?;
        let now = Instant::now();
        self.door.retain(|_, (_, _, until)| *until > now);
        let email = handshake::clean_email(&asked.email).map_err(Bad::Request)?;
        let record = account["record"].as_str().filter(|_| account["email"] == email.as_str());
        let (visitor, response) = handshake::answer_login(&self.keys()?, record, &email, &asked.request)?;
        let id = new_uid();
        self.door.insert(id.clone(), (visitor, email, now + AT_THE_DOOR));
        Ok(Challenge { id, response })
    }

    pub fn finish_login(&mut self, asked: &LoginFinish) -> Result<LoggedIn, Bad> {
        let (visitor, email, until) = self.door.remove(&asked.id).ok_or(Bad::Login)?;
        if until < Instant::now() {
            return Err(Bad::Login);
        }
        let guest = visitor.check(&email, &asked.proof).map_err(|_| Bad::Login)?;
        self.worked();
        let token = match &asked.device {
            Some(device) => self.add_numbered(device)?,
            None => {
                let leave = format!("change_{}{}", new_uid(), new_uid());
                let now = Instant::now();
                self.changes.retain(|_, until| *until > now);
                self.changes.insert(files::hash_text(&leave), now + CHANGES);
                leave
            }
        };
        let luggage = self.account()?.and_then(|account| account["luggage"].as_str().map(String::from));
        Ok(LoggedIn { token: guest.seal_token(&token), luggage })
    }

    /// A device whose name can be there already.
    fn add_numbered(&self, device: &str) -> Result<String, Bad> {
        let device: String = device.chars().filter(|c| !c.is_control()).take(40).collect();
        let device = if device.trim().is_empty() { "Device" } else { device.trim() };
        let known: HashSet<String> = self.devices()?.into_iter().map(|device| device.name).collect();
        let numbered = (2..).map(|number| format!("{device} {number}"));
        let free = std::iter::once(device.to_string()).chain(numbered).find(|name| !known.contains(name));
        self.add_device(&free.unwrap_or_default(), false)
    }

    /// Whether this one may make the account, or change the one there is.
    fn may_set(&mut self, token: &str, code: Option<&str>) -> Result<(), Bad> {
        if self.changes.get(&files::hash_text(token)).is_some_and(|until| *until > Instant::now()) {
            return Ok(());
        }
        if self.account()?.is_some() {
            return Err(Bad::Request("This server has an account already. Log in to it instead".into()));
        }
        let Some(code) = code else {
            return if self.device(token)?.read_only { Err(Bad::ReadOnly) } else { Ok(()) };
        };
        self.count_try()?;
        if !self.is_code(code)? {
            return Err(Bad::Request("This code is wrong or too old".into()));
        }
        self.worked();
        Ok(())
    }

    pub fn start_account(&mut self, token: &str, asked: &AccountStart) -> Result<Answered, Bad> {
        self.may_set(token, asked.code.as_deref())?;
        let email = handshake::clean_email(&asked.email).map_err(Bad::Request)?;
        Ok(Answered { response: handshake::answer_account(&self.keys()?, &email, &asked.request)? })
    }

    pub fn finish_account(&mut self, token: &str, asked: &AccountFinish) -> Result<(), Bad> {
        self.may_set(token, asked.code.as_deref())?;
        if asked.luggage.len() > MOST_LUGGAGE {
            return Err(Bad::TooBig("This is too much to keep with the account".into()));
        }
        let email = handshake::clean_email(&asked.email).map_err(Bad::Request)?;
        let account = json!({ "email": email, "record": handshake::record(&asked.upload)?, "luggage": asked.luggage });
        self.set_info("account", &account.to_string())?;
        self.remove_info("code")?;
        self.changes.remove(&files::hash_text(token));
        Ok(())
    }

    pub fn hello(&self, device: &Device) -> Hello {
        Hello {
            server: self.server.clone(),
            device: device.name.clone(),
            read_only: device.read_only,
            max_page: self.limits.page,
            max_file: self.limits.file,
            batch: MOST_AT_ONCE,
        }
    }

    // ---- pages ----

    pub fn changes(&self, after: u64) -> Result<Changes, Bad> {
        let mut query = self.db.prepare_cached(
            "SELECT kind, id, version, seq,
                 CASE kind WHEN 'meta' THEN json_extract(value, '$.gone') END
             FROM items WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        )?;
        let after = i64::try_from(after).unwrap_or(i64::MAX);
        let mut next = after;
        let mut items = Vec::new();
        let mut rows = query.query(params![after, MOST_CHANGES])?;
        while let Some(row) = rows.next()? {
            next = row.get(3)?;
            items.push(Change {
                kind: kind(row.get::<_, String>(0)?.as_str()),
                id: row.get(1)?,
                version: number(row, 2)?,
                gone: row.get::<_, Option<i64>>(4)?.map(|gone| gone as u64),
            });
        }
        let more = items.len() as i64 == MOST_CHANGES;
        Ok(Changes { server: self.server.clone(), next: next as u64, more, items })
    }

    /// `None` as version: the newest.
    pub fn get(&self, key: &Key, version: Option<u64>) -> Result<Option<Item>, Bad> {
        let columns = "SELECT version, value, device, via, at FROM";
        let whole = "WHERE kind = ?1 AND id = ?2";
        let name = key.kind.name();
        let newest = self
            .db
            .query_row(&format!("{columns} items {whole}"), params![name, key.id], read_item)
            .optional()?;
        let Some(version) = version else { return Ok(newest) };
        if newest.as_ref().is_some_and(|item| item.version == version) {
            return Ok(newest);
        }
        let old = self.db.query_row(
            &format!("{columns} history {whole} AND version = ?3"),
            params![name, key.id, version as i64],
            read_item,
        );
        Ok(old.optional()?)
    }

    pub fn put(&mut self, device: &Device, key: &Key, put: &Put) -> Result<PutReply, Bad> {
        let one = [Sent { kind: key.kind, id: key.id.clone(), put: put.clone() }];
        let mut replies = self.put_each(device, &one)?;
        replies.pop().unwrap_or_else(|| Err(Bad::Broken("no answer".into())))
    }

    /// In this order, and all in one go: if the disk fails, none of them is there.
    pub fn put_all(&mut self, device: &Device, sent: &[Sent]) -> Result<Vec<Taken>, Bad> {
        if sent.len() > MOST_AT_ONCE {
            return Err(Bad::Request("These are too many at once".into()));
        }
        let replies = self.put_each(device, sent)?.into_iter().map(|reply| match reply {
            Ok(PutReply::Accepted(version)) => Taken::Accepted(version),
            Ok(PutReply::Stale(version)) => Taken::Stale(version),
            Err(bad) => Taken::Refused(bad.to_string()),
        });
        Ok(replies.collect())
    }

    /// The inner error is about one of them only, which then changed nothing.
    fn put_each(
        &mut self,
        device: &Device,
        sent: &[Sent],
    ) -> Result<Vec<Result<PutReply, Bad>>, Bad> {
        if device.read_only {
            return Err(Bad::ReadOnly);
        }
        if sent.iter().any(|sent| sent.put.server != self.server) {
            return Err(Bad::OtherServer);
        }
        let most = self.limits.page;
        let change = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut replies = Vec::with_capacity(sent.len());
        for Sent { kind, id, put } in sent {
            let key = Key { kind: *kind, id: id.clone() };
            match put_one(&change, device, &key, put, most) {
                Err(bad @ Bad::Broken(_)) => return Err(bad),
                reply => replies.push(reply),
            }
        }
        change.commit()?;
        Ok(replies)
    }

    /// The newest versions, as many as fit into one answer, but at least one.
    pub fn get_all(&self, wanted: &[Wanted]) -> Result<Vec<Option<Item>>, Bad> {
        let mut query = self.db.prepare_cached(
            "SELECT version, value, device, via, at, length(CAST(value AS BLOB)) FROM items
             WHERE kind = ?1 AND id = ?2",
        )?;
        let mut items = Vec::new();
        let mut size = 0;
        for Wanted { kind, id } in wanted.iter().take(MOST_AT_ONCE) {
            let found = query
                .query_row(params![kind.name(), id], |row| Ok((read_item(row)?, number(row, 5)?)))
                .optional()?;
            size += found.as_ref().map_or(0, |(_, size)| *size as usize);
            if size > MOST_ANSWERED && !items.is_empty() {
                break;
            }
            items.push(found.map(|(item, _)| item));
        }
        Ok(items)
    }

    /// Newest first, with the current one on top.
    pub fn history(&self, key: &Key) -> Result<Vec<Past>, Bad> {
        let mut query = self.db.prepare(
            "SELECT version, length(CAST(value AS BLOB)), device, via, at FROM items
                 WHERE kind = ?1 AND id = ?2
             UNION ALL
             SELECT version, length(CAST(value AS BLOB)), device, via, at FROM history
                 WHERE kind = ?1 AND id = ?2
             ORDER BY 1 DESC",
        )?;
        let past = query.query_map(params![key.kind.name(), key.id], |row| {
            Ok(Past {
                version: number(row, 0)?,
                size: number(row, 1)?,
                by: By { device: row.get(2)?, via: row.get(3)?, at: row.get(4)? },
            })
        })?;
        Ok(past.collect::<Result<_, _>>()?)
    }

    /// The records of all pages that were not deleted for good.
    pub fn pages(&self) -> Result<Vec<PageMeta>, Bad> {
        let mut query = self.db.prepare(
            "SELECT m.id, m.version, m.value FROM items m
             LEFT JOIN items p ON p.kind = 'page' AND p.id = m.id
             WHERE m.kind = 'meta' AND (json_extract(m.value, '$.gone') IS NULL
                 OR coalesce(p.version, 0) > json_extract(m.value, '$.gone'))",
        )?;
        let pages = query.query_map([], |row| {
            Ok(PageMeta { id: row.get(0)?, version: number(row, 1)?, value: json_in(row, 2)? })
        })?;
        Ok(pages.collect::<Result<_, _>>()?)
    }

    /// Pages outside the Trash that have every word. Titles first.
    pub fn search(&self, words: &str) -> Result<Vec<Found>, Bad> {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let pages = self.pages()?;
        let known: HashMap<&str, &Value> = pages.iter().map(|p| (p.id.as_str(), &p.value)).collect();
        let in_trash = |id: &str| {
            let mut at = Some(id);
            for _ in 0..=known.len() {
                let Some(meta) = at.and_then(|id| known.get(id)) else { return false };
                if meta["trashed"] == true || meta.get("gone").is_some() {
                    return true;
                }
                at = meta["parent"].as_str();
            }
            false
        };
        let mut found = Vec::new();
        let mut in_text = Vec::new();
        for page in pages.iter().filter(|page| !in_trash(&page.id)) {
            let title = page.value["title"].as_str().unwrap_or_default().to_lowercase();
            if words.iter().all(|word| title.contains(word)) {
                let id = page.id.clone();
                found.push(Found { page: id, block: String::new(), line: String::new() });
                continue;
            }
            let Some(item) = self.get(&Key::page(&page.id), None)? else { continue };
            let lines = plain::lines(&item.value);
            let low: Vec<String> = lines.iter().map(|(_, text)| text.to_lowercase()).collect();
            let has = |word: &String| title.contains(word) || low.iter().any(|t| t.contains(word));
            if words.iter().all(has) {
                // The block that has the most of them.
                let count = |i: &usize| words.iter().filter(|word| low[*i].contains(*word)).count();
                let best = (0..lines.len()).rev().max_by_key(count);
                let (block, line) = best.map_or_else(Default::default, |i| {
                    (lines[i].0.clone(), plain::excerpt(&lines[i].1, &words))
                });
                in_text.push(Found { page: page.id.clone(), block, line });
            }
        }
        found.append(&mut in_text);
        found.truncate(MOST_FOUND);
        Ok(found)
    }

    // ---- attachments ----

    pub fn file_path(&self, name: &str) -> Option<PathBuf> {
        files::is_name(name).then(|| self.dir.join("files").join(name))
    }

    /// Asking also says that somebody is about to use them, so they stay for another month.
    pub fn missing(&self, names: &[String]) -> Result<Vec<String>, Bad> {
        let mut out = Vec::new();
        for name in names {
            let path = self.file_path(name).ok_or_else(not_a_file)?;
            let known =
                self.db.execute("UPDATE files SET at = ?1 WHERE name = ?2", params![now(), name])?;
            if known == 0 || !path.exists() {
                out.push(name.clone());
            }
        }
        Ok(out)
    }

    pub fn room_for(&self, size: u64) -> Result<(), Bad> {
        if size > self.limits.file {
            return Err(Bad::TooBig("This file is too big for the server".into()));
        }
        let sum: i64 =
            self.db.query_row("SELECT coalesce(sum(size), 0) FROM files", [], |r| r.get(0))?;
        if sum as u64 + size > self.limits.files {
            return Err(Bad::TooBig("The server has no room for more files".into()));
        }
        Ok(())
    }

    /// Takes over a complete upload.
    pub fn add_file(&self, name: &str, part: &Path, size: u64) -> Result<(), Bad> {
        self.room_for(size)?;
        let to = self.file_path(name).ok_or_else(not_a_file)?;
        fs::rename(part, to)?;
        self.db.execute(
            "INSERT OR REPLACE INTO files (name, size, at) VALUES (?1, ?2, ?3)",
            params![name, size as i64, now()],
        )?;
        Ok(())
    }

    /// Where an upload goes until it is complete.
    pub fn part_path(&self) -> PathBuf {
        self.dir.join("files").join(format!("part-{}", new_uid()))
    }

    // ---- upkeep ----

    /// Thins out old versions and removes what was deleted for good. Once a day is enough.
    pub fn clean_up(&mut self) -> Result<(), Bad> {
        self.clean_up_at(now())
    }

    pub fn clean_up_at(&mut self, now: i64) -> Result<(), Bad> {
        let change = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        change.execute(
            "DELETE FROM history AS old WHERE at < ?1 AND EXISTS (
                 SELECT 1 FROM history newer WHERE newer.kind = old.kind AND newer.id = old.id
                     AND newer.at / 86400 = old.at / 86400 AND newer.version > old.version)",
            [now - KEEP_ALL],
        )?;
        let gone: Vec<(String, i64)> = {
            let mut query = change.prepare(
                "SELECT m.id, json_extract(m.value, '$.gone') FROM items m
                 LEFT JOIN items p ON p.kind = 'page' AND p.id = m.id
                 WHERE m.kind = 'meta' AND m.at < ?1 AND json_extract(m.value, '$.gone') IS NOT NULL
                     AND coalesce(p.version, 0) <= json_extract(m.value, '$.gone')
                     AND coalesce(json_extract(m.value, '$.title'), '') <> '(deleted)'",
            )?;
            query
                .query_map([now - GONE_AFTER], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        for (id, version) in gone {
            // The records stay, so that devices that were away for long learn about it.
            let meta =
                json!({ "gone": version, "title": "(deleted)", "trashed": true, "place": 0 });
            change.execute("DELETE FROM history WHERE id = ?1", [&id])?;
            change.execute(
                "UPDATE items SET value = 'null' WHERE kind = 'page' AND id = ?1",
                [&id],
            )?;
            change.execute(
                "UPDATE items SET value = ?2 WHERE kind = 'meta' AND id = ?1",
                params![id, meta.to_string()],
            )?;
        }

        let mut used: HashSet<String> = HashSet::new();
        {
            let mut query = change.prepare(
                "SELECT value FROM items WHERE kind = 'page' AND instr(value, '\"file\"') > 0
                 UNION ALL
                 SELECT value FROM history WHERE kind = 'page' AND instr(value, '\"file\"') > 0
                 UNION ALL
                 SELECT value FROM items WHERE kind = 'meta' AND instr(value, '\"picture:') > 0
                 UNION ALL
                 SELECT value FROM history WHERE kind = 'meta' AND instr(value, '\"picture:') > 0",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let mut names = Vec::new();
                files::used(&json_in(row, 0)?, &mut names);
                used.extend(names);
            }
        }
        let old: Vec<String> = {
            let mut query = change.prepare("SELECT name FROM files WHERE at < ?1")?;
            query.query_map([now - GONE_AFTER], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        let unused: Vec<String> = old.into_iter().filter(|name| !used.contains(name)).collect();
        for name in &unused {
            change.execute("DELETE FROM files WHERE name = ?1", [name])?;
        }
        change.commit()?;
        for path in unused.iter().filter_map(|name| self.file_path(name)) {
            let _ = fs::remove_file(path);
        }
        // Uploads that broke off. One that is still running is younger than a day.
        for entry in fs::read_dir(self.dir.join("files"))? {
            let entry = entry?;
            let part = entry.file_name().to_string_lossy().starts_with("part-");
            let age = entry.metadata()?.modified()?.elapsed().unwrap_or_default();
            if part && age.as_secs() as i64 > DAY {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    /// Writes a complete copy into a new folder. Works while the server runs. To restore, start
    /// the server with that folder.
    pub fn backup(&self, to: &Path) -> Result<(), Bad> {
        if to.join("notes.db").exists() {
            return Err(Bad::Request(format!("There is already a backup in {}", to.display())));
        }
        private_folder(&to.join("files"))?;
        let target = to.join("notes.db");
        self.db.execute("VACUUM INTO ?1", [target.to_string_lossy()])?;
        let copy = Connection::open(&target)?;
        copy.execute("DELETE FROM info WHERE key = 'server'", [])?;
        let mut query = copy.prepare("SELECT name FROM files")?;
        let names: Vec<String> = query.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for name in names {
            let from = self.dir.join("files").join(&name);
            if from.exists() {
                fs::copy(from, to.join("files").join(name))?;
            }
        }
        Ok(())
    }
}

/// Everything that can be wrong with it is found before anything is written.
fn put_one(
    change: &Transaction,
    device: &Device,
    key: &Key,
    put: &Put,
    most: u64,
) -> Result<PutReply, Bad> {
    check_value(key.kind, &put.value)?;
    let good = |text: &str| !text.contains(char::is_control) && text.chars().count() <= 60;
    if !is_uid(&key.id) || !is_uid(&put.push) || !good(&put.via) {
        return Err(Bad::Request("This is not a page id".into()));
    }
    let value = put.value.to_string();
    if value.len() as u64 > most {
        return Err(Bad::TooBig("This page is too big for the server".into()));
    }

    let known: Option<i64> = change
        .query_row("SELECT version FROM pushes WHERE push = ?1", [&put.push], |r| r.get(0))
        .optional()?;
    if let Some(version) = known {
        return Ok(PutReply::Accepted(version as u64));
    }
    let name = key.kind.name();
    let old: Option<(i64, String, String, String, i64)> = change
        .query_row(
            "SELECT version, value, device, via, at FROM items WHERE kind = ?1 AND id = ?2",
            params![name, key.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let version = old.as_ref().map_or(0, |old| old.0);
    if version as u64 != put.base {
        return Ok(PutReply::Stale(version as u64));
    }

    let at = now();
    if let Some((_, text, by, via, when)) = &old {
        let kept: Option<i64> = change.query_row(
            "SELECT max(at) FROM history WHERE kind = ?1 AND id = ?2",
            params![name, key.id],
            |r| r.get(0),
        )?;
        // Losing a good part of a page may be a mistake, whoever did it.
        let shrank = value.len() + text.len() / 10 + 100 < text.len();
        let keep = *by != device.name
            || *via != put.via
            || put.via != "app"
            || shrank
            || kept.is_none_or(|kept| when - kept >= KEEP_EVERY);
        if keep {
            change.execute(
                "INSERT OR REPLACE INTO history (kind, id, version, value, device, via, at)
                 SELECT kind, id, version, value, device, via, at FROM items
                 WHERE kind = ?1 AND id = ?2",
                params![name, key.id],
            )?;
        }
    }
    change.execute(
        "INSERT OR REPLACE INTO items (kind, id, version, seq, value, device, via, at)
         VALUES (?1, ?2, ?3, (SELECT coalesce(max(seq), 0) + 1 FROM items), ?4, ?5, ?6, ?7)",
        params![name, key.id, version + 1, value, device.name, put.via, at],
    )?;
    change.execute(
        "INSERT INTO pushes (push, version) VALUES (?1, ?2)",
        params![put.push, version + 1],
    )?;
    Ok(PutReply::Accepted(version as u64 + 1))
}

pub fn not_a_file() -> Bad {
    Bad::Request("This is not the name of a file".into())
}

/// Nothing that the app could not open again is taken.
fn check_value(kind: Kind, value: &Value) -> Result<(), Bad> {
    let good = match kind {
        Kind::Page => value["blocks"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().all(|b| b["id"].as_str().is_some_and(is_uid))),
        Kind::Meta => {
            value["title"].is_string()
                && (value.get("gone").is_none() || value["gone"].as_i64().is_some_and(|v| v >= 0))
        }
    };
    if good { Ok(()) } else { Err(Bad::Request("This is not a page".into())) }
}

fn kind(name: &str) -> Kind {
    Kind::from_name(name).unwrap_or(Kind::Page)
}

fn number(row: &Row, at: usize) -> rusqlite::Result<u64> {
    row.get::<_, i64>(at).map(|number| number as u64)
}

fn json_in(row: &Row, at: usize) -> rusqlite::Result<Value> {
    let text: String = row.get(at)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn read_item(row: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        version: number(row, 0)?,
        value: json_in(row, 1)?,
        by: By { device: row.get(2)?, via: row.get(3)?, at: row.get(4)? },
    })
}

fn read_device(row: &Row) -> rusqlite::Result<Device> {
    Ok(Device {
        name: row.get(0)?,
        read_only: row.get(1)?,
        created: row.get(2)?,
        seen: row.get(3)?,
        revoked: row.get(4)?,
    })
}
