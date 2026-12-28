//! Blocks as Markdown and back. What is written here, the importer reads as the same blocks.

use std::collections::HashSet;

use notes_model::database::Database;
use notes_model::import::blocks_from_markdown;
use notes_sync::text::Rich;
use notes_sync::{files, new_uid};
use serde_json::{Value, json};

/// Kinds that Markdown has. All others are shown as "(kind) text".
const KINDS: [&str; 12] = [
    "p", "h1", "h2", "h3", "h4", "h5", "h6", "bullet", "numbered", "todo", "quote", "code",
];
/// What Markdown cannot say. It stays on the words that stay.
const LOOKS: [&str; 6] = ["ink", "mark", "u", "comments", "note", "tex"];

/// Links to pages look like "page:<id>". The importer only takes real addresses.
const PAGE: &str = "](page:";
const STAND_IN: &str = "https://page.invalid/";

/// One block the way people and programs see it.
#[derive(Debug)]
pub struct Shown {
    pub id: String,
    /// `<start of the id>@<hash of what is in it>`
    pub reference: String,
    pub kind: String,
    pub depth: usize,
    pub markdown: String,
    /// Of a table or database.
    pub rows: Option<Value>,
}

/// Changes as soon as anything in the block changes.
pub fn hash(value: &Value) -> String {
    files::hash_text(&value.to_string())[..6].to_string()
}

/// How much of each id is needed to tell them apart.
pub fn short(ids: &[&str]) -> usize {
    let differ = |length: &usize| {
        let mut seen = HashSet::new();
        ids.iter().all(|id| seen.insert(id.get(..*length).unwrap_or(id)))
    };
    (6..32).find(differ).unwrap_or(32)
}

pub fn cut(id: &str, length: usize) -> &str {
    id.get(..length).unwrap_or(id)
}

pub fn blocks(page: &Value) -> &[Value] {
    page["blocks"].as_array().map(Vec::as_slice).unwrap_or_default()
}

pub fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub fn show(page: &Value) -> Vec<Shown> {
    let blocks = blocks(page);
    let ids: Vec<&str> = blocks.iter().map(|block| text_of(block, "id")).collect();
    let length = short(&ids);
    let mut numbers = [0usize; 32];
    let mut out = Vec::new();
    for block in blocks {
        let depth = block["depth"].as_u64().unwrap_or(0).min(31) as usize;
        let kind = text_of(block, "type");
        numbers[depth + 1..].fill(0);
        numbers[depth] = if kind == "numbered" { numbers[depth] + 1 } else { 0 };
        let id = text_of(block, "id");
        let (markdown, rows) = write(block, numbers[depth]);
        out.push(Shown {
            id: id.into(),
            reference: format!("{}@{}", cut(id, length), hash(block)),
            kind: kind.into(),
            depth,
            markdown,
            rows,
        });
    }
    out
}

fn write(block: &Value, number: usize) -> (String, Option<Value>) {
    let kind = text_of(block, "type");
    let data = &block["data"];
    let line = || inline(&block["text"]);
    let one_line = || line().replace('\n', "<br>");
    let text = match kind {
        "p" => start_escaped(&one_line()),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = kind[1..].parse().unwrap_or(1);
            format!("{} {}", "#".repeat(level), one_line())
        }
        "bullet" => format!("- {}", one_line()),
        "numbered" => format!("{number}. {}", one_line()),
        "todo" => format!("- [{}] {}", if block["done"] == true { "x" } else { " " }, one_line()),
        "quote" => format!("> {}", one_line()),
        "code" => {
            let code = Rich::read(&block["text"]).text();
            let mut fence = "```".to_string();
            while code.contains(&fence) {
                fence.push('`');
            }
            let language = Some(text_of(data, "lang")).filter(|lang| *lang != "plain");
            format!("{fence}{}\n{code}\n{fence}", language.unwrap_or_default())
        }
        "divider" => "---".into(),
        "table" => return table(data),
        "database" => return database(data),
        "bookmark" => format!("(bookmark) {} {}", text_of(data, "title"), text_of(data, "url")),
        "page" => format!("(page) page:{}", text_of(data, "page")),
        _ if block["text"].is_array() => format!("({kind}) {}", one_line()),
        _ => {
            let parts = ["name", "title", "caption", "url"].map(|key| text_of(data, key));
            format!("({kind}) {}", parts.join(" ").trim())
        }
    };
    (text, None)
}

/// A formatted text as Markdown.
fn inline(spans: &Value) -> String {
    let mut out = String::new();
    for span in spans.as_array().into_iter().flatten() {
        let text = text_of(span, "t");
        let on = |key: &str| span[key] == true;
        // Marks have to touch the words.
        let core = text.trim();
        let marked = ["b", "i", "s", "code"].into_iter().any(on) || span["link"].is_string();
        if core.is_empty() || !marked {
            escape(text, &mut out);
            continue;
        }
        let from = text.len() - text.trim_start().len();
        out.push_str(&text[..from]);
        let mut part = String::new();
        if on("code") {
            let fence = if core.contains('`') { "``" } else { "`" };
            part = format!("{fence}{core}{fence}");
        } else {
            escape(core, &mut part);
        }
        for (key, mark) in [("i", "*"), ("b", "**"), ("s", "~~")] {
            if on(key) {
                part = format!("{mark}{part}{mark}");
            }
        }
        if let Some(link) = span["link"].as_str() {
            part = format!("[{part}]({link})");
        }
        out.push_str(&part);
        out.push_str(&text[from + core.len()..]);
    }
    out
}

fn escape(text: &str, out: &mut String) {
    for (at, c) in text.char_indices() {
        let rest = &text[at..];
        let next = rest[c.len_utf8()..].chars().next();
        let special = match c {
            '`' | '*' => true,
            '\\' => next.is_some_and(|c| c.is_ascii_punctuation()),
            '_' => !out.chars().next_back().is_some_and(char::is_alphanumeric),
            '~' | '=' => next == Some(c),
            '[' => {
                let starts = ["[[", "[^", "[!", "[ ]", "[x]", "[X]"].iter().any(|s| rest.starts_with(s));
                starts || ["](", "][", "]:"].iter().any(|end| rest.contains(end))
            }
            '<' => next.is_some_and(|c| c.is_alphanumeric() || "/!".contains(c)),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
    }
}

/// A paragraph that starts like a heading or a list is still a paragraph.
fn start_escaped(text: &str) -> String {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let after = &text[digits..];
    let item = |text: &str| ["- ", "+ "].iter().any(|mark| text.starts_with(mark)) || text == "-";
    if digits > 0 && after.starts_with(['.', ')']) {
        format!("{}\\{after}", &text[..digits])
    } else if digits == 0 && (text.starts_with(['#', '>', '|', '$']) || item(text) || text == "---") {
        format!("\\{text}")
    } else {
        text.into()
    }
}

fn grid(columns: &[String], rows: &[(String, Vec<String>)]) -> (String, Value) {
    let cell = |text: &str| text.replace('|', "\\|").replace('\n', "<br>");
    let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let names = std::iter::once("row".to_string()).chain(columns.iter().map(|name| cell(name)));
    let mut out = vec![line(names.collect()), line(vec!["---".into(); columns.len() + 1])];
    let mut list = Vec::new();
    for (reference, cells) in rows {
        let all = std::iter::once(reference.clone()).chain(cells.iter().map(|text| cell(text)));
        out.push(line(all.collect()));
        let cells: Vec<Value> = columns
            .iter()
            .zip(cells)
            .map(|(name, text)| json!({ "column": name, "text": text }))
            .collect();
        list.push(json!({ "ref": reference, "cells": cells }));
    }
    (out.join("\n"), Value::Array(list))
}

fn database(data: &Value) -> (String, Option<Value>) {
    let db = Database::read(data);
    let columns: Vec<String> = db.properties.iter().map(|p| p.name.clone()).collect();
    let raw = data["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    let rows: Vec<(String, Vec<String>)> = db
        .rows
        .iter()
        .map(|row| {
            let own = raw.iter().find(|raw| raw["id"] == row.id).unwrap_or(&Value::Null);
            let cells = db.properties.iter().map(|property| row.text(property)).collect();
            (format!("{}@{}", row.id, hash(own)), cells)
        })
        .collect();
    let (text, rows) = grid(&columns, &rows);
    (format!("(database) {}\n{text}", db.name), Some(rows))
}

/// A cell of a simple table.
pub fn cell(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(_) => Rich::read(value).text(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The names of the columns of a simple table, and whether its first row has them.
pub fn table_columns(data: &Value) -> (Vec<String>, bool) {
    let rows = data["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    let cells = |row: &Value| row["cells"].as_array().map_or(0, Vec::len);
    let width = rows.iter().map(cells).max().unwrap_or(0);
    let width = width.max(data["columns"].as_array().map_or(0, Vec::len));
    let header = data["header"] != false && !rows.is_empty();
    let name = |at: usize| {
        let name = if header { cell(&rows[0]["cells"][at]) } else { String::new() };
        if name.trim().is_empty() { (at + 1).to_string() } else { name }
    };
    ((0..width).map(name).collect(), header)
}

fn table(data: &Value) -> (String, Option<Value>) {
    let (columns, header) = table_columns(data);
    let rows = data["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    let ids: Vec<&str> = rows.iter().map(|row| text_of(row, "id")).collect();
    let length = short(&ids);
    let rows: Vec<(String, Vec<String>)> = rows
        .iter()
        .skip(usize::from(header))
        .map(|row| {
            let reference = format!("{}@{}", cut(text_of(row, "id"), length), hash(row));
            (reference, (0..columns.len()).map(|at| cell(&row["cells"][at])).collect())
        })
        .collect();
    let (text, rows) = grid(&columns, &rows);
    (format!("(table)\n{text}"), Some(rows))
}

// ---- reading ----

pub fn read(text: &str) -> Vec<Value> {
    let text = text.replace(PAGE, &format!("]({STAND_IN}"));
    let mut blocks = blocks_from_markdown(&text, &mut new_uid);
    for block in &mut blocks {
        for span in block["text"].as_array_mut().into_iter().flatten() {
            if let Some(id) = span["link"].as_str().and_then(|link| link.strip_prefix(STAND_IN)) {
                span["link"] = format!("page:{id}").into();
            }
        }
    }
    blocks
}

/// The block with new text, and blocks to put below it if the text has more than one.
pub fn edit(old: &Value, text: &str) -> Result<Vec<Value>, String> {
    let kind = text_of(old, "type");
    if !old["text"].is_array() {
        return Err(match kind {
            "table" | "database" => "Use \"notes row add\" and \"notes row set\" for this one".into(),
            _ => format!("A block of the kind \"{kind}\" has no text to edit"),
        });
    }
    let was = Rich::read(&old["text"]);
    let looks = |text: Rich| {
        let mut text = text;
        text.keep_looks(&was, &LOOKS);
        let mut spans = text.to_value();
        // An equation is kept beside its text. If the text was changed, it is only text.
        let same = |span: &Value| {
            let mut old = old["text"].as_array().into_iter().flatten();
            old.any(|old| old["tex"] == span["tex"] && old["t"] == span["t"])
        };
        for span in spans.as_array_mut().into_iter().flatten() {
            if !same(span)
                && let Some(span) = span.as_object_mut()
            {
                span.remove("tex");
            }
        }
        spans
    };
    let mut new = old.clone();
    if kind == "code" && !text.trim_start().starts_with("```") {
        new["text"] = looks(Rich::plain(text.trim_end_matches('\n')));
        return Ok(vec![new]);
    }
    if !KINDS.contains(&kind) {
        let text = text.strip_prefix(&format!("({kind}) ")).unwrap_or(text);
        // Only quotes can hold several lines, and what starts like a list is only text.
        let quote = read(&format!("> {}", start_escaped(&text.trim().replace('\n', "<br>"))));
        new["text"] = looks(quote.first().map_or(Rich::default(), |block| Rich::read(&block["text"])));
        return Ok(vec![new]);
    }
    let mut blocks = read(text);
    let depth = old["depth"].as_u64().unwrap_or(0);
    for block in &mut blocks {
        let deeper = (block["depth"].as_u64().unwrap_or(0) + depth).min(8);
        if deeper > 0 {
            block["depth"] = deeper.into();
        }
    }
    if blocks.is_empty() {
        new["text"] = json!([]);
        return Ok(vec![new]);
    }
    let first = blocks[0].clone();
    if !first["text"].is_array() {
        return Err("This text does not make a text block. Add it with \"notes append\"".into());
    }
    new["text"] = looks(Rich::read(&first["text"]));
    let map = new.as_object_mut().ok_or("This block is damaged")?;
    if first["type"] != kind {
        map.insert("type".into(), first["type"].clone());
        map.remove("data");
    }
    for key in ["data", "done"] {
        if let Some(value) = first.get(key) {
            map.insert(key.into(), value.clone());
        } else if key == "done" {
            map.remove(key);
        }
    }
    blocks[0] = new;
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there_and_back(block: Value) {
        let mut block = block;
        block["id"] = new_uid().into();
        let page = json!({ "blocks": [block] });
        let shown = show(&page).remove(0).markdown;
        let mut back = read(&shown);
        assert_eq!(back.len(), 1, "{shown}");
        back[0]["id"] = block["id"].clone();
        assert_eq!(back[0], block, "{shown}");
        assert_eq!(edit(&block, &shown).unwrap(), [block], "{shown}");
    }

    #[test]
    fn markdown_means_the_same_blocks() {
        for text in ["plain", "2 * 3 * 4", "snake_case and _this_", "# no heading", "- no list", "[x] y", "<div> a <b>", "[a]: b", "[[wiki]]",
            "1. no number", "[a](b) and [c]", "a \\ b \\* c", "`tick`", "> x", "| a |", "~~x~~", "1 == 2"] {
            there_and_back(json!({ "type": "p", "text": [{ "t": text }] }));
            there_and_back(json!({ "type": "todo", "done": true, "text": [{ "t": text }] }));
            there_and_back(json!({ "type": "h2", "text": [{ "t": text }] }));
        }
        there_and_back(json!({ "type": "p", "text": [{ "t": "a " }, { "t": "bold", "b": true },
            { "t": " and " }, { "t": "x*y", "i": true }, { "t": " in " }, { "t": "co*de", "code": true },
            { "t": " with " }, { "t": "a link", "link": "https://example.org/a" }, { "t": " or " },
            { "t": "a page", "link": "page:0123456789abcdef0123456789abcdef" }] }));
        there_and_back(json!({ "type": "quote", "text": [{ "t": "one\ntwo" }] }));
        there_and_back(json!({ "type": "code", "data": { "lang": "rust" }, "text": [{ "t": "let a = 1;\n  b" }] }));
    }

    #[test]
    fn edits_keep_what_markdown_cannot_say() {
        let old = json!({ "id": new_uid(), "type": "toggle", "closed": true, "depth": 2, "new": 5,
            "text": [{ "t": "red", "ink": "red" }, { "t": " fox" }] });
        let new = edit(&old, "(toggle) red **dog**").unwrap();
        assert_eq!(new.len(), 1);
        assert_eq!(new[0]["text"], json!([{ "t": "red", "ink": "red" }, { "t": " " }, { "t": "dog", "b": true }]));
        assert_eq!((&new[0]["type"], &new[0]["new"], &new[0]["depth"]), (&json!("toggle"), &json!(5), &json!(2)));
        let old = json!({ "id": new_uid(), "type": "p", "depth": 1, "text": [{ "t": "milk" }] });
        let new = edit(&old, "- [ ] milk\n- [ ] eggs").unwrap();
        assert_eq!((&new[0]["id"], &new[0]["type"], &new[0]["done"]), (&old["id"], &json!("todo"), &json!(false)));
        assert_eq!((&new[1]["type"], &new[1]["depth"]), (&json!("todo"), &json!(1)));
        assert!(edit(&json!({ "type": "divider" }), "x").is_err());
    }
}
