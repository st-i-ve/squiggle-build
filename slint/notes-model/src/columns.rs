//! Columns. Blocks that stand side by side have a `Col` each; there is no block around them. A row
//! of columns is an unbroken run of blocks with the same `Col::row`, and a new column starts where
//! `Col::at` changes. So nothing special is left behind when a column loses its last block.
//!
//! Only blocks at depth 0 count. What is nested in them goes along.

use std::ops::Range;
use std::rc::Rc;

use crate::{Block, Change, Doc, Kind, Tag, caret, library};

/// More would leave too little room for text.
pub const MOST_COLUMNS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Col {
    /// The same for all blocks of one row.
    pub row: Rc<str>,
    pub at: u8,
    /// The width of the column compared with the others of its row.
    pub width: u16,
}

const WIDTH: u16 = 1000;

/// One column: its blocks and its part of the row's width.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub blocks: Range<usize>,
    pub share: f32,
}

impl Doc {
    /// Every row with at least two columns.
    pub fn column_rows(&self) -> Vec<Vec<Column>> {
        let mut rows: Vec<Vec<Column>> = Vec::new();
        let mut last: Option<&Col> = None;
        for (i, block) in self.blocks.iter().enumerate() {
            if block.depth > 0 {
                if last.is_some()
                    && let Some(column) = rows.last_mut().and_then(|row| row.last_mut())
                {
                    column.blocks.end = i + 1;
                }
                continue;
            }
            if let Some(col) = &block.col {
                let same_row = last.is_some_and(|last| last.row == col.row);
                let same_column = same_row && last.is_some_and(|last| last.at == col.at);
                if !same_row {
                    rows.push(Vec::new());
                }
                if let Some(row) = rows.last_mut() {
                    match row.last_mut() {
                        Some(column) if same_column => column.blocks.end = i + 1,
                        _ => row.push(Column {
                            blocks: i..i + 1,
                            share: f32::from(col.width.clamp(100, 10_000)),
                        }),
                    }
                }
            }
            last = block.col.as_ref();
        }
        rows.retain(|row| row.len() > 1);
        for row in &mut rows {
            let all: f32 = row.iter().map(|column| column.share).sum();
            row.iter_mut().for_each(|column| column.share /= all);
        }
        rows
    }

    /// The block at depth 0 that `block` is nested in, or itself.
    fn root(&self, block: usize) -> usize {
        (0..=block).rev().find(|i| self.blocks[*i].depth == 0).unwrap_or(0)
    }

    /// The column a block stands in, also for nested ones.
    pub fn col_of(&self, block: usize) -> Option<&Col> {
        self.blocks[self.root(block)].col.as_ref()
    }

    /// Turns the caret's block into the first of `count` columns.
    pub fn make_columns(&mut self, count: usize) -> Option<Change> {
        let at = self.sel.focus.block;
        if self.blocks[at].depth > 0 || self.blocks[at].col.is_some() {
            return None;
        }
        let row: Rc<str> = library::new_uid().into();
        let range = at..self.subtree_end(at);
        let mut new = self.blocks[range.clone()].to_vec();
        new[0].col = Some(Col { row: row.clone(), at: 0, width: WIDTH });
        for i in 1..count.min(MOST_COLUMNS) {
            let mut block = Block::empty(Kind::P);
            block.col = Some(Col { row: row.clone(), at: i as u8, width: WIDTH });
            new.push(block);
        }
        // There has to be a way out below the row.
        if range.end == self.blocks.len() {
            new.push(Block::empty(Kind::P));
        }
        Some(self.apply_as_is(range, new, self.sel, Tag::Other))
    }

    /// Moves blocks into a new column on the right of the one that `target` is in.
    pub fn move_beside(&mut self, range: Range<usize>, target: usize) -> Option<Change> {
        let target = self.root(target);
        if range.is_empty() || range.contains(&target) {
            return None;
        }
        let row = match &self.blocks[target].col {
            Some(col) => {
                let same = |block: &Block| {
                    block.depth > 0 || block.col.as_ref().is_some_and(|c| c.row == col.row)
                };
                let above = self.blocks[..target].iter().rev().take_while(|b| same(b)).count();
                let below = self.blocks[target..].iter().take_while(|b| same(b)).count();
                // Nested blocks above the row belong to a block that is not part of it.
                let start = (target - above..=target).find(|i| self.blocks[*i].depth == 0)?;
                start..target + below
            }
            None => target..self.subtree_end(target),
        };
        let id: Rc<str> = match &self.blocks[target].col {
            Some(col) => col.row.clone(),
            None => library::new_uid().into(),
        };
        let all = row.start.min(range.start)..row.end.max(range.end);
        let mut new: Vec<Block> = Vec::new();
        let mut moved: Vec<Block> = Vec::new();
        let (mut at, mut last) = (0u8, self.blocks[row.start].col.clone());
        // Where the new column goes: behind the last block of the target's column.
        let (mut place, mut found) = (0, None);
        for i in all.clone() {
            let mut block = self.blocks[i].clone();
            if row.contains(&i) && block.depth == 0 {
                if block.col.as_ref().map(|c| c.at) != last.as_ref().map(|c| c.at) {
                    at += 1;
                    if found.is_some_and(|found| at == found + 1) {
                        at += 1; // Room for the new one.
                    }
                }
                last = block.col.clone();
                if i == target {
                    found = Some(at);
                }
                let width = block.col.as_ref().map_or(WIDTH, |c| c.width);
                block.col = Some(Col { row: id.clone(), at, width });
            }
            if range.contains(&i) {
                moved.push(block);
                continue;
            }
            new.push(block);
            if row.contains(&i) && found.is_none_or(|found| at == found) {
                place = new.len();
            }
        }
        let found = found?;
        if usize::from(at.max(found + 1)) + 1 > MOST_COLUMNS {
            return None;
        }
        let depth = moved[0].depth;
        for block in &mut moved {
            block.depth -= depth;
            let col = Col { row: id.clone(), at: found + 1, width: WIDTH };
            block.col = (block.depth == 0).then_some(col);
        }
        let start = all.start + place;
        let after = match moved.iter().position(|block| block.kind.has_text()) {
            Some(i) => caret(start + i, 0),
            None => {
                let i = (0..new.len()).find(|i| new[*i].kind.has_text())?;
                caret(all.start + i, 0)
            }
        };
        new.splice(place..place, moved);
        Some(self.apply_as_is(all, new, after, Tag::Other))
    }

    /// New widths for the columns of the row that starts with the block at `row`.
    pub fn set_shares(&mut self, row: usize, shares: &[f32]) -> Option<Change> {
        let columns = self.column_rows().into_iter().find(|r| r[0].blocks.start == row)?;
        let all = row..columns.last()?.blocks.end;
        let mut new = self.blocks[all.clone()].to_vec();
        for (column, share) in columns.iter().zip(shares) {
            for block in &mut new[column.blocks.start - row..column.blocks.end - row] {
                if let Some(col) = &mut block.col {
                    col.width = (share * 1000.0 * columns.len() as f32).clamp(100.0, 10_000.0) as u16;
                }
            }
        }
        Some(self.apply_as_is(all, new, self.sel, Tag::Other))
    }

    /// A paragraph at the end of the page, outside of any columns.
    pub fn paragraph_at_end(&mut self) -> Change {
        let at = self.blocks.len();
        self.apply_as_is(at..at, vec![Block::empty(Kind::P)], caret(at, 0), Tag::Other)
    }

    /// The column that new blocks in place of `range` belong to: that of the first block they
    /// replace, or of the one above.
    pub(crate) fn col_near(&self, range: &Range<usize>) -> Option<Col> {
        let near = if range.is_empty() { range.start.checked_sub(1)? } else { range.start };
        self.col_of(near).cloned()
    }
}
