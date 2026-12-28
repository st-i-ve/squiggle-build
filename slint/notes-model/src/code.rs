//! Typing in code: brackets and quotes that close themselves, lines that keep their indent, and
//! the words that fit what is being typed.

use std::collections::HashSet;

use crate::{Change, Cut, Doc, Kind, Pos, Sel, Tag, highlight::Language};

const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
const INDENT: &str = "    ";

/// What a key did.
pub enum Typed {
    Change(Change),
    /// Only the caret moved: the bracket was already there.
    Moved,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Spaces and tabs at the start of the line that `off` is in.
fn indent_at(text: &str, off: usize) -> &str {
    let line = &text[text[..off].rfind('\n').map_or(0, |at| at + 1)..off];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

impl Doc {
    fn code_at_caret(&self) -> Option<(&str, usize)> {
        let Pos { block, off } = self.sel.focus;
        let here = &self.blocks[block];
        (here.kind.is_source() && self.sel.anchor.block == block).then(|| (here.text.as_str(), off))
    }

    /// One typed character in code. `None`: it is typed the usual way.
    pub fn type_in_code(&mut self, typed: &str) -> Option<Typed> {
        let mut letters = typed.chars();
        let (Some(c), None) = (letters.next(), letters.next()) else { return None };
        let (text, off) = self.code_at_caret()?;
        let quotes: &[char] = match self.blocks[self.sel.focus.block].kind {
            Kind::Code => &['"', '\'', '`'],
            // A quote is a prime in LaTeX.
            _ => &[],
        };
        let close = PAIRS.iter().find(|pair| pair.0 == c).map(|pair| pair.1);
        let close = close.or_else(|| quotes.contains(&c).then_some(c));

        if !self.sel.is_caret() {
            // Around what is selected, which stays selected.
            let close = close?;
            let (start, end) = (self.sel.start(), self.sel.end());
            let block = start.block;
            let mut new = self.blocks[block].clone();
            new.text.insert(end.off, close.encode_utf8(&mut [0; 4]), 0);
            new.text.insert(start.off, typed, 0);
            let by = c.len_utf8();
            let sel = Sel {
                anchor: Pos::new(block, start.off + by),
                focus: Pos::new(block, end.off + by),
            };
            return Some(Typed::Change(self.apply(block..block + 1, vec![new], sel, Tag::Other)));
        }

        let next = text[off..].chars().next();
        let before = text[..off].chars().next_back();
        let closes = PAIRS.iter().any(|pair| pair.1 == c) || quotes.contains(&c);
        if closes && next == Some(c) && self.is_closed_here(c, off) {
            let to = Pos::new(self.sel.focus.block, off + c.len_utf8());
            self.set_sel(Sel::caret(to));
            return Some(Typed::Moved);
        }
        // A bracket that closes a block goes back to where the block began.
        if let Some(pair) = PAIRS.iter().find(|pair| pair.1 == c) {
            let line = text[..off].rfind('\n').map_or(0, |at| at + 1);
            let blank = !text[line..off].is_empty() && text[line..off].trim().is_empty();
            let open = blank.then(|| opening(text, off, *pair)).flatten()?;
            let indent = indent_at(text, open + 1).to_string();
            let Cut { range, mut block, off } = self.cut();
            block.text.remove(line..off);
            block.text.insert(line, &format!("{indent}{c}"), 0);
            let at = Sel::caret(Pos::new(range.start, line + indent.len() + 1));
            return Some(Typed::Change(self.apply(range, vec![block], at, Tag::Typing)));
        }
        let close = close?;
        let free = next.is_none_or(|n| n.is_whitespace() || ")]},;:".contains(n) || quotes.contains(&n));
        // "don't", and Rust's 'a, need no second quote; nor does the last one of three.
        let quote = quotes.contains(&c);
        let alone = !quote || before.is_none_or(|b| !is_word(b) && b != c && b != '&' && b != '<' && b != '\\');
        if !free || !alone {
            return None;
        }
        let Cut { range, mut block, off } = self.cut();
        block.text.insert(off, &format!("{c}{close}"), 0);
        let at = Sel::caret(Pos::new(range.start, off + c.len_utf8()));
        Some(Typed::Change(self.apply(range, vec![block], at, Tag::Typing)))
    }

    /// Whether the closing `c` at the caret has a partner in front, so that typing it again only
    /// steps over it.
    fn is_closed_here(&self, c: char, off: usize) -> bool {
        let Some((text, _)) = self.code_at_caret() else { return false };
        match PAIRS.iter().find(|pair| pair.1 == c) {
            Some(pair) => opening(text, off, *pair).is_some(),
            None => {
                let line = &text[text[..off].rfind('\n').map_or(0, |at| at + 1)..off];
                line.matches(c).count() % 2 == 1
            }
        }
    }

    /// Enter in code: keeps the indent, and opens up a pair of brackets.
    pub fn enter_in_code(&mut self) -> Option<Change> {
        let (text, off) = self.code_at_caret()?;
        if !self.sel.is_caret() || self.blocks[self.sel.focus.block].kind != Kind::Code {
            return None;
        }
        let indent = indent_at(text, off).to_string();
        let before = text[..off].trim_end_matches([' ', '\t']).chars().next_back();
        let next = text[off..].chars().next();
        let opens = before.is_some_and(|c| "([{:".contains(c));
        let pair = PAIRS.iter().any(|(open, close)| before == Some(*open) && next == Some(*close));
        let inside = if opens { format!("\n{indent}{INDENT}") } else { format!("\n{indent}") };
        let after = if pair { format!("\n{indent}") } else { String::new() };
        let Cut { range, mut block, off } = self.cut();
        block.text.insert(off, &format!("{inside}{after}"), 0);
        let at = Sel::caret(Pos::new(range.start, off + inside.len()));
        Some(self.apply(range, vec![block], at, Tag::Other))
    }

    /// Backspace in code: an empty pair goes as a whole, and an indent by its steps.
    pub fn erase_in_code(&mut self) -> Option<Change> {
        let (text, off) = self.code_at_caret()?;
        let block = self.sel.focus.block;
        if !self.sel.is_caret() || off == 0 {
            return None;
        }
        let before = text[..off].chars().next_back()?;
        let next = text[off..].chars().next();
        let quotes = self.blocks[block].kind == Kind::Code && "\"'`".contains(before);
        let pair = PAIRS.iter().any(|(open, close)| *open == before && next == Some(*close));
        if pair || (quotes && next == Some(before)) {
            return Some(self.delete_in_block(block, off - 1..off + 1));
        }
        let line = text[..off].rfind('\n').map_or(0, |at| at + 1);
        let spaces = &text[line..off];
        if spaces.len() > 1 && spaces.bytes().all(|b| b == b' ') {
            let back = (spaces.len() - 1) % INDENT.len() + 1;
            return Some(self.delete_in_block(block, off - back..off));
        }
        None
    }

    /// Where the word at the caret starts, and the words that go on like it: those of the
    /// language, and those already in this block. Nothing before the second letter.
    pub fn code_words(&self) -> Option<(usize, Vec<String>)> {
        let (text, off) = self.code_at_caret()?;
        let block = &self.blocks[self.sel.focus.block];
        if block.kind != Kind::Code || !self.sel.is_caret() || text[off..].starts_with(is_word) {
            return None;
        }
        let start = off - text[..off].chars().rev().take_while(|c| is_word(*c)).map(char::len_utf8).sum::<usize>();
        let typed = &text[start..off];
        if typed.chars().count() < 2 || typed.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let wanted = typed.to_lowercase();
        let fits = |word: &str| {
            word.len() > typed.len() && word != typed && word.to_lowercase().starts_with(&wanted)
        };
        let language = Language::from_name(block.data_str("lang"));
        let fixed: Vec<&str> = language.words().collect();
        let mut seen = HashSet::new();
        let mut words = Vec::new();
        // The nearest ones first: what was just written is written again.
        let own = text[..start].split(|c| !is_word(c)).rev().chain(text[off..].split(|c| !is_word(c)));
        for word in own.chain(fixed.iter().copied()).filter(|word| fits(word)) {
            if seen.insert(word) {
                words.push(word.to_string());
            }
            if words.len() == 8 {
                break;
            }
        }
        (!words.is_empty()).then_some((start, words))
    }
}

/// The bracket that is still open in front of `off`.
fn opening(text: &str, off: usize, (open, close): (char, char)) -> Option<usize> {
    let mut deep = 0;
    for (at, c) in text[..off].char_indices().rev() {
        if c == close {
            deep += 1;
        } else if c == open {
            if deep == 0 {
                return Some(at);
            }
            deep -= 1;
        }
    }
    None
}
