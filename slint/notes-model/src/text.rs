//! Formatted text: one string plus runs of style that cover it exactly.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// The flags below, and small numbers: text colour, highlight, link, comments and footnote.
pub type Style = u64;
pub const BOLD: Style = 1;
pub const ITALIC: Style = 2;
pub const CODE: Style = 4;
pub const UNDERLINE: Style = 8;
pub const STRIKE: Style = 16;
/// Text colour: 0 is the normal one, others are `COLORS` counted from 1.
pub const INK: Style = 0xf00;
/// Highlight colour, numbered the same way.
pub const MARK: Style = 0xf000;
/// See `link`.
pub const LINK: Style = 0xffff_0000;
/// See `comment`. As part of the style, comments move with their text through every edit.
pub const COMMENT: Style = 0xffff_0000_0000;
/// See `note`.
pub const NOTE: Style = 0xffff_0000_0000_0000;

/// The names used in the page file. The theme has one tint for each.
pub const COLORS: [&str; 8] =
    ["gray", "red", "orange", "yellow", "green", "teal", "blue", "purple"];

pub fn ink(color: u32) -> Style {
    (Style::from(color) << 8) & INK
}

pub fn mark(color: u32) -> Style {
    (Style::from(color) << 12) & MARK
}

pub fn ink_of(style: Style) -> u32 {
    ((style & INK) >> 8) as u32
}

pub fn mark_of(style: Style) -> u32 {
    ((style & MARK) >> 12) as u32
}

thread_local! {
    /// Every address used so far. Styles carry the place in this list, which keeps them small.
    static LINKS: RefCell<Vec<Rc<str>>> = const { RefCell::new(Vec::new()) };
}

/// The style for a link to `url`. An empty address gives 0, which means no link.
pub fn link(url: &str) -> Style {
    if url.is_empty() {
        return 0;
    }
    LINKS.with_borrow_mut(|links| {
        let at = links.iter().position(|known| **known == *url).unwrap_or_else(|| {
            links.push(url.into());
            links.len() - 1
        });
        // After 65535 different links in one session, new ones stay plain text.
        u16::try_from(at + 1).map_or(0, |n| Style::from(n) << 16)
    })
}

thread_local! {
    /// Ids of comments and footnotes, used like `LINKS`.
    static IDS: RefCell<Vec<Rc<str>>> = const { RefCell::new(Vec::new()) };
}

fn number_of(id: &str) -> Style {
    if id.is_empty() {
        return 0;
    }
    IDS.with_borrow_mut(|ids| {
        let at = ids.iter().position(|known| **known == *id).unwrap_or_else(|| {
            ids.push(id.into());
            ids.len() - 1
        });
        u16::try_from(at + 1).map_or(0, Style::from)
    })
}

fn id_of(number: Style) -> Option<Rc<str>> {
    IDS.with_borrow(|ids| ids.get((number as usize).checked_sub(1)?).cloned())
}

/// The style for text that these comments are about.
pub fn comment<S: AsRef<str>>(ids: &[S]) -> Style {
    let mut ids: Vec<&str> = ids.iter().map(AsRef::as_ref).filter(|id| !id.is_empty()).collect();
    ids.sort_unstable();
    ids.dedup();
    number_of(&ids.join(" ")) << 32
}

/// The ids of the comments on text with this style.
pub fn comments_of(style: Style) -> Vec<String> {
    let ids = id_of((style & COMMENT) >> 32);
    ids.map_or(Vec::new(), |ids| ids.split(' ').map(str::to_string).collect())
}

/// The style of the one character that stands for a footnote.
pub fn note(id: &str) -> Style {
    number_of(id) << 48
}

pub fn note_of(style: Style) -> Option<Rc<str>> {
    id_of((style & NOTE) >> 48)
}

/// The address of a link. Not the LaTeX of an equation, which is kept in the same place.
pub fn link_of(style: Style) -> Option<Rc<str>> {
    entry(style).filter(|url| !url.starts_with(TEX))
}

fn entry(style: Style) -> Option<Rc<str>> {
    let at = ((style & LINK) >> 16) as usize;
    LINKS.with_borrow(|links| links.get(at.checked_sub(1)?).cloned())
}

/// Stands in the text for an equation, whose LaTeX is in its style. So it is one character for
/// the caret, for deleting and for selecting.
pub const ATOM: char = '\u{fffc}';
/// Marks an entry of `LINKS` as LaTeX. No address that may be opened starts like this.
const TEX: &str = "tex:";

/// The style of an `ATOM` that shows this LaTeX.
pub fn math(tex: &str) -> Style {
    link(&format!("{TEX}{tex}"))
}

pub fn math_of(style: Style) -> Option<String> {
    entry(style)?.strip_prefix(TEX).map(str::to_string)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    len: usize,
    style: Style,
}

/// Offsets are always byte offsets on character boundaries.
/// Runs are never empty, and two neighbours never share a style.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    s: String,
    runs: Vec<Run>,
}

impl Text {
    pub fn new(s: &str, style: Style) -> Self {
        let mut text = Text::default();
        text.push(s, style);
        text
    }

    pub fn as_str(&self) -> &str {
        &self.s
    }

    pub fn len(&self) -> usize {
        self.s.len()
    }

    pub fn has_atoms(&self) -> bool {
        self.s.contains(ATOM)
    }

    /// The text of a range with each equation written as `$LaTeX$`, and without the characters
    /// that stand for footnotes.
    pub fn plain(&self, range: Range<usize>) -> String {
        let part = self.slice(range);
        let mut out = String::new();
        for (run, style) in part.runs() {
            if style & NOTE != 0 {
                continue;
            }
            match math_of(style) {
                Some(tex) => part.s[run].chars().for_each(|_| out.push_str(&format!("${tex}$"))),
                None => out.extend(part.s[run].chars().filter(|c| *c != ATOM)),
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.s.is_empty()
    }

    /// Every run with the byte range it covers.
    pub fn runs(&self) -> Vec<(Range<usize>, Style)> {
        let mut at = 0;
        self.runs
            .iter()
            .map(|run| {
                let range = at..at + run.len;
                at = range.end;
                (range, run.style)
            })
            .collect()
    }

    pub fn push(&mut self, s: &str, style: Style) {
        if s.is_empty() {
            return;
        }
        self.s.push_str(s);
        match self.runs.last_mut() {
            Some(last) if last.style == style => last.len += s.len(),
            _ => self.runs.push(Run { len: s.len(), style }),
        }
    }

    pub fn append(&mut self, other: &Text) {
        for (range, style) in other.runs() {
            self.push(&other.s[range], style);
        }
    }

    pub fn slice(&self, range: Range<usize>) -> Text {
        let mut out = Text::default();
        for (run, style) in self.runs() {
            let start = run.start.max(range.start);
            let end = run.end.min(range.end);
            if start < end {
                out.push(&self.s[start..end], style);
            }
        }
        out
    }

    pub fn insert(&mut self, at: usize, s: &str, style: Style) {
        let tail = self.slice(at..self.len());
        *self = self.slice(0..at);
        self.push(s, style);
        self.append(&tail);
    }

    pub fn remove(&mut self, range: Range<usize>) {
        let tail = self.slice(range.end..self.len());
        *self = self.slice(0..range.start);
        self.append(&tail);
    }

    /// The style that text typed at `at` takes: the character before it, or the first one.
    pub fn style_at(&self, at: usize) -> Style {
        self.runs()
            .iter()
            .find(|(range, _)| at <= range.end)
            .map_or(0, |(_, style)| *style)
    }

    /// The style for text that is typed at `at`. What stands right behind a link or a comment is
    /// not part of it, and nothing typed ever is a footnote.
    pub fn typing_style(&self, at: usize) -> Style {
        let style = self.style_at(at) & !NOTE;
        let next = if at > 0 && at < self.len() { self.style_at(at + 1) } else { 0 };
        let mut out = style & !(LINK | COMMENT);
        for mask in [LINK, COMMENT] {
            // An equation is one character: nothing typed beside it is part of it.
            let math = mask == LINK && math_of(style).is_some();
            if style & mask == next & mask && !math {
                out |= style & mask;
            }
        }
        out
    }

    /// Whether any of the text has a comment or a footnote.
    pub fn is_annotated(&self) -> bool {
        self.runs.iter().any(|run| run.style & (COMMENT | NOTE) != 0)
    }

    /// Replaces the comments on a range by what `f` makes of them.
    pub fn map_comments(&mut self, range: Range<usize>, f: impl Fn(Vec<String>) -> Vec<String>) {
        for (run, style) in self.runs() {
            let (start, end) = (run.start.max(range.start), run.end.min(range.end));
            if start < end {
                self.set_bits(start..end, COMMENT, comment(&f(comments_of(style))));
            }
        }
    }

    pub fn all_have(&self, range: Range<usize>, flag: Style) -> bool {
        self.slice(range).runs.iter().all(|run| run.style & flag != 0)
    }

    pub fn set_style(&mut self, range: Range<usize>, flag: Style, on: bool) {
        self.set_bits(range, flag, if on { flag } else { 0 });
    }

    /// Replaces the part of the style that `mask` covers, such as `INK` or `LINK`.
    pub fn set_bits(&mut self, range: Range<usize>, mask: Style, value: Style) {
        let mut out = self.slice(0..range.start);
        for (run, style) in self.runs() {
            let start = run.start.max(range.start);
            let end = run.end.min(range.end);
            if start < end {
                // An equation would lose its LaTeX with its link.
                let mask = if math_of(style).is_some() { mask & !LINK } else { mask };
                out.push(&self.s[start..end], (style & !mask) | (value & mask));
            }
        }
        out.append(&self.slice(range.end..self.len()));
        *self = out;
    }

    /// Plain text, for code. Comments and footnotes stay.
    pub fn clear_style(&mut self) {
        const KEEP: Style = COMMENT | NOTE;
        if self.s.contains(ATOM) {
            let mut out = Text::default();
            for (run, style) in self.runs() {
                match math_of(style) {
                    Some(tex) => out.push(&format!("${tex}$"), style & COMMENT),
                    None => out.push(&self.s[run], style & KEEP),
                }
            }
            *self = out;
        }
        if self.runs.iter().any(|run| run.style & !KEEP != 0) {
            self.set_bits(0..self.len(), !KEEP, 0);
        }
    }
}
