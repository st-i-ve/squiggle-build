//! The headings of a page, and how much is written in it.

use crate::{Doc, Kind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub block: usize,
    /// 1 to 6.
    pub level: u8,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub words: usize,
    /// Without spaces.
    pub letters: usize,
}

/// Counts as writing programs do: Chinese and Japanese characters are a word each.
pub fn count(text: &str) -> Counts {
    let mut counts = Counts::default();
    let mut in_word = false;
    for c in text.chars() {
        if c.is_whitespace() {
            in_word = false;
            continue;
        }
        counts.letters += 1;
        let ideograph = matches!(u32::from(c),
            0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff);
        if ideograph {
            counts.words += 1;
            in_word = false;
        } else if c.is_alphanumeric() {
            counts.words += usize::from(!in_word);
            in_word = true;
        } else if !matches!(c, '\'' | '’' | '-' | '.' | ',' | '_' | '@') {
            in_word = false;
        }
    }
    counts
}

impl Doc {
    /// Headings with text, in order.
    pub fn outline(&self) -> Vec<Heading> {
        let level = |kind: Kind| match kind {
            Kind::H1 => 1,
            Kind::H2 => 2,
            Kind::H3 => 3,
            Kind::H4 => 4,
            Kind::H5 => 5,
            _ => 6,
        };
        let blocks = self.blocks().iter().enumerate();
        blocks
            .filter(|(_, block)| block.kind.is_heading())
            .map(|(i, block)| Heading {
                block: i,
                level: level(block.kind),
                text: block.text.plain(0..block.text.len()).replace('\n', " ").trim().to_string(),
            })
            .filter(|heading| !heading.text.is_empty())
            .collect()
    }

    pub fn counts(&self) -> Counts {
        let mut all = Counts::default();
        for block in self.blocks() {
            let one = if block.kind.has_text() {
                count(block.text.as_str())
            } else if block.kind.has_cells() {
                let table = block.kind == Kind::Table;
                let read = if table { crate::table::plain_text } else { crate::database::plain_text };
                count(&read(&block.data))
            } else {
                continue;
            };
            all.words += one.words;
            all.letters += one.letters;
        }
        all
    }
}
