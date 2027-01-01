//! Markdown while typing: `# `, `- `, `**bold**` and so on.
//!
//! It runs after the typed character is in the text and makes a second edit, so that undo
//! first gives back exactly what was typed.

use std::ops::Range;

use serde_json::json;

use crate::{
    BOLD, Block, CODE, Change, Doc, ITALIC, Kind, LINK, Pos, STRIKE, Sel, Style, Tag, caret, link,
};

/// A mark, and the style between two of them. Longer marks come first.
static MARKS: [(&str, Style); 5] =
    [("**", BOLD), ("__", BOLD), ("~~", STRIKE), ("`", CODE), ("*", ITALIC)];

impl Doc {
    /// To be called after one character was typed.
    pub fn markdown(&mut self) -> Option<Change> {
        if !self.sel.is_caret() {
            return None;
        }
        let Pos { block: at, off } = self.sel.focus;
        let block = &self.blocks[at];
        if block.kind.is_source() {
            return None;
        }
        let before = &block.text.as_str()[..off];
        match before.chars().next_back()? {
            ' ' if before.trim_end().ends_with('$') => self.typed_math(at, off),
            ' ' if block.kind == Kind::P => self.prefix(at, off),
            '`' if before == "```" => self.fence(at, off, ""),
            '-' if before == "---" && block.kind == Kind::P && off == block.text.len() => {
                Some(self.apply_slash(0..off, Kind::Divider))
            }
            '*' | '_' | '~' | '`' => self.inline(at, off),
            ')' => self.typed_link(at, off),
            _ => None,
        }
    }

    /// "```rust" and Enter.
    pub fn fence_on_enter(&mut self) -> Option<Change> {
        let Pos { block: at, off } = self.sel.focus;
        let block = &self.blocks[at];
        let language = block.text.as_str().strip_prefix("```")?;
        if !self.sel.is_caret()
            || !matches!(block.kind, Kind::P | Kind::Code)
            || off != block.text.len()
            || !language.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '#')
        {
            return None;
        }
        let language = language.to_string();
        self.fence(at, off, &language)
    }

    fn fence(&mut self, at: usize, off: usize, language: &str) -> Option<Change> {
        let mut block = self.blocks[at].clone();
        block.text.remove(0..off);
        block.turn(Kind::Code);
        let name = crate::highlight::Language::from_name(language).name();
        block.data = json!({ "lang": name }).into();
        Some(self.apply(at..at + 1, vec![block], caret(at, 0), Tag::Other))
    }

    fn prefix(&mut self, at: usize, off: usize) -> Option<Change> {
        let text = &self.blocks[at].text;
        let (kind, done) = match &text.as_str()[..off - 1] {
            "#" => (Kind::H1, false),
            "##" => (Kind::H2, false),
            "###" => (Kind::H3, false),
            "####" => (Kind::H4, false),
            "#####" => (Kind::H5, false),
            "######" => (Kind::H6, false),
            "-" | "*" | "+" => (Kind::Bullet, false),
            "[]" | "[ ]" => (Kind::Todo, false),
            "[x]" | "[X]" => (Kind::Todo, true),
            ">" => (Kind::Quote, false),
            number => {
                let digits = number.strip_suffix(['.', ')'])?;
                let good = (1..=3).contains(&digits.len())
                    && digits.chars().all(|c| c.is_ascii_digit());
                if !good {
                    return None;
                }
                (Kind::Numbered, false)
            }
        };
        let mut block: Block = self.blocks[at].clone();
        block.text.remove(0..off);
        block.turn(kind);
        block.done = done;
        Some(self.apply(at..at + 1, vec![block], caret(at, 0), Tag::Other))
    }

    /// Whether any of a range is inline code, where marks are only text.
    pub(crate) fn has_code(&self, at: usize, range: Range<usize>) -> bool {
        self.blocks[at].text.slice(range).runs().iter().any(|(_, style)| style & CODE != 0)
    }

    fn inline(&mut self, at: usize, off: usize) -> Option<Change> {
        let s = self.blocks[at].text.as_str();
        let before = &s[..off];
        let (mark, style) = MARKS.iter().find(|(mark, _)| before.ends_with(*mark))?;
        let n = mark.len();
        let inner_end = off - n;
        let open = before[..inner_end].rfind(*mark)?;
        let inner = &before[open + n..inner_end];
        let letter = mark.chars().next()?;
        // "**bold*" is only half typed, and "2 * 3 * 4" is not formatting.
        let doubled = |part: &str| part.ends_with(letter);
        if inner.is_empty()
            || (n == 1 && doubled(&before[..open]))
            || inner.starts_with(letter)
            || inner.starts_with(char::is_whitespace)
            || inner.ends_with(char::is_whitespace)
            || before[..open].chars().next_back().is_some_and(char::is_alphanumeric)
            || inner.contains('\n')
            || self.has_code(at, open..off)
        {
            return None;
        }
        let style = *style;
        let mut block = self.blocks[at].clone();
        block.text.remove(inner_end..off);
        block.text.remove(open..open + n);
        block.text.set_style(open..inner_end - n, style, true);
        let change =
            self.apply(at..at + 1, vec![block], caret(at, inner_end - n), Tag::Other);
        // What is typed next is plain again.
        self.pending = Some(self.blocks[at].text.style_at(inner_end - n) & !(style | LINK));
        Some(change)
    }

    /// `[text](address)`
    fn typed_link(&mut self, at: usize, off: usize) -> Option<Change> {
        let s = &self.blocks[at].text.as_str()[..off];
        let middle = s.rfind("](")?;
        let open = s[..middle].rfind('[')?;
        let url = &s[middle + 2..off - 1];
        let name = open + 1..middle;
        if name.is_empty()
            || url.is_empty()
            || url.contains(char::is_whitespace)
            || self.has_code(at, open..off)
        {
            return None;
        }
        let style = link(&address(url)?);
        let end = open + name.len();
        let mut block = self.blocks[at].clone();
        block.text.remove(middle..off);
        block.text.remove(open..open + 1);
        block.text.set_bits(open..end, LINK, style);
        Some(self.apply(at..at + 1, vec![block], caret(at, end), Tag::Other))
    }

    /// Pasting an address over selected text makes it a link.
    pub fn link_selection(&mut self, pasted: &str) -> Option<Change> {
        let Sel { anchor, focus } = self.sel;
        let looks_right = pasted.starts_with("http://") || pasted.starts_with("https://");
        if anchor == focus || !looks_right || pasted.trim().contains(char::is_whitespace) {
            return None;
        }
        self.style_selection(LINK, link(pasted.trim()))
    }
}

/// True for `file:`, `c:` and the like; false for a plain host with a port, such as `nas:3010`.
fn names_another_kind(address: &str) -> bool {
    let host = address.split(['/', '?', '#']).next().unwrap_or_default();
    host.split_once(':')
        .is_some_and(|(_, port)| port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()))
}

/// A typed address as one that can be opened, or `None` if its kind is not allowed. Only web
/// and mail addresses are, and `page:` with the name of a page: anything else could start a
/// program.
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let low = typed.to_ascii_lowercase();
    if typed.is_empty() || typed.contains(char::is_control) {
        None
    } else if let Some(uid) = typed.strip_prefix("page:") {
        crate::library::is_uid(uid).then(|| typed.into())
    } else if ["http://", "https://", "mailto:"].iter().any(|kind| low.starts_with(kind)) {
        Some(typed.into())
    } else if typed.contains('\\') || names_another_kind(&low) {
        None
    } else if typed.contains('@') && !typed.contains('/') {
        Some(format!("mailto:{typed}"))
    } else {
        Some(format!("https://{typed}"))
    }
}
