//! Whole blocks: nesting, moving, copying, deleting, and what a closed toggle hides.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use serde_json::Value;

use crate::columns::Col;
use crate::{Block, COMMENT, Change, Doc, Kind, MAX_DEPTH, Pos, Sel, Tag, Text, caret};

impl Doc {
    /// The first block after `block` that is not nested in it.
    pub fn subtree_end(&self, block: usize) -> usize {
        let depth = self.blocks[block].depth;
        let below = &self.blocks[block + 1..];
        block + 1 + below.iter().take_while(|b| b.depth > depth).count()
    }

    /// The outermost closed toggle that hides `block`.
    pub fn hider(&self, block: usize) -> Option<usize> {
        let mut depth = self.blocks[block].depth;
        let mut found = None;
        for i in (0..block).rev() {
            if depth == 0 {
                break;
            }
            if self.blocks[i].depth < depth {
                depth = self.blocks[i].depth;
                if self.blocks[i].closed {
                    found = Some(i);
                }
            }
        }
        found
    }

    pub fn next_visible(&self, block: usize) -> Option<usize> {
        let next = if self.blocks[block].closed { self.subtree_end(block) } else { block + 1 };
        (next < self.blocks.len()).then_some(next)
    }

    pub fn prev_visible(&self, block: usize) -> Option<usize> {
        let above = block.checked_sub(1)?;
        Some(self.hider(above).unwrap_or(above))
    }

    /// Whether each block is hidden inside a closed toggle.
    pub fn hidden(&self) -> Vec<bool> {
        let mut closed: Option<u8> = None;
        self.blocks
            .iter()
            .map(|block| {
                if closed.is_some_and(|depth| block.depth > depth) {
                    return true;
                }
                closed = block.closed.then_some(block.depth);
                false
            })
            .collect()
    }

    /// The number a numbered list item shows.
    pub fn number(&self, block: usize) -> usize {
        let depth = self.blocks[block].depth;
        let above = self.blocks[..block].iter().rev();
        1 + above
            .filter(|b| b.depth <= depth)
            .take_while(|b| b.depth == depth && b.kind == Kind::Numbered)
            .count()
    }

    /// The selected blocks, with everything nested in the last one.
    fn selected_blocks(&self) -> Range<usize> {
        self.sel.start().block..self.subtree_end(self.sel.end().block)
    }

    /// Tab: nests the selected blocks in the one above.
    pub fn indent(&mut self) -> Option<Change> {
        let range = self.selected_blocks();
        let above = self.prev_visible(range.start)?;
        let first = self.blocks[range.start].depth;
        if first > self.blocks[above].depth || self.blocks[above].depth >= MAX_DEPTH {
            return None;
        }
        // The new parent: the nearest block above that is as deep as the first selected one.
        let parent = (0..range.start).rev().find(|i| self.blocks[*i].depth <= first)?;
        let row = |i: usize| self.col_of(i).map(|col| (&col.row, col.at));
        if row(parent) != row(range.start) {
            return None; // It is in another column.
        }
        if self.blocks[parent].closed || !self.blocks[parent].kind.has_text() {
            return None; // The blocks would vanish into it.
        }
        Some(self.shift(range, 1))
    }

    /// Shift+Tab.
    pub fn outdent(&mut self) -> Option<Change> {
        let range = self.selected_blocks();
        (self.blocks[range.start].depth > 0).then(|| self.shift(range, -1))
    }

    fn shift(&mut self, range: Range<usize>, by: i8) -> Change {
        let mut new = self.blocks[range.clone()].to_vec();
        for block in &mut new {
            block.depth = block.depth.saturating_add_signed(by).min(MAX_DEPTH);
        }
        self.apply(range, new, self.sel, Tag::Other)
    }

    /// A new empty paragraph below a block and what is nested in it, with the caret in it.
    pub fn paragraph_after(&mut self, block: usize) -> Change {
        let depth = self.blocks[block].depth;
        let at = if self.blocks[block].closed { self.subtree_end(block) } else { block + 1 };
        // Between a block and its nested ones, the new paragraph is the first of those.
        let depth = self.blocks.get(at).map_or(depth, |next| next.depth.max(depth));
        self.apply(at..at, vec![Block::empty(Kind::P).at_depth(depth)], caret(at, 0), Tag::Other)
    }

    pub fn delete_blocks(&mut self, range: Range<usize>) -> Change {
        let kept = |i: &usize| !range.contains(i) && self.blocks[*i].kind.has_text();
        let mut new = Vec::new();
        if !(0..self.blocks.len()).any(|i| kept(&i)) {
            new.push(Block::empty(Kind::P));
        }
        let at = range.start;
        // The caret goes to the text below, else above.
        let below = (range.end..self.blocks.len()).find(|i| self.blocks[*i].kind.has_text());
        let above = (0..at).rev().find(|i| self.blocks[*i].kind.has_text());
        let after = match (new.is_empty(), below, above) {
            (false, ..) => caret(at, 0),
            (true, Some(i), _) => caret(i - range.len(), 0),
            (true, None, above) => {
                let i = above.unwrap_or(0);
                caret(i, self.blocks[i].text.len())
            }
        };
        self.apply(range, new, after, Tag::Other)
    }

    /// Takes over a version of this page that came from another device. Blocks that both have keep
    /// their place on the screen, and the caret stays in its block. Returns whether anything but
    /// the title changed. Then nothing can be undone any more: those steps were about the old page.
    pub fn replace_with(&mut self, other: Doc) -> bool {
        self.title = other.title;
        self.sync = other.sync;
        self.version += 1;
        let same_meta = self.meta == other.meta;
        self.meta = other.meta;
        let same_board = self.board == other.board;
        if !same_board {
            self.board = other.board;
        }
        let known: HashMap<Rc<str>, Block> =
            self.blocks.iter().map(|block| (block.uid.clone(), block.clone())).collect();
        let mut blocks = other.blocks;
        for block in &mut blocks {
            let old = known.get(&block.uid);
            block.id = old.map_or(0, |old| old.id);
            block.rev = old.map_or(0, |old| old.rev);
            if old != Some(&*block) {
                self.stamp(block);
            }
        }
        if blocks == self.blocks && same_meta {
            return !same_board;
        }
        let place = |pos: Pos| -> Option<Pos> {
            let uid = &self.blocks[pos.block].uid;
            let at = blocks.iter().position(|block| block.uid == *uid && block.kind.has_text())?;
            let text = blocks[at].text.as_str();
            let mut off = pos.off.min(text.len());
            while !text.is_char_boundary(off) {
                off -= 1;
            }
            Some(Pos::new(at, off))
        };
        let sel = match (place(self.sel.anchor), place(self.sel.focus)) {
            (Some(anchor), Some(focus)) => Sel { anchor, focus },
            // Its block is gone: to the nearest text at the same height in the page.
            _ => {
                let near = self.sel.focus.block.min(blocks.len() - 1);
                let texts = (0..blocks.len()).filter(|i| blocks[*i].kind.has_text());
                caret(texts.min_by_key(|i| i.abs_diff(near)).unwrap_or(0), 0)
            }
        };
        self.blocks = blocks;
        self.sel = sel;
        self.pending = None;
        self.sealed = true;
        self.undo.clear();
        self.redo.clear();
        true
    }

    pub fn duplicate_blocks(&mut self, range: Range<usize>) -> Change {
        let mut new = self.blocks[range.clone()].to_vec();
        for block in &mut new {
            block.id = 0;
            // A comment is about one place.
            block.text.set_bits(0..block.text.len(), COMMENT, 0);
            block.uid = Rc::default();
        }
        let at = range.end;
        let after = if new[0].kind.has_text() { caret(at, new[0].text.len()) } else { self.sel };
        self.apply(at..at, new, after, Tag::Other)
    }

    /// Moves blocks to just before the block at `to`, and makes the first one `depth` deep.
    pub fn move_blocks(&mut self, range: Range<usize>, to: usize, depth: u8) -> Option<Change> {
        // They join the block they pass last.
        let near = if to > range.start { to - 1 } else { to };
        let col = self.blocks.get(near).and_then(|_| self.col_of(near)).cloned();
        self.move_blocks_to(range, to, depth, col)
    }

    /// The same, into a column that the caller picks: between two columns, `to` alone does not
    /// say which one is meant.
    pub fn move_blocks_to(
        &mut self,
        range: Range<usize>,
        to: usize,
        depth: u8,
        col: Option<Col>,
    ) -> Option<Change> {
        if range.is_empty() || (range.contains(&to) && to != range.start) {
            return None;
        }
        let by = i16::from(depth) - i16::from(self.blocks[range.start].depth);
        let same_column = self.col_of(range.start) == col.as_ref();
        if by == 0 && same_column && (to == range.start || to == range.end) {
            return None;
        }
        let mut moved = self.blocks[range.clone()].to_vec();
        for block in &mut moved {
            block.depth = (i16::from(block.depth) + by).clamp(0, i16::from(MAX_DEPTH)) as u8;
            block.col = if block.depth == 0 { col.clone() } else { None };
        }
        let count = range.len();
        let (all, start) = if to <= range.start {
            moved.extend_from_slice(&self.blocks[to..range.start]);
            (to..range.end, to)
        } else {
            let mut new = self.blocks[range.end..to].to_vec();
            new.append(&mut moved);
            moved = new;
            (range.start..to, to - count)
        };
        let has_text = (start..start + count).find(|i| moved[i - all.start].kind.has_text());
        let after = match has_text {
            Some(i) => caret(i, 0),
            // The caret stays with its own block, wherever that is now.
            None => {
                let id = self.blocks[self.sel.focus.block].id;
                match moved.iter().position(|block| block.id == id) {
                    Some(i) => caret(all.start + i, self.sel.focus.off),
                    None => Sel::caret(self.sel.focus),
                }
            }
        };
        Some(self.apply_as_is(all, moved, after, Tag::Other))
    }

    /// Where the caret would be if a drop between `to - 1` and `to` asked for `wanted` depth:
    /// at most one deeper than the block above, at least as deep as the block below.
    pub fn drop_depth(&self, range: &Range<usize>, to: usize, wanted: u8) -> u8 {
        let above = (0..to).rev().find(|i| !range.contains(i));
        let below = (to..self.blocks.len()).find(|i| !range.contains(i));
        let most = above.map_or(0, |i| {
            let block = &self.blocks[i];
            if block.closed || !block.kind.has_text() { block.depth } else { block.depth + 1 }
        });
        let least = below.map_or(0, |i| self.blocks[i].depth).min(most);
        wanted.clamp(least, most.min(MAX_DEPTH))
    }

    /// Makes a heading hide what is nested in it, or stop doing so. The first time, what stands
    /// below it goes into it: everything up to the next heading that is as large.
    pub fn set_folding(&mut self, block: usize, on: bool) -> Change {
        let depth = self.blocks[block].depth;
        let level = |kind: Kind| [Kind::H1, Kind::H2, Kind::H3, Kind::H4, Kind::H5, Kind::H6].iter().position(|h| *h == kind);
        let own = level(self.blocks[block].kind);
        let mut end = self.subtree_end(block);
        if on && end == block + 1 {
            let col = self.col_of(block).map(|col| (col.row.clone(), col.at));
            while end < self.blocks.len() {
                let next = &self.blocks[end];
                let ends = next.depth == depth && level(next.kind).is_some_and(|other| Some(other) <= own);
                let away = self.col_of(end).map(|col| (col.row.clone(), col.at)) != col;
                if next.depth < depth || ends || away {
                    break;
                }
                end += 1;
            }
        }
        let mut new = self.blocks[block..end].to_vec();
        let mut data = new[0].data.as_object().cloned().unwrap_or_default();
        data.insert("toggle".into(), on.into());
        new[0].data = Rc::new(Value::Object(data));
        let nested = self.subtree_end(block) - block;
        for (i, one) in new.iter_mut().enumerate().skip(1) {
            if on && nested == 1 {
                one.depth = (one.depth + 1).min(MAX_DEPTH);
            } else if !on && i < nested {
                one.depth -= 1;
            }
        }
        self.apply(block..end, new, self.sel, Tag::Other)
    }

    /// Turns a block into a button: a toggle that adds a copy of what is in it below itself.
    pub fn make_button(&mut self, block: usize) -> Change {
        let mut new = self.blocks[block].clone();
        let depth = new.depth;
        new.turn(Kind::Toggle);
        new.data = Rc::new(serde_json::json!({ "press": true }));
        new.closed = true;
        if new.text.is_empty() {
            new.text = Text::new("New to-do", 0);
        }
        let after = caret(block, new.text.len());
        let inside = Block::empty(Kind::Todo).at_depth((depth + 1).min(MAX_DEPTH));
        let none = self.subtree_end(block) == block + 1;
        let new = if none { vec![new, inside] } else { vec![new] };
        self.apply(block..block + 1, new, after, Tag::Other)
    }

    /// Presses such a button. `None`: there is nothing in it.
    pub fn press(&mut self, block: usize) -> Option<Change> {
        let end = self.subtree_end(block);
        let mut new = self.blocks[block + 1..end].to_vec();
        if !self.blocks[block].is_button() || new.is_empty() {
            return None;
        }
        for one in &mut new {
            one.id = 0;
            one.uid = Rc::default();
            one.depth = one.depth.saturating_sub(1);
            one.text.set_bits(0..one.text.len(), COMMENT, 0);
        }
        let first = new.iter().position(|one| one.kind.has_text());
        let after = first.map_or(self.sel, |at| caret(end + at, new[at].text.len()));
        Some(self.apply(end..end, new, after, Tag::Other))
    }

    pub fn set_closed(&mut self, block: usize, closed: bool) -> Change {
        let mut new = self.blocks[block].clone();
        new.closed = closed;
        // The caret must not stay behind in what is now hidden.
        let hides = closed && (block + 1..self.subtree_end(block)).contains(&self.sel.focus.block);
        let after = if hides { caret(block, new.text.len()) } else { self.sel };
        self.apply(block..block + 1, vec![new], after, Tag::Other)
    }

    /// New content for a block with data. While `typing`, neighbouring calls are one undo step.
    pub fn set_data(&mut self, block: usize, data: Value, typing: bool) -> Change {
        let mut new = self.blocks[block].clone();
        new.data = Rc::new(data);
        let tag = if typing { Tag::Data } else { Tag::Other };
        self.apply(block..block + 1, vec![new], self.sel, tag)
    }

    /// Saved with the page but not a step to undo, such as which view of a table is open.
    pub fn set_data_quiet(&mut self, block: usize, data: Value) -> Change {
        let mut new = self.blocks[block].clone();
        new.data = Rc::new(data);
        self.stamp(&mut new);
        self.blocks[block] = new;
        self.version += 1;
        Change { at: block, removed: 1, inserted: 1 }
    }

    /// Changes one value in the data and leaves the rest as it is.
    pub fn set_data_key(&mut self, block: usize, key: &str, value: Value) -> Change {
        let mut data = match &*self.blocks[block].data {
            Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        data.insert(key.into(), value);
        self.set_data(block, Value::Object(data), false)
    }
}
