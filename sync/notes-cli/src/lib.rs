//! What the command `notes` does. Everything goes through the server's version check, so nothing
//! typed in the app meanwhile is ever written over.

pub mod markdown;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notes_model::database::{self, Database};
use notes_sync::client::{Client, Fail, Remote};
use notes_sync::folder::meta_value;
use notes_sync::merge::is_gone;
use notes_sync::proto::{Past, PageMeta, Put, PutReply};
pub use notes_sync::when;
use notes_sync::{Key, new_uid};
use serde_json::{Map, Value, json};

use markdown::{Shown, blocks, cell, cut, edit, hash, read, short, show, table_columns, text_of};

const VIA: &str = "notes";

/// One page as the server has it.
#[derive(Debug)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub trashed: bool,
    pub version: u64,
    pub value: Value,
}

#[derive(Debug)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub depth: usize,
}

#[derive(Debug)]
pub struct Hit {
    pub page: String,
    pub title: String,
    pub block: String,
    pub line: String,
}

pub struct Notes {
    client: Client,
}

fn say(fail: Fail) -> String {
    fail.to_string()
}

fn millis() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}

/// `a1b2c3@9f8e7d`: what somebody read. The part behind the "@" is needed for changes that
/// replace something.
fn reference<'a>(text: &'a str, needed: bool) -> Result<(&'a str, &'a str), String> {
    let (id, hash) = text.split_once('@').unwrap_or((text, ""));
    if needed && hash.is_empty() {
        return Err("Give the whole reference, such as a1b2c3@9f8e7d. \"notes read\" shows it".into());
    }
    Ok((id, hash))
}

fn check(value: &Value, seen: &str, what: &str) -> Result<(), String> {
    if seen.is_empty() || hash(value) == seen {
        return Ok(());
    }
    Err(format!("This {what} was changed since you read it. Nothing was written. Read the page again"))
}

fn one_of<T>(mut found: Vec<T>, what: &str, typed: &str) -> Result<T, String> {
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("There is no {what} \"{typed}\"")),
        n => Err(format!("{n} {what}s fit \"{typed}\". Use a longer id")),
    }
}

fn find_block(page: &Value, id: &str) -> Result<usize, String> {
    if id.is_empty() {
        return Err("No block was named".into());
    }
    let found = blocks(page).iter().enumerate();
    let found = found.filter(|(_, block)| text_of(block, "id").starts_with(id));
    one_of(found.map(|(at, _)| at).collect(), "block", id)
}

fn blocks_mut(page: &mut Value) -> Result<&mut Vec<Value>, String> {
    page["blocks"].as_array_mut().ok_or_else(|| "This page is damaged".into())
}

/// Whether a page or one it is nested in is in the Trash.
fn in_trash(metas: &HashMap<&str, &Value>, id: &str) -> bool {
    let mut seen = HashSet::new();
    let mut at = id;
    while seen.insert(at) {
        let Some(meta) = metas.get(at) else { return false };
        if meta["trashed"] == true {
            return true;
        }
        let Some(parent) = meta["parent"].as_str() else { return false };
        at = parent;
    }
    false
}

fn index(metas: &[PageMeta]) -> HashMap<&str, &Value> {
    metas.iter().map(|meta| (meta.id.as_str(), &meta.value)).collect()
}

fn find_page<'a>(metas: &'a [PageMeta], typed: &str) -> Result<&'a PageMeta, String> {
    let typed = typed.trim().trim_start_matches("page:");
    let low = typed.to_lowercase();
    let all = index(metas);
    let titled: Vec<&PageMeta> = metas
        .iter()
        .filter(|m| text_of(&m.value, "title").to_lowercase() == low && !in_trash(&all, &m.id))
        .collect();
    let hex = low.len() >= 6 && low.bytes().all(|b| b.is_ascii_hexdigit());
    let named: Vec<&PageMeta> = metas.iter().filter(|m| hex && m.id.starts_with(&low)).collect();
    if named.len() == 1 && titled.is_empty() {
        return Ok(named[0]);
    }
    if titled.len() > 1 {
        let ids: Vec<&str> = titled.iter().map(|meta| meta.id.as_str()).collect();
        return Err(format!("{} pages are called \"{typed}\". Use one of these ids: {}", ids.len(), ids.join(", ")));
    }
    one_of(if titled.is_empty() { named } else { titled }, "page", typed)
}

impl Notes {
    pub fn new(client: Client) -> Notes {
        Notes { client }
    }

    /// The name of this device on the server, and whether it may only read.
    pub fn status(&mut self) -> Result<(String, bool), String> {
        let hello = self.client.hello().map_err(say)?;
        Ok((hello.device, hello.read_only))
    }

    fn metas(&self) -> Result<Vec<PageMeta>, String> {
        let mut metas = self.client.pages().map_err(say)?;
        metas.retain(|meta| !meta.value.is_null() && !is_gone(&meta.value));
        metas.sort_by_cached_key(|meta| (meta.value["place"].as_i64().unwrap_or(0), meta.id.clone()));
        Ok(metas)
    }

    /// The pages as a tree, or those in the Trash.
    pub fn list(&self, trash: bool) -> Result<Vec<Entry>, String> {
        let metas = self.metas()?;
        let all = index(&metas);
        let shown: Vec<&PageMeta> = metas.iter().filter(|m| in_trash(&all, &m.id) == trash).collect();
        let ids: HashSet<&str> = shown.iter().map(|meta| meta.id.as_str()).collect();
        let mut under: HashMap<Option<&str>, Vec<&PageMeta>> = HashMap::new();
        for meta in shown.iter().rev() {
            let parent = meta.value["parent"].as_str().filter(|parent| ids.contains(parent));
            under.entry(parent).or_default().push(meta);
        }
        let mut out = Vec::new();
        let mut open: Vec<(usize, &PageMeta)> =
            under.remove(&None).unwrap_or_default().into_iter().map(|meta| (0, meta)).collect();
        while let Some((depth, meta)) = open.pop() {
            let title = text_of(&meta.value, "title").to_string();
            out.push(Entry { id: meta.id.clone(), title, depth });
            let nested = under.remove(&Some(meta.id.as_str())).unwrap_or_default();
            open.extend(nested.into_iter().map(|meta| (depth + 1, meta)));
        }
        // Pages nested in each other, which two devices can bring about.
        for meta in under.into_values().flatten() {
            let title = text_of(&meta.value, "title").to_string();
            out.push(Entry { id: meta.id.clone(), title, depth: 0 });
        }
        Ok(out)
    }

    pub fn search(&self, words: &str) -> Result<Vec<Hit>, String> {
        let found = self.client.search(words).map_err(say)?;
        let metas = self.metas()?;
        let all = index(&metas);
        let hits = found.into_iter().filter_map(|found| {
            let meta = all.get(found.page.as_str())?;
            let title = text_of(meta, "title").to_string();
            Some(Hit { page: found.page, title, block: found.block, line: found.line })
        });
        Ok(hits.collect())
    }

    /// The page as it is now, or an earlier version of it.
    pub fn page(&mut self, typed: &str, version: Option<u64>) -> Result<Page, String> {
        let metas = self.metas()?;
        let meta = find_page(&metas, typed)?;
        let key = Key::page(&meta.id);
        let item = match version {
            Some(version) => self.client.past(&key, version).map_err(say)?,
            None => self.client.get(&key).map_err(say)?,
        };
        let item = item.filter(|item| !item.value.is_null());
        let item = item.ok_or("This version is not there any more. \"notes history\" lists the others")?;
        Ok(Page {
            id: meta.id.clone(),
            title: text_of(&meta.value, "title").into(),
            trashed: in_trash(&index(&metas), &meta.id),
            version: item.version,
            value: item.value,
        })
    }

    pub fn history(&self, typed: &str) -> Result<Vec<Past>, String> {
        let metas = self.metas()?;
        self.client.history(&Key::page(&find_page(&metas, typed)?.id)).map_err(say)
    }

    // ---- writing ----

    /// Reads, changes and writes. If somebody was faster, it starts over with what they wrote.
    fn change(
        &mut self,
        key: &Key,
        change: &mut dyn FnMut(Option<&Value>) -> Result<Value, String>,
    ) -> Result<Value, String> {
        let server = self.client.hello().map_err(say)?.server;
        for _ in 0..6 {
            let old = self.client.get(key).map_err(say)?;
            let was = old.as_ref().map(|item| &item.value);
            if was.is_some_and(|value| value.is_null() || is_gone(value)) {
                return Err("This page was deleted for good".into());
            }
            let mut new = change(was)?;
            if was == Some(&new) {
                return Ok(new);
            }
            if new["edited"].is_number() {
                new["edited"] = millis().into();
            }
            let base = old.as_ref().map_or(0, |item| item.version);
            let put = Put {
                server: server.clone(),
                push: new_uid(),
                base,
                via: VIA.into(),
                value: new.clone(),
            };
            // The same push sent twice counts once, so a lost answer does no harm.
            let mut reply = self.client.put(key, &put);
            for wait in [1, 3] {
                if !matches!(reply, Err(Fail::Offline(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_secs(wait));
                reply = self.client.put(key, &put);
            }
            match reply {
                Ok(PutReply::Accepted(_)) => return Ok(new),
                Ok(PutReply::Stale(_)) => {}
                Err(Fail::Offline(why)) => {
                    return Err(format!(
                        "The server stopped answering: {why}. Read the page again to see whether \
                         the change arrived"
                    ));
                }
                Err(fail) => return Err(say(fail)),
            }
        }
        Err("Others keep changing this page. Try again".into())
    }

    fn change_page(
        &mut self,
        typed: &str,
        change: &mut dyn FnMut(&mut Value) -> Result<(), String>,
    ) -> Result<Value, String> {
        let metas = self.metas()?;
        let key = Key::page(&find_page(&metas, typed)?.id);
        self.change(&key, &mut |old| {
            let mut page = old.cloned().ok_or("This page has no contents on the server yet")?;
            change(&mut page)?;
            Ok(page)
        })
    }

    /// Returns the id of the new page.
    pub fn create(&mut self, title: &str, parent: Option<&str>, text: &str) -> Result<String, String> {
        let metas = self.metas()?;
        let parent = parent.map(|typed| find_page(&metas, typed)).transpose()?;
        if parent.is_some_and(|parent| in_trash(&index(&metas), &parent.id)) {
            return Err("That page is in the Trash".into());
        }
        let last = metas.iter().filter_map(|meta| meta.value["place"].as_i64()).max().unwrap_or(0);
        let parent = parent.map(|meta| meta.id.as_str());
        let meta = meta_value(title, None, parent, false, last.max(0) + (1 << 20));
        let id = new_uid();
        let now = millis();
        let page = json!({ "blocks": read(text), "created": now, "edited": now });
        // The contents first: a page is only shown once its title is there.
        self.change(&Key::page(&id), &mut |_| Ok(page.clone()))?;
        self.change(&Key::meta(&id), &mut |_| Ok(meta.clone()))?;
        Ok(id)
    }

    /// At the end of the page, or below a block and what is nested in it.
    pub fn append(&mut self, page: &str, after: Option<&str>, text: &str) -> Result<Vec<Shown>, String> {
        let new = read(text);
        if new.is_empty() {
            return Err("There is nothing to add".into());
        }
        let ids: Vec<String> = new.iter().map(|block| text_of(block, "id").into()).collect();
        let page = self.change_page(page, &mut |page| {
            let mut new = new.clone();
            let at = match after {
                Some(after) => {
                    let (id, _) = reference(after, false)?;
                    let at = find_block(page, id)?;
                    let depth = |block: &Value| block["depth"].as_u64().unwrap_or(0);
                    let own = depth(&blocks(page)[at]);
                    for block in new.iter_mut().filter(|_| own > 0) {
                        block["depth"] = (depth(block) + own).min(8).into();
                    }
                    let nested = blocks(page)[at + 1..].iter().take_while(|b| depth(b) > own);
                    at + 1 + nested.count()
                }
                None => blocks(page).len(),
            };
            blocks_mut(page)?.splice(at..at, new);
            Ok(())
        })?;
        Ok(show(&page).into_iter().filter(|shown| ids.contains(&shown.id)).collect())
    }

    /// Puts something else in place of a block's text.
    pub fn edit(&mut self, page: &str, block: &str, text: &str) -> Result<Vec<Shown>, String> {
        let (id, seen) = reference(block, true)?;
        let mut ids = Vec::new();
        let page = self.change_page(page, &mut |page| {
            let at = find_block(page, id)?;
            let old = &blocks(page)[at];
            check(old, seen, "block")?;
            let new = edit(old, text)?;
            ids = new.iter().map(|block| text_of(block, "id").to_string()).collect();
            blocks_mut(page)?.splice(at..=at, new);
            Ok(())
        })?;
        Ok(show(&page).into_iter().filter(|shown| ids.contains(&shown.id)).collect())
    }

    pub fn tick(&mut self, page: &str, block: &str, done: bool) -> Result<Vec<Shown>, String> {
        let (id, seen) = reference(block, false)?;
        let mut found = String::new();
        let page = self.change_page(page, &mut |page| {
            let at = find_block(page, id)?;
            let block = &mut blocks_mut(page)?[at];
            check(block, seen, "to-do")?;
            if block["type"] != "todo" {
                return Err("This block is not a to-do".into());
            }
            block["done"] = done.into();
            found = text_of(block, "id").into();
            Ok(())
        })?;
        Ok(show(&page).into_iter().filter(|shown| shown.id == found).collect())
    }

    /// Adds a row to a table or database, or changes one. `cells` are `column=text`.
    /// Returns the row's reference.
    pub fn row(
        &mut self,
        page: &str,
        block: &str,
        row: Option<&str>,
        cells: &[String],
    ) -> Result<String, String> {
        let (id, _) = reference(block, false)?;
        let row = row.map(|row| reference(row, true)).transpose()?;
        let cells: Vec<(&str, &str)> = cells
            .iter()
            .map(|cell| cell.split_once('=').ok_or(format!("\"{cell}\" is not column=text")))
            .collect::<Result<_, _>>()?;
        let mut out = String::new();
        self.change_page(page, &mut |page| {
            let at = find_block(page, id)?;
            let block = &mut blocks_mut(page)?[at];
            let (data, now) = match text_of(block, "type") {
                "database" => database_row(&block["data"], row, &cells)?,
                "table" => table_row(&block["data"], row, &cells)?,
                _ => return Err("This block is not a table or database".into()),
            };
            block["data"] = data;
            out = now;
            Ok(())
        })?;
        Ok(out)
    }

    fn change_meta(
        &mut self,
        typed: &str,
        change: &mut dyn FnMut(&mut Map<String, Value>),
    ) -> Result<String, String> {
        let metas = self.metas()?;
        let id = find_page(&metas, typed)?.id.clone();
        self.change(&Key::meta(&id), &mut |old| {
            let mut meta = old.cloned().ok_or("This page has no title on the server yet")?;
            change(meta.as_object_mut().ok_or("This page is damaged")?);
            Ok(meta)
        })?;
        Ok(id)
    }

    pub fn rename(&mut self, page: &str, title: &str) -> Result<String, String> {
        self.change_meta(page, &mut |meta| {
            meta.insert("title".into(), title.into());
        })
    }

    pub fn trash(&mut self, page: &str) -> Result<String, String> {
        self.change_meta(page, &mut |meta| {
            meta.insert("trashed".into(), true.into());
        })
    }

    pub fn restore(&mut self, page: &str) -> Result<String, String> {
        let metas = self.metas()?;
        let all = index(&metas);
        let parent = find_page(&metas, page)?.value["parent"].as_str();
        let lost = parent.is_some_and(|parent| !all.contains_key(parent) || in_trash(&all, parent));
        self.change_meta(page, &mut |meta| {
            meta.insert("trashed".into(), false.into());
            if lost {
                meta.remove("parent");
            }
        })
    }

    /// Brings back an earlier version of a page as a new version, so this can be undone, too.
    pub fn revert(&mut self, page: &str, version: u64) -> Result<String, String> {
        let old = self.page(page, Some(version))?;
        let now = self.page(&old.id, None)?;
        self.change(&Key::page(&old.id), &mut |current| {
            if current != Some(&now.value) {
                return Err("The page was changed just now. Nothing was written".into());
            }
            Ok(old.value.clone())
        })?;
        Ok(old.id)
    }
}

fn column(names: &[String], typed: &str) -> Result<usize, String> {
    let low = typed.trim().to_lowercase();
    let found: Vec<usize> =
        (0..names.len()).filter(|at| names[*at].trim().to_lowercase() == low).collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => match low.parse::<usize>() {
            Ok(n) if (1..=names.len()).contains(&n) => Ok(n - 1),
            _ => Err(format!("There is no column \"{typed}\". There are: {}", names.join(", "))),
        },
        _ => Err(format!("Several columns are called \"{typed}\". Use the column's number")),
    }
}

type RowSeen<'a> = Option<(&'a str, &'a str)>;

fn database_row(data: &Value, row: RowSeen, cells: &[(&str, &str)]) -> Result<(Value, String), String> {
    let raw = |data: &Value, id: i32| -> Value {
        let mut rows = data["rows"].as_array().into_iter().flatten();
        rows.find(|row| row["id"] == id).cloned().unwrap_or_default()
    };
    let mut data = data.clone();
    let id = match row {
        Some((id, seen)) => {
            let id: i32 = id.parse().map_err(|_| "A row of a database is named by a number")?;
            let old = raw(&data, id);
            if old.is_null() {
                return Err(format!("There is no row {id}"));
            }
            check(&old, seen, "row")?;
            id
        }
        None => {
            let before: HashSet<i32> = Database::read(&data).rows.iter().map(|row| row.id).collect();
            let change = database::apply(&data, "row-add", 0, 0, "").ok_or("No row could be added")?;
            data = change.data;
            let after = Database::read(&data);
            let new = after.rows.iter().find(|row| !before.contains(&row.id));
            new.ok_or("No row could be added")?.id
        }
    };
    let db = Database::read(&data);
    let names: Vec<String> = db.properties.iter().map(|property| property.name.clone()).collect();
    for (name, text) in cells {
        let property = &db.properties[column(&names, name)?];
        if let Some(change) = database::apply(&data, "text", id, property.id, text) {
            data = change.data;
            continue;
        }
        let now = Database::read(&data);
        let has = now.rows.iter().find(|row| row.id == id).map(|row| row.text(property));
        if has.as_deref().unwrap_or_default().trim() != text.trim() {
            return Err(format!("\"{text}\" does not fit the column \"{}\"", property.name));
        }
    }
    let reference = format!("{id}@{}", hash(&raw(&data, id)));
    Ok((data, reference))
}

fn table_row(data: &Value, row: RowSeen, cells: &[(&str, &str)]) -> Result<(Value, String), String> {
    let (names, _) = table_columns(data);
    let mut data = data.clone();
    let rows = data["rows"].as_array_mut().ok_or("This table is damaged")?;
    let at = match row {
        Some((id, seen)) => {
            let found = rows.iter().enumerate().filter(|(_, row)| text_of(row, "id").starts_with(id));
            let at = one_of(found.map(|(at, _)| at).collect(), "row", id)?;
            check(&rows[at], seen, "row")?;
            at
        }
        None => {
            rows.push(json!({ "id": new_uid(), "cells": vec![""; names.len()] }));
            rows.len() - 1
        }
    };
    let list = rows[at]["cells"].as_array_mut().ok_or("This table is damaged")?;
    list.resize(names.len().max(list.len()), "".into());
    for (name, text) in cells {
        let old = &mut list[column(&names, name)?];
        if cell(old) != *text {
            // Formatted cells are lists of spans.
            *old = if old.is_array() { json!([{ "t": text }]) } else { (*text).into() };
        }
    }
    let ids: Vec<&str> = rows.iter().map(|row| text_of(row, "id")).collect();
    let reference = format!("{}@{}", cut(ids[at], short(&ids)), hash(&rows[at]));
    Ok((data, reference))
}
