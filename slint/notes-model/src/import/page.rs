//! Makes the blocks of one page, from the tree of Notion's HTML. `markdown.rs` adds the other
//! form with the same helpers.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::grid::{self, Cell, Column, Grid, Hint};
use super::html::{Element, Node};
use super::{FileUse, Index, Kind, Made, PICTURES, Prop, Target, Thing, first_line, folder, plain, split_ending, split_id, title_column};
use crate::highlight::Language;
use crate::{COLORS, MAX_DEPTH};

/// Elements that are part of a line of text.
const INLINE: [&str; 34] = [
    "a", "strong", "b", "em", "i", "u", "ins", "del", "s", "strike", "code", "mark", "span",
    "time", "br", "sub", "sup", "small", "label", "font", "kbd", "abbr", "acronym", "bdi", "bdo",
    "big", "cite", "data", "dfn", "q", "samp", "tt", "var", "wbr",
];
/// Elements that only hold others.
const HOLDERS: [&str; 24] = [
    "div", "article", "section", "main", "header", "footer", "html", "body", "ul", "ol", "tbody",
    "center", "figcaption", "aside", "thead", "tfoot", "dl", "dt", "dd", "form", "fieldset",
    "address", "menu", "picture",
];

/// The look of a piece of text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    /// Places in `COLORS` counted from 1.
    pub ink: u32,
    pub mark: u32,
    pub link: String,
}

pub type Line = Vec<(String, Look)>;

pub fn push(line: &mut Line, text: &str, look: &Look) {
    match line.last_mut() {
        Some((last, same)) if same == look => last.push_str(text),
        _ if text.is_empty() => {}
        _ => line.push((text.to_string(), look.clone())),
    }
}

/// Without empty space at the end, and at the start if wanted.
fn trim(line: &mut Line, start: bool) {
    while let Some((text, _)) = line.last_mut() {
        text.truncate(text.trim_end().len());
        if !text.is_empty() {
            break;
        }
        line.pop();
    }
    while start && let Some((text, _)) = line.first_mut() {
        *text = text.trim_start().to_string();
        if !text.is_empty() {
            break;
        }
        line.remove(0);
    }
}

fn split_lines(line: Line) -> Vec<Line> {
    let mut out = vec![Line::new()];
    for (text, look) in line {
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                out.push(Line::new());
            }
            if let Some(last) = out.last_mut() {
                push(last, part, &look);
            }
        }
    }
    out
}

fn spans(line: &Line) -> Value {
    let color = |n: u32| (n as usize).checked_sub(1).and_then(|n| COLORS.get(n));
    line.iter()
        .filter(|(text, _)| !text.is_empty())
        .map(|(text, look)| {
            let mut span = json!({ "t": text });
            let flags = [
                ("b", look.bold), ("i", look.italic), ("u", look.underline), ("s", look.strike),
                ("code", look.code),
            ];
            for (name, _) in flags.iter().filter(|(_, on)| *on) {
                span[*name] = json!(true);
            }
            if let Some(name) = color(look.ink) {
                span["ink"] = json!(name);
            }
            if let Some(name) = color(look.mark) {
                span["mark"] = json!(name);
            }
            if !look.link.is_empty() {
                span["link"] = json!(look.link);
            }
            span
        })
        .collect()
}

struct Out {
    kind: &'static str,
    depth: usize,
    done: bool,
    closed: bool,
    line: Option<Line>,
    data: Value,
    /// The row of columns it is in, which column of it, and how wide that is.
    col: Option<(usize, usize, usize)>,
}

pub struct Maker<'a> {
    pub index: &'a Index,
    /// The path of the page in the export, which its links start from.
    pub from: &'a str,
    pub made: &'a mut Made,
    out: Vec<Out>,
    /// Files that the line being read links to. They follow it as blocks.
    pub waiting: Vec<(usize, String)>,
    /// Whether files can come along. They cannot when text is pasted.
    pub with_files: bool,
    /// Where `[text][name]` of Markdown leads to.
    pub refs: HashMap<String, String>,
}

/// Blocks with this many levels are the deepest; the rest is put on the last level.
const DEEPEST: usize = MAX_DEPTH as usize;

impl<'a> Maker<'a> {
    pub fn new(index: &'a Index, from: &'a str, made: &'a mut Made) -> Self {
        Maker { index, from, made, out: Vec::new(), waiting: Vec::new(), with_files: true, refs: HashMap::new() }
    }

    pub fn note(&mut self, what: &str, detail: &str) {
        self.made.notes.add(what, detail);
    }

    pub fn finish(self, new_uid: &mut dyn FnMut() -> String) -> Vec<Value> {
        if self.out.iter().any(|block| block.depth > DEEPEST) {
            self.made.notes.add("Nested deeper than 8 levels: put on the 8th", "");
        }
        let count = self.out.iter().filter_map(|block| block.col).map(|(row, ..)| row + 1).max();
        let names: Vec<String> = (0..count.unwrap_or(0)).map(|_| new_uid()).collect();
        self.out
            .into_iter()
            .map(|block| {
                let mut value = json!({ "id": new_uid(), "type": block.kind });
                if block.depth > 0 {
                    value["depth"] = json!(block.depth.min(DEEPEST));
                }
                if let Some((row, at, width)) = block.col {
                    value["col"] = json!({ "row": names[row], "at": at, "width": width });
                }
                if block.kind == "todo" {
                    value["done"] = json!(block.done);
                }
                if block.closed {
                    value["closed"] = json!(true);
                }
                if let Some(line) = &block.line {
                    value["text"] = spans(line);
                }
                if !block.data.is_null() {
                    value["data"] = block.data;
                }
                value
            })
            .collect()
    }

    fn loose(&self) -> bool {
        self.index.kind != Kind::Notion
    }

    /// The first line is often the title again.
    pub fn drop_title(&mut self, title: &str) {
        let Some(line) = self.out.first().filter(|b| b.kind == "h1").and_then(|b| b.line.as_ref()) else {
            return;
        };
        let text: String = line.iter().map(|(text, _)| text.as_str()).collect();
        if text.split_whitespace().eq(title.split_whitespace()) {
            self.out.remove(0);
        }
    }

    // ---- putting blocks ----

    /// A block with text. Only quotes, callouts and code can hold several lines, so other
    /// lines become paragraphs below.
    pub fn put(&mut self, kind: &'static str, depth: usize, mut line: Line, done: bool, closed: bool) {
        trim(&mut line, false);
        let whole = matches!(kind, "quote" | "callout" | "code");
        let mut lines = if whole { vec![line] } else { split_lines(line) }.into_iter();
        let first = lines.next().unwrap_or_default();
        self.out.push(Out { kind, depth, done, closed, line: Some(first), data: Value::Null, col: None });
        let nested = matches!(kind, "bullet" | "numbered" | "todo" | "toggle");
        for line in lines {
            let depth = depth + usize::from(nested);
            let (done, closed) = (false, false);
            self.out.push(Out { kind: "p", depth, done, closed, line: Some(line), data: Value::Null, col: None });
        }
        self.put_waiting(depth + usize::from(nested));
    }

    pub fn put_waiting(&mut self, depth: usize) {
        for (entry, name) in std::mem::take(&mut self.waiting) {
            self.put_file(depth, entry, &name);
        }
    }

    pub fn put_text(&mut self, kind: &'static str, depth: usize, text: &str) {
        self.put(kind, depth, vec![(text.to_string(), Look::default())], false, false);
    }

    pub fn put_data(&mut self, kind: &'static str, depth: usize, data: Value) {
        self.out.push(Out { kind, depth, done: false, closed: false, line: None, data, col: None });
    }

    fn put_text_data(&mut self, kind: &'static str, depth: usize, line: Line, data: Value) {
        self.put(kind, depth, line, false, false);
        // `put` makes one block for these kinds, and files that the text links to after it.
        if let Some(block) = self.out.iter_mut().rev().find(|block| block.kind == kind) {
            block.data = data;
        }
    }

    pub fn put_code(&mut self, depth: usize, text: &str, language: &str) {
        let known = Language::from_name(language);
        let low = language.to_ascii_lowercase();
        if known.name() == "plain" && !["", "plain text", "plain", "text", "txt"].contains(&low.as_str()) {
            self.note("Code languages without colours here", language);
        }
        let line = vec![(text.to_string(), Look::default())];
        self.put_text_data("code", depth, line, json!({ "lang": known.name() }));
    }

    pub fn put_equation(&mut self, depth: usize, latex: &str) {
        self.note(EQUATION, latex);
        let line = vec![(latex.trim().to_string(), Look::default())];
        self.put_text_data("code", depth, line, json!({ "lang": "plain" }));
    }

    pub fn put_callout(&mut self, depth: usize, icon: &str, mut line: Line) {
        let icon = icon.trim();
        let known = [
            ("💡", "lightbulb"), ("⚠", "warning"), ("❗", "warning"), ("‼", "warning"),
            ("🚨", "warning"), ("🚧", "warning"), ("⛔", "warning"), ("✅", "check"), ("✔", "check"),
            ("☑", "check"), ("ℹ", "info"),
        ];
        let name = known.iter().find(|(emoji, _)| icon.starts_with(emoji)).map(|(_, name)| *name);
        if name.is_none() && !icon.is_empty() {
            line.insert(0, (format!("{icon} "), Look::default()));
        }
        self.put_text_data("callout", depth, line, json!({ "icon": name.unwrap_or("info") }));
    }

    pub fn put_page(&mut self, depth: usize, uid: &str) {
        self.put_data("page", depth, json!({ "page": uid }));
    }

    pub fn put_file(&mut self, depth: usize, entry: usize, name: &str) {
        let name = name.trim().replace(['\n', '/'], " ");
        let ending = split_ending(&name).1;
        self.made.files.push(FileUse {
            entry,
            picture: PICTURES.contains(&ending.as_str()),
            name: if name.is_empty() { "File".into() } else { name },
            size: 0,
        });
        // The real data takes its place when the file has been copied.
        self.put_data("file", depth, json!({ "use": self.made.files.len() - 1 }));
    }

    /// A block of its own for an address: a page, a file, a database or a card.
    pub fn put_target(&mut self, depth: usize, address: &str, name: &str) {
        let name = name.trim();
        match self.index.target(self.from, address) {
            Target::Page(uid) => self.put_page(depth, &uid),
            Target::File(entry) => {
                let own = super::percent(super::last_part(address));
                self.put_file(depth, entry, if name.is_empty() { &own } else { name });
            }
            Target::Csv(table) if self.shows(table) => self.csv(table, depth),
            Target::Csv(table) => match self.index.uid(Thing::Csv(table)) {
                Some(uid) => self.put_page(depth, uid),
                None => self.put_text("p", depth, name),
            },
            Target::Web(url) => {
                let title = if name == url { "" } else { name };
                self.put_data("bookmark", depth, json!({ "url": url, "title": title }));
            }
            Target::Place => self.put_text("p", depth, name),
            Target::Unknown => {
                self.note("Links to something that is not in the export", address);
                let text = if name.is_empty() || name == address {
                    address.to_string()
                } else {
                    format!("{name} ({address})")
                };
                self.put_text("p", depth, &text);
            }
        }
    }

    pub fn put_image(&mut self, depth: usize, address: &str, name: &str) {
        if let Some(data) = address.strip_prefix("data:") {
            let (about, body) = data.split_once(',').unwrap_or_default();
            let ending = about.split(';').next().and_then(|kind| kind.strip_prefix("image/"));
            let ending = ending.unwrap_or("file").replace("svg+xml", "svg");
            if self.with_files
                && about.ends_with(";base64")
                && let Some(bytes) = base64(body)
            {
                let entry = self.index.size + self.made.found.len();
                let name = if name.is_empty() { "Picture" } else { name };
                let name = format!("{name}.{ending}");
                self.made.found.push((name.clone(), bytes));
                return self.put_file(depth, entry, &name);
            }
            self.note("Pictures inside the page itself: left out", name);
            self.put_text("p", depth, &format!("[Picture] {name}"));
            return;
        }
        let target = self.index.target(self.from, address);
        if matches!(target, Target::Web(_)) {
            self.note("Pictures on the web: kept as links, because this app loads nothing from the web", address);
            let name = if name.is_empty() { "Picture" } else { name };
            self.put_target(depth, address, name);
        } else {
            // The name of the file, not the text that describes the picture.
            let file = super::percent(super::last_part(address));
            self.put_target(depth, address, &file);
            // Obsidian writes the width behind the caption.
            let caption = name.split('|').next().unwrap_or_default().trim();
            if self.loose()
                && !caption.is_empty()
                && caption != file
                && let Some(block) = self.out.last_mut().filter(|block| block.data["use"].is_u64())
            {
                block.data["caption"] = json!(caption);
            }
        }
    }

    fn put_grid(&mut self, depth: usize, grid: &mut Grid) {
        self.made.databases += 1;
        let index = self.index;
        for row in &mut grid.rows {
            for cell in &mut row.cells {
                let pages = cell.docs.iter().filter_map(|doc| index.uid(Thing::Doc(*doc)));
                cell.pages = pages.map(str::to_string).collect();
                self.prepare(cell);
            }
        }
        let first = self.made.first;
        let notes = &mut self.made.notes;
        let offset = self.made.offset;
        let data = grid.to_value(first, offset, &mut |what, detail| notes.add(what, detail));
        self.put_data("database", depth, data);
    }

    /// Pictures and looks of a cell, which need the pages and files of the whole export.
    fn prepare(&mut self, cell: &mut Cell) {
        let index = self.index;
        let found: Vec<(usize, String)> = cell
            .links
            .iter()
            .filter_map(|address| match index.target(self.from, address) {
                Target::File(entry) => Some((entry, super::percent(super::last_part(address)))),
                _ => None,
            })
            .filter(|(_, name)| PICTURES.contains(&split_ending(name).1.as_str()))
            .collect();
        if !found.is_empty() && found.len() == cell.links.len() {
            for (entry, name) in found {
                self.made.files.push(FileUse { entry, name, size: 0, picture: true });
                cell.files.push(self.made.files.len() - 1);
            }
        } else if !cell.styled.is_empty() {
            let mut line = Line::new();
            self.inlines(&cell.styled, &Look::default(), &mut line);
            trim(&mut line, true);
            self.waiting.clear(); // The names of these files are in the text.
            if line.iter().any(|(_, look)| *look != Look::default()) {
                cell.spans = spans(&line);
            }
        }
    }

    /// A table from Markdown. The cells of a simple table are plain text, so the marks go.
    pub fn put_marked_table(&mut self, depth: usize, rows: &[Vec<String>]) {
        let mut changed = false;
        let rows: Vec<Vec<String>> = rows
            .iter()
            .map(|row| {
                let cells = row.iter().map(|cell| {
                    let line = self.line(cell);
                    self.waiting.clear(); // The names of these files are in the text.
                    changed |= line.iter().any(|(_, look)| *look != Look::default());
                    let mut text = String::new();
                    for (part, look) in &line {
                        text.push_str(part);
                        if look.link.contains("://") && !look.link.contains(part.trim()) {
                            text.push_str(&format!(" ({})", look.link));
                        }
                    }
                    text
                });
                cells.collect()
            })
            .collect();
        if changed {
            self.note("Bold and the like inside simple tables: now plain text", "");
        }
        self.put_table(depth, true, &rows);
    }

    pub fn put_table(&mut self, depth: usize, header: bool, rows: &[Vec<String>]) {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return;
        }
        let rows: Vec<Value> = rows.iter().map(|cells| json!({ "cells": cells })).collect();
        let columns = vec![json!({ "width": 180 }); width];
        self.put_data("table", depth, json!({ "header": header, "columns": columns, "rows": rows }));
    }

    // ---- databases ----

    /// Whether this page is where a CSV database is shown.
    fn shows(&self, table: usize) -> bool {
        let host = self.index.tables[table].host.map(|doc| self.index.docs[doc].path.as_str());
        host == Some(self.from)
            && !self.out.iter().any(|block| block.data["notion"] == json!(self.index.tables[table].stem))
    }

    /// The databases of this page that no link of its own block led to.
    pub fn hosted(&mut self, doc: usize) {
        for table in 0..self.index.tables.len() {
            if self.index.tables[table].host == Some(doc) && self.shows(table) {
                self.csv(table, 0);
            }
        }
    }

    pub fn csv(&mut self, table: usize, depth: usize) {
        let table = &self.index.tables[table];
        let mut grid = Grid { name: table.name.clone(), ..Grid::default() };
        let mut lines = table.rows.iter();
        for name in lines.next().into_iter().flatten() {
            grid.columns.push(Column { name: name.trim().to_string(), hint: Hint::Unknown });
        }
        let width = grid.columns.len();

        // Which page belongs to which row is only told by its title.
        let index = self.index;
        let own = Thing::Csv(position(index, &table.stem));
        let mut pages: Vec<usize> = (0..index.docs.len())
            .filter(|doc| index.above(&index.docs[*doc].path) == Some(own))
            .collect();
        let title = title_column(&table.rows, &pages.iter().map(|doc| plain(&index.docs[*doc].title)).collect());
        if let Some(column) = grid.columns.get_mut(title) {
            column.hint = Hint::Title;
        }
        let lines: Vec<&Vec<String>> = lines.collect();
        let equal = |line: &[String], doc: usize| {
            let same = |prop: &&Prop| {
                let at = grid.columns.iter().position(|column| column.name == prop.name);
                at.and_then(|at| line.get(at)).is_some_and(|cell| cell.trim() == prop.cell.shown())
            };
            index.docs[doc].props.iter().filter(same).count()
        };
        let mut titles: Vec<String> = pages.iter().map(|doc| plain(&index.docs[*doc].title)).collect();
        // The page of every line. Whole names first, so that a page never goes to a longer name
        // that only starts like its own.
        let mut found: Vec<Option<usize>> = vec![None; lines.len()];
        for whole in [true, false] {
            for (line, found) in lines.iter().zip(&mut found).filter(|(_, found)| found.is_none()) {
                let name = line.get(title).map_or("", String::as_str);
                let name = if name.trim().is_empty() { "Untitled" } else { name };
                let name = plain(if whole { name } else { first_line(name) });
                // With several pages of one title, the one with the most equal properties.
                let fits = pages.iter().enumerate().filter(|(place, _)| titles[*place] == name);
                let best = fits.max_by_key(|(place, doc)| (equal(line, **doc), usize::MAX - place));
                if let Some(place) = best.map(|(place, _)| place) {
                    titles.remove(place);
                    *found = Some(pages.remove(place));
                }
            }
        }
        // A name that the page writes in another way: all of its properties tell, if they are
        // those of one line only.
        pages.retain(|doc| {
            let all = index.docs[*doc].props.len();
            let mut fits = (0..lines.len()).filter(|at| found[*at].is_none() && equal(lines[*at], *doc) == all);
            let (first, second) = (fits.next(), fits.next());
            match (first, second) {
                (Some(at), None) if all > 1 => {
                    found[at] = Some(*doc);
                    false
                }
                _ => true,
            }
        });
        for (line, page) in lines.into_iter().zip(found) {
            let row = grid.add_row(page.and_then(|doc| self.row_page(doc)));
            // An HTML page knows more than the CSV: types, colours and links.
            if let Some(doc) = page.filter(|doc| index.docs[*doc].html) {
                self.fill_from_page(&mut grid, row, doc);
            }
            for (at, cell) in line.iter().enumerate().take(width) {
                let mut cell = Cell::listed(cell);
                find_docs(&mut cell, index, self.from);
                grid.fill(row, at, &cell);
            }
        }
        for doc in pages {
            self.row_from_page(&mut grid, title, doc);
        }
        let guessed = grid.columns.iter().any(|column| column.hint == Hint::Unknown);
        if guessed {
            self.note(
                "Databases from CSV: the types of their columns were worked out from the values",
                &grid.name,
            );
        }
        let stem = table.stem.clone();
        self.put_grid(depth, &mut grid);
        if let Some(block) = self.out.last_mut() {
            block.data["notion"] = json!(stem);
        }
    }

    fn row_page(&self, doc: usize) -> Option<String> {
        let doc = &self.index.docs[doc];
        (!doc.merged).then(|| doc.uid.clone())
    }

    /// A row that only its page tells about.
    fn row_from_page(&mut self, grid: &mut Grid, title: usize, doc: usize) {
        let row = grid.add_row(self.row_page(doc));
        let index = self.index;
        if grid.columns.is_empty() {
            grid.column("Name", Hint::Title);
        }
        grid.fill(row, title, &Cell::plain(&index.docs[doc].title));
        self.fill_from_page(grid, row, doc);
    }

    fn fill_from_page(&mut self, grid: &mut Grid, row: usize, doc: usize) {
        let index = self.index;
        for prop in &index.docs[doc].props {
            let known = grid.columns.iter().any(|column| column.name == prop.name);
            let at = grid.column(&prop.name, prop.hint);
            if !known && let Some(other) = prop.other {
                self.note_type(&grid.name, &prop.name, other);
            }
            grid.fill(row, at, &prop.cell);
        }
    }

    fn note_type(&mut self, database: &str, column: &str, other: &str) {
        if matches!(other, "status" | "ID") {
            return; // The same thing here: a choice, and a number.
        }
        let text = format!("Database columns of type {other}: now only their values");
        self.note(&text, &format!("{database}: {column}"));
    }

    /// Databases of the form that has a link to the CSV, or to the page of the database, and below
    /// it only the first rows. The link counts, and the rows come from the CSV and their pages.
    fn previews(&mut self, holder: &Element, depth: usize) {
        let mut rest: Vec<Node> = Vec::new();
        let mut after_link = false;
        for node in &holder.children {
            match node.element() {
                Some(e) if is_preview_link(e) => {
                    self.flow(&std::mem::take(&mut rest), depth, &Look::default());
                    self.put_target(depth, e.attr("href").unwrap_or_default(), &e.text());
                    after_link = true;
                }
                Some(e) if after_link && e.tag == "div" && is_small(e) => after_link = false,
                Some(e) if e.has("collection-title") || (after_link && e.tag == "br") => {}
                None if node.is_blank() => {}
                _ => {
                    after_link = false;
                    rest.push(node.clone());
                }
            }
        }
        self.flow(&rest, depth, &Look::default());
    }

    /// A database as Notion's HTML shows it.
    fn collection(&mut self, element: &Element, depth: usize) {
        if preview_links(element).next().is_some() {
            return self.previews(element, depth);
        }
        let table = if element.tag == "table" { Some(element) } else { element.tag("table") };
        let mut grid = Grid::default();
        if let Some(name) = element.class("collection-title") {
            grid.name = name.text().trim().to_string();
        }
        if grid.name.is_empty() {
            let own = self.index.docs.iter().find(|doc| doc.path == self.from);
            grid.name = own.map_or(String::new(), |doc| doc.title.clone());
        }
        let Some(table) = table else {
            // A view that the export does not write as a table.
            self.note("Databases that are not in the export as a table", &grid.name);
            self.flow(&element.children, depth, &Look::default());
            return;
        };
        let mut rows = Vec::new();
        table.find_all(&|e| e.tag == "tr", &mut rows);
        let mut body = rows.iter();
        if let Some(head) = rows.first().filter(|row| row.elements().any(|cell| cell.tag == "th")) {
            body.next();
            for cell in head.elements() {
                let (mut hint, mut other) = (Hint::Unknown, None);
                let mut icons = Vec::new();
                cell.find_all(&|e| e.classes().any(|c| c.starts_with("types")), &mut icons);
                for class in icons.iter().flat_map(|icon| icon.classes()) {
                    if class.starts_with("types") {
                        (hint, other) = grid::hint(class);
                    }
                }
                let name = shown_text(&cell.children, false).trim().to_string();
                if let Some(other) = other {
                    self.note_type(&grid.name, &name, other);
                }
                grid.columns.push(Column { name, hint });
            }
        }
        let mut title = grid.columns.iter().position(|column| column.hint == Hint::Title);
        let index = self.index;
        let mut seen = Vec::new();
        let mut folders = Vec::new();
        for line in body {
            let row = grid.add_row(None);
            for (at, cell) in line.elements().filter(|e| matches!(e.tag.as_str(), "td" | "th")).enumerate() {
                if at >= grid.columns.len() {
                    grid.column(&format!("Column {}", at + 1), Hint::Unknown);
                }
                if cell.has("cell-title") {
                    title = Some(at);
                    let link = cell.tag("a").and_then(|a| a.attr("href")).unwrap_or_default();
                    if let Some(doc) = doc_of(index, self.from, link) {
                        grid.rows[row].page = self.row_page(doc);
                        seen.push((row, doc));
                        let place = folder(&index.docs[doc].path);
                        if !folders.contains(&place) {
                            folders.push(place);
                        }
                    }
                }
                let mut value = read_cell(cell);
                find_docs(&mut value, index, self.from);
                if cell.has("cell-title") {
                    // Without the address of the row's page.
                    value = Cell::plain(&cell.text());
                }
                grid.fill(row, at, &value);
            }
        }
        let title = title.unwrap_or(0);
        if grid.columns.is_empty() {
            grid.column("Name", Hint::Title);
        }
        grid.columns[title].hint = Hint::Title;

        // Columns and rows that the view hides.
        for (row, doc) in &seen {
            self.fill_from_page(&mut grid, *row, *doc);
        }
        let mine = index.docs.iter().position(|doc| doc.path == self.from);
        for (i, doc) in index.docs.iter().enumerate() {
            let hidden = doc.is_row
                && folders.contains(&folder(&doc.path))
                && index.above(&doc.path) == mine.map(Thing::Doc)
                && !seen.iter().any(|(_, seen)| *seen == i);
            if hidden {
                self.row_from_page(&mut grid, title, i);
            }
        }
        for table in index.tables.iter().filter(|table| table.twin.is_some() && table.twin == mine) {
            let fits = split_id(super::last_part(&table.stem)).0 == grid.name
                || folders.contains(&table.stem.as_str());
            let rows = table.rows.len().saturating_sub(1);
            if fits && rows > grid.rows.len() {
                self.note(
                    "Databases with fewer rows here than in Notion's CSV",
                    &format!("{}: {} of {rows}", grid.name, grid.rows.len()),
                );
            }
        }
        self.put_grid(depth, &mut grid);
    }

    // ---- HTML ----

    pub fn html_page(&mut self, tree: &Element) {
        let page = tree.tag("article").or_else(|| tree.tag("body")).unwrap_or(tree);
        let header = page.elements().find(|e| e.tag == "header").filter(|_| !self.loose());
        if let Some(header) = header {
            if let Some(cover) = header.class("page-cover-image") {
                let address = cover.attr("src").unwrap_or_default();
                if let Target::File(entry) = self.index.target(self.from, address) {
                    let name = super::percent(super::last_part(address));
                    self.made.files.push(FileUse { entry, name, size: 0, picture: true });
                    self.made.cover = Some(self.made.files.len() - 1);
                } else {
                    self.made.gallery = super::gallery(address);
                    if self.made.gallery.is_some() {
                        self.note("Page covers from Notion's own gallery: now a similar colour", address);
                    } else {
                        self.note("Page covers from the web: left out", address);
                    }
                }
            }
            if let Some(text) = header.class("page-description") {
                self.flow(&text.children, 0, &Look::default());
            }
        }
        for node in &page.children {
            if header.is_some() && node.element().is_some_and(|e| e.tag == "header") {
                continue;
            }
            let blank = node.element().is_none_or(|e| e.text().trim().is_empty());
            let body = node.element().is_some_and(|e| e.has("page-body"));
            if header.is_some() && !body && !blank {
                self.note("Parts beside the text of a page, such as comments: put at the end", "");
            }
            match node.element().filter(|e| body && preview_links(e).next().is_some()) {
                Some(e) => self.previews(e, 0),
                None => self.flow(std::slice::from_ref(node), 0, &Look::default()),
            }
        }
        // Files in properties. A cell can only hold their names.
        if let Some(table) = header.and_then(|header| header.class("properties")) {
            let mut links = Vec::new();
            table.find_all(&|e| e.tag == "a" || e.tag == "img", &mut links);
            for link in links {
                let address = link.attr("href").or(link.attr("src")).unwrap_or_default();
                if let Target::File(entry) = self.index.target(self.from, address) {
                    let name = super::percent(super::last_part(address));
                    self.note("Files in properties: also put into the page", &name);
                    self.put_file(0, entry, &name);
                }
            }
        }
    }

    /// Blocks and loose text, in order.
    pub fn flow(&mut self, nodes: &[Node], depth: usize, look: &Look) {
        let mut line = Line::new();
        for (i, node) in nodes.iter().enumerate() {
            if is_inline(node) {
                self.inline(node, nodes.get(i + 1), look, &mut line);
                continue;
            }
            self.flush(&mut line, depth);
            if let Node::Element(element) = node {
                self.block(element, depth, look);
            }
        }
        self.flush(&mut line, depth);
    }

    fn flush(&mut self, line: &mut Line, depth: usize) {
        let line = std::mem::take(line);
        if line.iter().any(|(text, _)| !text.trim().is_empty()) {
            self.put("p", depth, line, false, false);
        } else {
            self.put_waiting(depth);
        }
    }

    /// The text at the start of a block, and what is nested in it.
    fn lead<'n>(&mut self, nodes: &'n [Node], look: &Look) -> (Line, &'n [Node]) {
        let end = nodes.iter().position(|node| !is_inline(node)).unwrap_or(nodes.len());
        let mut line = Line::new();
        for (i, node) in nodes[..end].iter().enumerate() {
            self.inline(node, nodes.get(i + 1), look, &mut line);
        }
        (line, &nodes[end..])
    }

    fn texty(&mut self, kind: &'static str, nodes: &[Node], depth: usize, look: &Look, done: bool, closed: bool) {
        let (mut line, rest) = self.lead(nodes, look);
        if kind != "p" {
            trim(&mut line, true);
        }
        let blank = line.iter().all(|(text, _)| text.trim().is_empty());
        let nested = rest.iter().any(|node| !node.is_blank());
        // Notion wraps some blocks that are not text into a paragraph.
        if kind == "p" && blank && nested {
            self.put_waiting(depth);
            self.flow(rest, depth, look);
            return;
        }
        self.put(kind, depth, line, done, closed);
        // Colours are for this block only.
        let beside = kind == "p" && self.loose();
        self.flow(rest, depth + usize::from(!beside), &Look::default());
    }

    fn block(&mut self, element: &Element, depth: usize, look: &Look) {
        let look = &colored(element, look);
        let nodes = element.children.as_slice();
        match element.tag.as_str() {
            "p" => self.texty("p", nodes, depth, look, false, false),
            "h1" => self.texty("h1", nodes, depth, look, false, false),
            "h2" => self.texty("h2", nodes, depth, look, false, false),
            "h3" => self.texty("h3", nodes, depth, look, false, false),
            "h4" if element.has("collection-title") => {}
            "h4" => self.texty("h4", nodes, depth, look, false, false),
            "h5" => self.texty("h5", nodes, depth, look, false, false),
            "h6" => self.texty("h6", nodes, depth, look, false, false),
            "ul" | "ol" => {
                let kind = if element.has("to-do-list") {
                    "todo"
                } else if element.has("toggle") {
                    "toggle"
                } else if element.tag == "ol" {
                    "numbered"
                } else {
                    "bullet"
                };
                for node in nodes {
                    match node.element() {
                        Some(item) if item.tag == "li" => self.item(kind, item, depth, look),
                        _ => self.flow(std::slice::from_ref(node), depth, look),
                    }
                }
            }
            "li" => self.item("bullet", element, depth, look),
            "details" => self.details(element, depth, look),
            "summary" => self.texty("p", nodes, depth, look, false, false),
            "blockquote" => self.boxed("quote", "", nodes, depth, look),
            "figure" => self.figure(element, depth, look),
            "pre" => {
                let code = element.tag("code").unwrap_or(element);
                let class = code.attr("class").unwrap_or_default();
                let language = class.split_once("language-").map_or("", |(_, name)| name.trim());
                self.put_code(depth, code.text().trim_end_matches('\n'), language);
            }
            "hr" => self.put_data("divider", depth, Value::Null),
            "table" if element.has("collection-content") => self.collection(element, depth),
            "table" => self.table(element, depth),
            "aside" if element.has("callout") => self.figure(element, depth, look),
            "nav" if self.loose() => self.flow(nodes, depth, look),
            "nav" => {
                self.note("Tables of contents: now plain lines", "");
                for item in element.elements() {
                    let level = item
                        .classes()
                        .find_map(|c| c.strip_prefix("table_of_contents-indent-")?.parse().ok())
                        .unwrap_or(0);
                    self.put_text("p", depth + level, item.text().trim());
                }
            }
            "div" if element.has("collection-content") => self.collection(element, depth),
            "div" if element.has("column-list") => {
                self.columns(element, depth, look);
            }
            "img" => {
                let name = element.attr("alt").unwrap_or_default();
                self.put_image(depth, element.attr("src").unwrap_or_default(), name);
            }
            "video" | "audio" | "iframe" | "embed" | "object" => {
                let source = element.tag("source").and_then(|e| e.attr("src"));
                let address = element.attr("src").or(element.attr("data")).or(source);
                match address {
                    Some(address) => self.put_target(depth, address, ""),
                    None => self.unknown(element, depth, look),
                }
            }
            "svg" => self.note("Drawings (SVG): left out", ""),
            "a" if self.loose() && element.tag("img").is_some() => {
                self.flow(nodes, depth, look);
                let address = element.attr("href").unwrap_or_default();
                if matches!(self.index.target(self.from, address), Target::Web(_)) {
                    self.put_target(depth, address, "");
                }
            }
            "a" => self.card(element, depth),
            "head" | "title" | "template" | "noscript" | "colgroup" | "col" | "link" | "meta" => {}
            tag if HOLDERS.contains(&tag) => self.flow(nodes, depth, look),
            _ => self.unknown(element, depth, look),
        }
    }

    fn columns(&mut self, element: &Element, depth: usize, look: &Look) {
        let columns: Vec<&Element> = element.elements().filter(|e| e.has("column")).collect();
        if depth > 0 || columns.len() < 2 {
            self.note("Columns inside other blocks: now one below the other", "");
            return self.flow(&element.children, depth, look);
        }
        let row = self.out.iter().filter_map(|block| block.col).map(|(row, ..)| row + 1).max().unwrap_or(0);
        for (at, column) in columns.iter().enumerate() {
            let start = self.out.len();
            self.flow(&column.children, 0, look);
            if self.out.len() == start {
                self.put_text("p", 0, "");
            }
            let width = column.attr("style").and_then(|style| style.split_once("width:"));
            let width = width.and_then(|(_, rest)| rest.trim().split('%').next()?.parse::<f64>().ok());
            let width = width.map_or(1000, |width| (width * 20.0) as usize).clamp(100, 10_000);
            for block in self.out[start..].iter_mut().filter(|block| block.depth == 0) {
                // Columns in a column are one below the other.
                block.col = Some((row, at.min(crate::columns::MOST_COLUMNS - 1), width));
            }
        }
    }

    /// Something newer than this importer. Its text stays.
    fn unknown(&mut self, element: &Element, depth: usize, look: &Look) {
        let what = format!("{} {}", element.tag, element.attr("class").unwrap_or_default());
        self.note("Blocks this app does not know: only their text is here", &what);
        self.flow(&element.children, depth, look);
    }

    fn item(&mut self, kind: &'static str, item: &Element, depth: usize, look: &Look) {
        let nodes = item.children.as_slice();
        match kind {
            "toggle" if item.elements().any(|e| e.tag == "details") => self.flow(nodes, depth, look),
            "todo" => {
                let is_box = |node: &Node| node.element().is_some_and(|e| e.has("checkbox"));
                let at = nodes.iter().position(is_box);
                let done = at.and_then(|at| nodes[at].element()).is_some_and(|e| e.has("checkbox-on"));
                self.texty("todo", &nodes[at.map_or(0, |at| at + 1)..], depth, look, done, false);
            }
            _ => self.texty(kind, nodes, depth, look, false, false),
        }
    }

    fn details(&mut self, element: &Element, depth: usize, look: &Look) {
        let at = element.children.iter().position(|n| n.element().is_some_and(|e| e.tag == "summary"));
        let summary = at.and_then(|at| element.children[at].element());
        let rest = &element.children[at.map_or(0, |at| at + 1)..];
        let style = summary.and_then(|e| e.attr("style")).unwrap_or_default();
        let sizes = [("1.875em", "h1"), ("1.5em", "h2"), ("1.25em", "h3")];
        let heading = sizes.iter().find(|(size, _)| style.contains(size)).map(|(_, kind)| *kind);
        let look = &summary.map_or(look.clone(), |e| colored(e, look));
        let (mut line, more) = self.lead(summary.map_or(&[], |e| e.children.as_slice()), look);
        trim(&mut line, true);
        if heading.is_some() {
            self.note("Headings that fold: now headings that are always open", "");
        }
        let closed = heading.is_none() && element.attr("open").is_none();
        self.put(heading.unwrap_or("toggle"), depth, line, false, closed);
        self.flow(more, depth + 1, &Look::default());
        self.flow(rest, depth + 1, &Look::default());
    }

    /// A quote or callout: its first paragraphs are its text, the rest is nested in it.
    fn boxed(&mut self, kind: &str, icon: &str, nodes: &[Node], depth: usize, look: &Look) {
        let (mut line, mut rest) = self.lead(nodes, look);
        trim(&mut line, true);
        while let Some((node, after)) = rest.split_first() {
            if !node.is_blank() {
                let Some(p) = node.element().filter(|e| e.tag == "p") else { break };
                if p.children.iter().any(|node| !is_inline(node)) {
                    break;
                }
                let (mut more, _) = self.lead(&p.children, &colored(p, look));
                trim(&mut more, false);
                if !line.is_empty() {
                    push(&mut line, "\n", &Look::default());
                }
                line.append(&mut more);
            }
            rest = after;
        }
        if kind == "callout" {
            self.put_callout(depth, icon, line);
        } else {
            self.put("quote", depth, line, false, false);
        }
        self.flow(rest, depth + 1, &Look::default());
    }

    fn figure(&mut self, element: &Element, depth: usize, look: &Look) {
        let caption = element.elements().find(|e| e.tag == "figcaption");
        let link = element.elements().find(|e| e.tag == "a");
        if element.has("callout") {
            let parts: Vec<&Element> = element.elements().collect();
            let with_icon = parts.len() > 1 && (parts[0].has("icon") || parts[0].class("icon").is_some());
            let icon = if with_icon { callout_icon(parts[0]) } else { String::new() };
            let skip = usize::from(with_icon);
            // Normally one element, which holds the text.
            match parts.get(skip..).unwrap_or_default() {
                [one] if one.tag == "div" => self.boxed("callout", &icon, &one.children, depth, look),
                _ => {
                    let from = parts.get(skip).and_then(|first| {
                        element.children.iter().position(|n| n.element() == Some(*first))
                    });
                    let nodes = &element.children[from.unwrap_or(element.children.len())..];
                    self.boxed("callout", &icon, nodes, depth, look);
                }
            }
            return;
        } else if element.has("link-to-page") {
            match link {
                Some(link) => {
                    let mut name = Vec::new();
                    // Without the page's icon, which it keeps by itself.
                    name.extend(link.children.iter().filter(|n| !n.element().is_some_and(|e| e.has("icon"))).cloned());
                    let address = link.attr("href").unwrap_or_default();
                    self.put_target(depth, address, &shown_text(&name, false));
                }
                None => self.flow(&element.children, depth, look),
            }
        } else if element.has("equation") || element.class("katex").is_some() {
            self.put_equation(depth, &latex(element));
        } else if let Some(card) = element.find(&|e| e.tag == "a" && e.has("bookmark")) {
            self.card(card, depth);
        } else if let Some(image) = element.tag("img") {
            let address = image.attr("src").or(link.and_then(|link| link.attr("href")));
            let name = caption.map(|e| e.text()).unwrap_or_default();
            self.put_image(depth, address.unwrap_or_default(), name.trim());
        } else if let Some(source) = element.class("source") {
            let link = if source.tag == "a" { Some(source) } else { source.tag("a") };
            match link {
                Some(link) => self.put_target(depth, link.attr("href").unwrap_or_default(), &link.text()),
                None => self.flow(&source.children, depth, look),
            }
        } else {
            let rest: Vec<Node> = element
                .children
                .iter()
                .filter(|n| n.element().is_none_or(|e| e.tag != "figcaption"))
                .cloned()
                .collect();
            self.flow(&rest, depth, look);
        }
        if let (Some(caption), Some(block)) = (caption, self.out.last_mut())
            && let Some(at) = block.data["use"].as_u64()
            && self.made.files[at as usize].picture
            && caption.find(&|e| e.tag == "a").is_none()
        {
            block.data["caption"] = json!(caption.text().trim());
            return;
        }
        if let Some(caption) = caption {
            let (line, rest) = self.lead(&caption.children, &Look { italic: true, ..look.clone() });
            if line.iter().any(|(text, _)| !text.trim().is_empty()) {
                self.put("p", depth, line, false, false);
            }
            self.flow(rest, depth, look);
        }
    }

    fn card(&mut self, link: &Element, depth: usize) {
        let address = link.attr("href").unwrap_or_default();
        let text = |class: &str| link.class(class).map(|e| e.text().trim().to_string());
        let title = text("bookmark-title").unwrap_or_else(|| shown_text(&link.children, false));
        let before = self.out.len();
        self.put_target(depth, address, &title);
        if let (Some(about), Some(block)) = (text("bookmark-description"), self.out.get_mut(before))
            && block.kind == "bookmark"
            && !about.is_empty()
        {
            block.data["description"] = json!(about);
        }
    }

    fn table(&mut self, element: &Element, depth: usize) {
        let mut lines = Vec::new();
        element.find_all(&|e| e.tag == "tr", &mut lines);
        let header = lines.first().is_some_and(|line| {
            line.elements().next().is_some() && line.elements().all(|cell| cell.tag == "th")
        });
        let styled = |e: &Element| {
            matches!(e.tag.as_str(), "strong" | "em" | "mark" | "del" | "code" | "b" | "i" | "a")
        };
        if lines.iter().any(|line| line.find(&styled).is_some()) {
            self.note("Formatting inside simple tables: only the text is here", "");
        }
        let rows: Vec<Vec<String>> = lines
            .iter()
            .map(|line| {
                line.elements().map(|cell| shown_text(&cell.children, false).trim().to_string()).collect()
            })
            .collect();
        self.put_table(depth, header, &rows);
    }

    // ---- text in a line ----

    fn inline(&mut self, node: &Node, next: Option<&Node>, look: &Look, line: &mut Line) {
        let element = match node {
            Node::Text(text) => return push(line, text, look),
            Node::Element(element) => element,
        };
        let mut look = colored(element, look);
        match element.tag.as_str() {
            "br" => {
                // Notion writes one too many before text with another look.
                let styled = next.and_then(Node::element).is_some_and(|e| {
                    matches!(e.tag.as_str(), "strong" | "em" | "mark" | "del")
                        || e.has("notion-text-equation-token")
                });
                if !styled {
                    push(line, "\n", &look);
                }
                return;
            }
            // Google Docs puts everything it copies into a <b> that says it is not bold.
            "strong" | "b" if !element.attr("style").is_some_and(|s| s.contains("normal")) => {
                look.bold = true;
            }
            "em" | "i" => look.italic = true,
            "u" | "ins" => look.underline = true,
            "del" | "s" | "strike" => look.strike = true,
            "code" | "kbd" => look.code = true,
            "time" => {
                let text = element.text();
                return push(line, text.trim_start_matches('@'), &look);
            }
            "img" => {
                self.note("Emojis of your own: only their name is here", "");
                return push(line, element.attr("alt").unwrap_or_default(), &look);
            }
            "span" if element.has("notion-text-equation-token") || element.has("katex") => {
                let text = latex(element);
                self.note(EQUATION, &text);
                look.code = true;
                return push(line, text.trim(), &look);
            }
            "span" if element.attr("style").is_some_and(|s| s.contains("border-bottom")) => {
                look.underline = true;
            }
            "a" => {
                let address = element.attr("href").unwrap_or_default();
                let after = self.link(address, &element.text(), &mut look);
                self.inlines(&element.children, &look, line);
                look.link.clear();
                return push(line, &after, &look);
            }
            _ => {}
        }
        self.inlines(&element.children, &look, line);
    }

    fn inlines(&mut self, nodes: &[Node], look: &Look, line: &mut Line) {
        for (i, node) in nodes.iter().enumerate() {
            self.inline(node, nodes.get(i + 1), look, line);
        }
    }

    /// Gives a piece of text its link. What cannot be a link is returned, to be put after it.
    pub fn link(&mut self, address: &str, text: &str, look: &mut Look) -> String {
        match self.index.target(self.from, address) {
            Target::Web(url) => look.link = url,
            Target::Page(uid) => look.link = format!("page:{uid}"),
            Target::Csv(table) => {
                if let Some(uid) = self.index.uid(Thing::Csv(table)) {
                    look.link = format!("page:{uid}");
                }
            }
            Target::File(entry) => {
                let name = super::percent(super::last_part(address));
                self.waiting.push((entry, name));
            }
            Target::Place => self.note("Links to a place in the same page: now plain text", text),
            Target::Unknown if address.is_empty() => {}
            Target::Unknown => {
                self.note("Links to something that is not in the export", address);
                if text.trim() != address {
                    return format!(" ({address})");
                }
            }
        }
        String::new()
    }
}

pub const EQUATION: &str = "Equations: kept as their LaTeX text";

fn position(index: &Index, stem: &str) -> usize {
    index.tables.iter().position(|table| table.stem == stem).unwrap_or(usize::MAX)
}

/// The page a link of a row goes to.
pub fn doc_of(index: &Index, from: &str, address: &str) -> Option<usize> {
    let web = address.contains("://");
    let thing = if web {
        let path = address.split(['?', '#']).next()?;
        super::id_at_end(super::last_part(path)).and_then(|id| index.ids.get(&id).copied())
    } else {
        index.find(from, &super::percent(address.split(['?', '#']).next()?))
    };
    match thing {
        Some(Thing::Doc(doc)) => Some(doc),
        _ => None,
    }
}

fn is_inline(node: &Node) -> bool {
    match node {
        Node::Text(_) => true,
        Node::Element(e) if e.tag == "a" => {
            !e.has("bookmark") && e.find(&|inner| !is_inline_tag(inner)).is_none()
        }
        Node::Element(e) => is_inline_tag(e),
    }
}

fn is_inline_tag(element: &Element) -> bool {
    INLINE.contains(&element.tag.as_str())
        || (element.tag == "img" && (element.has("icon") || element.has("notion-emoji") || element.has("custom-emoji")))
}

/// Notion marks colours with the classes `block-color-red` and `highlight-red_background`.
fn colored(element: &Element, look: &Look) -> Look {
    let mut look = look.clone();
    for class in element.classes() {
        let name = class.strip_prefix("block-color-").or(class.strip_prefix("highlight-"));
        match name {
            Some(name) if name.ends_with("_background") => look.mark = grid::color(name),
            Some(name) => look.ink = grid::color(name),
            None => {}
        }
    }
    // Text that was copied from other programs has its looks here.
    if let Some(style) = element.attr("style") {
        let style = style.to_ascii_lowercase().replace(' ', "");
        let has = |names: &[&str]| names.iter().any(|name| style.contains(name));
        if has(&["font-weight:normal", "font-weight:400"]) {
            look.bold = false;
        } else if has(&["font-weight:bold", "font-weight:6", "font-weight:7", "font-weight:8"]) {
            look.bold = true;
        }
        look.italic |= has(&["font-style:italic"]);
        look.strike |= has(&["text-decoration:line-through"]);
    }
    look
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn latex(element: &Element) -> String {
    let source = element.tag("annotation").map(|e| e.text());
    source.unwrap_or_else(|| element.text()).trim().to_string()
}

/// The emoji of an icon: its text, or an attribute in newer exports.
fn emoji(element: &Element) -> String {
    let text = element.text().trim().to_string();
    if !text.is_empty() {
        return text;
    }
    let holder = element.find(&|e| e.attr("data-emoji").is_some());
    let own = element.attr("data-emoji").or(holder.and_then(|e| e.attr("data-emoji")));
    own.unwrap_or_default().trim().to_string()
}

/// The link to a database above the first rows of it: the name is written as code.
fn is_preview_link(element: &Element) -> bool {
    element.tag == "a" && element.elements().any(|e| e.tag == "code") && {
        let address = element.attr("href").unwrap_or_default().to_ascii_lowercase();
        !address.contains("://") && (address.ends_with(".csv") || address.ends_with(".html"))
    }
}

fn is_small(element: &Element) -> bool {
    element.attr("style").is_some_and(|style| style.replace(' ', "").contains("font-size:0.7em"))
}

/// The databases that a `collection-content` or the body of a page only shows the first rows of.
fn preview_links(holder: &Element) -> impl Iterator<Item = &Element> {
    holder.elements().filter(|e| is_preview_link(e))
}

/// Where the links of all such databases of a page go.
pub fn previews(tree: &Element) -> Vec<String> {
    let mut holders = Vec::new();
    tree.find_all(&|e| e.tag == "div" && e.has("page-body"), &mut holders);
    tree.find_all(&|e| e.tag == "div" && e.has("collection-content"), &mut holders);
    let links = holders.into_iter().flat_map(preview_links);
    links.filter_map(|link| link.attr("href").map(str::to_string)).collect()
}

/// An emoji, or the one that is closest to the name of one of Notion's own icons.
fn callout_icon(element: &Element) -> String {
    let text = emoji(element);
    if !text.is_empty() {
        return text;
    }
    let name = element.tag("img").and_then(|e| e.attr("src")).unwrap_or_default().to_lowercase();
    let name = super::last_part(&name);
    let known = [("light", "💡"), ("alert", "⚠"), ("warning", "⚠"), ("exclamation", "⚠"), ("check", "✅")];
    known.iter().find(|(word, _)| name.contains(word)).map_or("ℹ", |(_, emoji)| emoji).to_string()
}

/// Text for a cell. A link to the web shows its address unless the text is the address.
fn shown_text(nodes: &[Node], list: bool) -> String {
    let mut out = String::new();
    push_shown(nodes, list, &mut out);
    out
}

fn push_shown(nodes: &[Node], list: bool, out: &mut String) {
    for (i, node) in nodes.iter().enumerate() {
        let element = match node {
            Node::Text(text) => {
                out.push_str(text);
                continue;
            }
            Node::Element(element) => element,
        };
        // Several people, pages or files stand side by side without anything between them.
        let follows = i > 0 && nodes[i - 1].element().is_some_and(|e| e.tag != "br");
        if list && follows && !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push_str(", ");
        }
        match element.tag.as_str() {
            "br" => out.push('\n'),
            "svg" => {}
            "time" => out.push_str(element.text().trim_start_matches('@')),
            "img" => out.push_str(element.attr("alt").unwrap_or_default()),
            "a" => {
                let mut text = String::new();
                push_shown(&element.children, list, &mut text);
                let address = element.attr("href").unwrap_or_default();
                let web = address.starts_with("http") || address.starts_with("mailto:");
                let bare = |a: &str| {
                    let a = a.trim().trim_end_matches('/');
                    a.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("mailto:").to_string()
                };
                if web && bare(&text) != bare(address) && !address.contains("notion.so/") {
                    text = if text.trim().is_empty() { address.into() } else { format!("{text} ({address})") };
                }
                out.push_str(&text);
            }
            _ if element.has("katex") || element.has("notion-text-equation-token") => {
                out.push_str(&latex(element));
            }
            "p" | "div" | "li" | "tr" => {
                if !out.is_empty() && !out.ends_with('\n') && !list {
                    out.push('\n');
                }
                push_shown(&element.children, list, out);
            }
            _ => push_shown(&element.children, list, out),
        }
    }
}

/// A cell of a database, or the value of a property.
fn read_cell(cell: &Element) -> Cell {
    if let Some(check) = cell.class("checkbox") {
        return Cell { check: Some(check.has("checkbox-on")), ..Cell::default() };
    }
    let mut found = Vec::new();
    cell.find_all(&|e| e.has("selected-value") || e.has("status-value"), &mut found);
    if !found.is_empty() {
        let tags = found.iter().map(|tag| {
            let tint = tag.classes().find_map(|c| c.strip_prefix("select-value-color-"));
            let name = tag.text().split_whitespace().collect::<Vec<_>>().join(" ");
            (name, tint.map_or(0, grid::color))
        });
        return Cell { tags: tags.filter(|(name, _)| !name.is_empty()).collect(), ..Cell::default() };
    }
    let mut out = Cell::plain(&shown_text(&cell.children, true));
    // The text outside of links and pictures.
    let rest: Vec<Node> = cell
        .children
        .iter()
        .filter(|node| node.element().is_none_or(|e| !matches!(e.tag.as_str(), "a" | "img")))
        .cloned()
        .collect();
    let only_links = shown_text(&rest, false).trim().trim_matches([',', ' ']).is_empty();
    let mut links = Vec::new();
    cell.find_all(&|e| e.tag == "a" || e.tag == "img", &mut links);
    if only_links {
        let address = |e: &&Element| e.attr("href").or(e.attr("src")).map(str::to_string);
        out.links = links.iter().filter_map(address).collect();
    }
    let styled = |e: &Element| {
        matches!(e.tag.as_str(), "strong" | "em" | "mark" | "del" | "code" | "b" | "i" | "u" | "a")
            || e.attr("style").is_some_and(|style| style.contains("border-bottom"))
    };
    if cell.find(&styled).is_some() {
        out.styled = cell.children.clone();
    }
    out
}

/// The pages that a cell links to, if every link in it leads to one.
pub fn find_docs(cell: &mut Cell, index: &Index, from: &str) {
    let docs: Vec<usize> =
        cell.links.iter().filter_map(|address| doc_of(index, from, address)).collect();
    if docs.len() == cell.links.len() {
        cell.docs = docs;
    }
}

#[derive(Default)]
pub struct Looked {
    pub title: String,
    pub icon: String,
    pub props: Vec<Prop>,
    pub empty: bool,
}

/// What the database needs to know about a page before any page is made.
pub fn look(tree: &Element) -> Looked {
    let mut out = Looked::default();
    let page = tree.tag("article").unwrap_or(tree);
    let header = page.elements().find(|e| e.tag == "header");
    let title = page.class("page-title").or_else(|| tree.tag("title"));
    out.title = title.map(|e| shown_text(&e.children, false)).unwrap_or_default();
    if let Some(icon) = page.class("page-header-icon") {
        let own = icon.tag("img").and_then(|e| {
            e.attr("alt").filter(|name| !name.is_empty() && !name.is_ascii()).or(e.attr("src"))
        });
        let own = own.unwrap_or_default();
        let text = emoji(icon);
        out.icon = if text.is_empty() { own.to_string() } else { text };
    }
    let mut has_files = false;
    if let Some(table) = header.and_then(|header| header.class("properties")) {
        let mut rows = Vec::new();
        table.find_all(&|e| e.tag == "tr", &mut rows);
        for row in rows {
            let cells: Vec<&Element> = row.elements().collect();
            let &[name, value, ..] = cells.as_slice() else { continue };
            let class = row.classes().find(|c| c.starts_with("property-row-")).unwrap_or_default();
            let (hint, other) = grid::hint(class);
            let mut links = Vec::new();
            value.find_all(&|e| e.tag == "a" || e.tag == "img", &mut links);
            has_files |= links.iter().any(|link| {
                let address = link.attr("href").or(link.attr("src")).unwrap_or_default();
                !address.contains("://") && !address.contains(".html") && !address.starts_with("mailto:")
            });
            out.props.push(Prop {
                name: shown_text(&name.children, false).trim().to_string(),
                hint,
                other,
                cell: read_cell(value),
            });
        }
    }
    let something = |e: &Element| {
        matches!(
            e.tag.as_str(),
            "img" | "hr" | "table" | "figure" | "pre" | "details" | "li" | "iframe" | "video" | "audio" | "input"
        )
    };
    let filled = |e: &Element| !e.text().trim().is_empty() || something(e) || e.find(&something).is_some();
    let outside = page.elements().filter(|e| e.tag != "header").any(filled);
    let above = header.is_some_and(|header| {
        header.class("page-cover-image").is_some()
            || header.class("page-description").is_some_and(|e| !e.text().trim().is_empty())
    });
    out.empty = !outside && !above && !has_files;
    out
}
