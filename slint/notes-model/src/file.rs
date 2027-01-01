//! The page file: the same JSON shape as `shared/doc.json`, with more kinds of blocks.

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::canvas::Canvas;
use crate::columns::Col;
use crate::notes::NOTE_CHAR;
use crate::text::{BOLD, CODE, COLORS, ITALIC, STRIKE, Style, Text, UNDERLINE};
use crate::text::{comment, comments_of, note, note_of};
use crate::text::{ATOM, ink, ink_of, link, link_of, mark, mark_of, math, math_of};
use crate::{Block, Doc, Kind, MAX_DEPTH};

const NAMES: [(Kind, &str); 24] = [
    (Kind::P, "p"),
    (Kind::H1, "h1"),
    (Kind::H2, "h2"),
    (Kind::H3, "h3"),
    (Kind::H4, "h4"),
    (Kind::H5, "h5"),
    (Kind::H6, "h6"),
    (Kind::Bullet, "bullet"),
    (Kind::Numbered, "numbered"),
    (Kind::Todo, "todo"),
    (Kind::Toggle, "toggle"),
    (Kind::Quote, "quote"),
    (Kind::Callout, "callout"),
    (Kind::Code, "code"),
    (Kind::Equation, "equation"),
    (Kind::Divider, "divider"),
    (Kind::Image, "image"),
    (Kind::File, "file"),
    (Kind::Bookmark, "bookmark"),
    (Kind::Page, "page"),
    (Kind::Table, "table"),
    (Kind::Database, "database"),
    (Kind::Contents, "contents"),
    (Kind::Crumbs, "breadcrumb"),
];

/// The type of the block that holds the whiteboard.
const BOARD: &str = "whiteboard";
/// Its `uid`. The same on every device, so that two boards made for one page become one.
const BOARD_UID: &str = "00000000000000000000000000000b0a";

#[derive(Serialize, Deserialize)]
struct FilePage {
    title: String,
    /// Looked at one by one, so that a block we do not understand spoils nothing else.
    blocks: Vec<Value>,
    /// See `Doc::sync`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sync: String,
    /// See `Doc::meta`.
    #[serde(flatten)]
    meta: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct FileBlock {
    /// See `Block::uid`.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    id: Value,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    depth: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    done: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    col: Option<FileCol>,
    #[serde(default, skip_serializing_if = "is_false")]
    closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<Vec<FileSpan>>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    data: Value,
}

/// See `Col`.
#[derive(Serialize, Deserialize)]
struct FileCol {
    row: String,
    at: u8,
    width: u16,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct FileSpan {
    t: String,
    #[serde(skip_serializing_if = "is_false")]
    b: bool,
    #[serde(skip_serializing_if = "is_false")]
    i: bool,
    #[serde(skip_serializing_if = "is_false")]
    u: bool,
    #[serde(skip_serializing_if = "is_false")]
    s: bool,
    #[serde(skip_serializing_if = "is_false")]
    code: bool,
    /// Text colour and highlight, by name.
    #[serde(skip_serializing_if = "String::is_empty")]
    ink: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    mark: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    link: String,
    /// The ids of the comments and the footnote that belong here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    comments: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    note: String,
    /// An equation in the text. `t` then holds it as `$LaTeX$`, for programs that do not know it.
    #[serde(skip_serializing_if = "String::is_empty")]
    tex: String,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

fn color(name: &str) -> u32 {
    COLORS.iter().position(|known| *known == name).map_or(0, |i| i as u32 + 1)
}

fn color_name(color: u32) -> String {
    let name = (color as usize).checked_sub(1).and_then(|i| COLORS.get(i));
    name.map_or(String::new(), |name| name.to_string())
}

fn read_span(span: &FileSpan) -> Style {
    let flags =
        [(span.b, BOLD), (span.i, ITALIC), (span.u, UNDERLINE), (span.s, STRIKE), (span.code, CODE)];
    let flags = flags.iter().filter(|(on, _)| *on).fold(0, |all, (_, flag)| all | flag);
    // Only addresses that may be opened: a page file can come from anywhere.
    let url = crate::markdown::address(&span.link).unwrap_or_default();
    let colors = ink(color(&span.ink)) | mark(color(&span.mark));
    let link = if span.tex.is_empty() { link(&url) } else { math(&span.tex) };
    flags | colors | link | comment(&span.comments) | note(&span.note)
}

/// `Doc::new` replaces names that are missing or used twice.
fn uid(value: &Value) -> Rc<str> {
    value.as_str().unwrap_or_default().into()
}

/// `None` if this is not a block we know.
pub(crate) fn read_block(value: &Value) -> Option<Block> {
    let block = FileBlock::deserialize(value).ok()?;
    let kind = NAMES.iter().find(|(_, name)| *name == block.kind)?.0;
    let text = join(block.text.unwrap_or_default());
    let mut new = Block::new(kind, text);
    new.depth = block.depth.min(MAX_DEPTH);
    new.done = block.done.unwrap_or(false);
    new.closed = block.closed;
    new.col = block.col.map(|col| Col { row: col.row.into(), at: col.at, width: col.width });
    new.data = block.data.into();
    new.uid = uid(&block.id);
    Some(new)
}

/// A block we do not know is kept as it is.
pub(crate) fn read_block_or_keep(value: Value) -> Block {
    read_block(&value).unwrap_or_else(|| {
        let depth = value.get("depth").and_then(Value::as_u64).unwrap_or(0);
        let name = value.get("id").map(uid).unwrap_or_default();
        let mut block = Block::with_data(Kind::Unknown, value);
        block.uid = name;
        block.depth = depth.min(u64::from(MAX_DEPTH)) as u8;
        block
    })
}

/// Formatted text outside of a block, as on the whiteboard.
pub(crate) fn read_spans(value: &Value) -> Text {
    join(Vec::<FileSpan>::deserialize(value).unwrap_or_default())
}

fn join(spans: Vec<FileSpan>) -> Text {
    let mut text = Text::default();
    for span in spans {
        if span.tex.is_empty() {
            let lost = span.t.is_empty() && !span.note.is_empty();
            text.push(if lost { NOTE_CHAR } else { &span.t }, read_span(&span));
        } else {
            text.push(&ATOM.to_string(), read_span(&span));
        }
    }
    text
}

pub(crate) fn write_spans(text: &Text) -> Value {
    serde_json::to_value(spans(text)).unwrap_or_default()
}

pub fn from_json(json: &str) -> Result<Doc, String> {
    let page: FilePage = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut board = Canvas::default();
    let mut blocks = Vec::new();
    for value in page.blocks {
        // The whiteboard is a block only in the file; see canvas/mod.rs.
        match value.get("data").filter(|_| is_board(&value)) {
            Some(data) => board.add_value(data),
            None => blocks.push(read_block_or_keep(value)),
        }
    }
    let mut doc = Doc::new(page.title, blocks);
    doc.board = board;
    doc.sync = page.sync;
    doc.meta = Rc::new(Value::Object(page.meta));
    Ok(doc)
}

fn is_board(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some(BOARD)
        && value.get("data").is_some_and(Value::is_object)
}

fn spans(text: &Text) -> Vec<FileSpan> {
    let mut pieces = Vec::new();
    for (range, style) in text.runs() {
        if math_of(style).is_some() {
            // Two equations in a row that are the same share a run.
            let one = ATOM.len_utf8();
            pieces.extend(range.step_by(one).map(|at| (at..at + one, style)));
        } else {
            pieces.push((range, style));
        }
    }
    let spans = pieces.into_iter().map(|(range, style)| FileSpan {
        // The character of a footnote stays: `plain` leaves it out.
        t: match math_of(style) {
            Some(_) => text.plain(range),
            None => text.as_str()[range].to_string(),
        },
        b: style & BOLD != 0,
        i: style & ITALIC != 0,
        u: style & UNDERLINE != 0,
        s: style & STRIKE != 0,
        code: style & CODE != 0,
        ink: color_name(ink_of(style)),
        mark: color_name(mark_of(style)),
        link: link_of(style).map_or(String::new(), |url| url.to_string()),
        comments: comments_of(style),
        note: note_of(style).map_or(String::new(), |id| id.to_string()),
        tex: math_of(style).unwrap_or_default(),
    });
    spans.collect()
}

pub(crate) fn write_block(block: &Block) -> Value {
    let Some((_, name)) = NAMES.iter().find(|(kind, _)| *kind == block.kind) else {
        let mut raw = (*block.data).clone();
        if let Some(map) = raw.as_object_mut() {
            map.insert("id".into(), Value::from(&*block.uid));
        }
        return raw;
    };
    let file = FileBlock {
        id: Value::from(&*block.uid),
        kind: name.to_string(),
        depth: block.depth,
        done: (block.kind == Kind::Todo).then_some(block.done),
        closed: block.closed,
        col: block.col.as_ref().map(|col| FileCol {
            row: col.row.to_string(),
            at: col.at,
            width: col.width,
        }),
        text: block.kind.has_text().then(|| spans(&block.text)),
        data: (*block.data).clone(),
    };
    // A plain struct with string keys: this cannot fail.
    serde_json::to_value(file).unwrap_or_default()
}

pub fn to_json(doc: &Doc) -> String {
    let mut blocks: Vec<Value> = doc.blocks().iter().map(write_block).collect();
    if !doc.board.is_empty() {
        blocks.push(json!({ "id": BOARD_UID, "type": BOARD, "data": doc.board.to_value() }));
    }
    let page = FilePage {
        title: doc.title.clone(),
        blocks,
        sync: doc.sync.clone(),
        meta: doc.meta.as_object().cloned().unwrap_or_default(),
    };
    serde_json::to_string(&page).unwrap_or_default()
}
