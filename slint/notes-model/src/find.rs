//! Finding and replacing text in one page.

use std::ops::Range;

use crate::{Change, Doc, Kind, LINK, NOTE, Pos, Sel, Tag, database, table};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct How {
    /// Upper and lower case are different letters.
    pub case: bool,
    pub whole_words: bool,
}

/// One match. In a table or another block without text of its own, `range` is `None`: the block
/// is shown, but nothing in it is replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub block: usize,
    pub range: Option<Range<usize>>,
}

fn low(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    // Letters that turn into several in lower case only match themselves.
    let mut all = c.to_lowercase();
    match (all.next(), all.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// Where `query` stands in `text`. Matches never overlap.
pub fn matches(text: &str, query: &str, how: How) -> Vec<Range<usize>> {
    let same = |c: char| if how.case { c } else { low(c) };
    let query: Vec<char> = query.chars().map(same).collect();
    let Some(first) = query.first() else { return Vec::new() };
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut before = None;
    let mut done = 0;
    for (at, c) in text.char_indices() {
        let previous = before.replace(c);
        if at < done || same(c) != *first {
            continue;
        }
        let mut rest = text[at..].chars();
        if !query.iter().all(|wanted| rest.next().is_some_and(|c| same(c) == *wanted)) {
            continue;
        }
        let end = text.len() - rest.as_str().len();
        let letter = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        if how.whole_words && (letter(previous) || letter(rest.next())) {
            continue;
        }
        out.push(at..end);
        done = end;
    }
    out
}

impl Doc {
    pub fn find(&self, query: &str, how: How) -> Vec<Found> {
        let mut out = Vec::new();
        if query.is_empty() {
            return out;
        }
        for (i, block) in self.blocks().iter().enumerate() {
            if block.kind.has_text() {
                let all = matches(block.text.as_str(), query, how);
                out.extend(all.into_iter().map(|range| Found { block: i, range: Some(range) }));
                continue;
            }
            let hidden = match block.kind {
                Kind::Table => table::plain_text(&block.data),
                Kind::Database => database::plain_text(&block.data),
                Kind::Image | Kind::File => block.data_str("name").to_string(),
                Kind::Bookmark => format!("{}\n{}", block.data_str("title"), block.data_str("url")),
                _ => continue,
            };
            if !matches(&hidden, query, how).is_empty() {
                out.push(Found { block: i, range: None });
            }
        }
        out
    }

    /// Puts `with` in the place of every match in text, as one step to undo. The new words look
    /// like the first letter of the old ones, and comments on them stay.
    pub fn replace_found(&mut self, found: &[Found], with: &str) -> Option<Change> {
        let texts: Vec<(usize, Range<usize>)> =
            found.iter().filter_map(|f| Some((f.block, f.range.clone()?))).collect();
        let range = texts.first()?.0..texts.last()?.0 + 1;
        let mut new = self.blocks[range.clone()].to_vec();
        for (block, part) in texts.iter().rev() {
            let text = &mut new.get_mut(block.checked_sub(range.start)?)?.text;
            text.as_str().get(part.clone())?;
            let mut style = text.style_at(part.start + 1) & !NOTE;
            if style & LINK != 0 && !text.all_have(part.clone(), LINK) {
                style &= !LINK;
            }
            text.remove(part.clone());
            text.insert(part.start, with, style);
        }
        let (block, part) = texts.last()?;
        // Earlier matches in the same block moved the last one.
        let before = texts.iter().filter(|(b, _)| b == block).rev().skip(1);
        let start = before.fold(part.start, |at, (_, part)| at + with.len() - part.len());
        let after = Sel::caret(Pos::new(*block, start + with.len()));
        Some(self.apply(range, new, after, Tag::Other))
    }
}
