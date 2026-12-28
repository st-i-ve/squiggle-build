//! All notes in one .zip, and back. The .zip holds the notes' folder as it is: `library.json`,
//! `collections.json`, `settings.json`, `pages/<uid>.json` and `files/<name>`.
//!
//! Restoring never changes a page that is there. A page of the backup whose name is still in use
//! comes back as a page of its own, under a new name, and the links among the pages that come
//! back lead to each other.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek, SeekFrom, Write};

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use serde_json::Value;

use crate::library::{Library, NewPage, is_uid};
use crate::import::zip::Archive;

/// Pages and lists are no larger than this.
const MOST_TEXT: u64 = 256 << 20;
const FULL: u64 = 0xffff_ffff;

// ---- writing ----

struct Written {
    name: String,
    method: u16,
    crc: u32,
    packed: u64,
    size: u64,
    offset: u64,
}

/// Writes a .zip that any program opens. Large ones get the longer numbers of zip64.
pub struct Writer<W: Write + Seek> {
    out: W,
    list: Vec<Written>,
}

/// Counts what goes through.
struct Counted<'a, W> {
    out: &'a mut W,
    count: u64,
}

impl<W: Write> Write for Counted<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.out.write(bytes)?;
        self.count += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

fn number(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl<W: Write + Seek> Writer<W> {
    pub fn new(out: W) -> Self {
        Writer { out, list: Vec::new() }
    }

    /// `pack`: worth making smaller. Pictures are not. Files of 4 GB and more are refused.
    pub fn add(&mut self, name: &str, source: &mut dyn Read, pack: bool) -> io::Result<()> {
        let offset = self.out.stream_position()?;
        let method = if pack { 8 } else { 0 };
        let mut entry =
            Written { name: name.into(), method, crc: 0, packed: 0, size: 0, offset };
        self.out.write_all(&local(&entry))?;
        let mut crc = Crc::new();
        let mut counted = Counted { out: &mut self.out, count: 0 };
        let mut part = vec![0; 1 << 16];
        let mut copy = |to: &mut dyn Write| -> io::Result<()> {
            loop {
                let count = match source.read(&mut part) {
                    Ok(0) => return Ok(()),
                    Ok(count) => count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                };
                crc.update(&part[..count]);
                entry.size += count as u64;
                if entry.size >= FULL {
                    return Err(io::Error::other("a file of 4 GB or more does not fit"));
                }
                to.write_all(&part[..count])?;
            }
        };
        if pack {
            let mut packer = DeflateEncoder::new(&mut counted, Compression::default());
            copy(&mut packer)?;
            packer.finish()?;
        } else {
            copy(&mut counted)?;
        }
        entry.packed = counted.count;
        entry.crc = crc.sum();
        // The sizes were not known at the start.
        let end = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(offset))?;
        self.out.write_all(&local(&entry))?;
        self.out.seek(SeekFrom::Start(end))?;
        self.list.push(entry);
        Ok(())
    }

    /// Without this the file is not a .zip.
    pub fn finish(mut self) -> io::Result<W> {
        let start = self.out.stream_position()?;
        for entry in &self.list {
            let far = entry.offset >= FULL;
            let mut head = Vec::new();
            head.extend(b"PK\x01\x02");
            head.extend(45u16.to_le_bytes()); // Made by.
            head.extend(shared(entry, far));
            let extra: u16 = if far { 12 } else { 0 };
            head.extend(extra.to_le_bytes());
            head.extend([0; 10]); // Comment, disk and attributes.
            head.extend(number(entry.offset).to_le_bytes());
            head.extend(entry.name.as_bytes());
            if far {
                head.extend(1u16.to_le_bytes());
                head.extend(8u16.to_le_bytes());
                head.extend(entry.offset.to_le_bytes());
            }
            self.out.write_all(&head)?;
        }
        let end = self.out.stream_position()?;
        let (count, len) = (self.list.len() as u64, end - start);
        let mut tail = Vec::new();
        if count >= 0xffff || start >= FULL || len >= FULL {
            tail.extend(b"PK\x06\x06");
            tail.extend(44u64.to_le_bytes());
            tail.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for value in [count, count, len, start] {
                tail.extend(value.to_le_bytes());
            }
            tail.extend(b"PK\x06\x07\0\0\0\0");
            tail.extend(end.to_le_bytes());
            tail.extend(1u32.to_le_bytes());
        }
        tail.extend(b"PK\x05\x06\0\0\0\0");
        let short = u16::try_from(count).unwrap_or(u16::MAX).to_le_bytes();
        tail.extend(short);
        tail.extend(short);
        tail.extend(number(len).to_le_bytes());
        tail.extend(number(start).to_le_bytes());
        tail.extend([0, 0]);
        self.out.write_all(&tail)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// What both headers of a file have, up to the length of its name.
fn shared(entry: &Written, far: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(if far { 45u16 } else { 20 }.to_le_bytes());
    out.extend(0x0800u16.to_le_bytes()); // The name is UTF-8.
    out.extend(entry.method.to_le_bytes());
    out.extend([0, 0, 0x21, 0]); // No time: 1 January 1980.
    out.extend(entry.crc.to_le_bytes());
    out.extend(number(entry.packed).to_le_bytes());
    out.extend(number(entry.size).to_le_bytes());
    out.extend((entry.name.len() as u16).to_le_bytes());
    out
}

fn local(entry: &Written) -> Vec<u8> {
    let mut out = b"PK\x03\x04".to_vec();
    out.extend(shared(entry, false));
    out.extend([0, 0]);
    out.extend(entry.name.as_bytes());
    out
}

// ---- reading ----

/// How a page of the backup compares with the notes that are here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// There is no such page here.
    Missing,
    /// It was deleted here for good, or lies in the Trash.
    Deleted,
    Same,
    Different,
}

pub struct Backup {
    archive: Archive,
    library: Library,
    /// Where each file of the .zip is.
    places: HashMap<String, usize>,
}

impl Backup {
    pub fn open(archive: Archive) -> Result<Backup, String> {
        let list = archive.entries().iter().enumerate();
        let places: HashMap<String, usize> = list.map(|(i, e)| (e.path.clone(), i)).collect();
        let mut archive = archive;
        let list = *places.get("library.json").ok_or("This .zip is not a backup of these notes")?;
        let json = archive.text(list, MOST_TEXT).map_err(|error| error.to_string())?;
        let library = Library::from_json(&json)?;
        Ok(Backup { archive, library, places })
    }

    /// The page list as it was.
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// The pages that can come back: each parent before its children.
    pub fn pages(&self) -> Vec<String> {
        let mut out: Vec<(usize, &str)> = Vec::new();
        for page in self.library.pages() {
            if self.places.contains_key(&page_path(&page.uid)) {
                out.push((self.library.ancestors(page.id).len(), &page.uid));
            }
        }
        out.sort_by_key(|(depth, _)| *depth);
        out.into_iter().map(|(_, uid)| uid.to_string()).collect()
    }

    /// `collections.json` and other small files.
    pub fn text(&mut self, name: &str) -> Option<String> {
        let place = *self.places.get(name)?;
        self.archive.text(place, MOST_TEXT).ok()
    }

    pub fn page(&mut self, uid: &str) -> Option<String> {
        self.text(&page_path(uid))
    }

    /// `None`: the backup does not have this file.
    pub fn file(&mut self, name: &str) -> Option<io::Result<impl Read + '_>> {
        let place = *self.places.get(&format!("files/{name}"))?;
        Some(self.archive.read(place))
    }

    /// Reads everything once. An error means that the .zip is damaged.
    pub fn check(&mut self, mut step: impl FnMut(f64)) -> Result<(), String> {
        let count = self.archive.entries().len();
        for i in 0..count {
            step(i as f64 / count as f64);
            let path = self.archive.entries()[i].path.clone();
            let read = self.archive.read(i).and_then(|mut e| io::copy(&mut e, &mut io::sink()));
            read.map_err(|error| format!("{path}: {error}"))?;
        }
        Ok(())
    }

    /// The names under which the chosen pages come back. A page that is not here keeps its own,
    /// so that old links to it work again.
    pub fn names(
        &self,
        chosen: &[String],
        here: &Library,
        mut fresh: impl FnMut() -> String,
    ) -> HashMap<String, String> {
        let free = |uid: &String| here.by_uid(uid).is_none() && !here.was_deleted(uid);
        chosen
            .iter()
            .map(|uid| (uid.clone(), if free(uid) { uid.clone() } else { fresh() }))
            .collect()
    }

    /// The pictures that are the icons of these pages.
    pub fn icon_files(&self, chosen: &[String]) -> HashSet<String> {
        let page = |uid: &String| self.library.get(self.library.by_uid(uid)?);
        let file = |uid: &String| page(uid)?.icon.as_deref()?.strip_prefix(crate::import::PICTURE_ICON);
        chosen.iter().filter_map(file).map(str::to_string).collect()
    }

    /// The pages for the list, in the order of `chosen`. A copy whose parent does not come back
    /// goes into `beside`; a page that was missing goes back to where it was, if that is here.
    pub fn new_pages(
        &self,
        chosen: &[String],
        names: &HashMap<String, String>,
        here: &Library,
        beside: Option<&str>,
    ) -> Vec<NewPage> {
        let page = |uid: &String| {
            let page = self.library.get(self.library.by_uid(uid)?)?;
            let new = names.get(uid)?;
            let above = page.parent.and_then(|id| self.library.get(id)).map(|page| &page.uid);
            let usable = |uid: &&String| here.by_uid(uid).is_some_and(|id| !here.in_trash(id));
            let parent = match above.and_then(|above| names.get(above)) {
                Some(parent) => Some(parent.clone()),
                None if new != uid => beside.map(str::to_string),
                None => above.filter(usable).cloned(),
            };
            Some(NewPage {
                uid: new.clone(),
                parent,
                title: page.title.clone(),
                icon: page.icon.clone(),
            })
        };
        chosen.iter().filter_map(page).collect()
    }
}

fn page_path(uid: &str) -> String {
    format!("pages/{uid}.json")
}

/// Compares a page with the one that is here. When it was edited does not count.
pub fn compare(backup: &str, here: Option<&str>) -> State {
    let Some(here) = here else { return State::Missing };
    if backup == here {
        return State::Same;
    }
    let read = |json: &str| {
        let mut value: Value = serde_json::from_str(json).ok()?;
        value.as_object_mut()?.remove("edited");
        Some(value)
    };
    match (read(backup), read(here)) {
        (Some(a), Some(b)) if a == b => State::Same,
        _ => State::Different,
    }
}

/// Puts the new names of pages and files into a page. `None` if it is not JSON.
pub fn rename(
    json: &str,
    pages: &HashMap<String, String>,
    files: &HashMap<String, String>,
) -> Option<String> {
    let mut value: Value = serde_json::from_str(json).ok()?;
    walk(&mut value, &|text| match files.get(text) {
        Some(new) => Some(new.clone()),
        None => with_new_uids(text, pages),
    });
    Some(value.to_string())
}

fn walk(value: &mut Value, new: &impl Fn(&str) -> Option<String>) {
    match value {
        Value::String(text) => {
            if let Some(new) = new(text) {
                *text = new;
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|value| walk(value, new)),
        Value::Object(map) => {
            map.values_mut().for_each(|value| walk(value, new));
            let old: Vec<String> = map.keys().filter(|key| new(key).is_some()).cloned().collect();
            for key in old {
                if let (Some(value), Some(new)) = (map.remove(&key), new(&key)) {
                    map.insert(new, value);
                }
            }
        }
        _ => {}
    }
}

/// `None` if there is nothing to change. A uid counts only if it stands alone.
fn with_new_uids(text: &str, pages: &HashMap<String, String>) -> Option<String> {
    if text.len() < 32 {
        return None;
    }
    let mut out = String::new();
    let mut done = 0;
    let parts = text.split(|c: char| !c.is_ascii_alphanumeric());
    for part in parts.filter(|part| is_uid(part)) {
        if let Some(new) = pages.get(part).filter(|new| *new != part) {
            let at = part.as_ptr() as usize - text.as_ptr() as usize;
            out.push_str(&text[done..at]);
            out.push_str(new);
            done = at + part.len();
        }
    }
    (done > 0).then(|| out + &text[done..])
}

/// The files that the pages with this JSON use.
pub fn files_of(pages: &[String]) -> HashSet<String> {
    let docs = pages.iter().filter_map(|json| crate::from_json(json).ok());
    docs.flat_map(|doc| doc.files()).collect()
}
