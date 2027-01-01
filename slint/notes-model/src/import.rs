//! Reads what other apps export and turns it into pages of our own. The largest part is about
//! the .zip that Notion makes with "Export all workspace content", as HTML or as Markdown & CSV.
//! Folders and .zip files of Markdown or HTML, Obsidian vaults, Bear's backups and Word's files
//! go the same way: see `Kind`.
//!
//! The export is only read. The result is a `Plan`: new pages under one new page, and the files
//! they need. Nothing is saved here. What this app has no block for becomes text, and the page
//! "Import report" lists it.
//!
//! Notion's layout was taken from two public sample exports and from open-source importers:
//! - A page is `Title <32 hex>.html` or `.md`, and what is nested in it is in a folder of the
//!   same name. The folder is also found if its name lacks the 32 characters.
//! - A database is `Name <32 hex>.csv` with the shown columns, `…_all.csv` with all of them, and
//!   a folder with one page for each row. In HTML it is a table inside a page.

mod front;
mod grid;
mod html;
mod markdown;
mod page;
mod word;
pub mod zip;

use crate::os::OnDisk;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use serde_json::{Map, Value, json};

use grid::{Cell, DayFirst, Hint};
use page::Maker;
use zip::Archive;
pub use zip::Source;

/// One page or table. Text this large is not a note.
const MAX_TEXT: u64 = 64 << 20;
/// How many places the report names for one kind of note.
const MAX_PLACES: usize = 200;
const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const CANCELLED: &str = "Cancelled";

/// Where an export comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Notion,
    Markdown,
    Html,
    Obsidian,
    Bear,
    Word,
}

impl Kind {
    pub const ALL: [(Kind, &'static str); 6] = [
        (Kind::Notion, "Notion"),
        (Kind::Markdown, "Markdown"),
        (Kind::Html, "HTML"),
        (Kind::Obsidian, "Obsidian"),
        (Kind::Bear, "Bear"),
        (Kind::Word, "Word"),
    ];

    pub fn name(self) -> &'static str {
        Kind::ALL.iter().find(|(kind, _)| *kind == self).map_or("", |(_, name)| name)
    }

    fn is_page(self, path: &str) -> bool {
        let low = path.to_ascii_lowercase();
        let ending = split_ending(&low).1;
        match self {
            Kind::Notion => matches!(ending.as_str(), "html" | "htm" | "md" | "markdown"),
            Kind::Markdown | Kind::Obsidian => matches!(ending.as_str(), "md" | "markdown" | "mdown" | "mkd"),
            Kind::Html => matches!(ending.as_str(), "html" | "htm" | "xhtml"),
            Kind::Bear => {
                matches!(ending.as_str(), "md" | "markdown")
                    || (ending == "txt" && folder(&low).ends_with(".textbundle"))
            }
            Kind::Word => low.ends_with(".docx/word/document.xml"),
        }
    }

    /// The path that tells the name of a page and where it is. Bear and Word keep a page and
    /// its pictures together in a folder.
    fn place(self, path: &str) -> &str {
        let low = path.to_ascii_lowercase();
        match self {
            Kind::Word => &path[..path.len() - "/word/document.xml".len()],
            Kind::Bear if folder(&low).ends_with(".textbundle") => folder(path),
            _ => path,
        }
    }

    /// Parts of a page's own folder that are neither pages nor files of the user.
    fn is_part(self, path: &str) -> bool {
        let low = path.to_ascii_lowercase();
        match self {
            Kind::Word => low.ends_with(".docx") || low.contains(".docx/"),
            Kind::Bear => low.ends_with(".textbundle/info.json"),
            _ => false,
        }
    }
}

/// What a file or folder most likely is, by its name and the names in it. `None`: nothing that can
/// be read.
pub fn guess(path: &Path) -> Option<Kind> {
    let low = path.to_string_lossy().to_lowercase();
    if !path.is_a_folder() {
        match split_ending(&low).1.as_str() {
            "md" | "markdown" => return Some(Kind::Markdown),
            "html" | "htm" => return Some(Kind::Html),
            "docx" => return Some(Kind::Word),
            "bear2bk" | "textpack" => return Some(Kind::Bear),
            "zip" => {}
            _ => return None,
        }
    }
    let archive = if path.is_a_folder() {
        Archive::on_disk(path).ok()?
    } else {
        Archive::open(Box::new(std::io::BufReader::new(crate::os::fs::File::open(path).ok()?))).ok()?
    };
    guess_from(archive.entries().iter().map(|entry| entry.path.as_str()))
}

/// The same from the names alone.
pub fn guess_from<'a>(paths: impl Iterator<Item = &'a str>) -> Option<Kind> {
    let (mut markdown, mut html, mut word, mut bear, mut notion, mut vault) = (0, 0, 0, 0, false, false);
    for path in paths {
        let low = path.to_ascii_lowercase();
        vault |= low.split('/').any(|part| part == ".obsidian");
        bear += usize::from(low.contains(".textbundle/"));
        let (name, ending) = split_ending(&low);
        // Notion ends every name with a space and 32 letters and digits, and packs its parts as
        // .zip files in the .zip.
        let mark = name.rsplit(' ').next().unwrap_or("").trim_end_matches("_all");
        notion |= mark.len() == 32 && mark.bytes().all(|b| b.is_ascii_hexdigit());
        notion |= ending == "zip" && low.contains("part-");
        match ending.as_str() {
            "md" | "markdown" => markdown += 1,
            "html" | "htm" => html += 1,
            "docx" => word += 1,
            _ => {}
        }
    }
    if notion {
        Some(Kind::Notion)
    } else if bear > 0 {
        Some(Kind::Bear)
    } else if vault && markdown > 0 {
        Some(Kind::Obsidian)
    } else {
        let most = markdown.max(html).max(word);
        (most > 0).then(|| {
            if most == markdown { Kind::Markdown } else if most == html { Kind::Html } else { Kind::Word }
        })
    }
}

pub const REPORT: &str = "Import report";

/// An export that was opened.
pub struct Export {
    kind: Kind,
    archive: Archive,
    /// How many minutes this PC's clock is ahead of UTC, for times in the export.
    pub offset: i64,
}

/// What an import would do. It holds the text of every page, but no files.
pub struct Plan {
    /// Parents come before what is nested in them. The first one holds all others, the second
    /// one is the report.
    pub pages: Vec<Page>,
    /// Files to copy. Pages refer to them by their place in this list.
    pub files: Vec<FileUse>,
    pub counts: Counts,
    pub notes: Vec<Note>,
    kind: Kind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub pages: usize,
    pub databases: usize,
    /// Rows without a text of their own. They are in their database and get no page.
    pub plain_rows: usize,
    pub files: usize,
    pub file_bytes: u64,
    /// Things that this app shows in another way than Notion.
    pub changed: usize,
}

pub struct Page {
    pub uid: String,
    pub parent: Option<String>,
    pub title: String,
    /// The name of a Lucide icon.
    pub icon: Option<String>,
    blocks: Vec<Value>,
    /// Fields of the page itself, such as its tags.
    fields: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileUse {
    /// For `Export::file`.
    pub entry: usize,
    pub name: String,
    pub size: u64,
    /// Whether to show it as a picture, if it can be read as one.
    pub picture: bool,
}

/// A file after it was copied into the notes' folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    /// Its name in there.
    pub file: String,
    pub size: u64,
    /// Width and height, if it is a picture.
    pub picture: Option<(u32, u32)>,
}

/// One kind of thing that is not as it was in Notion.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub what: String,
    pub count: usize,
    /// The page, if there is one, and what exactly.
    pub places: Vec<(Option<String>, String)>,
}

#[derive(Default)]
struct Notes {
    list: Vec<Note>,
    /// The page that is being made.
    page: Option<String>,
}

impl Notes {
    fn add(&mut self, what: &str, detail: &str) {
        let at = self.list.iter().position(|note| note.what == what).unwrap_or_else(|| {
            self.list.push(Note { what: what.into(), count: 0, places: Vec::new() });
            self.list.len() - 1
        });
        let note = &mut self.list[at];
        note.count += 1;
        let place = (self.page.clone(), detail.trim().chars().take(200).collect::<String>());
        if note.places.len() < MAX_PLACES && note.places.last() != Some(&place) {
            note.places.push(place);
        }
    }
}

// ---- what is in the export ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thing {
    Doc(usize),
    Csv(usize),
    File(usize),
    Group(usize),
}

/// A folder that no page belongs to. It becomes a page that lists what is in it.
struct Group {
    uid: String,
    title: String,
    path: String,
}

struct Prop {
    name: String,
    hint: Hint,
    /// Notion's name for a type this app does not have.
    other: Option<&'static str>,
    cell: Cell,
}

/// A page of the export.
struct Doc {
    entry: usize,
    path: String,
    /// See `Kind::place`.
    place: String,
    html: bool,
    uid: String,
    title: String,
    icon: String,
    props: Vec<Prop>,
    /// Nothing in it but a title and properties.
    empty: bool,
    /// Pages that rows of the tables in it link to.
    links: Vec<usize>,
    /// Whether it has a database as an HTML table with all rows, not only the first ones.
    full_table: bool,
    /// Where its text starts, after the title and the properties. Only for Notion's Markdown.
    start: usize,
    /// Folders that hold the rows of the tables in it.
    folders: HashSet<String>,
    /// It is in a database that is shown on the page above it.
    is_row: bool,
    /// Only a row, without a page of its own.
    merged: bool,
    fields: Map<String, Value>,
}

/// A database of the Markdown & CSV form.
struct Csv {
    /// The path without `.csv`.
    stem: String,
    name: String,
    /// The `.csv` and the `_all.csv`.
    entries: [Option<usize>; 2],
    rows: Vec<Vec<String>>,
    /// The cells of several lines, as `plain` has them.
    tall: HashSet<String>,
    /// The page it is shown on.
    host: Option<usize>,
    /// The page that has the same database as an HTML table.
    twin: Option<usize>,
    /// Its own page, if it is on no other.
    uid: String,
}

/// Every file of the export by its path.
#[derive(Default)]
struct Index {
    kind: Kind,
    /// How many files there are.
    size: usize,
    docs: Vec<Doc>,
    tables: Vec<Csv>,
    paths: HashMap<String, Thing>,
    ids: HashMap<String, Thing>,
    /// The page or database that a folder belongs to.
    folders: HashMap<String, Thing>,
    /// Folders whose name fits several of them: a page and a database that are both called "Tasks"
    /// share the folder "Tasks".
    shared: HashMap<String, Vec<Thing>>,
    /// Pages in such a folder, and the database whose rows they are.
    owned: HashMap<String, Thing>,
    groups: Vec<Group>,
    /// By the last part of the path in lower case, for links that say no more.
    names: HashMap<String, Vec<(String, Thing)>>,
    /// Parts of pages.
    parts: HashSet<usize>,
}

/// Where a link goes.
#[derive(Debug, PartialEq)]
enum Target {
    Page(String),
    Csv(usize),
    File(usize),
    Web(String),
    /// Another place in a page.
    Place,
    Unknown,
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// The path without the ending, and the ending in lower case.
fn split_ending(path: &str) -> (&str, String) {
    match path.rsplit_once('.') {
        Some((stem, ending)) if !ending.contains('/') => (stem, ending.to_ascii_lowercase()),
        _ => (path, String::new()),
    }
}

/// "Title 1580080aa5a380d1b0c7c2f979343d88" is the title and the id.
fn split_id(name: &str) -> (&str, Option<String>) {
    let at = name.len().wrapping_sub(32);
    match name.get(at..) {
        Some(id) if id.bytes().all(|b| b.is_ascii_hexdigit()) => {
            (name[..at].trim_end_matches([' ', '-']), Some(id.to_ascii_lowercase()))
        }
        _ => (name, None),
    }
}

/// The id at the end of a web address of Notion or of an element: with or without `-`.
fn id_at_end(text: &str) -> Option<String> {
    let id: String = text
        .chars()
        .rev()
        .filter(|c| *c != '-')
        .take(32)
        .take_while(char::is_ascii_hexdigit)
        .collect();
    (id.len() == 32).then(|| id.chars().rev().collect::<String>().to_ascii_lowercase())
}

/// Turns `%20` back into a space.
fn percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

fn is_inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

fn join(folder: &str, path: &str) -> String {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

impl Index {
    fn new(kind: Kind, archive: &Archive, new_uid: &mut dyn FnMut() -> String) -> Index {
        let mut index = Index { kind, size: archive.entries().len(), ..Index::default() };
        let notion = kind == Kind::Notion;
        // Pages have an id in their name. A file without one was attached by the user, unless
        // no page has one.
        let with_ids = notion && archive.entries().iter().any(|entry| {
            let stem = split_ending(&entry.path).0;
            kind.is_page(&entry.path) && split_id(last_part(stem)).1.is_some()
        });
        let all: HashSet<&str> = archive.entries().iter().map(|e| e.path.as_str()).collect();
        for (i, entry) in archive.entries().iter().enumerate() {
            let (stem, ending) = split_ending(&entry.path);
            let (mut name, id) = split_id(last_part(stem));
            if kind.is_part(&entry.path) && !kind.is_page(&entry.path) {
                index.parts.insert(i);
            }
            if entry.path == "index.html" && with_ids {
                continue; // Only a list of all pages.
            }
            let thing = if kind.is_page(&entry.path) && (id.is_some() || !with_ids) {
                let place = kind.place(&entry.path);
                if !notion {
                    name = last_part(split_ending(place).0);
                }
                index.docs.push(Doc {
                    entry: i,
                    path: entry.path.clone(),
                    place: place.to_string(),
                    html: ending.contains("htm"),
                    uid: new_uid(),
                    title: name.to_string(),
                    icon: String::new(),
                    props: Vec::new(),
                    empty: false,
                    links: Vec::new(),
                    full_table: false,
                    start: 0,
                    folders: HashSet::new(),
                    is_row: false,
                    merged: false,
                    fields: Map::new(),
                });
                Thing::Doc(index.docs.len() - 1)
            } else if notion && ending == "csv" {
                let (base, whole) = stem.strip_suffix("_all").map_or((stem, false), |s| (s, true));
                let (name, id) = split_id(last_part(base));
                let twin = if whole { format!("{base}.csv") } else { format!("{base}_all.csv") };
                if id.is_none() && !all.contains(twin.as_str()) {
                    Thing::File(i)
                } else {
                    let known = index.tables.iter().position(|table| table.stem == base);
                    let at = known.unwrap_or_else(|| {
                        index.tables.push(Csv {
                            stem: base.to_string(),
                            name: name.to_string(),
                            entries: [None, None],
                            rows: Vec::new(),
                            tall: HashSet::new(),
                            host: None,
                            twin: None,
                            uid: new_uid(),
                        });
                        index.tables.len() - 1
                    });
                    index.tables[at].entries[usize::from(whole)] = Some(i);
                    if let Some(id) = id {
                        index.ids.entry(id).or_insert(Thing::Csv(at));
                    }
                    Thing::Csv(at)
                }
            } else {
                Thing::File(i)
            };
            index.paths.insert(entry.path.clone(), thing);
            if !notion {
                let place = match thing {
                    Thing::Doc(doc) => split_ending(&index.docs[doc].place).0,
                    _ => entry.path.as_str(),
                };
                let place = place.to_lowercase();
                index.names.entry(last_part(&place).to_string()).or_default().push((place, thing));
            }
            if let (Thing::Doc(_), Some(id)) = (thing, id) {
                index.ids.insert(id, thing);
            }
        }
        let owners: Vec<(String, Thing)> = (index.docs.iter().enumerate())
            .map(|(i, doc)| (split_ending(&doc.place).0.to_string(), Thing::Doc(i)))
            .chain(index.tables.iter().enumerate().map(|(i, t)| (t.stem.clone(), Thing::Csv(i))))
            .collect();
        for (stem, thing) in &owners {
            index.folders.entry(stem.clone()).or_insert(*thing);
        }
        // Folders without the id. An exact name counts more, so these come second.
        for (stem, thing) in owners {
            let bare = join(folder(&stem), split_id(last_part(&stem)).0);
            match index.folders.get(&bare) {
                // This one's own folder, for a name without an id.
                Some(known) if *known == thing => {}
                Some(known) if bare != stem => {
                    let known = *known;
                    index.shared.entry(bare).or_insert_with(|| vec![known]).push(thing);
                }
                Some(_) => {}
                None => {
                    index.folders.insert(bare, thing);
                }
            }
        }
        index.add_groups(new_uid);
        index
    }

    /// Pages for the folders that no page belongs to, except those that hold everything.
    fn add_groups(&mut self, new_uid: &mut dyn FnMut() -> String) {
        let places: Vec<String> = (self.docs.iter().map(|doc| doc.place.clone()))
            .chain(self.tables.iter().map(|table| table.stem.clone()))
            .collect();
        let mut common = places.first().map_or("", |place| folder(place));
        while !common.is_empty() && !places.iter().all(|p| is_inside(p, common)) {
            common = folder(common);
        }
        for place in &places {
            let mut at = folder(place);
            while !at.is_empty() && at != common && !self.folders.contains_key(at) {
                let name = last_part(at);
                let title = if self.kind == Kind::Notion { split_id(name).0 } else { name };
                self.folders.insert(at.to_string(), Thing::Group(self.groups.len()));
                self.groups.push(Group { uid: new_uid(), title: title.into(), path: at.into() });
                at = folder(at);
            }
        }
    }

    /// What `[[name]]` leads to: the name of a page or file, perhaps with folders before it.
    fn find_name(&self, from: &str, link: &str) -> Option<Thing> {
        let link = join("", link.split(['#', '^']).next()?.trim()).to_lowercase();
        let link = link.strip_suffix(".md").unwrap_or(&link);
        let known = self.names.get(last_part(link))?;
        let near = folder(from).to_lowercase();
        known
            .iter()
            .filter(|(path, _)| path == link || path.strip_suffix(link).is_some_and(|p| p.ends_with('/')))
            .min_by_key(|(path, _)| (path != link, folder(path) != near, path.len()))
            .map(|(_, thing)| *thing)
    }

    /// The page or file a thing is shown as.
    fn shown(&self, thing: Thing) -> Target {
        match thing {
            Thing::File(entry) => Target::File(entry),
            Thing::Csv(table) => Target::Csv(table),
            thing => self.uid(thing).map_or(Target::Unknown, |uid| Target::Page(uid.to_string())),
        }
    }

    /// The page or database whose folder a file is in.
    fn above(&self, path: &str) -> Option<Thing> {
        if let Some(thing) = self.owned.get(path) {
            return Some(*thing);
        }
        let mut at = folder(path);
        while !at.is_empty() {
            if let Some(thing) = self.folders.get(at) {
                return Some(*thing);
            }
            at = folder(at);
        }
        None
    }

    /// Whether a page and a database have the same name in the same place.
    fn side_by_side(&self, doc: usize, table: usize) -> bool {
        let both = [Thing::Doc(doc), Thing::Csv(table)];
        self.shared.values().any(|owners| both.iter().all(|one| owners.contains(one)))
    }

    /// The name of the page that shows a thing.
    fn uid(&self, thing: Thing) -> Option<&str> {
        match thing {
            Thing::Doc(i) if self.docs[i].merged => {
                self.above(&self.docs[i].place).and_then(|above| self.uid(above))
            }
            Thing::Doc(i) => Some(&self.docs[i].uid),
            Thing::Csv(i) => {
                let table = &self.tables[i];
                Some(table.host.or(table.twin).map_or(&table.uid, |doc| &self.docs[doc].uid))
            }
            Thing::Group(i) => Some(&self.groups[i].uid),
            Thing::File(_) => None,
        }
    }

    fn find(&self, from: &str, path: &str) -> Option<Thing> {
        let id = || split_id(last_part(split_ending(path).0)).1;
        self.paths
            .get(&join(folder(from), path))
            .or_else(|| self.paths.get(&join("", path)))
            .or_else(|| self.ids.get(&id()?))
            .copied()
            .or_else(|| {
                let short = !self.names.is_empty() && !path.contains("..");
                short.then(|| self.find_name(from, path)).flatten()
            })
    }

    /// Where a link in the page at `from` goes.
    fn target(&self, from: &str, address: &str) -> Target {
        let address = address.trim();
        let low = address.to_ascii_lowercase();
        if address.starts_with('#') {
            return Target::Place;
        }
        if low.starts_with("http://") || low.starts_with("https://") {
            let rest = low.split_once("://").map_or("", |(_, rest)| rest);
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let ours = ["notion.so", "notion.site", "notion.com"]
                .iter()
                .any(|name| host.strip_suffix(name).is_some_and(|h| h.is_empty() || h.ends_with('.')));
            if ours {
                let path = rest.split(['?', '#']).next().unwrap_or_default();
                let thing = id_at_end(last_part(path)).and_then(|id| self.ids.get(&id));
                if let Some(uid) = thing.and_then(|thing| self.uid(*thing)) {
                    return Target::Page(uid.to_string());
                }
            }
            return crate::address(address).map_or(Target::Unknown, Target::Web);
        }
        if low.starts_with("mailto:") {
            return crate::address(address).map_or(Target::Unknown, Target::Web);
        }
        let path = address.split(['#', '?']).next().unwrap_or_default();
        if path.is_empty() {
            return Target::Unknown;
        }
        match self.find(from, &percent(path)).or_else(|| self.find(from, path)) {
            Some(thing) => self.shown(thing),
            None => Target::Unknown,
        }
    }
}

// ---- reading ----

impl Export {
    /// Only looks at the list of files.
    pub fn open(file: Box<dyn Source>) -> Result<Export, String> {
        let archive = Archive::open(file)?;
        let export = archive.entries().iter().any(|entry| {
            matches!(split_ending(&entry.path).1.as_str(), "html" | "htm" | "md" | "csv")
        });
        if !export {
            return Err("There are no Notion pages in this .zip".into());
        }
        Ok(Export { kind: Kind::Notion, archive, offset: 0 })
    }

    /// A folder, a .zip or one page.
    pub fn open_path(kind: Kind, path: &Path) -> Result<Export, String> {
        let low = path.to_string_lossy().to_lowercase();
        let zips = [".zip", ".bear2bk", ".textpack"];
        let mut archive = if !path.is_a_folder() && zips.iter().any(|ending| low.ends_with(ending)) {
            let file = crate::os::fs::File::open(path);
            let file = file.map_err(|error| format!("The file cannot be opened: {error}"))?;
            Archive::open(Box::new(std::io::BufReader::new(file)))?
        } else {
            Archive::on_disk(path)?
        };
        match kind {
            Kind::Word => archive.look_into(".docx"),
            Kind::Bear => archive.look_into(".textpack"),
            _ => {}
        }
        if !archive.entries().iter().any(|entry| kind.is_page(&entry.path)) {
            let what = match kind {
                Kind::Word => "There are no Word files (.docx) in it".to_string(),
                kind => format!("There are no {} pages in it", kind.name()),
            };
            return Err(what);
        }
        Ok(Export { kind, archive, offset: 0 })
    }

    /// The bytes of a file, by `FileUse::entry`. Reading fails if they are damaged.
    pub fn file(&mut self, entry: usize) -> std::io::Result<impl Read + '_> {
        self.archive.read(entry)
    }

    /// Reads every page. `new_uid` makes the names of the new pages and blocks. `step` hears how
    /// many of how many files are done and answers false to stop.
    pub fn plan(
        &mut self,
        new_uid: &mut dyn FnMut() -> String,
        step: &mut dyn FnMut(usize, usize) -> bool,
    ) -> Result<Plan, String> {
        let mut index = Index::new(self.kind, &self.archive, new_uid);
        let mut notes = Notes::default();
        for refused in self.archive.refused() {
            notes.add("Files that could not be read", refused);
        }
        let all = index.docs.len() * 2 + index.tables.len();
        let mut done = 0;
        let mut next = || {
            done += 1;
            if step(done, all) { Ok(()) } else { Err(CANCELLED.to_string()) }
        };

        for i in 0..index.tables.len() {
            next()?;
            self.read_table(&mut index, i, &mut notes);
        }
        self.share_out(&mut index);
        let mut first = None;
        let mut collections = HashMap::new();
        for i in 0..index.docs.len() {
            next()?;
            self.look_at(&mut index, i, &mut first, &mut collections, &mut notes);
        }
        sort_rows(&mut index, &collections);

        let root = new_uid();
        let report = new_uid();
        let mut made = Made { files: Vec::new(), notes, first, offset: self.offset, databases: 0, cover: None, gallery: None, found: Vec::new() };
        let mut pages = vec![
            Page {
                uid: root.clone(),
                parent: None,
                title: format!("Imported from {}", self.kind.name()),
                icon: Some("archive".into()),
                blocks: Vec::new(),
                fields: Map::new(),
            },
            Page {
                uid: report.clone(),
                parent: Some(root.clone()),
                title: REPORT.into(),
                icon: Some("list-todo".into()),
                blocks: Vec::new(),
                fields: Map::new(),
            },
        ];
        let parent = |index: &Index, path: &str| {
            index.above(path).and_then(|above| index.uid(above)).unwrap_or(&root).to_string()
        };
        for i in 0..index.docs.len() {
            next()?;
            if index.docs[i].merged {
                continue;
            }
            let doc = &index.docs[i];
            made.notes.page = Some(doc.uid.clone());
            let blocks = self.make_page(&index, i, &mut made, new_uid);
            // The properties of a row are in its database.
            let mut fields = if doc.is_row || doc.props.is_empty() {
                doc.fields.clone()
            } else {
                front::from_props(&doc.props, made.first)
            };
            if let Some(cover) = made.cover.take() {
                fields.insert("cover".into(), json!({ "use": cover }));
            }
            if let Some(name) = made.gallery.take() {
                fields.insert("cover".into(), json!({ "gallery": name }));
            }
            pages.push(Page {
                uid: doc.uid.clone(),
                parent: Some(parent(&index, &doc.place)),
                title: doc.title.clone(),
                icon: page_icon(&doc.icon).or_else(|| {
                    let entry = own_icon(&index, doc)?;
                    let name = percent(last_part(&doc.icon));
                    made.files.push(FileUse { entry, name, size: 0, picture: true });
                    Some(format!("{USE}{}", made.files.len() - 1))
                }),
                blocks,
                fields,
            });
        }
        for (i, table) in index.tables.iter().enumerate() {
            if table.host.is_some() || table.twin.is_some() {
                continue;
            }
            made.notes.page = Some(table.uid.clone());
            let mut maker = Maker::new(&index, &table.stem, &mut made);
            maker.csv(i, 0);
            let blocks = maker.finish(new_uid);
            pages.push(Page {
                uid: table.uid.clone(),
                parent: Some(parent(&index, &table.stem)),
                title: if table.name.is_empty() { "Untitled".into() } else { table.name.clone() },
                icon: Some("database".into()),
                blocks,
                fields: Map::new(),
            });
        }
        for group in &index.groups {
            pages.push(Page {
                uid: group.uid.clone(),
                parent: Some(parent(&index, &group.path)),
                title: group.title.clone(),
                icon: Some("folder".into()),
                blocks: Vec::new(),
                fields: Map::new(),
            });
        }
        let mut pages = parents_first(pages);

        made.notes.page = None;
        for group in &index.groups {
            let mut maker = Maker::new(&index, "", &mut made);
            for page in pages.iter().filter(|page| page.parent.as_deref() == Some(&group.uid)) {
                maker.put_page(0, &page.uid);
            }
            let blocks = maker.finish(new_uid);
            if let Some(page) = pages.iter_mut().find(|page| page.uid == group.uid) {
                page.blocks = blocks;
            }
        }
        let mut maker = Maker::new(&index, "", &mut made);
        maker.put_text("p", 0, "Everything from the export is in the pages nested in this one.");
        maker.put_page(0, &report);
        for page in pages.iter().filter(|p| p.parent.as_deref() == Some(&root) && p.uid != report) {
            maker.put_page(0, &page.uid);
        }
        pages[0].blocks = maker.finish(new_uid);

        // Files that were not reached by any link still come along.
        let used: HashSet<usize> = made.files.iter().map(|file| file.entry).collect();
        let mut left: Vec<usize> = index
            .paths
            .values()
            .filter_map(|thing| match thing {
                Thing::File(entry) if !used.contains(entry) && !index.parts.contains(entry) => Some(*entry),
                _ => None,
            })
            .collect();
        left.sort_unstable();
        let mut maker = Maker::new(&index, "", &mut made);
        if !left.is_empty() {
            maker.put_text("h2", 0, "Files that no page points to");
            for entry in left {
                let entry = (entry, &self.archive.entries()[entry]);
                maker.put_file(0, entry.0, &percent(last_part(&entry.1.path)));
            }
        }
        pages[1].blocks = maker.finish(new_uid);

        for (name, bytes) in std::mem::take(&mut made.found) {
            self.archive.add_bytes(&name, bytes);
        }
        for file in &mut made.files {
            file.size = self.archive.entries()[file.entry].size;
        }
        let counts = Counts {
            pages: pages.len() - 2 - index.groups.len(),
            databases: made.databases,
            plain_rows: index.docs.iter().filter(|doc| doc.merged).count(),
            files: made.files.len(),
            file_bytes: made.files.iter().map(|file| file.size).sum(),
            changed: made.notes.list.iter().map(|note| note.count).sum(),
        };
        Ok(Plan { pages, files: made.files, counts, notes: made.notes.list, kind: self.kind })
    }

    fn read_table(&mut self, index: &mut Index, i: usize, notes: &mut Notes) {
        // The one with all columns comes first; the other one counts if that is damaged.
        let [shown, whole] = index.tables[i].entries;
        for entry in [whole, shown].into_iter().flatten() {
            match self.archive.text(entry, MAX_TEXT) {
                Ok(text) => {
                    index.tables[i].rows = grid::read_csv(&text);
                    let cells = index.tables[i].rows.iter().flatten();
                    index.tables[i].tall =
                        cells.filter(|cell| cell.trim().contains('\n')).map(|cell| plain(cell)).collect();
                    if !index.tables[i].rows.is_empty() {
                        return;
                    }
                }
                Err(error) => {
                    let path = &self.archive.entries()[entry].path;
                    notes.add("Files that could not be read", &format!("{path}: {error}"));
                }
            }
        }
    }

    /// Finds the rows among the pages in a folder that a page and databases share.
    fn share_out(&mut self, index: &mut Index) {
        let shared: Vec<(String, Vec<usize>)> = index
            .shared
            .iter()
            .map(|(place, owners)| {
                let tables = owners.iter().filter_map(|thing| match thing {
                    Thing::Csv(table) => Some(*table),
                    _ => None,
                });
                (place.clone(), tables.collect())
            })
            .collect();
        for (place, tables) in shared.into_iter().filter(|(_, tables)| !tables.is_empty()) {
            let mut inside = Vec::new();
            for doc in index.docs.iter().filter(|doc| !doc.html && folder(&doc.path) == place) {
                if let Ok(text) = self.archive.text(doc.entry, MAX_TEXT) {
                    inside.push((doc.path.clone(), text));
                }
            }
            for table in tables {
                let rows = &index.tables[table].rows;
                let columns = rows.first().cloned().unwrap_or_default();
                let tall = &index.tables[table].tall;
                let looks: Vec<markdown::Looked> =
                    inside.iter().map(|(_, text)| markdown::look(text, &columns, tall)).collect();
                let names: HashSet<String> = looks.iter().map(|page| plain(&page.title)).collect();
                let column = title_column(rows, &names);
                let titles: HashSet<String> = rows
                    .iter()
                    .skip(1)
                    .filter_map(|row| row.get(column))
                    .flat_map(|cell| [plain(cell), plain(first_line(cell))])
                    .collect();
                let mut looks = looks.into_iter();
                inside.retain(|(path, _)| {
                    let Some(page) = looks.next() else { return true };
                    let row = !page.props.is_empty() || titles.contains(&plain(&page.title));
                    if row {
                        index.owned.insert(path.clone(), Thing::Csv(table));
                    }
                    !row
                });
            }
        }
    }

    /// The first look at a page: its title, icon, properties and which rows it shows.
    fn look_at(
        &mut self,
        index: &mut Index,
        i: usize,
        first: &mut DayFirst,
        collections: &mut HashMap<String, usize>,
        notes: &mut Notes,
    ) {
        // An error is told when the page is made.
        let Ok(text) = self.archive.text(index.docs[i].entry, MAX_TEXT) else { return };
        let path = index.docs[i].path.clone();
        if self.kind == Kind::Word {
            return;
        } else if self.kind != Kind::Notion {
            return self.look_at_file(&mut index.docs[i], &text);
        }
        if !index.docs[i].html {
            let table = match index.above(&path) {
                Some(Thing::Csv(table)) => Some(&index.tables[table]),
                _ => None,
            };
            let columns = table.and_then(|table| table.rows.first()).map_or(&[][..], Vec::as_slice);
            let none = HashSet::new();
            let page = markdown::look(&text, columns, table.map_or(&none, |table| &table.tall));
            for link in &page.links {
                if let Target::Csv(table) = index.target(&path, link)
                    && index.tables[table].host.is_none()
                    && (index.above(&index.tables[table].stem) == Some(Thing::Doc(i))
                        || index.side_by_side(i, table))
                {
                    index.tables[table].host = Some(i);
                }
            }
            let doc = &mut index.docs[i];
            if !page.title.is_empty() {
                doc.title = page.title;
            }
            doc.props = page.props;
            doc.empty = page.empty;
            doc.start = page.start;
        } else {
            let tree = html::parse(&text);
            let mut tables = Vec::new();
            tree.find_all(&|e| e.tag == "table" && e.has("collection-content"), &mut tables);
            let full_table = !tables.is_empty();
            for link in page::previews(&tree) {
                if let Target::Csv(table) = index.target(&path, &link)
                    && index.tables[table].host.is_none()
                {
                    index.tables[table].host = Some(i);
                }
            }
            let mut links = Vec::new();
            let mut cells = Vec::new();
            for table in tables {
                table.find_all(&|e| e.has("cell-title"), &mut cells);
            }
            for cell in cells {
                let link = cell.tag("a").and_then(|a| a.attr("href")).unwrap_or_default();
                if let Some(row) = page::doc_of(index, &path, link) {
                    links.push(row);
                }
            }
            let mut boxes = Vec::new();
            tree.find_all(&|e| e.tag == "div" && e.has("collection-content"), &mut boxes);
            for id in boxes.iter().filter_map(|e| id_at_end(e.attr("id")?)) {
                collections.insert(id, i);
            }
            let look = page::look(&tree);
            let doc = &mut index.docs[i];
            if !look.title.is_empty() {
                doc.title = look.title;
            }
            doc.icon = look.icon;
            doc.props = look.props;
            doc.empty = look.empty;
            doc.links = links;
            doc.full_table = full_table;
        }
        let mut props = std::mem::take(&mut index.docs[i].props);
        for prop in &mut props {
            page::find_docs(&mut prop.cell, index, &path);
        }
        let doc = &mut index.docs[i];
        doc.props = props;
        doc.title = doc.title.split_whitespace().collect::<Vec<_>>().join(" ");
        if doc.title.is_empty() {
            doc.title = "Untitled".into();
        }
        if first.is_none() {
            *first = doc.props.iter().find_map(|prop| grid::day_first(&prop.cell.text));
        }
        let doc = &index.docs[i];
        if !doc.icon.is_empty() && page_icon(&doc.icon).is_none() && own_icon(index, doc).is_none() {
            notes.page = Some(doc.uid.clone());
            notes.add("Page icons this app does not have", &doc.icon);
            notes.page = None;
        }
    }

    /// The title, tags and properties of a page that is not from Notion.
    fn look_at_file(&self, doc: &mut Doc, text: &str) {
        let title = if doc.html {
            let tree = html::parse_loose(text);
            let title = tree.tag("title").or_else(|| tree.tag("h1"));
            title.map(|title| title.text()).unwrap_or_default()
        } else {
            let (front, body) = front::split(text);
            let title = front::fields(&front, &mut doc.fields);
            if matches!(self.kind, Kind::Obsidian | Kind::Bear) {
                front::hashtags(body, &mut doc.fields);
            }
            match title {
                Some(title) => title,
                // The name of the file is the title there.
                None if self.kind == Kind::Obsidian => String::new(),
                None => markdown::title(body),
            }
        };
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() {
            doc.title = title.chars().take(300).collect();
        }
    }

    fn make_page(
        &mut self,
        index: &Index,
        i: usize,
        made: &mut Made,
        new_uid: &mut dyn FnMut() -> String,
    ) -> Vec<Value> {
        let doc = &index.docs[i];
        let text = match self.archive.text(doc.entry, MAX_TEXT) {
            Ok(text) => text,
            Err(error) => {
                let problem = format!("{}: {error}", doc.path);
                made.notes.add("Files that could not be read", &problem);
                let mut maker = Maker::new(index, &doc.path, made);
                maker.put_text("p", 0, &format!("This page could not be read: {error}"));
                return maker.finish(new_uid);
            }
        };
        let mut maker = Maker::new(index, &doc.path, made);
        if self.kind != Kind::Notion {
            match self.kind {
                Kind::Word => {
                    let base = folder(&doc.path);
                    let mut part = |name: &str| {
                        let entry = match index.paths.get(&format!("{base}/{name}")) {
                            Some(Thing::File(entry)) => *entry,
                            _ => return html::Element::default(),
                        };
                        html::parse_xml(&self.archive.text(entry, MAX_TEXT).unwrap_or_default())
                    };
                    let word = word::Word::new(
                        &part("styles.xml"),
                        &part("numbering.xml"),
                        &part("_rels/document.xml.rels"),
                        part("footnotes.xml"),
                    );
                    maker.word(&word, &html::parse_xml(&text));
                }
                _ if doc.html => maker.html_page(&html::parse_loose(&text)),
                _ => maker.markdown(front::split(&text).1),
            }
            maker.drop_title(&doc.title);
            return maker.finish(new_uid);
        }
        if doc.html {
            maker.html_page(&html::parse(&text));
        } else {
            maker.markdown(text.get(doc.start..).unwrap_or_default());
            // Shown on this page because of a link that turned out to be inside other text.
            maker.hosted(i);
        }
        maker.finish(new_uid)
    }
}

/// What is collected while pages are made.
#[derive(Default)]
struct Made {
    files: Vec<FileUse>,
    notes: Notes,
    first: DayFirst,
    offset: i64,
    databases: usize,
    /// The picture at the top of the page that is being made, by its place in `files`.
    cover: Option<usize>,
    /// Or one that this app draws.
    gallery: Option<&'static str>,
    /// Files that were inside the text of a page, with their names. As entries they come after
    /// all files of the export.
    found: Vec<(String, Vec<u8>)>,
}

/// The same for pages that only show the first rows: the CSV tells which pages are its rows.
fn own_rows(index: &mut Index, owners: &[Thing], mut inside: Vec<usize>) {
    if owners.iter().any(|thing| matches!(thing, Thing::Doc(i) if index.docs[*i].full_table)) {
        return;
    }
    let tables = owners.iter().filter_map(|thing| match thing {
        Thing::Csv(table) => Some(*table),
        _ => None,
    });
    for table in tables {
        let rows = &index.tables[table].rows;
        let names = inside.iter().map(|i| plain(&index.docs[*i].title)).collect();
        let column = title_column(rows, &names);
        let titles: HashSet<String> = (rows.iter().skip(1))
            .filter_map(|row| row.get(column))
            .flat_map(|cell| [plain(cell), plain(first_line(cell))])
            .collect();
        let columns: HashSet<String> =
            rows.first().into_iter().flatten().map(|name| name.trim().to_string()).collect();
        let (mine, others): (Vec<usize>, Vec<usize>) = inside.into_iter().partition(|i| {
            let doc = &index.docs[*i];
            let known = doc.props.iter().all(|prop| columns.contains(&prop.name));
            known && (!doc.props.is_empty() || titles.contains(&plain(&doc.title)))
        });
        for i in mine {
            index.owned.insert(index.docs[i].path.clone(), Thing::Csv(table));
        }
        inside = others;
    }
}

/// Finds out which pages are rows of a database, and which of those are nothing but a row.
fn sort_rows(index: &mut Index, collections: &HashMap<String, usize>) {
    // Two pages of one name share a folder: the pages that a table links to are its rows, and so
    // are those beside them that have properties too.
    for (place, owners) in index.shared.clone() {
        let inside: Vec<usize> =
            (0..index.docs.len()).filter(|i| index.docs[*i].html && folder(&index.docs[*i].path) == place).collect();
        let owner = owners.iter().copied().find(|thing| match thing {
            Thing::Doc(i) => index.docs[*i].links.iter().any(|row| inside.contains(row)),
            _ => false,
        });
        let Some(Thing::Doc(owner)) = owner else {
            own_rows(index, &owners, inside);
            continue;
        };
        for i in inside.into_iter().filter(|i| *i != owner) {
            if index.docs[owner].links.contains(&i) || !index.docs[i].props.is_empty() {
                index.owned.insert(index.docs[i].path.clone(), Thing::Doc(owner));
            }
        }
    }
    let above: Vec<Option<Thing>> = index.docs.iter().map(|doc| index.above(&doc.path)).collect();
    for i in 0..index.docs.len() {
        for row in index.docs[i].links.clone() {
            // A linked view of a database elsewhere does not own its rows.
            if row != i && above[row] == Some(Thing::Doc(i)) {
                index.docs[row].is_row = true;
                let place = folder(&index.docs[row].path).to_string();
                index.docs[i].folders.insert(place);
            }
        }
    }
    let mut parents = HashSet::new();
    for i in 0..index.docs.len() {
        match above[i] {
            Some(Thing::Doc(owner)) => {
                let doc = &index.docs[i];
                // Rows that the exported view does not show.
                if !doc.props.is_empty() && index.docs[owner].folders.contains(folder(&doc.path)) {
                    index.docs[i].is_row = true;
                }
                parents.insert(owner);
            }
            Some(Thing::Csv(_)) => index.docs[i].is_row = true,
            _ => {}
        }
    }
    for table in 0..index.tables.len() {
        let stem = &index.tables[table].stem;
        let id = split_id(last_part(stem)).1;
        let same = |doc: &Doc| {
            doc.full_table && (split_ending(&doc.path).0 == stem.as_str() || doc.folders.contains(stem))
        };
        let twin = index
            .docs
            .iter()
            .position(same)
            .or_else(|| id.and_then(|id| collections.get(&id).copied()).filter(|i| index.docs[*i].full_table));
        if let Some(Thing::Doc(owner)) = index.above(stem) {
            parents.insert(owner);
        }
        index.tables[table].twin = twin;
    }
    // A relation leads to pages, so those stay pages.
    let wanted: HashSet<usize> = index
        .docs
        .iter()
        .flat_map(|doc| doc.props.iter().flat_map(|prop| prop.cell.docs.iter().copied()))
        .collect();
    for i in 0..index.docs.len() {
        let doc = &index.docs[i];
        let only_row = doc.is_row && doc.empty && doc.icon.is_empty()
            && !parents.contains(&i)
            && !wanted.contains(&i);
        index.docs[i].merged = only_row;
    }
}

/// Parents before what is nested in them, otherwise in the order they had.
fn parents_first(pages: Vec<Page>) -> Vec<Page> {
    let mut nested: HashMap<Option<String>, Vec<Page>> = HashMap::new();
    for page in pages {
        nested.entry(page.parent.clone()).or_default().push(page);
    }
    let mut out = Vec::new();
    let mut open: Vec<Page> = nested.remove(&None).unwrap_or_default();
    while let Some(page) = open.pop() {
        let mut inside = nested.remove(&Some(page.uid.clone())).unwrap_or_default();
        inside.reverse();
        open.append(&mut inside);
        out.push(page);
    }
    out
}

/// Only the letters and digits, small: Notion writes one name in several ways. A name without any
/// stays as it is, but for its spaces.
fn plain(text: &str) -> String {
    let letters: String =
        text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if letters.is_empty() { text.split_whitespace().collect() } else { letters }
}

fn first_line(cell: &str) -> &str {
    cell.trim().lines().next().unwrap_or_default()
}

/// The column of a CSV database that has the names of its rows. `names`: of the pages, by `plain`.
fn title_column(rows: &[Vec<String>], names: &HashSet<String>) -> usize {
    let width = rows.first().map_or(0, Vec::len);
    let fits = |at: usize| {
        let cells = rows.iter().skip(1).take(200).filter_map(|row| row.get(at));
        cells
            .filter(|cell| !cell.trim().is_empty())
            .filter(|cell| names.contains(&plain(cell)) || names.contains(&plain(first_line(cell))))
            .count()
    };
    // The first of several that fit as well.
    (0..width).max_by_key(|at| (fits(*at), width - at)).unwrap_or(0)
}

/// What stands before the place of a file in `Plan::files`, until it was copied.
const USE: &str = "use:";
/// What stands before the name of a kept picture that is the icon of a page.
pub const PICTURE_ICON: &str = "picture:";

/// The user's own picture that is the icon of a page.
fn own_icon(index: &Index, doc: &Doc) -> Option<usize> {
    let ending = split_ending(doc.icon.split('?').next()?).1;
    if !PICTURES.contains(&ending.as_str()) {
        return None;
    }
    match index.target(&doc.path, &doc.icon) {
        Target::File(entry) => Some(entry),
        _ => None,
    }
}

/// The icon of a page as library.json has it: an emoji as it is, or the name of a Lucide icon
/// with a colour. Notion's own icons are pictures on the web, whose names tell both.
fn page_icon(icon: &str) -> Option<String> {
    if let Some((_, name)) = icon.split_once("/icons/") {
        let name = name.split(['.', '?']).next()?;
        let (name, tint) = name.rsplit_once('_').unwrap_or((name, ""));
        // Whole names, for what is only a part of other words.
        let whole = [
            ("clipping", "sticky-note"), ("camera-roll", "image"), ("city", "building-complex"), ("car", "car"),
            ("tshirt", "shirt"), ("lipstick", "brush"), ("food-and-drink", "utensils"), ("burger", "hamburger"),
            ("map-pin-alternate", "map-pin"), ("map-pin", "map-pin"), ("computer-chip", "cpu"), ("package", "package"),
            ("octagon", "octagon"), ("gem", "gem"), ("shopping-basket", "shopping-cart"), ("bicycle", "bike"),
            ("telescope", "telescope"), ("shop", "store"), ("compose", "pencil"), ("command-line", "terminal"),
            ("meeting", "users"), ("cafe", "coffee"), ("daisy", "flower"), ("stars", "sparkles"), ("spider", "bug"),
            ("drafts", "files"), ("note-sixteenth", "music"), ("soccer", "goal"), ("avocado", "salad"),
        ];
        let known = [
            ("circle-", "circle"), ("triangle", "triangle"), ("hexagon", "hexagon"),
            ("document", "file-text"), ("page", "file-text"), ("notebook", "notebook-pen"), ("book", "book-open"),
            ("light-bulb", "lightbulb"), ("star", "star"), ("heart", "heart"), ("checkmark", "check"),
            ("list", "list-todo"), ("checklist", "list-todo"), ("calendar", "calendar"), ("clock", "clock"),
            ("folder", "folder"), ("archive", "archive"), ("inbox", "inbox"), ("flag", "flag"),
            ("target", "target"), ("code", "code"), ("bug", "bug"), ("wrench", "wrench"), ("rocket", "rocket"),
            ("globe", "globe"), ("map", "map"), ("home", "house"), ("people", "users"), ("user", "user"),
            ("mail", "mail"), ("phone", "phone"), ("briefcase", "briefcase"), ("cart", "shopping-cart"),
            ("wallet", "wallet"), ("chart", "chart-line"), ("music", "music"), ("camera", "camera"),
            ("image", "image"), ("palette", "palette"), ("coffee", "coffee"), ("leaf", "leaf"),
            ("sun", "sun"), ("moon", "moon"), ("database", "database"),
        ];
        let whole = whole.iter().find(|(word, _)| name == *word);
        let (_, own) = whole.or_else(|| known.iter().find(|(word, _)| name.contains(word)))?;
        let colors = ["gray", "red", "orange", "yellow", "green", "blue", "purple", "pink", "brown"];
        let color = colors.iter().find(|color| tint.ends_with(**color));
        return Some(color.map_or(own.to_string(), |color| format!("{own}#{color}")));
    }
    let emoji = !icon.is_empty()
        && icon.chars().count() <= 16
        && icon.chars().any(|c| !c.is_ascii())
        && !icon.chars().any(|c| c.is_alphabetic() || c.is_whitespace());
    emoji.then(|| icon.to_string())
}

/// The cover of ours that is closest to one of Notion's own, by its web address.
fn gallery(address: &str) -> Option<&'static str> {
    let name = address.split_once("/page-cover/")?.1.to_ascii_lowercase();
    let colors = ["gray", "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "brown"];
    let color = colors.iter().find(|color| name.contains(**color)).copied();
    color.or(name.contains("beige").then_some("brown")).or(name.contains("gradient").then_some("dawn"))
}

impl Plan {
    /// Whether this file is the icon of a page.
    pub fn is_icon(&self, file: usize) -> bool {
        let icon = format!("{USE}{file}");
        self.pages.iter().any(|page| page.icon.as_deref() == Some(&icon))
    }

    /// Gives the pages their own pictures as icons, once those were copied.
    pub fn settle_icons(&mut self, stored: &HashMap<usize, Stored>) {
        for page in &mut self.pages {
            let Some(at) = page.icon.as_deref().and_then(|icon| icon.strip_prefix(USE)) else { continue };
            let kept = at.parse().ok().and_then(|at: usize| stored.get(&at));
            let kept = kept.filter(|kept| kept.picture.is_some());
            page.icon = kept.map(|kept| format!("{PICTURE_ICON}{}", kept.file));
        }
    }

    /// The page file. `stored` has the files that were copied, by their place in `files`, and
    /// `failed` those that were not, with the reason.
    pub fn page_json(
        &self,
        at: usize,
        stored: &HashMap<usize, Stored>,
        failed: &[(usize, String)],
        new_uid: &mut dyn FnMut() -> String,
    ) -> String {
        let page = &self.pages[at];
        let mut blocks = Vec::new();
        if at == 1 {
            blocks = self.report(stored.len(), failed, new_uid);
        }
        for block in &page.blocks {
            match block["data"]["use"].as_u64() {
                Some(number) => blocks.push(self.with_file(block, number as usize, stored)),
                None if block["type"] == "database" => {
                    let mut block = block.clone();
                    self.fill_cells(&mut block["data"]["rows"], stored);
                    blocks.push(block);
                }
                None => blocks.push(block.clone()),
            }
        }
        let mut out = Value::Object(page.fields.clone());
        if let Some(at) = page.fields.get("cover").and_then(|cover| cover["use"].as_u64()) {
            let at = at as usize;
            out["cover"] = match stored.get(&at) {
                Some(stored) if stored.picture.is_some() => {
                    json!({ "file": stored.file, "name": self.files[at].name })
                }
                // Not a picture this app can show, so it is a file above the text.
                _ => {
                    blocks.insert(0, self.with_file(&json!({ "id": new_uid() }), at, stored));
                    Value::Null
                }
            };
            if out["cover"].is_null() && let Some(fields) = out.as_object_mut() {
                fields.remove("cover");
            }
        }
        out["title"] = json!(page.title);
        out["blocks"] = json!(blocks);
        out.to_string()
    }

    /// Puts the names of copied pictures into the cells of a database.
    fn fill_cells(&self, rows: &mut Value, stored: &HashMap<usize, Stored>) {
        let cells = rows.as_array_mut().into_iter().flatten();
        let cells = cells.filter_map(|row| row["cells"].as_object_mut()).flat_map(|c| c.values_mut());
        for cell in cells {
            let Some(items) = cell.as_array_mut() else { continue };
            for item in items.iter_mut() {
                let Some(at) = item["use"].as_u64().map(|at| at as usize) else { continue };
                let name = self.files.get(at).map_or("", |file| file.name.as_str());
                let file = stored.get(&at).map_or("", |stored| stored.file.as_str());
                *item = json!({ "file": file, "name": name });
            }
            items.retain(|item| item["file"] != "" || item["name"].is_null());
        }
    }

    fn with_file(&self, block: &Value, at: usize, stored: &HashMap<usize, Stored>) -> Value {
        let mut block = block.clone();
        let name = self.files.get(at).map_or("", |file| file.name.as_str());
        match stored.get(&at) {
            Some(Stored { file, picture: Some((w, h)), .. }) => {
                block["type"] = json!("image");
                let caption = block["data"]["caption"].take();
                block["data"] = json!({ "file": file, "name": name, "w": w, "h": h });
                if caption.as_str().is_some_and(|caption| !caption.is_empty()) {
                    block["data"]["caption"] = caption;
                }
            }
            Some(Stored { file, size, .. }) => {
                block["type"] = json!("file");
                block["data"] = json!({ "file": file, "name": name, "size": size });
            }
            None => {
                let caption = block["data"]["caption"].as_str().unwrap_or_default().to_string();
                block["type"] = json!("p");
                block["data"] = Value::Null;
                let text = format!("{name} (this file could not be copied) {caption}");
                block["text"] = json!([{ "t": text.trim_end() }]);
            }
        }
        block
    }

    fn report(
        &self,
        copied: usize,
        failed: &[(usize, String)],
        new_uid: &mut dyn FnMut() -> String,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        let mut add = |kind: &str, spans: Value| {
            out.push(json!({ "id": new_uid(), "type": kind, "text": spans }));
        };
        let plain = |text: String| json!([{ "t": text }]);
        let counts = &self.counts;
        add("bullet", plain(format!("Pages: {}", counts.pages)));
        add("bullet", plain(format!("Databases: {}", counts.databases)));
        if counts.plain_rows > 0 {
            let text = format!(
                "Rows without any text of their own: {}. They are in their database and got no page.",
                counts.plain_rows
            );
            add("bullet", plain(text));
        }
        add("bullet", plain(format!("Files: {copied} of {}", self.files.len())));
        if !failed.is_empty() {
            add("h2", plain("Files that could not be copied".into()));
            for (at, reason) in failed {
                let name = self.files.get(*at).map_or("", |file| file.name.as_str());
                add("bullet", plain(format!("{name}: {reason}")));
            }
        }
        if self.notes.is_empty() {
            add("p", plain("Everything else came over as it was.".into()));
            return out;
        }
        add("h2", plain(format!("Different from {}", self.kind.name())));
        for note in &self.notes {
            add("h3", plain(format!("{} ({})", note.what, note.count)));
            for (uid, detail) in &note.places {
                let page = uid.as_ref().and_then(|uid| self.pages.iter().find(|p| p.uid == *uid));
                match page {
                    Some(page) => {
                        let rest = if detail.is_empty() { String::new() } else { format!(": {detail}") };
                        let link = format!("page:{}", page.uid);
                        add("bullet", json!([{ "t": page.title, "link": link }, { "t": rest }]));
                    }
                    None => add("bullet", plain(detail.clone())),
                }
            }
            if note.places.len() >= MAX_PLACES {
                add("bullet", plain("And more".into()));
            }
        }
        out
    }
}

fn blocks_with(make: impl FnOnce(&mut Maker<'_>), new_uid: &mut dyn FnMut() -> String) -> Vec<Value> {
    let index = Index { kind: Kind::Markdown, ..Index::default() };
    let mut made = Made::default();
    let mut maker = Maker::new(&index, "", &mut made);
    maker.with_files = false;
    make(&mut maker);
    maker.finish(new_uid)
}

/// Whether pasted text is worth reading as Markdown: several lines, of which some are clearly
/// that, and none looks like a program.
pub fn is_markdown(text: &str) -> bool {
    let mut marks = 0;
    let mut lines = 0;
    let mut fence = false;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        lines += 1;
        if line.trim_start().starts_with("```") {
            fence = !fence;
            marks += 1;
        }
        if fence {
            continue;
        }
        let end = line.trim_end();
        let start = line.trim_start();
        let code = end.ends_with([';', '{', '}'])
            || ["#!", "import ", "from ", "def ", "class ", "fn ", "return ", "//"].iter().any(|s| start.starts_with(s));
        if code {
            return false;
        }
        marks += usize::from(markdown::is_marked(start));
    }
    lines > 1 && marks > 0 && marks * 6 >= lines
}

/// The `blocks` of a page file, from Markdown.
pub fn blocks_from_markdown(text: &str, new_uid: &mut dyn FnMut() -> String) -> Vec<Value> {
    blocks_with(|maker| maker.markdown(text), new_uid)
}

/// The `blocks` of a page file, from any HTML.
pub fn blocks_from_html(html: &str, new_uid: &mut dyn FnMut() -> String) -> Vec<Value> {
    blocks_with(|maker| maker.html_page(&html::parse_loose(html)), new_uid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str, out: &mut HashSet<String>) {
        out.extend(text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string));
    }

    fn page_words(element: &html::Element, out: &mut HashSet<String>) {
        if element.has("katex-html") || element.has("bookmark-href") || element.tag == "math" {
            return;
        }
        for node in &element.children {
            match node {
                html::Node::Text(text) => words(text, out),
                html::Node::Element(e) => page_words(e, out),
            }
        }
    }

    fn json_words(value: &Value, out: &mut HashSet<String>) {
        match value {
            Value::String(text) => words(text, out),
            Value::Array(items) => items.iter().for_each(|item| json_words(item, out)),
            Value::Object(map) => map.values().for_each(|item| json_words(item, out)),
            _ => {}
        }
    }

    /// Every word of a real export arrives somewhere.
    #[test]
    fn no_word_of_a_real_export_is_lost() {
        let bytes = include_bytes!("../tests/data/notion-html.zip").to_vec();
        let mut export = Export::open(Box::new(std::io::Cursor::new(bytes))).unwrap();
        let mut count = 0;
        let mut uid = || {
            count += 1;
            format!("{count:032x}")
        };
        let plan = export.plan(&mut uid, &mut |_, _| true).unwrap();
        let mut found = HashSet::new();
        for page in &plan.pages {
            words(&page.title, &mut found);
            page.blocks.iter().for_each(|block| json_words(block, &mut found));
        }
        plan.files.iter().for_each(|file| words(&file.name, &mut found));
        plan.notes.iter().flat_map(|n| &n.places).for_each(|(_, text)| words(text, &mut found));
        for entry in 0..export.archive.entries().len() {
            let path = export.archive.entries()[entry].path.clone();
            if !path.ends_with(".html") || path == "index.html" {
                continue;
            }
            let tree = html::parse(&export.archive.text(entry, MAX_TEXT).unwrap());
            let mut wanted = HashSet::new();
            page_words(&tree, &mut wanted);
            let mut lost: Vec<&String> = wanted.difference(&found).collect();
            lost.sort();
            assert!(lost.is_empty(), "{path}: {lost:?}");
        }
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(split_id("My page 1580080aa5a380d1b0c7c2f979343d88").0, "My page");
        assert_eq!(split_id("Übung"), ("Übung", None));
        assert_eq!(id_at_end("1580080a-a5a3-80d1-b0c7-c2f979343d88").unwrap().len(), 32);
        assert_eq!(id_at_end("short"), None);
        assert_eq!(join("a/b", "../c.html"), "a/c.html");
        assert_eq!(join("a", "../../../c"), "c");
        assert_eq!(percent("a%20b%C3%A9%zz"), "a bé%zz");
    }

    #[test]
    fn dates() {
        let whole = |text: &str| Some((text.to_string(), true));
        assert_eq!(grid::day("@March 1, 2024", None), whole("2024-03-01"));
        assert_eq!(grid::day("1 Mar 2024", None), whole("2024-03-01"));
        assert_eq!(grid::day("2024/03/01", None), whole("2024-03-01"));
        assert_eq!(grid::day("03/04/2024", None), None);
        assert_eq!(grid::day("03/04/2024", Some(true)), whole("2024-04-03"));
        assert_eq!(grid::day("25/12/2024", None), whole("2024-12-25"));
        let part = Some(("2024-12-04".to_string(), false));
        assert_eq!(grid::day("December 4, 2024 8:45 AM (GMT+2)", None), part);
        assert_eq!(grid::day("December 4, 2024 → December 6, 2024", None), part);
        assert_eq!(grid::day("February 30, 2024", None), None);
        assert_eq!(grid::day("next Friday", None), None);
        assert_eq!(grid::day("June 5 men", None), None);
    }

    #[test]
    fn csv() {
        let rows = grid::read_csv("\u{feff}A,B\n\"x, \"\"y\"\"\",\"two\nlines\"\n,\n1,");
        assert_eq!(rows, [["A", "B"], ["x, \"y\"", "two\nlines"], ["1", ""]]);
    }
}
