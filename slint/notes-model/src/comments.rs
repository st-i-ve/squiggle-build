//! Comments on a part of the text, with replies.
//!
//! What belongs to a comment is marked in the style of the text itself (`COMMENT` in text.rs),
//! so it moves along when the text is edited, split, merged or moved, and undo brings it back.
//! What people wrote is in the page's "comments" field.

use serde_json::{Value, json};

use crate::library::new_uid;
use crate::text::comments_of;
use crate::{Change, Doc, Pos, Tag};

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// Milliseconds since 1970.
    pub at: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub id: String,
    /// The text it was made about, as it was then.
    pub quote: String,
    pub done: bool,
    /// The comment itself, then the replies.
    pub messages: Vec<Message>,
    /// Where it starts now. `None`: the text was deleted.
    pub place: Option<Pos>,
}

fn message(value: &Value) -> Message {
    Message {
        at: value.get("at").and_then(Value::as_u64).unwrap_or(0),
        text: value.get("text").and_then(Value::as_str).unwrap_or("").into(),
    }
}

impl Doc {
    fn comment_list(&self) -> &[Value] {
        self.meta.get("comments").and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    /// Every comment, in the order of the text; those that lost their text come last.
    pub fn threads(&self) -> Vec<Thread> {
        if self.comment_list().is_empty() {
            return Vec::new();
        }
        let mut places: Vec<(String, Pos)> = Vec::new();
        for (i, block) in self.blocks.iter().enumerate().filter(|(_, b)| b.text.is_annotated()) {
            for (range, style) in block.text.runs() {
                for id in comments_of(style) {
                    if !places.iter().any(|(known, _)| *known == id) {
                        places.push((id, Pos::new(i, range.start)));
                    }
                }
            }
        }
        let mut threads: Vec<Thread> = self
            .comment_list()
            .iter()
            .map(|value| {
                let part = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or("");
                let replies = value.get("replies").and_then(Value::as_array);
                let mut messages = vec![message(value)];
                messages.extend(replies.into_iter().flatten().map(message));
                Thread {
                    id: part("id").into(),
                    quote: part("quote").into(),
                    done: value.get("done").and_then(Value::as_bool).unwrap_or(false),
                    messages,
                    place: places.iter().find(|(id, _)| id == part("id")).map(|(_, pos)| *pos),
                }
            })
            .collect();
        threads.sort_by_key(|thread| (thread.place.is_none(), thread.place, thread.messages[0].at));
        threads
    }

    pub(crate) fn has_comment(&self, id: &str) -> bool {
        let list = self.meta.get("comments").and_then(Value::as_array);
        list.into_iter().flatten().any(|thread| thread["id"] == id)
    }

    /// Ids of the comments that are not resolved.
    pub fn open_comments(&self) -> Vec<String> {
        let open = self.comment_list().iter().filter(|value| value["done"] != true);
        open.filter_map(|value| value["id"].as_str()).map(str::to_string).collect()
    }

    /// Whether there is selected text that a comment can be about.
    pub fn can_comment(&self) -> bool {
        (self.sel.start().block..=self.sel.end().block).any(|i| {
            self.blocks[i].kind.has_text() && self.sel_in_block(i).is_some_and(|part| !part.is_empty())
        })
    }

    /// Puts a comment on the selected text. Returns its id too.
    pub fn add_comment(&mut self, text: &str, now: u64) -> Option<(String, Change)> {
        let text = text.trim();
        if text.is_empty() || !self.can_comment() {
            return None;
        }
        let id = new_uid();
        let quote: String = self.selected_text().chars().take(200).collect();
        let range = self.sel.start().block..self.sel.end().block + 1;
        let mut new = self.blocks[range.clone()].to_vec();
        for (i, block) in range.clone().zip(&mut new) {
            if let Some(part) = self.sel_in_block(i)
                && block.kind.has_text()
            {
                block.text.map_comments(part, |mut ids| {
                    ids.push(id.clone());
                    ids
                });
            }
        }
        let mut list = self.comment_list().to_vec();
        list.push(json!({ "id": id, "at": now, "text": text, "quote": quote }));
        let change = self.apply(range, new, self.sel, Tag::Other);
        self.join_field("comments", list.into());
        Some((id, change))
    }

    fn edit_comment(&mut self, id: &str, f: impl FnOnce(&mut Value)) -> Option<Change> {
        let mut list = self.comment_list().to_vec();
        let at = list.iter().position(|value| value["id"] == id)?;
        f(&mut list[at]);
        Some(self.set_field("comments", list.into()))
    }

    pub fn reply(&mut self, id: &str, text: &str, now: u64) -> Option<Change> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        self.edit_comment(id, |value| {
            let new = json!({ "at": now, "text": text });
            match value.get_mut("replies").and_then(Value::as_array_mut) {
                Some(replies) => replies.push(new),
                None => value["replies"] = json!([new]),
            }
        })
    }

    /// New words for the comment (0) or one of its replies (from 1).
    pub fn rewrite_comment(&mut self, id: &str, message: usize, text: &str) -> Option<Change> {
        let text = text.trim();
        let thread = self.threads().into_iter().find(|thread| thread.id == id)?;
        if text.is_empty() || thread.messages.get(message)?.text == text {
            return None;
        }
        self.edit_comment(id, |value| match message.checked_sub(1) {
            None => value["text"] = text.into(),
            Some(reply) => value["replies"][reply]["text"] = text.into(),
        })
    }

    pub fn resolve_comment(&mut self, id: &str, done: bool) -> Option<Change> {
        self.edit_comment(id, |value| value["done"] = done.into())
    }

    /// Deletes a reply, or with message 0 the whole comment.
    pub fn delete_comment(&mut self, id: &str, message: usize) -> Option<Change> {
        if let Some(reply) = message.checked_sub(1) {
            let count = self.threads().into_iter().find(|t| t.id == id)?.messages.len();
            if message >= count {
                return None;
            }
            return self.edit_comment(id, |value| {
                if let Some(replies) = value.get_mut("replies").and_then(Value::as_array_mut) {
                    replies.remove(reply);
                }
            });
        }
        let mut list = self.comment_list().to_vec();
        list.retain(|value| value["id"] != id);
        if list.len() == self.comment_list().len() {
            return None;
        }
        let has = |i: &usize| {
            let runs = self.blocks[*i].text.runs();
            runs.iter().any(|(_, style)| comments_of(*style).iter().any(|known| known == id))
        };
        let marked: Vec<usize> = (0..self.blocks.len()).filter(has).collect();
        let at = self.sel.focus.block;
        let range = match (marked.first(), marked.last()) {
            (Some(first), Some(last)) => *first..last + 1,
            _ => at..at,
        };
        let mut new = self.blocks[range.clone()].to_vec();
        for block in &mut new {
            block.text.map_comments(0..block.text.len(), |mut ids| {
                ids.retain(|known| known != id);
                ids
            });
        }
        let change = self.apply(range, new, self.sel, Tag::Other);
        self.join_field("comments", if list.is_empty() { Value::Null } else { list.into() });
        Some(change)
    }

    /// The comments on the character behind `pos`.
    pub fn comments_at(&self, pos: Pos) -> Vec<String> {
        let text = &self.blocks[pos.block].text;
        if text.is_empty() { Vec::new() } else { comments_of(text.style_at((pos.off + 1).min(text.len()))) }
    }
}
