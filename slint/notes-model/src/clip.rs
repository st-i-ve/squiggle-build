//! Copying and pasting blocks with their formatting. Blocks travel as the JSON of the page file.

use std::ops::Range;
use std::rc::Rc;

use serde_json::{Map, Value};

use crate::text::{Style, Text, note_of};
use crate::{Block, Change, Cut, Doc, Kind, MAX_DEPTH, Sel, Tag, caret, file};

pub fn blocks_to_json(blocks: &[Block]) -> String {
    Value::Array(blocks.iter().map(file::write_block).collect()).to_string()
}

/// The blocks are new ones: they have no names yet.
pub fn blocks_from_json(json: &str) -> Vec<Block> {
    let values: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    let read = |value: &Value| {
        let other = || value.is_object().then(|| Block::with_data(Kind::Unknown, value.clone()));
        file::read_block(value).or_else(other)
    };
    let mut blocks: Vec<Block> = values.iter().filter_map(read).collect();
    forget_names(&mut blocks);
    blocks
}

fn forget_names(blocks: &mut [Block]) {
    for block in blocks {
        block.id = 0;
        block.uid = Rc::default();
        block.col = None;
    }
}

/// Key of the footnote texts in the data of the first copied block. No page file has it.
const NOTES: &str = "copied_footnotes";

impl Doc {
    /// Whole blocks, for copying. The least deep one starts at the edge.
    pub fn copy_blocks(&self, range: Range<usize>) -> Vec<Block> {
        let mut out = self.blocks[range].to_vec();
        let least = out.iter().map(|block| block.depth).min().unwrap_or(0);
        out.iter_mut().for_each(|block| block.depth -= least);
        let used = |id: &str| {
            let runs = out.iter().flat_map(|block| block.text.runs());
            runs.filter_map(|(_, style)| note_of(style)).any(|known| *known == *id)
        };
        let texts = self.meta.get("footnotes").and_then(Value::as_object);
        let notes: Map<String, Value> = texts
            .into_iter()
            .flatten()
            .filter(|(id, _)| used(id))
            .map(|(id, text)| (id.clone(), text.clone()))
            .collect();
        if let Some(first) = out.first_mut().filter(|_| !notes.is_empty()) {
            let mut data = first.data.as_object().cloned().unwrap_or_default();
            data.insert(NOTES.into(), notes.into());
            first.data = Value::Object(data).into();
        }
        out
    }

    /// Fits copied blocks into this page. Comments of another page stay there. Returns the
    /// footnote texts of the page, if the blocks bring new ones.
    fn adopt(&self, blocks: &mut [Block]) -> Option<Value> {
        let mut texts = self.meta["footnotes"].as_object().cloned().unwrap_or_default();
        let known = texts.len();
        for block in blocks.iter_mut() {
            if block.data.get(NOTES).is_some() {
                let mut data = block.data.as_object().cloned().unwrap_or_default();
                if let Some(Value::Object(notes)) = data.remove(NOTES) {
                    for (id, text) in notes {
                        texts.entry(id).or_insert(text);
                    }
                }
                let data = if data.is_empty() { Value::Null } else { Value::Object(data) };
                block.data = data.into();
            }
            if block.text.is_annotated() {
                let all = 0..block.text.len();
                block.text.map_comments(all, |mut ids| {
                    ids.retain(|id| self.has_comment(id));
                    ids
                });
            }
        }
        (texts.len() > known).then(|| texts.into())
    }

    fn apply_copied(
        &mut self,
        range: Range<usize>,
        blocks: Vec<Block>,
        after: Sel,
        notes: Option<Value>,
    ) -> Change {
        let change = self.apply(range, blocks, after, Tag::Other);
        if let Some(notes) = notes {
            self.join_field("footnotes", notes);
        }
        change
    }

    /// The selected text with its formatting. The first and the last block can be parts.
    pub fn copy_selection(&self) -> Vec<Block> {
        if self.sel.is_caret() {
            return Vec::new();
        }
        let range = self.sel.start().block..self.sel.end().block + 1;
        let mut out = self.copy_blocks(range.clone());
        for (i, block) in range.zip(&mut out) {
            if let Some(part) = self.sel_in_block(i)
                && block.kind.has_text()
            {
                block.text = block.text.slice(part);
            }
        }
        out
    }

    /// Puts blocks where the caret is, or in place of the selection. A piece of text goes into
    /// the line; blocks of their own kind stay what they are. `None` if there is nothing.
    pub fn paste(&mut self, mut blocks: Vec<Block>) -> Option<Change> {
        let notes = self.adopt(&mut blocks);
        let first = blocks.first()?;
        let Cut { range, mut block, off } = self.cut();
        let at = range.start;
        if block.kind.keeps_newlines() {
            let lines: Vec<&str> = blocks.iter().map(|block| block.text.as_str()).collect();
            let lines = lines.join("\n");
            block.text.insert(off, &lines, 0);
            return Some(self.apply(range, vec![block], caret(at, off + lines.len()), Tag::Other));
        }
        let tail = block.text.slice(off..block.text.len());
        let was_empty = block.text.is_empty();
        block.text = block.text.slice(0..off);
        let into_line = first.kind.has_text() && (first.kind == Kind::P || !was_empty);
        let (kind, depth) = (block.kind, block.depth);

        forget_names(&mut blocks);
        for new in &mut blocks {
            new.depth = (new.depth + depth).min(MAX_DEPTH);
        }
        let mut all = Vec::new();
        if into_line {
            let first = blocks.remove(0);
            block.text.append(&first.text);
            all.push(block);
        } else if !block.text.is_empty() {
            all.push(block);
        }
        all.append(&mut blocks);
        // What was behind the caret stays behind what was pasted.
        let last = all.len() - 1;
        if all[last].kind.has_text() {
            let end = all[last].text.len();
            all[last].text.append(&tail);
            return Some(self.apply_copied(range, all, caret(at + last, end), notes));
        }
        let kind = if tail.is_empty() { Kind::P } else { kind };
        let mut rest = Block::new(kind, tail);
        rest.depth = depth;
        all.push(rest);
        Some(self.apply_copied(range, all, caret(at + last + 1, 0), notes))
    }

    /// Whole blocks before the block at `at`.
    pub fn insert_blocks(&mut self, at: usize, mut blocks: Vec<Block>) -> Option<Change> {
        let depth = at.checked_sub(1).map_or(0, |above| self.blocks[above].depth);
        let notes = self.adopt(&mut blocks);
        forget_names(&mut blocks);
        for block in &mut blocks {
            block.depth = (block.depth + depth).min(MAX_DEPTH);
        }
        let first = blocks.iter().position(|block| block.kind.has_text());
        let after = match (blocks.is_empty(), first) {
            (true, _) => return None,
            (_, Some(i)) => caret(at + i, blocks[i].text.len()),
            // The caret stays in its own block, which may move down.
            _ => {
                let mut sel = self.sel;
                for pos in [&mut sel.anchor, &mut sel.focus] {
                    pos.block += if pos.block >= at { blocks.len() } else { 0 };
                }
                sel
            }
        };
        Some(self.apply_copied(at..at, blocks, after, notes))
    }

    /// Puts text of one style in place of a part of the caret's block.
    pub fn replace_text(&mut self, range: Range<usize>, text: &str, style: Style) -> Change {
        let at = self.sel.focus.block;
        let mut block = self.blocks[at].clone();
        block.text.remove(range.clone());
        block.text.insert(range.start, text, style);
        self.pending = None;
        let end = range.start + text.len();
        self.apply(at..at + 1, vec![block], caret(at, end), Tag::Other)
    }
}

/// Text as blocks, one for each line.
pub fn lines(text: &str) -> Vec<Block> {
    text.lines().map(|line| Block::new(Kind::P, Text::new(line, 0))).collect()
}
