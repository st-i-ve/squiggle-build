//! What every page links to, its tags and its times, kept in memory. Whoever saves a page
//! hands its JSON to `PageIndex::put`, so that nobody has to read all pages to answer
//! "what links here?". It works on the JSON alone and can live on any thread.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::library::is_uid;
use crate::meta::tags_in;
use crate::outline::count;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The `uid` of a page.
    pub to: String,
    /// The text around the link. Empty for a link that is a block of its own.
    pub line: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub links: Vec<Link>,
    pub tags: Vec<String>,
    pub template: bool,
    /// A page that is a whiteboard: see boardpage.rs.
    pub board: bool,
    /// The day that a journal page is about, as "2026-12-26".
    pub journal: Option<String>,
    /// The "cover" field as it is: see cover.rs of the program.
    pub cover: Option<Value>,
    /// Milliseconds since 1970. 0: not known.
    pub created: u64,
    pub edited: u64,
    pub words: usize,
    /// The keys of its synced blocks.
    pub synced: Vec<String>,
}

const LONGEST_LINE: usize = 160;

fn spans(block: &Value) -> impl Iterator<Item = &Value> {
    block.get("text").and_then(Value::as_array).into_iter().flatten()
}

/// Links in tables, databases, whiteboards and whatever comes later: `"page": "<uid>"`, or any
/// text that is `page:<uid>`.
fn walk(value: &Value, found: &mut dyn FnMut(&str)) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(uid) if key == "page" && is_uid(uid) => found(uid),
                    _ => walk(value, found),
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|value| walk(value, found)),
        Value::String(text) => {
            if let Some(uid) = text.strip_prefix("page:").filter(|uid| is_uid(uid)) {
                found(uid);
            }
        }
        _ => {}
    }
}

impl Entry {
    /// `page` is the whole page file.
    pub fn new(page: &Value) -> Self {
        let mut links: Vec<Link> = Vec::new();
        let mut words = 0;
        for block in page.get("blocks").and_then(Value::as_array).into_iter().flatten() {
            let mut line = String::new();
            for span in spans(block).filter(|span| span.get("note").is_none()) {
                line.push_str(span.get("t").and_then(Value::as_str).unwrap_or(""));
            }
            words += count(&line).words;
            let mut add = |to: &str| {
                let line = line.trim().replace('\n', " ").chars().take(LONGEST_LINE).collect();
                let link = Link { to: to.into(), line };
                if !links.contains(&link) {
                    links.push(link);
                }
            };
            spans(block).filter_map(|span| span.get("link")).for_each(|link| walk(link, &mut add));
            if let Some(data) = block.get("data") {
                walk(data, &mut add);
            }
        }
        let rest = page.as_object().into_iter().flatten();
        for (_, value) in rest.filter(|(key, _)| !matches!(key.as_str(), "blocks" | "title")) {
            walk(value, &mut |to| links.push(Link { to: to.into(), line: String::new() }));
        }
        let time = |key: &str| page.get(key).and_then(Value::as_u64).unwrap_or(0);
        Entry {
            links,
            tags: tags_in(page),
            template: page.get("template") == Some(&Value::Bool(true)),
            board: page.get("view").and_then(Value::as_str) == Some("board"),
            cover: page.get("cover").filter(|cover| !cover.is_null()).cloned(),
            journal: page.get("journal").and_then(Value::as_str).map(str::to_string),
            created: time("created"),
            edited: time("edited"),
            words,
            synced: crate::synced::keys_in(page),
        }
    }

    pub fn from_json(json: &str) -> Option<Self> {
        Some(Entry::new(&serde_json::from_str(json).ok()?))
    }
}

/// By the `uid` of the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageIndex {
    pages: BTreeMap<String, Entry>,
    /// Every page has been read once since the start.
    pub complete: bool,
}

impl PageIndex {
    pub fn get(&self, uid: &str) -> Option<&Entry> {
        self.pages.get(uid)
    }

    pub fn put(&mut self, uid: &str, entry: Entry) {
        self.pages.insert(uid.into(), entry);
    }

    pub fn remove(&mut self, uid: &str) {
        self.pages.remove(uid);
    }

    /// The pages that show this synced block.
    pub fn with_synced(&self, key: &str) -> Vec<String> {
        let has = |entry: &Entry| entry.synced.iter().any(|known| known == key);
        self.pages.iter().filter(|(_, entry)| has(entry)).map(|(uid, _)| uid.clone()).collect()
    }

    /// The pages that link to this one, each with the texts around its links.
    pub fn backlinks(&self, uid: &str) -> Vec<(&str, Vec<&str>)> {
        let mut out = Vec::new();
        for (from, entry) in self.pages.iter().filter(|(from, _)| *from != uid) {
            let here: Vec<&str> =
                entry.links.iter().filter(|link| link.to == uid).map(|l| l.line.as_str()).collect();
            if !here.is_empty() {
                out.push((from.as_str(), here));
            }
        }
        out
    }

    /// The pages that this one links to, each once.
    pub fn outgoing(&self, uid: &str) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for link in self.pages.get(uid).map_or(&[][..], |entry| &entry.links) {
            if link.to != uid && !out.contains(&link.to.as_str()) {
                out.push(&link.to);
            }
        }
        out
    }

    /// Every tag among the pages that `shown` lets through, with how many pages have it.
    pub fn tags(&self, shown: impl Fn(&str) -> bool) -> Vec<(String, usize)> {
        let mut all: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, entry) in self.pages.iter().filter(|(uid, _)| shown(uid)) {
            for tag in &entry.tags {
                *all.entry(tag).or_default() += 1;
            }
        }
        let mut out: Vec<(String, usize)> =
            all.into_iter().map(|(tag, count)| (tag.to_string(), count)).collect();
        out.sort_by_key(|(tag, _)| tag.to_lowercase());
        out
    }

    pub fn with_tag(&self, tag: &str) -> Vec<&str> {
        let has = |entry: &Entry| entry.tags.iter().any(|known| known == tag);
        self.pages.iter().filter(|(_, entry)| has(entry)).map(|(uid, _)| uid.as_str()).collect()
    }

    /// The journal page of a day, written "2026-12-26".
    pub fn on_day(&self, day: &str) -> Option<&str> {
        let mut pages = self.pages.iter();
        let found = pages.find(|(_, entry)| entry.journal.as_deref() == Some(day));
        found.map(|(uid, _)| uid.as_str())
    }

    /// For a change of tags whose page is not saved yet.
    pub fn set_tags(&mut self, uid: &str, tags: Vec<String>) {
        self.pages.entry(uid.into()).or_default().tags = tags;
    }

    pub fn templates(&self) -> Vec<&str> {
        self.pages.iter().filter(|(_, entry)| entry.template).map(|(uid, _)| uid.as_str()).collect()
    }
}

/// The colour a tag has until another one is chosen: always the same for the same name.
pub fn tag_color(tag: &str) -> u8 {
    let sum = tag.bytes().fold(7u32, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte.into()));
    (sum % 7) as u8 + 2 // Not gray.
}
