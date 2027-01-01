//! Footnotes. In the text a footnote is one character with the style `NOTE`, so it moves with
//! the words around it. Its own text is in the page's "footnotes" field. Numbers are not stored:
//! they follow the order in the page.

use serde_json::{Map, Value};

use crate::library::new_uid;
use crate::text::{note, note_of};
use crate::{Change, Doc, NOTE, Pos, Tag, caret};

/// Stands in the text for the number. The screen shows the number in its place.
pub const NOTE_CHAR: &str = "※";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub text: String,
    /// Its first place in the page.
    pub place: Pos,
}

impl Doc {
    fn note_texts(&self) -> Map<String, Value> {
        self.meta.get("footnotes").and_then(Value::as_object).cloned().unwrap_or_default()
    }

    /// The footnotes of the page. Number 1 comes first.
    pub fn notes(&self) -> Vec<Note> {
        let mut out: Vec<Note> = Vec::new();
        for (i, block) in self.blocks.iter().enumerate().filter(|(_, b)| b.text.is_annotated()) {
            for (range, style) in block.text.runs() {
                if let Some(id) = note_of(style)
                    && !out.iter().any(|known| *known.id == *id)
                {
                    let text = self.meta["footnotes"][&*id].as_str().unwrap_or("").into();
                    out.push(Note { id: id.to_string(), text, place: Pos::new(i, range.start) });
                }
            }
        }
        out
    }

    /// A new footnote behind the caret or the selected text. Returns its id too.
    pub fn add_note(&mut self) -> Option<(String, Change)> {
        let at = self.sel.end();
        if !self.blocks[at.block].kind.has_text() {
            return None;
        }
        let id = new_uid();
        let mut block = self.blocks[at.block].clone();
        block.text.insert(at.off, NOTE_CHAR, note(&id));
        let after = caret(at.block, at.off + NOTE_CHAR.len());
        let change = self.apply(at.block..at.block + 1, vec![block], after, Tag::Other);
        let mut texts = self.note_texts();
        texts.insert(id.clone(), "".into());
        self.join_field("footnotes", texts.into());
        Some((id, change))
    }

    pub fn set_note(&mut self, id: &str, text: &str) -> Option<Change> {
        let mut texts = self.note_texts();
        if texts.get(id).and_then(Value::as_str) == Some(text) {
            return None;
        }
        texts.insert(id.into(), text.into());
        Some(self.set_field("footnotes", texts.into()))
    }

    /// Takes the number out of the text, wherever it stands. Its words stay in the file.
    pub fn remove_note(&mut self, id: &str) -> Option<Change> {
        let style = note(id);
        let has = |i: &usize| self.blocks[*i].text.runs().iter().any(|(_, s)| s & NOTE == style);
        let found: Vec<usize> = (0..self.blocks.len()).filter(has).collect();
        let range = *found.first()?..found.last()? + 1;
        let mut new = self.blocks[range.clone()].to_vec();
        for block in &mut new {
            for (part, _) in block.text.runs().into_iter().rev().filter(|(_, s)| s & NOTE == style) {
                block.text.remove(part);
            }
        }
        // Text that a caret may stand in got shorter.
        let mut sel = self.sel;
        for pos in [&mut sel.anchor, &mut sel.focus] {
            if range.contains(&pos.block) {
                let old = self.blocks[pos.block].text.runs();
                let gone = old.iter().filter(|(_, s)| s & NOTE == style);
                pos.off -= gone.map(|(r, _)| pos.off.clamp(r.start, r.end) - r.start).sum::<usize>();
            }
        }
        Some(self.apply(range, new, sel, Tag::Other))
    }

    /// The footnote whose number is at `pos`, before or behind it.
    pub fn note_at(&self, pos: Pos) -> Option<String> {
        let runs = self.blocks[pos.block].text.runs();
        let near = runs.iter().filter(|(range, _)| (range.start..=range.end).contains(&pos.off));
        near.filter_map(|(_, style)| note_of(*style)).next().map(|id| id.to_string())
    }
}
