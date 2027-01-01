//! Whiteboards are pages of their own, beside the pages for text, which show them as a card.
//!
//! Up to version 0.9 every page had a whiteboard on its other side. `Doc::split_board` moves such
//! a board to a page of its own and leaves a card in its place.

use std::rc::Rc;

use serde_json::{Value, json};


use crate::{Block, Change, Doc, Kind, Tag};

/// In the "view" field of a page file. Up to version 0.9 it said which side of a page showed, and
/// was "whiteboard" or not there.
const VIEW: &str = "board";

/// The page a board moves to has a name that comes from the page it was on, so that two devices
/// that move the same board end up with one page.
pub fn board_uid(page: &str) -> String {
    let half = |start: u64| {
        page.bytes().chain(*b"board").fold(start, |hash, byte| {
            let hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            hash ^ (hash >> 29)
        })
    };
    format!("{:016x}{:016x}", half(0xcbf2_9ce4_8422_2325), half(0x9e37_79b9_7f4a_7c15))
}

/// A picture of the whiteboard on another page. A click opens it.
pub fn board_card(page: &str) -> Block {
    let data = json!({ "board": true, "page": page, "name": "Whiteboard", "w": 1600, "h": 900 });
    Block::with_data(Kind::Image, data)
}

impl Block {
    /// The page whose whiteboard this picture shows.
    pub fn board_page(&self) -> Option<&str> {
        if self.is_board() { self.data["page"].as_str() } else { None }
    }
}

impl Doc {
    pub fn new_board(title: String) -> Doc {
        let mut doc = Doc::new(title, Vec::new());
        doc.put_field("view", VIEW.into());
        doc
    }

    /// A block in place of another one.
    pub fn swap_block(&mut self, at: usize, new: Block) -> Change {
        let old = &self.blocks[at];
        let new = Block { depth: old.depth, col: old.col.clone(), ..new };
        self.apply(at..at + 1, vec![new], self.sel, Tag::Other)
    }

    /// Puts a card for a whiteboard at the end of the page.
    pub fn add_board_card(&mut self, to: &str) -> Change {
        let end = self.blocks.len();
        self.apply(end..end, vec![board_card(to)], self.sel, Tag::Other)
    }

    pub fn is_board_page(&self) -> bool {
        self.meta().get("view").and_then(Value::as_str) == Some(VIEW)
    }

    /// Before the page is shown. A page with only a drawing on it becomes a page for that. From a
    /// page with text too, the drawing is taken away and returned as a page of its own with the
    /// name `to`; what showed it shows that page now, or else a card at the end does.
    pub fn split_board(&mut self, to: &str) -> Option<Doc> {
        if self.is_board_page() {
            return None;
        }
        let shows_own = |block: &Block| block.is_board() && block.board_page().is_none();
        let turned = self.meta().get("view").is_some();
        if self.is_blank() {
            if turned || !self.board.is_empty() {
                self.put_field("view", VIEW.into());
            }
            return None;
        }
        let shown = self.blocks.iter().any(shows_own);
        if turned {
            self.put_field("view", Value::Null);
        }
        if self.board.is_empty() && !shown {
            return None;
        }
        for block in self.blocks.iter_mut().filter(|block| shows_own(block)) {
            let mut data = (*block.data).clone();
            data["page"] = to.into();
            block.data = Rc::new(data);
        }
        if !shown {
            let mut card = board_card(to);
            self.stamp(&mut card);
            self.blocks.push(card);
        }
        self.version += 1;
        let title = if self.title.trim().is_empty() { "Whiteboard".into() } else { format!("{} – whiteboard", self.title.trim()) };
        let mut board = Doc::new_board(title);
        board.board = std::mem::take(&mut self.board);
        Some(board)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Body, Item, Rect};
    use crate::{Text, from_json, to_json};

    fn drawn(blocks: Vec<Block>) -> Doc {
        let mut doc = Doc::new("Home".into(), blocks);
        doc.board.begin();
        doc.board.put(Item::new(Rect::new(0.0, 0.0, 100.0, 60.0), Body::Shape(Default::default())));
        doc.board.commit();
        doc.put_field("view", "whiteboard".into());
        doc
    }

    #[test]
    fn a_drawing_behind_text_gets_its_own_page() {
        let mut doc = drawn(vec![Block::new(Kind::P, Text::new("Words", 0))]);
        let to = board_uid("0123456789abcdef0123456789abcdef");
        assert!(crate::library::is_uid(&to));
        assert_eq!(to, board_uid("0123456789abcdef0123456789abcdef"));
        assert_ne!(to, board_uid("0123456789abcdef0123456789abcdee"));
        let board = doc.split_board(&to).unwrap();
        assert!(!doc.is_board_page() && doc.board.is_empty());
        assert!(board.is_board_page() && board.board.len() == 1);
        assert_eq!(board.title, "Home – whiteboard");
        // Both are the same after a trip to the disk, and nothing moves a second time.
        let mut doc = from_json(&to_json(&doc)).unwrap();
        assert_eq!(doc.blocks()[0].text.as_str(), "Words");
        assert_eq!(doc.blocks().last().unwrap().board_page(), Some(to.as_str()));
        assert!(doc.split_board("other").is_none());
        let mut board = from_json(&to_json(&board)).unwrap();
        assert!(board.split_board("other").is_none());
        assert!(board.is_board_page() && board.board.len() == 1);
    }

    #[test]
    fn what_showed_the_board_goes_on_showing_it() {
        let own = Block::with_data(Kind::Image, json!({ "board": true, "caption": "Plan" }));
        let mut doc = drawn(vec![Block::new(Kind::P, Text::new("Words", 0)), own]);
        let count = doc.blocks().len();
        assert!(doc.split_board("abc").is_some());
        assert_eq!(doc.blocks().len(), count);
        assert_eq!(doc.blocks()[1].board_page(), Some("abc"));
        assert_eq!(doc.blocks()[1].data_str("caption"), "Plan");
    }

    #[test]
    fn a_page_with_only_a_drawing_is_a_whiteboard() {
        let mut doc = drawn(Vec::new());
        doc.put_field("view", Value::Null);
        assert!(doc.split_board("abc").is_none());
        assert!(doc.is_board_page() && doc.board.len() == 1);
        let mut plain = Doc::new("Text".into(), Vec::new());
        assert!(plain.split_board("abc").is_none() && !plain.is_board_page());
    }
}
