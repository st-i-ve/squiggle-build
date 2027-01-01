//! Word's .docx: the text, headings, lists, tables, links, pictures and footnotes of
//! `word/document.xml`. How things are laid out on paper is left out.

use std::collections::HashMap;

use super::html::{Element, Node};
use super::page::{EQUATION, Line, Look, Maker, push};
use super::{Target, Thing, folder, grid, join, last_part};

#[derive(Default)]
struct Style {
    name: String,
    based_on: String,
    list: Option<(String, usize)>,
    outline: Option<usize>,
}

#[derive(Default)]
pub struct Word {
    styles: HashMap<String, Style>,
    /// Whether a level of a list has numbers.
    lists: HashMap<(String, usize), bool>,
    links: HashMap<String, String>,
    footnotes: Element,
}

fn value<'a>(element: &'a Element, tag: &str) -> Option<&'a str> {
    element.elements().find(|e| e.tag == tag)?.attr("w:val")
}

fn child<'a>(element: &'a Element, tag: &str) -> Option<&'a Element> {
    element.elements().find(|e| e.tag == tag)
}

/// The list and its level.
fn list_of(properties: &Element) -> Option<(String, usize)> {
    let list = child(properties, "w:numpr")?;
    let level = value(list, "w:ilvl").and_then(|level| level.parse().ok()).unwrap_or(0);
    Some((value(list, "w:numid")?.to_string(), level))
}

fn outline_of(properties: &Element) -> Option<usize> {
    value(properties, "w:outlinelvl")?.parse().ok().filter(|level| *level < 9)
}

fn all<'a>(element: &'a Element, tag: &str) -> Vec<&'a Element> {
    let mut out = Vec::new();
    element.find_all(&|e| e.tag == tag, &mut out);
    out
}

impl Word {
    pub fn new(styles: &Element, lists: &Element, links: &Element, footnotes: Element) -> Word {
        let mut word = Word { footnotes, ..Word::default() };
        for style in all(styles, "w:style") {
            let properties = child(style, "w:ppr");
            let new = Style {
                name: value(style, "w:name").unwrap_or_default().to_lowercase(),
                based_on: value(style, "w:basedon").unwrap_or_default().to_string(),
                list: properties.and_then(list_of),
                outline: properties.and_then(outline_of),
            };
            word.styles.insert(style.attr("w:styleid").unwrap_or_default().to_string(), new);
        }
        let mut kinds = HashMap::new();
        for list in all(lists, "w:abstractnum") {
            for level in list.elements().filter(|e| e.tag == "w:lvl") {
                let numbered = value(level, "w:numfmt").is_some_and(|f| !matches!(f, "bullet" | "none"));
                let at: usize = level.attr("w:ilvl").and_then(|at| at.parse().ok()).unwrap_or(0);
                kinds.insert((list.attr("w:abstractnumid").unwrap_or_default(), at), numbered);
            }
        }
        for list in all(lists, "w:num") {
            let kind = value(list, "w:abstractnumid").unwrap_or_default();
            for ((_, level), numbered) in kinds.iter().filter(|((id, _), _)| *id == kind) {
                let id = list.attr("w:numid").unwrap_or_default().to_string();
                word.lists.insert((id, *level), *numbered);
            }
        }
        for link in all(links, "relationship") {
            let part = |name: &str| link.attr(name).unwrap_or_default().to_string();
            word.links.insert(part("id"), part("target"));
        }
        word
    }

    /// A style and those it is based on.
    fn styles_of(&self, id: &str) -> impl Iterator<Item = &Style> {
        let mut next = self.styles.get(id);
        std::iter::from_fn(move || {
            let style = next?;
            next = self.styles.get(&style.based_on);
            Some(style)
        })
        .take(10)
    }
}

const HEADINGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];

/// What the text of a paragraph points to.
#[derive(Default)]
struct Found<'a> {
    footnotes: Vec<String>,
    /// Text boxes, which come after the paragraph they hang on.
    boxes: Vec<&'a Element>,
}

impl Maker<'_> {
    pub fn word(&mut self, word: &Word, page: &Element) {
        let Some(body) = page.tag("w:body") else {
            self.put_text("p", 0, "There is no text in this file");
            return;
        };
        let base = folder(self.from).to_string();
        let index = self.index;
        for (part, what) in [
            ("comments.xml", "Comments in Word files: left out"),
            ("endnotes.xml", "Endnotes in Word files: left out"),
        ] {
            if index.paths.contains_key(&format!("{base}/{part}")) {
                self.note(what, "");
            }
        }
        let mut found = Found::default();
        self.word_blocks(word, body, &mut found);
        if found.footnotes.is_empty() {
            return;
        }
        self.put_data("divider", 0, serde_json::Value::Null);
        for (i, id) in found.footnotes.iter().enumerate() {
            let note = word.footnotes.find(&|e| e.tag == "w:footnote" && e.attr("w:id") == Some(id));
            let mut line = Line::new();
            push(&mut line, &format!("[{}] ", i + 1), &Look::default());
            if let Some(note) = note {
                for part in all(note, "w:p") {
                    self.word_line(word, part, &Look::default(), &mut line, &mut Found::default());
                }
            }
            self.put("p", 0, line, false, false);
        }
    }

    fn word_blocks<'a>(&mut self, word: &Word, holder: &'a Element, found: &mut Found<'a>) {
        for element in holder.elements() {
            match element.tag.as_str() {
                "w:p" => self.word_paragraph(word, element, found),
                "w:tbl" => self.word_table(word, element, found),
                "w:sectpr" | "w:sdtpr" | "w:sdtendpr" | "w:del" | "w:movefrom" => {}
                _ => self.word_blocks(word, element, found),
            }
        }
    }

    fn word_paragraph<'a>(&mut self, word: &Word, element: &'a Element, found: &mut Found<'a>) {
        let empty = Element::default();
        let properties = child(element, "w:ppr").unwrap_or(&empty);
        let id = value(properties, "w:pstyle").unwrap_or_default();
        let named = |names: &[&str]| word.styles_of(id).any(|s| names.contains(&s.name.as_str()));

        let heading = word.styles_of(id).find_map(|style| {
            let level = style.name.strip_prefix("heading ").and_then(|n| n.parse::<usize>().ok());
            level.or((style.name == "title").then_some(1)).or(style.outline.map(|n| n + 1))
        });
        let heading = outline_of(properties).map(|level| level + 1).or(heading).filter(|n| *n > 0);
        let list = list_of(properties).or_else(|| word.styles_of(id).find_map(|s| s.list.clone()));
        // The list 0 takes a paragraph out of the list of its style.
        let list = list.filter(|(list, _)| list != "0");

        let mut line = Line::new();
        self.word_line(word, element, &Look::default(), &mut line, found);
        let blank = line.iter().all(|(text, _)| text.trim().is_empty());
        let (kind, depth) = if let Some(level) = heading {
            for (_, look) in &mut line {
                look.bold = false; // A heading is bold anyway.
            }
            (HEADINGS[level.min(6) - 1], 0)
        } else if let Some((list, level)) = list {
            let numbered = word.lists.get(&(list, level)).copied().unwrap_or(false);
            (if numbered { "numbered" } else { "bullet" }, level)
        } else if named(&["list bullet"]) {
            ("bullet", 0)
        } else if named(&["list number"]) {
            ("numbered", 0)
        } else if named(&["quote", "intense quote", "block text"]) {
            ("quote", 0)
        } else {
            ("p", 0)
        };
        // Empty lines are how Word makes space.
        if blank {
            self.put_waiting(depth);
        } else {
            self.put(kind, depth, line, false, false);
        }
        for inner in std::mem::take(&mut found.boxes) {
            self.word_blocks(word, inner, found);
        }
    }

    fn word_table<'a>(&mut self, word: &Word, table: &'a Element, found: &mut Found<'a>) {
        let mut rows = Vec::new();
        let mut header = false;
        let mut lines: Vec<&Element> = Vec::new();
        for element in table.elements() {
            match element.tag.as_str() {
                "w:tr" => lines.push(element),
                "w:sdt" => lines.extend(all(element, "w:tr")),
                _ => {}
            }
        }
        for (i, row) in lines.into_iter().enumerate() {
            header |= i == 0 && row.find(&|e| e.tag == "w:tblheader").is_some();
            let mut cells = Vec::new();
            let mut open: Vec<&Element> = row.elements().collect();
            open.reverse();
            while let Some(element) = open.pop() {
                match element.tag.as_str() {
                    "w:tc" => {
                        let mut text = Vec::new();
                        for part in all(element, "w:p") {
                            let mut line = Line::new();
                            self.word_line(word, part, &Look::default(), &mut line, found);
                            text.push(line.iter().map(|(text, _)| text.as_str()).collect::<String>());
                        }
                        found.boxes.clear(); // Their paragraphs were among those of the cell.
                        cells.push(text.join("\n").trim().to_string());
                        // Cells that were joined are empty ones here.
                        let wide = child(element, "w:tcpr").and_then(|p| value(p, "w:gridspan"));
                        let wide: usize = wide.and_then(|wide| wide.parse().ok()).unwrap_or(1);
                        cells.extend(std::iter::repeat_n(String::new(), wide.clamp(1, 64) - 1));
                    }
                    "w:sdt" | "w:sdtcontent" => {
                        let from = open.len();
                        open.extend(element.elements());
                        open[from..].reverse();
                    }
                    _ => {}
                }
            }
            rows.push(cells);
        }
        self.put_table(0, header, &rows);
        self.put_waiting(0);
    }

    fn word_line<'a>(
        &mut self,
        word: &Word,
        element: &'a Element,
        look: &Look,
        line: &mut Line,
        found: &mut Found<'a>,
    ) {
        let look = &match child(element, "w:rpr") {
            Some(properties) => with_look(properties, look),
            None => look.clone(),
        };
        for inner in element.elements() {
            match inner.tag.as_str() {
                "w:t" => {
                    for node in &inner.children {
                        if let Node::Text(text) = node {
                            push(line, text, look);
                        }
                    }
                }
                "w:tab" => push(line, "\t", look),
                "w:br" if inner.attr("w:type").is_some_and(|kind| kind != "textwrapping") => {}
                "w:br" | "w:cr" => push(line, "\n", look),
                "w:nobreakhyphen" => push(line, "-", look),
                "w:sym" => self.note("Symbols from Word's own fonts: left out", ""),
                "w:hyperlink" => {
                    let mut look = look.clone();
                    let address = inner.attr("r:id").and_then(|id| word.links.get(id));
                    let mut after = String::new();
                    if let Some(address) = address {
                        after = self.link(address, "", &mut look);
                    }
                    self.word_line(word, inner, &look, line, found);
                    push(line, &after, &Look::default());
                }
                "w:footnotereference" => {
                    found.footnotes.push(inner.attr("w:id").unwrap_or_default().to_string());
                    push(line, &format!("[{}]", found.footnotes.len()), look);
                }
                "a:blip" => self.word_picture(word, inner.attr("r:embed")),
                "v:imagedata" => self.word_picture(word, inner.attr("r:id")),
                "w:txbxcontent" => found.boxes.push(inner),
                "m:omath" => {
                    let text: String = all(inner, "m:t").iter().map(|e| e.text()).collect();
                    self.note(EQUATION, &text);
                    push(line, &text, &Look { code: true, ..look.clone() });
                }
                "w:del" | "w:movefrom" => {
                    self.note("Text that was deleted with \"Track changes\" on: left out", "");
                }
                // The same again for older programs.
                "mc:fallback" | "w:ppr" | "w:rpr" | "w:instrtext" => {}
                _ => self.word_line(word, inner, look, line, found),
            }
        }
    }

    fn word_picture(&mut self, word: &Word, id: Option<&str>) {
        let Some(address) = id.and_then(|id| word.links.get(id)) else { return };
        let path = match address.strip_prefix('/') {
            // From the top of the .docx, not of the folder it is in.
            Some(path) => join(folder(folder(self.from)), path),
            None => join(folder(self.from), address),
        };
        match self.index.paths.get(&path) {
            Some(Thing::File(entry)) => {
                let name = last_part(&path).to_string();
                self.waiting.push((*entry, name));
            }
            _ if matches!(self.index.target(self.from, address), Target::Web(_)) => {
                self.note("Pictures on the web: left out, because this app loads nothing from the web", address);
            }
            _ => self.note("Pictures that are not in the file", address),
        }
    }
}

fn with_look(properties: &Element, look: &Look) -> Look {
    let mut look = look.clone();
    let on = |tag: &str, old: bool| match child(properties, tag) {
        Some(e) => !e.attr("w:val").is_some_and(|v| matches!(v, "0" | "false" | "none" | "off")),
        None => old,
    };
    look.bold = on("w:b", look.bold);
    look.italic = on("w:i", look.italic);
    look.strike = on("w:strike", look.strike);
    // The line under a link comes with the link.
    look.underline = look.link.is_empty() && on("w:u", look.underline);
    if let Some(name) = value(properties, "w:highlight") {
        look.mark = grid::color(&name.to_lowercase().replace("dark", ""));
    }
    look
}
