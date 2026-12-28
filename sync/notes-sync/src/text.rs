//! Merges two edits of one formatted text, word by word.
//!
//! A text is a list of spans as in a page file: `[{"t": "Hello ", "b": true}, {"t": "you"}]`.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use serde_json::{Map, Value};
use similar::{Algorithm, DiffTag, capture_diff_slices};

/// Everything of a span but its text.
type Look = Rc<Map<String, Value>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rich {
    chars: Vec<char>,
    /// One for each character.
    looks: Vec<Look>,
}

impl Rich {
    pub fn plain(text: &str) -> Rich {
        let mut out = Rich::default();
        out.push(text, &Look::default());
        out
    }

    /// Anything that is not a list of spans reads as an empty text.
    pub fn read(value: &Value) -> Rich {
        let mut out = Rich::default();
        for span in value.as_array().into_iter().flatten() {
            let Some(span) = span.as_object() else { continue };
            let mut look = span.clone();
            if let Some(Value::String(text)) = look.remove("t") {
                out.push(&text, &Rc::new(look));
            }
        }
        out
    }

    pub fn to_value(&self) -> Value {
        let mut spans = Vec::new();
        let mut from = 0;
        while from < self.chars.len() {
            let look = &self.looks[from];
            let same = self.looks[from..].iter().take_while(|other| *other == look).count();
            let mut span = (**look).clone();
            span.insert("t".into(), self.chars[from..from + same].iter().collect::<String>().into());
            spans.push(Value::Object(span));
            from += same;
        }
        Value::Array(spans)
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    fn push(&mut self, text: &str, look: &Look) {
        for c in text.chars() {
            self.chars.push(c);
            self.looks.push(look.clone());
        }
    }

    fn push_part(&mut self, from: &Rich, range: Range<usize>) {
        self.chars.extend_from_slice(&from.chars[range.clone()]);
        self.looks.extend_from_slice(&from.looks[range]);
    }

    /// Takes over looks that Markdown cannot say, such as colours, for the words that stayed.
    pub fn keep_looks(&mut self, old: &Rich, keys: &[&str]) {
        let (old_words, new_words) = (Words::of(old), Words::of(self));
        for op in capture_diff_slices(Algorithm::Myers, &old_words.words, &new_words.words) {
            if op.tag() != DiffTag::Equal {
                continue;
            }
            let from = old_words.chars(op.old_range()).start;
            for (n, at) in new_words.chars(op.new_range()).enumerate() {
                let old_look = &old.looks[from + n];
                if keys.iter().any(|key| old_look.contains_key(*key)) {
                    let mut look = (*self.looks[at]).clone();
                    for key in keys {
                        if let Some(value) = old_look.get(*key) {
                            look.insert((*key).into(), value.clone());
                        }
                    }
                    self.looks[at] = Rc::new(look);
                }
            }
        }
    }
}

/// A text cut into words. Every space and punctuation mark is a word of its own.
struct Words {
    words: Vec<String>,
    /// Where each word starts, and the end of the text.
    starts: Vec<usize>,
}

impl Words {
    fn of(text: &Rich) -> Words {
        let mut words: Vec<String> = Vec::new();
        let mut starts = Vec::new();
        let mut in_word = false;
        for (i, c) in text.chars.iter().enumerate() {
            let letter = c.is_alphanumeric();
            match words.last_mut() {
                Some(word) if letter && in_word => word.push(*c),
                _ => {
                    words.push(c.to_string());
                    starts.push(i);
                }
            }
            in_word = letter;
        }
        starts.push(text.chars.len());
        Words { words, starts }
    }

    /// The characters that a range of words covers.
    fn chars(&self, words: Range<usize>) -> Range<usize> {
        self.starts[words.start]..self.starts[words.end]
    }
}

/// These words of the base became those words.
#[derive(Clone, Debug)]
struct Hunk {
    base: Range<usize>,
    new: Range<usize>,
}

struct Side<'a> {
    text: &'a Rich,
    words: Words,
    hunks: Vec<Hunk>,
    /// Where a word of the base went, if it stayed.
    stayed: HashMap<usize, usize>,
}

impl<'a> Side<'a> {
    fn new(base: &Words, text: &'a Rich) -> Side<'a> {
        let words = Words::of(text);
        let mut hunks: Vec<Hunk> = Vec::new();
        let mut same: Vec<(usize, usize)> = Vec::new();
        for op in capture_diff_slices(Algorithm::Myers, &base.words, &words.words) {
            let (old, new) = (op.old_range(), op.new_range());
            if op.tag() == DiffTag::Equal {
                same.extend(old.zip(new));
                continue;
            }
            // Two changes with only a space or a comma between them are one change. Without
            // this, two rewritten sentences would be mixed word by word.
            let word = |i: usize| base.words[i].starts_with(char::is_alphanumeric);
            let joins = hunks.last().is_some_and(|last| !(last.base.end..old.start).any(word));
            match hunks.last_mut() {
                Some(last) if joins => {
                    last.base.end = old.end;
                    last.new.end = new.end;
                }
                _ => hunks.push(Hunk { base: old, new }),
            }
        }
        let inside = |i: usize| hunks.iter().any(|h| h.base.contains(&i));
        let stayed = same.into_iter().filter(|(old, _)| !inside(*old)).collect();
        Side { text, words, hunks, stayed }
    }

    fn look(&self, base_word: usize, offset: usize) -> Option<&Look> {
        let word = *self.stayed.get(&base_word)?;
        self.text.looks.get(self.words.starts[word] + offset)
    }
}

/// `None`: both sides changed the same words, each in its own way.
pub fn merge(base: &Rich, local: &Rich, remote: &Rich) -> Option<Rich> {
    if local == remote || base == remote {
        return Some(local.clone());
    }
    if base == local {
        return Some(remote.clone());
    }
    let words = Words::of(base);
    let left = Side::new(&words, local);
    let right = Side::new(&words, remote);
    let mut out = Rich::default();
    let keep = |out: &mut Rich, range: Range<usize>| {
        for word in range {
            for (offset, i) in words.chars(word..word + 1).enumerate() {
                let old = &base.looks[i];
                let l = left.look(word, offset).unwrap_or(old);
                let r = right.look(word, offset).unwrap_or(old);
                out.chars.push(base.chars[i]);
                out.looks.push(merge_look(old, l, r));
            }
        }
    };

    let (mut l, mut r) = (0, 0);
    let mut at = 0;
    loop {
        let (next_l, next_r) = (left.hunks.get(l), right.hunks.get(r));
        let first = match (next_l, next_r) {
            (None, None) => break,
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (Some(a), Some(b)) => {
                if (a.base.start, a.base.end) <= (b.base.start, b.base.end) { a } else { b }
            }
        };
        // Everything that touches the same words is decided together.
        let mut region = first.base.clone();
        let (from_l, from_r) = (l, r);
        loop {
            let l_joins = left.hunks.get(l).is_some_and(|h| meets(&h.base, &region));
            let r_joins = right.hunks.get(r).is_some_and(|h| meets(&h.base, &region));
            let joined = if l_joins {
                l += 1;
                &left.hunks[l - 1]
            } else if r_joins {
                r += 1;
                &right.hunks[r - 1]
            } else {
                break;
            };
            region.start = region.start.min(joined.base.start);
            region.end = region.end.max(joined.base.end);
        }
        keep(&mut out, at..region.start);
        at = region.end;

        let (ours, theirs) = (&left.hunks[from_l..l], &right.hunks[from_r..r]);
        if theirs.is_empty() {
            push_side(&mut out, base, &words, &left, ours, &region);
            continue;
        }
        if ours.is_empty() {
            push_side(&mut out, base, &words, &right, theirs, &region);
            continue;
        }
        let only_deletes = |hunks: &[Hunk]| hunks.iter().all(|h| h.new.is_empty());
        if region.is_empty() {
            // Both wrote something at the same spot.
            let (a, b) = (&ours[0].new, &theirs[0].new);
            out.push_part(local, left.words.chars(a.clone()));
            if left.words.words[a.clone()] != right.words.words[b.clone()] {
                let more = &remote.chars[right.words.chars(b.clone())];
                let ends = out.chars.last().is_some_and(|c| c.is_alphanumeric());
                if ends && more.first().is_some_and(|c| c.is_alphanumeric()) {
                    out.push(" ", &Look::default());
                }
                out.push_part(remote, right.words.chars(b.clone()));
            }
        } else if only_deletes(ours) && only_deletes(theirs) {
            for word in region {
                let gone = |hunks: &[Hunk]| hunks.iter().any(|h| h.base.contains(&word));
                if !gone(ours) && !gone(theirs) {
                    keep(&mut out, word..word + 1);
                }
            }
        } else if only_deletes(ours) {
            push_side(&mut out, base, &words, &right, theirs, &region);
        } else if only_deletes(theirs) {
            push_side(&mut out, base, &words, &left, ours, &region);
        } else {
            let mut a = Rich::default();
            let mut b = Rich::default();
            push_side(&mut a, base, &words, &left, ours, &region);
            push_side(&mut b, base, &words, &right, theirs, &region);
            if a.chars != b.chars {
                return None;
            }
            out.push_part(&a, 0..a.chars.len());
        }
    }
    keep(&mut out, at..words.words.len());
    Some(out)
}

/// Whether a change belongs to a region. Next to each other is not enough, except for two
/// insertions at one spot.
fn meets(change: &Range<usize>, region: &Range<usize>) -> bool {
    if change == region {
        return true;
    }
    match (change.is_empty(), region.is_empty()) {
        (true, true) => false,
        (true, false) => region.start < change.start && change.start < region.end,
        (false, true) => change.start < region.start && region.start < change.end,
        (false, false) => change.start < region.end && region.start < change.end,
    }
}

/// One side's version of a region.
fn push_side(
    out: &mut Rich,
    base: &Rich,
    words: &Words,
    side: &Side,
    hunks: &[Hunk],
    region: &Range<usize>,
) {
    let mut at = region.start;
    let unchanged = |out: &mut Rich, range: Range<usize>| {
        for word in range {
            match side.stayed.get(&word) {
                Some(new) => out.push_part(side.text, side.words.chars(*new..*new + 1)),
                None => out.push_part(base, words.chars(word..word + 1)),
            }
        }
    };
    for hunk in hunks {
        unchanged(out, at..hunk.base.start);
        out.push_part(side.text, side.words.chars(hunk.new.clone()));
        at = hunk.base.end;
    }
    unchanged(out, at..region.end);
}

/// Bold on one side and a colour on the other give both.
fn merge_look(base: &Look, local: &Look, remote: &Look) -> Look {
    if base == local {
        return remote.clone();
    }
    if base == remote || local == remote {
        return local.clone();
    }
    let mut out = (**remote).clone();
    for key in base.keys().chain(local.keys()) {
        if base.get(key) != local.get(key) {
            match local.get(key) {
                Some(value) => out.insert(key.clone(), value.clone()),
                None => out.remove(key),
            };
        }
    }
    Rc::new(out)
}

/// For two texts without a common base: one of them if it contains the other.
pub fn wider(a: &str, b: &str) -> Option<bool> {
    if a.contains(b) {
        Some(true)
    } else if b.contains(a) {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(base: &str, local: &str, remote: &str) -> Option<String> {
        let merged = merge(&Rich::plain(base), &Rich::plain(local), &Rich::plain(remote));
        merged.map(|text| text.text())
    }

    #[test]
    fn different_words() {
        let merged = run("Buy milk and bread", "Buy oat milk and bread", "Buy milk and rye bread");
        assert_eq!(merged.unwrap(), "Buy oat milk and rye bread");
        assert_eq!(run("a b c", "X b c", "a b Y").unwrap(), "X b Y");
    }

    #[test]
    fn same_spot() {
        assert_eq!(run("Buy", "Buy milk", "Buy eggs").unwrap(), "Buy milk eggs");
        assert_eq!(run("", "milk", "eggs").unwrap(), "milk eggs");
        assert_eq!(run("Buy", "Buy milk", "Buy milk").unwrap(), "Buy milk");
    }

    #[test]
    fn collisions() {
        assert_eq!(run("the cat", "the car", "the cut"), None);
        assert_eq!(run("Buy milk now", "Call the dentist at noon", "Get some eggs today"), None);
        assert_eq!(run("Meet at 5", "Meet at 6", "Meet at 7"), None);
        assert_eq!(run("Meet at 5", "Meet at 6", "Meet at 6").unwrap(), "Meet at 6");
    }

    #[test]
    fn deletes() {
        // Both deleted something: both are gone.
        assert_eq!(run("a b c d", "a c d", "a b d").unwrap().replace(' ', ""), "ad");
        // A deleted sentence that was edited comes back.
        assert_eq!(run("One. Two three. Four.", "One.", "One. Two or three. Four.").unwrap(),
            "One. Two or three. Four.");
    }

    #[test]
    fn looks() {
        let base = Rich::read(&json!([{ "t": "red and bold" }]));
        let local = Rich::read(&json!([{ "t": "red", "ink": "red" }, { "t": " and bold" }]));
        let remote = Rich::read(&json!([{ "t": "red and " }, { "t": "bold", "b": true }]));
        let merged = merge(&base, &local, &remote).unwrap().to_value();
        assert_eq!(merged, json!([
            { "t": "red", "ink": "red" }, { "t": " and " }, { "t": "bold", "b": true }
        ]));
    }

    #[test]
    fn colours_survive_a_markdown_edit() {
        let old = Rich::read(&json!([{ "t": "big ", "ink": "red" }, { "t": "news" }]));
        let mut new = Rich::plain("very big news");
        new.keep_looks(&old, &["ink"]);
        assert_eq!(new.to_value(), json!([
            { "t": "very " }, { "t": "big ", "ink": "red" }, { "t": "news" }
        ]));
    }
}
