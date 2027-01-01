//! Equations in a line of text. Each one is a single `ATOM` character whose style holds LaTeX.

use crate::{ATOM, Block, Change, Doc, INK, Kind, LINK, MARK, Pos, Tag, Text, caret, math, math_of};

const ONE: usize = ATOM.len_utf8();

impl Doc {
    /// The equation that starts at `off`, or that ends there.
    pub fn math_near(&self, block: usize, off: usize) -> Option<(usize, String)> {
        let text = &self.blocks[block].text;
        let at = |start: usize| {
            let here = text.as_str().get(start..)?.starts_with(ATOM);
            let style = here.then(|| text.style_at(start + ONE))?;
            Some((start, math_of(style)?))
        };
        at(off).or_else(|| at(off.checked_sub(ONE)?))
    }

    /// Puts an equation in the place of the selected text. `None` in code and without LaTeX.
    pub fn insert_math(&mut self, tex: &str) -> Option<Change> {
        let tex = tex.trim();
        let kind = self.blocks[self.sel.start().block].kind;
        if tex.is_empty() || kind.is_source() || !kind.has_text() {
            return None;
        }
        let crate::Cut { range, mut block, off } = self.cut();
        let style = block.text.style_at(off) & (INK | MARK);
        block.text.insert(off, &ATOM.to_string(), style | math(tex));
        let after = caret(range.start, off + ONE);
        Some(self.apply(range, vec![block], after, Tag::Other))
    }

    /// Changes the equation at `off`. Without LaTeX it goes away.
    pub fn set_math(&mut self, at: usize, off: usize, tex: &str) -> Option<Change> {
        let (off, old) = self.math_near(at, off)?;
        let tex = tex.trim();
        let mut block = self.blocks[at].clone();
        let style = block.text.style_at(off + ONE);
        block.text.remove(off..off + ONE);
        let mut end = off;
        if !tex.is_empty() {
            block.text.insert(off, &ATOM.to_string(), (style & !LINK) | math(tex));
            end += ONE;
        }
        (tex != old).then(|| self.apply(at..at + 1, vec![block], caret(at, end), Tag::Other))
    }

    /// `$x^2$` and a space make an equation in the line, `$$` and a space one of its own.
    pub(crate) fn typed_math(&mut self, at: usize, off: usize) -> Option<Change> {
        let text = &self.blocks[at].text;
        let before = text.as_str()[..off].strip_suffix("$ ")?;
        let close = before.len();
        // "$$" alone, or "$$x$$": the last "$" is gone already.
        let own = match before {
            "$" => Some(""),
            long => long.strip_prefix("$$").and_then(|tex| tex.strip_suffix('$')),
        };
        if let Some(tex) = own.filter(|_| self.blocks[at].kind == Kind::P)
            && off == text.len()
        {
            let tex = tex.trim().to_string();
            let new = Block::new(Kind::Equation, Text::new(&tex, 0)).at_depth(self.blocks[at].depth);
            return Some(self.apply(at..at + 1, vec![new], caret(at, tex.len()), Tag::Other));
        }
        let open = before.rfind('$')?;
        let tex = &before[open + 1..];
        // "5$ and 6$ " is about money.
        let free = before[..open].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        if tex.is_empty()
            || !free
            || before[..open].ends_with('$')
            || tex.starts_with(char::is_whitespace)
            || tex.ends_with(char::is_whitespace)
            || tex.contains(['\n', ATOM])
            || self.has_code(at, open..close)
        {
            return None;
        }
        let style = math(tex);
        let mut block = self.blocks[at].clone();
        block.text.remove(open..close + 1);
        block.text.insert(open, &ATOM.to_string(), style);
        let after: Pos = Pos::new(at, open + ONE + 1);
        Some(self.apply(at..at + 1, vec![block], crate::Sel::caret(after), Tag::Other))
    }
}
