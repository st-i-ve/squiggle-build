//! The block model behind the editor. It knows nothing about the screen.
//!
//! A page is a flat list of blocks and one selection. Every edit replaces one range of blocks
//! with another, so undo only has to keep both sides. How blocks split, merge and convert
//! follows AFFiNE's behaviour; the code is our own. Nesting is a number on each block.

pub mod backup;
mod blocks;
pub mod boardpage;
pub mod cards;
pub mod canvas;
pub mod clip;
mod code;
pub mod columns;
pub mod collections;
pub mod comments;
pub mod database;
pub mod day;
pub mod export;
mod file;
pub mod find;
pub mod highlight;
pub mod import;
pub mod index;
pub mod library;
mod markdown;
pub mod meta;
pub mod notes;
mod math;
pub mod os;
pub mod outline;
pub mod place;
pub mod settings;
pub mod spaces;
pub mod stickies;
pub mod synced;
pub mod table;
pub mod tabs;
mod text;
pub mod tiles;

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use serde_json::{Map, Value};

pub use code::Typed;
pub use file::{from_json, to_json};
pub use markdown::address;
pub use text::{
    ATOM, BOLD, CODE, COLORS, COMMENT, INK, ITALIC, LINK, MARK, NOTE, STRIKE, Style, Text,
    UNDERLINE, comment, comments_of, ink, ink_of, link, link_of, mark, mark_of, math, math_of, note,
    note_of,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    P,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Bullet,
    Numbered,
    Todo,
    Toggle,
    Quote,
    Callout,
    Code,
    /// LaTeX on lines of its own. The text is the source.
    Equation,
    Divider,
    Image,
    File,
    Bookmark,
    /// A link to another page.
    Page,
    Table,
    Database,
    /// The headings of the page.
    Contents,
    /// Where the page is among the others.
    Crumbs,
    /// Written by something newer than this. Kept in the file as it was.
    Unknown,
}

impl Kind {
    pub fn has_text(self) -> bool {
        !matches!(
            self,
            Kind::Divider
                | Kind::Image
                | Kind::File
                | Kind::Bookmark
                | Kind::Page
                | Kind::Table
                | Kind::Database
                | Kind::Contents
                | Kind::Crumbs
                | Kind::Unknown
        )
    }

    /// Blocks where the keyboard goes into cells of their own.
    pub fn has_cells(self) -> bool {
        matches!(self, Kind::Table | Kind::Database)
    }

    pub fn is_heading(self) -> bool {
        matches!(self, Kind::H1 | Kind::H2 | Kind::H3 | Kind::H4 | Kind::H5 | Kind::H6)
    }

    pub fn is_list(self) -> bool {
        matches!(self, Kind::Bullet | Kind::Numbered | Kind::Todo | Kind::Toggle)
    }

    /// Text for a program to read: no formatting, no Markdown.
    pub fn is_source(self) -> bool {
        matches!(self, Kind::Code | Kind::Equation)
    }

    /// Blocks where Enter adds a line instead of a new block.
    pub fn keeps_newlines(self) -> bool {
        matches!(self, Kind::Quote | Kind::Callout | Kind::Code | Kind::Equation)
    }
}

/// Deeper nesting than this is not possible.
pub const MAX_DEPTH: u8 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// Stays the same while the block is edited, for this session. 0 means "give me a new one".
    pub id: u32,
    /// The lasting name: in the page file, and the same on every device. "" means "give me a new
    /// one". It goes wherever `id` goes.
    pub uid: Rc<str>,
    /// Changes with every edit and is never reused, so it can key a cache of laid out text.
    pub rev: u32,
    pub kind: Kind,
    /// Nesting. A block belongs to the nearest block above it that is less deep.
    pub depth: u8,
    pub done: bool,
    /// Its place beside others: see columns.rs.
    pub col: Option<columns::Col>,
    /// A toggle that hides what is nested in it.
    pub closed: bool,
    pub text: Text,
    /// Whatever else a kind needs: the language of code, the file of an image, a whole table.
    pub data: Rc<Value>,
}

impl Block {
    pub fn new(kind: Kind, text: Text) -> Self {
        Block {
            id: 0,
            uid: Rc::default(),
            rev: 0,
            kind,
            depth: 0,
            done: false,
            col: None,
            closed: false,
            text,
            data: Rc::new(Value::Null),
        }
    }

    fn empty(kind: Kind) -> Self {
        Block::new(kind, Text::default())
    }

    pub fn with_data(kind: Kind, data: Value) -> Self {
        Block { data: Rc::new(data), ..Block::empty(kind) }
    }

    fn at_depth(mut self, depth: u8) -> Self {
        self.depth = depth;
        self
    }

    /// A text in `data`, or "" if there is none.
    pub fn data_str(&self, key: &str) -> &str {
        self.data.get(key).and_then(Value::as_str).unwrap_or("")
    }

    /// Whether it can hide what is nested in it: toggles, and headings that were made to.
    pub fn folds(&self) -> bool {
        self.kind == Kind::Toggle || (self.kind.is_heading() && self.data["toggle"] == true)
    }

    /// The part of a picture that shows: left, top, width and height, from 0 to 1. `None`: all.
    pub fn crop(&self) -> Option<[f32; 4]> {
        let list = self.data.get("crop")?.as_array()?;
        let at = |i: usize| list.get(i).and_then(Value::as_f64).map(|n| n as f32);
        let part = [at(0)?, at(1)?, at(2)?, at(3)?];
        let [x, y, w, h] = part;
        let fits = x >= 0.0 && y >= 0.0 && w >= 0.01 && h >= 0.01 && x + w <= 1.001 && y + h <= 1.001;
        fits.then_some(part)
    }

    /// A picture that shows the whiteboard of its own page.
    pub fn is_board(&self) -> bool {
        self.kind == Kind::Image && self.data["board"] == true
    }

    /// Adds a copy of what is nested in it when it is pressed.
    pub fn is_button(&self) -> bool {
        self.kind == Kind::Toggle && self.data["press"] == true
    }

    /// The colour behind the whole block, as a place in `COLORS` counted from 1. 0: none.
    pub fn back(&self) -> u32 {
        let name = self.data_str("back");
        COLORS.iter().position(|color| *color == name).map_or(0, |at| at as u32 + 1)
    }

    /// Gives the block another kind and drops what belonged to the old one, but for its colour.
    fn turn(&mut self, kind: Kind) {
        if self.kind != kind {
            let mut data = Map::new();
            let mut keep = |key: &str| {
                data.extend(self.data.get(key).map(|value| (key.to_string(), value.clone())));
            };
            if kind.has_text() && !kind.is_source() {
                keep("back");
            }
            if kind.is_heading() && self.kind.is_heading() {
                keep("toggle");
            }
            self.kind = kind;
            self.data = Rc::new(if data.is_empty() { Value::Null } else { Value::Object(data) });
        }
    }
}

/// A place in the page: a block index and a byte offset in its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub block: usize,
    pub off: usize,
}

impl Pos {
    pub fn new(block: usize, off: usize) -> Self {
        Pos { block, off }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sel {
    pub anchor: Pos,
    pub focus: Pos,
}

impl Sel {
    pub fn caret(pos: Pos) -> Self {
        Sel { anchor: pos, focus: pos }
    }

    pub fn is_caret(&self) -> bool {
        self.anchor == self.focus
    }

    pub fn start(&self) -> Pos {
        self.anchor.min(self.focus)
    }

    pub fn end(&self) -> Pos {
        self.anchor.max(self.focus)
    }
}

/// Which blocks an edit replaced: `removed` blocks at `at` became `inserted` blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub at: usize,
    pub removed: usize,
    pub inserted: usize,
}

/// Neighbouring edits with the same tag become one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Typing,
    Deleting,
    /// Typing inside a table or another block with data.
    Data,
    Other,
}

struct Edit {
    at: usize,
    removed: Vec<Block>,
    inserted: Vec<Block>,
    before: Sel,
    after: Sel,
    tag: Tag,
    /// Fields of `Doc::meta` that the edit changed: name, before and after. `Null` is none.
    meta: Vec<(String, Value, Value)>,
}

/// The blocks under the selection, folded into the single block that is left once the
/// selected text is gone. With a plain caret that is just the caret's own block.
struct Cut {
    range: Range<usize>,
    block: Block,
    off: usize,
}

pub struct Doc {
    pub title: String,
    /// The whiteboard of this page. It has an undo of its own.
    pub board: canvas::Canvas,
    /// Belongs to syncing. Read and written with the page, and never looked at here.
    pub sync: String,
    meta: Rc<Value>,
    blocks: Vec<Block>,
    sel: Sel,
    /// Style for the next typed text, set by Ctrl+B and friends without a selection.
    pending: Option<Style>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    sealed: bool,
    next_id: u32,
    next_rev: u32,
    version: u64,
}

impl Doc {
    pub fn new(title: String, blocks: Vec<Block>) -> Self {
        let mut doc = Doc {
            title,
            board: canvas::Canvas::default(),
            sync: String::new(),
            meta: Rc::new(Value::Object(Map::new())),
            blocks: Vec::new(),
            sel: Sel::default(),
            pending: None,
            undo: Vec::new(),
            redo: Vec::new(),
            sealed: false,
            next_id: 1,
            next_rev: 1,
            version: 0,
        };
        let mut blocks = blocks;
        // The caret always needs a block with text to stand in.
        if !blocks.iter().any(|block| block.kind.has_text()) {
            blocks.push(Block::empty(Kind::P));
        }
        let mut seen = HashSet::new();
        for block in &mut blocks {
            if !library::is_uid(&block.uid) || !seen.insert(block.uid.clone()) {
                block.uid = Rc::default();
            }
            doc.stamp(block);
        }
        let first = blocks.iter().position(|block| block.kind.has_text()).unwrap_or(0);
        doc.blocks = blocks;
        doc.sel = Sel::caret(Pos::new(first, 0));
        doc
    }

    /// The page as plain text, one line per block. For search.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            match block.kind {
                Kind::Table => out.push_str(&table::plain_text(&block.data)),
                Kind::Database => out.push_str(&database::plain_text(&block.data)),
                Kind::Image | Kind::File => out.push_str(block.data_str("name")),
                Kind::Bookmark => out.push_str(block.data_str("url")),
                kind if kind.has_text() => out.push_str(&block.text.plain(0..block.text.len())),
                _ => continue,
            }
            out.push('\n');
        }
        out.push_str(&self.board.plain_text());
        out
    }

    /// Changes with every change to the page, for whatever is worked out from it.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The pictures and files this page uses, also those that undo could bring back.
    pub fn files(&self) -> Vec<String> {
        let edits = self.undo.iter().chain(&self.redo);
        let past = edits.flat_map(|edit| edit.removed.iter().chain(&edit.inserted));
        let mut out = Vec::new();
        for block in self.blocks.iter().chain(past) {
            find_files(&block.data, &mut out);
        }
        // The page's cover, now and before.
        let edits = self.undo.iter().chain(&self.redo);
        for (_, before, after) in edits.flat_map(|edit| &edit.meta) {
            find_files(before, &mut out);
            find_files(after, &mut out);
        }
        find_files(&self.meta, &mut out);
        self.board.each_value_with_files(|value| find_files(value, &mut out));
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Every field of the page file that is about the whole page and is not the title or the
    /// blocks, also those that nobody here knows. Always an object.
    pub fn meta(&self) -> &Rc<Value> {
        &self.meta
    }

    /// Without a step to undo. See `set_field` for one that has it.
    pub fn set_meta(&mut self, meta: Value) {
        if meta.is_object() {
            self.meta = Rc::new(meta);
            self.version += 1;
        }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn sel(&self) -> Sel {
        self.sel
    }

    pub fn set_sel(&mut self, sel: Sel) {
        if sel != self.sel {
            self.sel = sel;
            self.pending = None;
            self.sealed = true;
        }
    }

    /// The nearest block below with text that is not inside a closed toggle.
    pub fn next_text_block(&self, block: usize) -> Option<usize> {
        let mut at = self.next_visible(block)?;
        while !self.blocks[at].kind.has_text() {
            at = self.next_visible(at)?;
        }
        Some(at)
    }

    pub fn prev_text_block(&self, block: usize) -> Option<usize> {
        let mut at = self.prev_visible(block)?;
        while !self.blocks[at].kind.has_text() {
            at = self.prev_visible(at)?;
        }
        Some(at)
    }

    pub fn select_all(&mut self) {
        let last = self.blocks.len() - 1;
        let end = Pos::new(last, self.blocks[last].text.len());
        self.set_sel(Sel { anchor: Pos::new(0, 0), focus: end });
    }

    /// The selected part of one block, if the selection touches it.
    pub fn sel_in_block(&self, block: usize) -> Option<Range<usize>> {
        let (start, end) = (self.sel.start(), self.sel.end());
        if self.sel.is_caret() || block < start.block || block > end.block {
            return None;
        }
        let from = if block == start.block { start.off } else { 0 };
        let to = if block == end.block { end.off } else { self.blocks[block].text.len() };
        Some(from..to)
    }

    pub fn selected_text(&self) -> String {
        let mut lines = Vec::new();
        for i in self.sel.start().block..=self.sel.end().block {
            if let Some(range) = self.sel_in_block(i) {
                if self.blocks[i].kind.has_text() {
                    lines.push(self.blocks[i].text.plain(range));
                } else {
                    lines.push("---".to_string());
                }
            }
        }
        lines.join("\n")
    }

    // ---- typing and deleting ----

    /// Types or pastes. Lines become blocks, except inside quotes and code.
    pub fn insert_text(&mut self, s: &str) -> Change {
        let s = s.replace("\r\n", "\n").replace('\r', "\n").replace(ATOM, "");
        let Cut { range, mut block, off } = self.cut();
        let typing = block.text.typing_style(off);
        const FOLLOW: Style = LINK | COMMENT | NOTE;
        let style =
            self.pending.take().map_or(typing, |style| (style & !FOLLOW) | (typing & FOLLOW));
        let at = range.start;

        if block.kind.keeps_newlines() || !s.contains('\n') {
            let before = block.text.as_str()[..off].chars().next_back();
            let new_word = before.is_some_and(char::is_whitespace)
                && !s.starts_with(char::is_whitespace);
            if new_word {
                self.sealed = true;
            }
            let tag = if s.chars().count() <= 2 { Tag::Typing } else { Tag::Other };
            block.text.insert(off, &s, style);
            return self.apply(range, vec![block], caret(at, off + s.len()), tag);
        }

        let depth = block.depth;
        let tail = block.text.slice(off..block.text.len());
        block.text = block.text.slice(0..off);
        let next_kind = if block.kind.is_list() { block.kind } else { Kind::P };
        let mut new = vec![block];
        for (i, line) in s.split('\n').enumerate() {
            if i == 0 {
                new[0].text.push(line, style);
            } else {
                new.push(Block::new(next_kind, Text::new(line, style)).at_depth(depth));
            }
        }
        let last = new.len() - 1;
        let end = new[last].text.len();
        new[last].text.append(&tail);
        self.apply(range, new, caret(at + last, end), Tag::Other)
    }

    /// Shift+Enter: a line break inside the block, whatever its kind.
    pub fn insert_line_break(&mut self) -> Change {
        let Cut { range, mut block, off } = self.cut();
        let style = block.text.typing_style(off) & COMMENT;
        block.text.insert(off, "\n", style);
        let at = range.start;
        self.apply(range, vec![block], caret(at, off + 1), Tag::Other)
    }

    /// Deletes the selection, whole blocks included.
    pub fn delete_selection(&mut self) -> Change {
        let Cut { range, block, off } = self.cut();
        let at = range.start;
        self.apply(range, vec![block], caret(at, off), Tag::Other)
    }

    /// Backspace and Delete inside one block. The interface picks the range, because what
    /// counts as one character depends on the shaped text.
    pub fn delete_in_block(&mut self, block: usize, range: Range<usize>) -> Change {
        let mut new = self.blocks[block].clone();
        let start = range.start;
        new.text.remove(range);
        self.apply(block..block + 1, vec![new], caret(block, start), Tag::Deleting)
    }

    /// Backspace with the caret at the very start of a block.
    pub fn backspace_at_start(&mut self) -> Option<Change> {
        let at = self.sel.focus.block;
        let block = self.blocks[at].clone();
        // First step: a special block becomes a plain paragraph.
        if block.kind != Kind::P {
            return Some(self.set_kind(Kind::P));
        }
        if block.depth > 0 {
            return self.outdent();
        }
        let above = self.prev_visible(at)?;
        let mut new = self.blocks[above..at].to_vec();
        match new[0].kind {
            Kind::Divider => {
                Some(self.apply(at - 1..at, vec![], caret(at - 1, 0), Tag::Other))
            }
            // Text never flows into code: step into it, and drop our block if it was empty.
            Kind::Code | Kind::Equation => {
                let end = caret(above, new[0].text.len());
                if block.text.is_empty() {
                    Some(self.apply(at..at + 1, vec![], end, Tag::Other))
                } else {
                    self.set_sel(end);
                    None
                }
            }
            // The interface selects such a block as a whole.
            kind if !kind.has_text() => None,
            _ => {
                let join = new[0].text.len();
                new[0].text.append(&block.text);
                Some(self.apply(above..at + 1, new, caret(above, join), Tag::Other))
            }
        }
    }

    /// Delete with the caret at the very end of a block.
    pub fn delete_at_end(&mut self) -> Option<Change> {
        let at = self.sel.focus.block;
        if self.blocks[at].closed {
            return None; // The next block is hidden.
        }
        let next = self.blocks.get(at + 1)?.clone();
        let mut block = self.blocks[at].clone();
        let end = caret(at, block.text.len());
        if next.kind == Kind::Divider {
            return Some(self.apply(at + 1..at + 2, vec![], end, Tag::Other));
        }
        if !next.kind.has_text() {
            return None;
        }
        if block.text.is_empty() && block.kind == Kind::P {
            return Some(self.apply(at..at + 1, vec![], end, Tag::Other));
        }
        if block.kind.is_source() != next.kind.is_source() {
            return None;
        }
        block.text.append(&next.text);
        Some(self.apply(at..at + 2, vec![block], end, Tag::Other))
    }

    // ---- blocks ----

    /// Enter.
    pub fn split(&mut self) -> Change {
        let Cut { range, mut block, off } = self.cut();
        let at = range.start;
        let at_end = off == block.text.len();
        let next = caret(at + 1, 0);

        if block.kind.is_list() && block.text.is_empty() {
            if block.depth > 0
                && let Some(change) = self.outdent()
            {
                return change;
            }
            block.turn(Kind::P);
            return self.apply(range, vec![block], caret(at, 0), Tag::Other);
        }
        if matches!(block.kind, Kind::Quote | Kind::Callout) && at_end && block.text.as_str().ends_with('\n') {
            // Enter on an empty last line leaves the quote.
            block.text.remove(off - 1..off);
            let below = Block::empty(Kind::P).at_depth(block.depth);
            return self.apply(range, vec![block, below], next, Tag::Other);
        }
        if block.kind == Kind::Equation {
            // Enter means done. Shift+Enter makes a new line.
            return self.paragraph_after(range.end - 1);
        }
        if block.kind.keeps_newlines() {
            let style = block.text.typing_style(off) & COMMENT;
            block.text.insert(off, "\n", style);
            return self.apply(range, vec![block], caret(at, off + 1), Tag::Other);
        }
        if block.folds() && block.closed {
            // What is hidden stays with the first half; the second one goes below it.
            let end = self.subtree_end(range.end - 1);
            let tail = block.text.slice(off..block.text.len());
            let kind = if block.kind == Kind::Toggle { Kind::Toggle } else { Kind::P };
            let below = Block::new(kind, tail).at_depth(block.depth);
            block.text = block.text.slice(0..off);
            let mut new = vec![block];
            new.extend_from_slice(&self.blocks[range.end..end]);
            let last = new.len();
            new.push(below);
            return self.apply(at..end, new, caret(at + last, 0), Tag::Other);
        }
        let (kind, depth) = match block.kind {
            // Inside an open toggle, Enter goes on with its content.
            _ if block.folds() => (Kind::P, (block.depth + 1).min(MAX_DEPTH)),
            kind if kind.is_heading() && at_end => (Kind::P, block.depth),
            kind => (kind, block.depth),
        };
        let tail = Block::new(kind, block.text.slice(off..block.text.len())).at_depth(depth);
        block.text = block.text.slice(0..off);
        self.apply(range, vec![block, tail], next, Tag::Other)
    }

    /// Ctrl+Enter: a new paragraph below. This is the way out of a code block.
    pub fn new_paragraph_below(&mut self) -> Change {
        self.paragraph_after(self.sel.focus.block)
    }

    /// Turns every selected block into `kind`.
    pub fn set_kind(&mut self, kind: Kind) -> Change {
        if !kind.has_text() {
            let at = self.sel.focus.block;
            return self.put_block(at, self.blocks[at].clone(), Block::empty(kind));
        }
        let range = self.sel.start().block..self.sel.end().block + 1;
        let mut new = self.blocks[range.clone()].to_vec();
        for block in &mut new {
            if block.kind.has_text() {
                block.turn(kind);
            }
        }
        self.apply(range, new, self.sel, Tag::Other)
    }

    /// The `/` menu: removes the typed "/filter" and converts the block, as one undo step.
    pub fn apply_slash(&mut self, slash: Range<usize>, kind: Kind) -> Change {
        if !kind.has_text() {
            return self.apply_slash_block(slash, Block::empty(kind));
        }
        let at = self.sel.focus.block;
        let mut block = self.blocks[at].clone();
        let off = slash.start;
        block.text.remove(slash);
        block.turn(kind);
        self.apply(at..at + 1, vec![block], caret(at, off), Tag::Other)
    }

    /// The same for a block without text of its own, which gets a place below the text.
    pub fn apply_slash_block(&mut self, slash: Range<usize>, new: Block) -> Change {
        let at = self.sel.focus.block;
        let mut block = self.blocks[at].clone();
        block.text.remove(slash);
        self.put_block(at, block, new)
    }

    /// Puts `new` under `block`, or in its place if it is empty, and a paragraph after it.
    fn put_block(&mut self, at: usize, block: Block, new: Block) -> Change {
        let depth = block.depth;
        let mut all = Vec::new();
        if !block.text.is_empty() {
            all.push(block);
        }
        all.push(new.at_depth(depth));
        all.push(Block::empty(Kind::P).at_depth(depth));
        let last = at + all.len() - 1;
        self.apply(at..at + 1, all, caret(last, 0), Tag::Other)
    }

    pub fn toggle_done(&mut self, block: usize) -> Change {
        let mut new = self.blocks[block].clone();
        new.done = !new.done;
        self.apply(block..block + 1, vec![new], self.sel, Tag::Other)
    }

    /// Bold, italic or inline code. Turns it off only if all of the selection has it.
    /// Returns `None` when there is no selection: the style then waits for the next typing.
    pub fn toggle_style(&mut self, flag: Style) -> Option<Change> {
        let caret = self.sel.focus;
        if self.sel.is_caret() {
            let block = &self.blocks[caret.block];
            if !block.kind.is_source() {
                let now = self.pending.unwrap_or_else(|| block.text.style_at(caret.off));
                self.pending = Some(now ^ flag);
            }
            return None;
        }
        let range = self.sel.start().block..self.sel.end().block + 1;
        let part = |doc: &Doc, i: usize| doc.sel_in_block(i).unwrap_or(0..0);
        let on = !range.clone().all(|i| {
            self.blocks[i].kind.is_source() || self.blocks[i].text.all_have(part(self, i), flag)
        });
        let mut new = self.blocks[range.clone()].to_vec();
        for (i, block) in range.clone().zip(&mut new) {
            block.text.set_style(part(self, i), flag, on);
        }
        Some(self.apply(range, new, self.sel, Tag::Other))
    }

    /// Colour, highlight or link for the selected text: see `Text::set_bits`.
    pub fn style_selection(&mut self, mask: Style, value: Style) -> Option<Change> {
        if self.sel.is_caret() {
            return None;
        }
        let range = self.sel.start().block..self.sel.end().block + 1;
        let mut new = self.blocks[range.clone()].to_vec();
        for (i, block) in range.clone().zip(&mut new) {
            if let Some(part) = self.sel_in_block(i) {
                block.text.set_bits(part, mask, value);
            }
        }
        Some(self.apply(range, new, self.sel, Tag::Other))
    }

    /// The style that all of the selected text has, for the buttons above it.
    pub fn selected_style(&self) -> Style {
        let mut styles = Vec::new();
        for i in self.sel.start().block..=self.sel.end().block {
            if let Some(part) = self.sel_in_block(i) {
                let runs = self.blocks[i].text.slice(part).runs();
                styles.extend(runs.iter().map(|(_, style)| *style));
            }
        }
        let Some(first) = styles.first().copied() else { return 0 };
        let mut all: Style = styles.iter().fold(!0, |all, style| all & *style);
        for mask in [INK, MARK, LINK] {
            let same = styles.iter().all(|style| style & mask == first & mask);
            all = (all & !mask) | if same { first & mask } else { 0 };
        }
        all & !(COMMENT | NOTE)
    }

    // ---- undo ----

    pub fn undo(&mut self) -> Option<Change> {
        let edit = self.undo.pop()?;
        let change =
            Change { at: edit.at, removed: edit.inserted.len(), inserted: edit.removed.len() };
        self.blocks.splice(edit.at..edit.at + change.removed, edit.removed.iter().cloned());
        self.sel = edit.before;
        self.version += 1;
        for (key, before, _) in edit.meta.iter().rev() {
            self.put_field(key, before.clone());
        }
        self.pending = None;
        self.sealed = true;
        self.redo.push(edit);
        Some(change)
    }

    pub fn redo(&mut self) -> Option<Change> {
        let edit = self.redo.pop()?;
        let change =
            Change { at: edit.at, removed: edit.removed.len(), inserted: edit.inserted.len() };
        self.blocks.splice(edit.at..edit.at + change.removed, edit.inserted.iter().cloned());
        self.sel = edit.after;
        self.version += 1;
        for (key, _, after) in &edit.meta {
            self.put_field(key, after.clone());
        }
        self.pending = None;
        self.sealed = true;
        self.undo.push(edit);
        Some(change)
    }

    // ---- inside ----

    fn cut(&self) -> Cut {
        let (start, end) = (self.sel.start(), self.sel.end());
        let mut block = self.blocks[start.block].clone();
        if !self.sel.is_caret() {
            let last = &self.blocks[end.block].text;
            let tail = last.slice(end.off..last.len());
            block.text = block.text.slice(0..start.off);
            block.text.append(&tail);
        }
        if !block.kind.has_text() {
            block.turn(Kind::P);
        }
        Cut { range: start.block..end.block + 1, block, off: start.off }
    }

    /// Gives a changed block its new revision, and an id if it has none.
    fn stamp(&mut self, block: &mut Block) {
        if block.id == 0 {
            block.id = self.next_id;
            self.next_id += 1;
        }
        if block.uid.is_empty() {
            block.uid = library::new_uid().into();
        }
        block.rev = self.next_rev;
        self.next_rev += 1;
        if block.kind != Kind::Todo {
            block.done = false;
        }
        if !block.folds() {
            block.closed = false;
        }
        if block.kind.is_source() {
            block.text.clear_style();
        }
    }

    /// Replaces blocks. New ones join the column they are put in.
    fn apply(&mut self, range: Range<usize>, mut new: Vec<Block>, after: Sel, tag: Tag) -> Change {
        if new.iter().any(|block| block.id == 0)
            && let Some(col) = self.col_near(&range)
        {
            for block in new.iter_mut().filter(|block| block.id == 0 && block.depth == 0) {
                block.col = Some(col.clone());
            }
        }
        self.apply_as_is(range, new, after, tag)
    }

    /// The one place where the page changes.
    fn apply_as_is(
        &mut self,
        range: Range<usize>,
        mut new: Vec<Block>,
        after: Sel,
        tag: Tag,
    ) -> Change {
        for block in &mut new {
            self.stamp(block);
        }
        let change = Change { at: range.start, removed: range.len(), inserted: new.len() };
        let before = self.sel;
        let removed: Vec<Block> = self.blocks.splice(range, new.iter().cloned()).collect();
        self.sel = after;
        self.version += 1;
        self.redo.clear();

        let sealed = std::mem::replace(&mut self.sealed, false);
        let one_for_one = change.removed == 1 && change.inserted == 1;
        match self.undo.last_mut() {
            Some(last)
                if !sealed
                    && one_for_one
                    && tag != Tag::Other
                    && last.tag == tag
                    && last.at == change.at
                    && last.inserted.len() == 1
                    && last.after == before =>
            {
                last.inserted = new;
                last.after = after;
            }
            _ => self.undo.push(Edit {
                at: change.at,
                removed,
                inserted: new,
                before,
                after,
                tag,
                meta: Vec::new(),
            }),
        }
        change
    }
}

fn caret(block: usize, off: usize) -> Sel {
    Sel::caret(Pos::new(block, off))
}

/// Looks everywhere, so that it also works for blocks of a newer version.
fn find_files(data: &Value, out: &mut Vec<String>) {
    match data {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(file) if key == "file" && !file.is_empty() => {
                        out.push(file.clone());
                    }
                    _ => find_files(value, out),
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|value| find_files(value, out)),
        _ => {}
    }
}
