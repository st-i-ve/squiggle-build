//! Writes pages as Markdown or HTML, alone or as a .zip with their pictures and files.

mod html;
mod markdown;
mod zip;

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek, Write};
use std::ops::Range;

use serde_json::Value;

use crate::{Block, Doc, Kind, Style, database, link_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Html,
}

impl Format {
    pub fn ending(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Html => "html",
        }
    }
}

/// A page to export. Parents come before what is nested in them.
pub struct Entry {
    pub uid: String,
    pub parent: Option<String>,
    pub title: String,
}

/// Where everything goes in the .zip.
#[derive(Default)]
pub struct Names {
    /// The path of each page, without the ending, and its title.
    pages: HashMap<String, (String, String)>,
    /// The path of each kept file.
    files: HashMap<String, String>,
    used: HashSet<String>,
}

/// A name that Windows, macOS and Linux accept.
pub fn clean_name(name: &str) -> String {
    let good = |c: char| if c.is_control() || "\\/:*?\"<>|#^[]".contains(c) { ' ' } else { c };
    let name: String = name.chars().map(good).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = name.trim_matches(['.', ' ']).chars().take(80).collect();
    let short = short.trim_end_matches(['.', ' ']);
    // Windows keeps these names for itself.
    let base = short.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let numbered = base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT"));
    if short.is_empty() {
        "Untitled".into()
    } else if numbered || matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        format!("{short}_")
    } else {
        short.into()
    }
}

impl Names {
    pub fn new(pages: &[Entry]) -> Names {
        let mut names = Names::default();
        for page in pages {
            let above = page.parent.as_ref().and_then(|uid| names.pages.get(uid));
            let folder = above.map_or(String::new(), |(path, _)| format!("{path}/"));
            let path = names.free(&format!("{folder}{}", clean_name(&page.title)), "");
            names.pages.insert(page.uid.clone(), (path, page.title.clone()));
        }
        names
    }

    fn free(&mut self, path: &str, ending: &str) -> String {
        let mut out = format!("{path}{ending}");
        let mut number = 2;
        // Two names that differ only in case are one on Windows.
        while !self.used.insert(out.to_lowercase()) {
            out = format!("{path} {number}{ending}");
            number += 1;
        }
        out
    }

    /// The path of a kept file, which gets one the first time.
    fn file(&mut self, file: &str, name: &str) -> String {
        if let Some(path) = self.files.get(file) {
            return path.clone();
        }
        let name = if name.is_empty() { file } else { name };
        let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
        let ending = if ending.is_empty() { String::new() } else { format!(".{}", clean_name(ending)) };
        let path = self.free(&format!("files/{}", clean_name(stem)), &ending);
        self.files.insert(file.into(), path.clone());
        path
    }
}

/// How the text of one page reaches other pages and files.
struct Around<'a> {
    names: &'a mut Names,
    /// `../` as often as the page is deep in folders.
    up: String,
    ending: &'static str,
    /// Gives the bytes of a picture that goes into the page itself.
    picture: Option<&'a mut dyn FnMut(&str) -> Option<Vec<u8>>>,
}

impl Around<'_> {
    /// The address and the title of a page. One that is not exported has no address.
    fn page(&self, uid: &str) -> (Option<String>, String) {
        match self.names.pages.get(uid) {
            Some((path, title)) => {
                let title = if title.is_empty() { "Untitled" } else { title };
                (Some(format!("{}{}.{}", self.up, percent(path), self.ending)), title.into())
            }
            None => (None, String::new()),
        }
    }

    fn file(&mut self, file: &str, name: &str) -> String {
        format!("{}{}", self.up, percent(&self.names.file(file, name)))
    }

    /// Where a link in the text goes. `None`: it stays plain text.
    fn link(&self, style: Style) -> Option<String> {
        let url = link_of(style)?;
        match url.strip_prefix("page:") {
            Some(uid) => self.page(uid).0,
            None => Some(url.to_string()),
        }
    }
}

fn percent(path: &str) -> String {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_./~".contains(&byte);
    path.bytes().map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The blocks nested in block `at`.
fn nested(blocks: &[Block], at: usize, end: usize) -> Range<usize> {
    let depth = blocks[at].depth;
    let count = blocks[at + 1..end].iter().take_while(|block| block.depth > depth).count();
    at + 1..at + 1 + count
}

/// A database as lines of text, with the names of its columns first, and the page of each row.
pub fn grid(data: &Value) -> (String, Vec<Vec<String>>, Vec<Option<String>>) {
    let table = database::Database::read(data);
    let mut lines = vec![table.properties.iter().map(|p| p.name.clone()).collect::<Vec<_>>()];
    for row in &table.rows {
        lines.push(table.properties.iter().map(|property| row.text(property)).collect());
    }
    let pages = table.rows.iter().map(|row| row.page().and_then(Value::as_str).map(str::to_string)).collect();
    (table.name.clone(), lines, pages)
}

/// The value of a property as it is read.
fn props(doc: &Doc) -> Vec<(String, String)> {
    doc.props().into_iter().map(|prop| (prop.name, prop.value)).collect()
}

/// One page as one file. Pictures are inside if it is HTML; nothing else comes along.
pub fn page(doc: &Doc, format: Format, picture: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> String {
    let mut names = Names::default();
    let mut around =
        Around { names: &mut names, up: String::new(), ending: format.ending(), picture: Some(picture) };
    match format {
        Format::Markdown => markdown::page(doc, &mut around),
        Format::Html => html::page(doc, &mut around),
    }
}

/// Blocks for the clipboard of Windows.
pub fn blocks_to_html(mut blocks: Vec<Block>) -> String {
    // Other programs cannot reach the notes' folder.
    blocks.retain(|block| !matches!(block.kind, Kind::Image | Kind::File | Kind::Page));
    let doc = Doc::new(String::new(), blocks);
    let mut names = Names::default();
    let mut around = Around { names: &mut names, up: String::new(), ending: "html", picture: None };
    html::body(&doc, &mut around)
}

/// Whether a page needs more than one file.
pub fn needs_zip(doc: &Doc, format: Format) -> bool {
    match format {
        Format::Markdown => !doc.files().is_empty(),
        Format::Html => doc.blocks().iter().any(|block| block.kind == Kind::File),
    }
}

/// Writes all pages and the files they use. `read` gives the text of a page, `open` a kept file.
/// `step` hears how many pages are done and answers false to stop. Returns what is missing.
pub fn write_zip<W: Write + Seek>(
    out: W,
    pages: &[Entry],
    format: Format,
    read: &mut dyn FnMut(&str) -> Result<Doc, String>,
    open: &mut dyn FnMut(&str) -> io::Result<Box<dyn Read>>,
    step: &mut dyn FnMut(usize) -> bool,
) -> io::Result<Vec<String>> {
    let mut names = Names::new(pages);
    let mut out = zip::Writer::new(out);
    let mut missing = Vec::new();
    let mut written = HashSet::new();
    for (i, page) in pages.iter().enumerate() {
        if !step(i) {
            return Err(io::Error::other("Cancelled"));
        }
        let path = names.pages[&page.uid].0.clone();
        let up = "../".repeat(path.matches('/').count());
        let doc = match read(&page.uid) {
            Ok(doc) => doc,
            Err(error) => {
                missing.push(format!("{}: {error}", page.title));
                continue;
            }
        };
        let mut around = Around { names: &mut names, up, ending: format.ending(), picture: None };
        let text = match format {
            Format::Markdown => markdown::page(&doc, &mut around),
            Format::Html => html::page(&doc, &mut around),
        };
        out.add(&format!("{path}.{}", format.ending()), &mut text.as_bytes())?;
        if format == Format::Markdown {
            for block in doc.blocks().iter().filter(|block| block.kind == Kind::Database) {
                let (name, lines, _) = grid(&block.data);
                let name = if name.is_empty() { page.title.clone() } else { name };
                let folder = path.rsplit_once('/').map_or(String::new(), |(f, _)| format!("{f}/"));
                let file = names.free(&format!("{folder}{}", clean_name(&name)), ".csv");
                out.add(&file, &mut csv(&lines).as_bytes())?;
            }
        }
        for file in doc.files() {
            if !written.insert(file.clone()) {
                continue;
            }
            let path = names.file(&file, "");
            match open(&file) {
                Ok(mut source) => out.add(&path, &mut source)?,
                Err(error) => missing.push(format!("{path}: {error}")),
            }
        }
    }
    if !missing.is_empty() {
        let text = format!("These are missing:\n{}\n", missing.join("\n"));
        out.add("Missing.txt", &mut text.as_bytes())?;
    }
    out.finish()?;
    Ok(missing)
}

fn csv(lines: &[Vec<String>]) -> String {
    let mut out = String::from("\u{feff}");
    for line in lines {
        let cell = |cell: &String| {
            if cell.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell.clone()
            }
        };
        out.push_str(&line.iter().map(cell).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out
}
