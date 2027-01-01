//! Blocks that are the same in several places. Every place has its own full copy inside a toggle
//! whose data has the same `sync` key, so a page is complete by itself, also without the others.
//! After an edit, whoever saves the pages hands the new copy to the other places.

use std::rc::Rc;

use serde_json::{Value, json};

use crate::text::COMMENT;
use crate::{Block, Change, Doc, Edit, Kind, MAX_DEPTH, Pos, Sel, Tag, Text, file, library};

/// What is in one such place, ready to be compared and to be put into another one.
#[derive(Clone, Debug)]
pub struct Shared {
    blocks: Vec<Block>,
    /// The same for two places that show the same.
    pub look: String,
}

impl Block {
    /// Set if the block is the head of a synced one.
    pub fn sync_key(&self) -> Option<&str> {
        let key = self.data.get("sync").and_then(Value::as_str)?;
        (self.kind == Kind::Toggle && library::is_uid(key)).then_some(key)
    }
}

/// Every key in a page file.
pub fn keys_in(page: &Value) -> Vec<String> {
    let blocks = page.get("blocks").and_then(Value::as_array).into_iter().flatten();
    let mut keys: Vec<String> =
        blocks.filter_map(|block| block["data"]["sync"].as_str().map(str::to_string)).collect();
    keys.sort();
    keys.dedup();
    keys
}

impl Doc {
    /// Puts these blocks into a new synced one. `None`: there is no room to nest them deeper.
    pub fn make_synced(&mut self, range: std::ops::Range<usize>) -> Option<Change> {
        let first = self.blocks.get(range.start)?;
        let depth = first.depth;
        let fits = |block: &Block| block.depth >= depth && block.depth < MAX_DEPTH;
        if !self.blocks[range.clone()].iter().all(fits) {
            return None;
        }
        let mut head = Block::new(Kind::Toggle, Text::new("Synced block", 0));
        head.depth = depth;
        head.col = first.col.clone();
        head.data = Rc::new(json!({ "sync": library::new_uid() }));
        let mut new = vec![head];
        new.extend(self.blocks[range.clone()].iter().cloned().map(|mut block| {
            block.depth += 1;
            block.col = None;
            block
        }));
        let down = |pos: Pos| if pos.block >= range.start { Pos::new(pos.block + 1, pos.off) } else { pos };
        let after = Sel { anchor: down(self.sel.anchor), focus: down(self.sel.focus) };
        Some(self.apply_as_is(range, new, after, Tag::Other))
    }

    /// From now on this place is on its own.
    pub fn stop_syncing(&mut self, block: usize) -> Change {
        self.set_data_key(block, "sync", Value::Null)
    }

    /// The places of the page, with where they start. One inside another of the same key is left
    /// out, and so is the outer one: it would grow without end.
    pub fn synced(&self) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        for (at, block) in self.blocks.iter().enumerate() {
            let Some(key) = block.sync_key() else { continue };
            let end = self.subtree_end(at);
            let above = (0..at).filter(|i| self.subtree_end(*i) > at);
            let mut near = (at + 1..end).chain(above);
            if !near.any(|i| self.blocks[i].sync_key() == Some(key)) {
                out.push((at, key.to_string()));
            }
        }
        out
    }

    pub fn shared(&self, at: usize) -> Shared {
        let depth = self.blocks[at].depth;
        let mut blocks = self.blocks[at..self.subtree_end(at)].to_vec();
        for block in &mut blocks {
            block.depth -= depth;
            block.id = 0;
            block.uid = Rc::default();
            block.col = None;
            // Comments belong to their page.
            block.text.set_bits(0..block.text.len(), COMMENT, 0);
        }
        // Each place is open or closed for itself.
        blocks[0].closed = false;
        let look = Value::Array(blocks.iter().map(file::write_block).collect()).to_string();
        Shared { blocks, look }
    }

    /// Makes the place at `at` look like `shared`. If `along`, it belongs to the edit before it, and
    /// both are undone together. `None`: it is like that already, or it is too deep for it.
    pub fn take_shared(&mut self, at: usize, shared: &Shared, along: bool) -> Option<Change> {
        if self.shared(at).look == shared.look {
            return None;
        }
        let end = self.subtree_end(at);
        let old = &self.blocks[at..end];
        let depth = old[0].depth;
        let mut new = shared.blocks.clone();
        if new.iter().any(|block| block.depth + depth > MAX_DEPTH) {
            return None;
        }
        for (i, block) in new.iter_mut().enumerate() {
            block.depth += depth;
            // What only changed keeps its name: links and linked databases find it by that.
            if let Some(old) = old.get(i).filter(|old| old.kind == block.kind) {
                block.id = old.id;
                block.uid = old.uid.clone();
            }
        }
        new[0].closed = old[0].closed;
        new[0].col = old[0].col.clone();
        let count = new.len();
        let place = |pos: Pos| {
            if pos.block < at {
                pos
            } else if pos.block >= end {
                Pos::new(pos.block - (end - at) + count, pos.off)
            } else {
                let block = pos.block.min(at + count - 1);
                let text = new[block - at].text.as_str();
                let off = (0..=pos.off.min(text.len())).rev().find(|off| text.is_char_boundary(*off));
                Pos::new(block, off.unwrap_or(0))
            }
        };
        let after = Sel { anchor: place(self.sel.anchor), focus: place(self.sel.focus) };
        let change = self.apply_as_is(at..end, new, after, Tag::Other);
        if along {
            self.join_last();
        }
        // The next letter is a step of its own, or it would be joined to the wrong blocks.
        self.sealed = true;
        Some(change)
    }

    /// Lets the other places in this page follow an edit at `at`. To be called until it is done: each
    /// call changes one of them, and is undone together with the edit.
    pub fn echo_synced(&mut self, at: usize) -> Option<Change> {
        if !self.blocks.iter().any(|block| block.sync_key().is_some()) {
            return None;
        }
        let places = self.synced();
        // The block before it as well: the edit may have taken away the last one of a place.
        for near in [Some(at), at.checked_sub(1)].into_iter().flatten() {
            for (from, key) in &places {
                if !(*from..self.subtree_end(*from)).contains(&near) {
                    continue;
                }
                let others: Vec<usize> =
                    places.iter().filter(|(i, known)| i != from && known == key).map(|(i, _)| *i).collect();
                if others.is_empty() {
                    continue;
                }
                let shared = self.shared(*from);
                for other in others {
                    if let Some(change) = self.take_shared(other, &shared, true) {
                        return Some(change);
                    }
                }
            }
        }
        None
    }

    /// Makes one undo step of the last two.
    fn join_last(&mut self) {
        let Some(second) = self.undo.pop() else { return };
        let Some(first) = self.undo.pop() else {
            self.undo.push(second);
            return;
        };
        let start = first.at.min(second.at);
        let end = (first.at + first.inserted.len()).max(second.at + second.removed.len());
        let end = end - second.removed.len() + second.inserted.len();
        let inserted = self.blocks[start..end].to_vec();
        let mut removed = inserted.clone();
        let from = second.at - start;
        removed.splice(from..from + second.inserted.len(), second.removed);
        let from = first.at - start;
        removed.splice(from..from + first.inserted.len(), first.removed);
        let mut meta = first.meta;
        meta.extend(second.meta);
        self.undo.push(Edit {
            at: start,
            removed,
            inserted,
            before: first.before,
            after: second.after,
            tag: Tag::Other,
            meta,
        });
    }
}
