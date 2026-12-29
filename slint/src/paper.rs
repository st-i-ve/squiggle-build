//! Pages on paper: lays a page out in dark on white, and writes it as a PDF or as one picture.
//!
//! The page becomes a list of strips from top to bottom: a line of text, a picture, a line of a
//! table. A sheet ends between two strips, so nothing is cut through, however long it is.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use krilla::action::{Action, LinkAction};
use krilla::annotation::{LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::image::Image;
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::Fill;
use krilla::text::{Font, GlyphId, KrillaGlyph};
use notes_model::table::Table;
use notes_model::{
    BOLD, Block, CODE, Doc, ITALIC, Kind, NOTE, STRIKE, Style, Text, UNDERLINE, export, ink_of,
    link_of, mark_of, note_of,
};
use parley::fontique::{Collection, SourceCache};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontData, FontFamily, FontFamilyName, FontStyle,
    FontWeight, GenericFamily, LayoutContext, LineHeight, OverflowWrap, StyleProperty,
};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, Size as FontSize};
use skrifa::outline::{DrawSettings, OutlinePen};

use crate::media::Pixels;

/// The width of the text, in the same units as on the screen.
const WIDTH: f32 = 720.0;
const NEST: f32 = 24.0;

type Rgb = [u8; 3];
const TEXT: Rgb = [0x1a, 0x1a, 0x1a];
const MUTED: Rgb = [0x6b, 0x6b, 0x6b];
const LINE: Rgb = [0xd0, 0xd0, 0xd0];
const BOX: Rgb = [0xf5, 0xf5, 0xf5];
const LINK: Rgb = [0x1f, 0x5f, 0xc4];
/// Readable on white, one for each of `COLORS`: for text, and for what is behind it.
const INKS: [Rgb; 8] = [
    [0x6b, 0x6b, 0x6b], [0xc4, 0x30, 0x2b], [0xb8, 0x5c, 0x00], [0x8a, 0x6d, 0x00],
    [0x1a, 0x7f, 0x37], [0x0b, 0x7a, 0x75], [0x1f, 0x5f, 0xc4], [0x7a, 0x3f, 0xc0],
];
const MARKS: [Rgb; 8] = [
    [0xe8, 0xe8, 0xe8], [0xfb, 0xd9, 0xd7], [0xfd, 0xe3, 0xc8], [0xfd, 0xf0, 0xb8],
    [0xd3, 0xf0, 0xda], [0xcd, 0xee, 0xec], [0xd6, 0xe6, 0xfb], [0xe8, 0xdb, 0xf8],
];

struct Glyph {
    id: u32,
    advance: f32,
    x: f32,
    y: f32,
    range: Range<usize>,
}

enum Shape {
    Letters { font: FontData, size: f32, ink: Rgb, x: f32, y: f32, glyphs: Vec<Glyph>, text: Rc<str> },
    Area { x: f32, y: f32, w: f32, h: f32, fill: Rgb },
    Picture { at: usize, x: f32, y: f32, w: f32, h: f32 },
    Link { x: f32, y: f32, w: f32, h: f32, url: Rc<str> },
}

impl Shape {
    fn moved(mut self, dx: f32, dy: f32) -> Shape {
        match &mut self {
            Shape::Letters { x, y, .. }
            | Shape::Area { x, y, .. }
            | Shape::Picture { x, y, .. }
            | Shape::Link { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
        }
        self
    }
}

#[derive(Default)]
struct Strip {
    /// Empty space above, which falls away at the top of a sheet.
    gap: f32,
    height: f32,
    /// Stays on the same sheet as the next one, like a heading.
    sticks: bool,
    shapes: Vec<Shape>,
}

/// How a stretch of text looks as a whole.
#[derive(Clone, Copy)]
struct Look {
    size: f32,
    line: f32,
    bold: bool,
    mono: bool,
    ink: Rgb,
}

const BODY: Look = Look { size: 15.0, line: 23.0, bold: false, mono: false, ink: TEXT };
/// Bold text from this size on is a heading or the title, in their own font.
const HEAD: f32 = 16.0;
const CELL: Look = Look { size: 13.0, line: 19.0, ..BODY };

pub struct Paper<'a> {
    fonts: FontContext,
    context: LayoutContext<()>,
    strips: Vec<Strip>,
    pictures: Vec<Pixels>,
    read: &'a mut dyn FnMut(&str) -> Option<Pixels>,
    /// The title of another page.
    title: &'a dyn Fn(&str) -> Option<String>,
    /// The number of each footnote.
    notes: HashMap<String, usize>,
}

fn family(mono: bool) -> FontFamily<'static> {
    let (name, other) = if mono {
        ("JetBrains Mono", GenericFamily::Monospace)
    } else {
        ("Inter", GenericFamily::SystemUi)
    };
    FontFamily::List(vec![FontFamilyName::named(name), FontFamilyName::Generic(other)].into())
}

fn head_family() -> FontFamily<'static> {
    let name = FontFamilyName::named(crate::layout::HEAD_FONT);
    FontFamily::List(vec![name, FontFamilyName::Generic(GenericFamily::SystemUi)].into())
}

/// The blocks nested in block `at`.
fn inside(blocks: &[Block], at: usize) -> Range<usize> {
    let depth = blocks[at].depth;
    let count = blocks[at + 1..].iter().take_while(|block| block.depth > depth).count();
    at + 1..at + 1 + count
}

/// `fonts`: the list that Slint uses, which has the fonts of this app.
pub fn lay_out<'a>(
    doc: &Doc,
    fonts: Collection,
    read: &'a mut dyn FnMut(&str) -> Option<Pixels>,
    title: &'a dyn Fn(&str) -> Option<String>,
) -> Paper<'a> {
    let notes = doc.notes();
    let mut paper = Paper {
        fonts: FontContext { collection: fonts, source_cache: SourceCache::default() },
        context: LayoutContext::new(),
        strips: Vec::new(),
        pictures: Vec::new(),
        read,
        title,
        notes: notes.iter().enumerate().map(|(i, note)| (note.id.clone(), i + 1)).collect(),
    };
    if let Some(file) = doc.meta()["cover"]["file"].as_str() {
        paper.picture(file, "", 0.0, None, None);
    }
    let name = if doc.title.trim().is_empty() { "Untitled" } else { doc.title.trim() };
    paper.words(name, Look { size: 30.0, line: 40.0, bold: true, ..BODY }, 0.0, 12.0, true);
    let mut about: Vec<(String, String)> = Vec::new();
    if !doc.tags().is_empty() {
        about.push(("Tags".into(), doc.tags().join(", ")));
    }
    about.extend(doc.props().into_iter().map(|prop| (prop.name, prop.value)));
    for (name, value) in about {
        paper.words(&format!("{name}: {value}"), Look { ink: MUTED, ..CELL }, 0.0, 2.0, false);
    }
    paper.blocks(doc.blocks());
    for (i, note) in notes.iter().enumerate() {
        if i == 0 {
            paper.rule();
        }
        paper.words(&format!("[{}] {}", i + 1, note.text), CELL, 0.0, 4.0, false);
    }
    paper
}

impl Paper<'_> {
    fn blocks(&mut self, blocks: &[Block]) {
        let mut numbers = [0usize; notes_model::MAX_DEPTH as usize + 2];
        // How deep the boxes are that the block is in, with their colours.
        let mut boxes: Vec<(usize, f32, Kind)> = Vec::new();
        for (i, block) in blocks.iter().enumerate() {
            let depth = usize::from(block.depth);
            numbers[depth + 1..].fill(0);
            numbers[depth] = if block.kind == Kind::Numbered { numbers[depth] + 1 } else { 0 };
            boxes.retain(|(end, ..)| i < *end);
            let left = depth as f32 * NEST;
            let from = self.strips.len();
            self.block(block, left, numbers[depth]);
            if matches!(block.kind, Kind::Quote | Kind::Callout) {
                boxes.push((inside(blocks, i).end, left, block.kind));
            }
            for (_, left, kind) in &boxes {
                self.shade(from, *left, *kind);
            }
        }
    }

    /// Puts the box of a quote or callout behind the strips from `from` on.
    fn shade(&mut self, from: usize, left: f32, kind: Kind) {
        for strip in &mut self.strips[from..] {
            // The gap belongs to the box as well.
            let (y, h) = (-strip.gap, strip.height + strip.gap);
            let bar = Shape::Area { x: left, y, w: 3.0, h, fill: LINE };
            strip.shapes.insert(0, bar);
            if kind == Kind::Callout {
                strip.shapes.insert(0, Shape::Area { x: left, y, w: WIDTH - left, h, fill: BOX });
            }
        }
    }

    fn block(&mut self, block: &Block, left: f32, number: usize) {
        let heading = |size: f32| Look { size, line: (size * 1.35).round(), bold: true, ..BODY };
        match block.kind {
            Kind::H1 => self.text(&block.text, heading(26.0), left, 22.0, true),
            Kind::H2 => self.text(&block.text, heading(21.0), left, 18.0, true),
            Kind::H3 => self.text(&block.text, heading(18.0), left, 14.0, true),
            Kind::H4 | Kind::H5 | Kind::H6 => self.text(&block.text, heading(15.0), left, 12.0, true),
            Kind::Bullet | Kind::Numbered | Kind::Todo | Kind::Toggle => {
                let from = self.strips.len();
                let look = if block.done && block.kind == Kind::Todo { Look { ink: MUTED, ..BODY } } else { BODY };
                self.text(&block.text, look, left + NEST, 3.0, false);
                self.marker(from, block, left, number);
            }
            Kind::Quote | Kind::Callout => self.text(&block.text, BODY, left + 16.0, 10.0, false),
            Kind::Code => {
                let from = self.strips.len();
                let look = Look { size: 12.5, line: 19.0, mono: true, ..BODY };
                self.words(block.text.as_str(), look, left + 12.0, 10.0, false);
                for strip in &mut self.strips[from..] {
                    let (w, h) = (WIDTH - left, strip.height);
                    strip.shapes.insert(0, Shape::Area { x: left, y: 0.0, w, h, fill: BOX });
                }
            }
            Kind::Divider => self.rule(),
            Kind::Image => {
                let width = block.data["width"].as_f64().map(|width| width as f32);
                self.picture(block.data_str("file"), block.data_str("name"), left, width, block.crop());
                if !block.data_str("caption").is_empty() {
                    self.words(block.data_str("caption"), Look { ink: MUTED, ..CELL }, left, 4.0, false);
                }
            }
            Kind::File => self.words(&format!("File: {}", block.data_str("name")), BODY, left, 6.0, false),
            Kind::Bookmark => {
                let (url, title) = (block.data_str("url"), block.data_str("title"));
                let shown = if title.is_empty() { url } else { title };
                self.text(&Text::new(shown, notes_model::link(url)), BODY, left, 6.0, false);
                if !title.is_empty() {
                    self.words(url, Look { ink: MUTED, ..CELL }, left, 0.0, false);
                }
            }
            Kind::Page => {
                let title = (self.title)(block.data_str("page"));
                self.words(&title.unwrap_or_else(|| "Another page".into()), BODY, left, 6.0, false);
            }
            Kind::Table => {
                let table = Table::read(&block.data);
                let widths: Vec<f32> = table.columns.iter().map(|column| column.width).collect();
                let rows: Vec<Vec<String>> = table.rows.into_iter().map(|row| row.cells).collect();
                self.table(&rows, &widths, table.header, left);
            }
            Kind::Database => {
                let (name, rows, _) = export::grid(&block.data);
                if !name.is_empty() {
                    self.words(&name, heading(15.0), left, 12.0, true);
                }
                let widths = vec![1.0; rows.first().map_or(1, Vec::len)];
                self.table(&rows, &widths, true, left);
            }
            Kind::Unknown => {
                let text = "(This block was made by a newer version of the app)";
                self.words(text, Look { ink: MUTED, ..BODY }, left, 6.0, false);
            }
            _ => self.text(&block.text, BODY, left, 8.0, false),
        }
    }

    fn rule(&mut self) {
        let line = Shape::Area { x: 0.0, y: 0.0, w: WIDTH, h: 1.0, fill: LINE };
        self.strips.push(Strip { gap: 14.0, height: 9.0, sticks: false, shapes: vec![line] });
    }

    /// What stands in front of a list item.
    fn marker(&mut self, from: usize, block: &Block, left: f32, number: usize) {
        let mut shapes = Vec::new();
        match block.kind {
            Kind::Todo => {
                let square = |inset: f32, fill: Rgb| {
                    let side = 13.0 - 2.0 * inset;
                    Shape::Area { x: left + 1.0 + inset, y: 5.0 + inset, w: side, h: side, fill }
                };
                shapes.push(square(0.0, MUTED));
                shapes.push(square(1.0, [0xff; 3]));
                if block.done {
                    shapes.push(square(3.0, MUTED));
                }
            }
            Kind::Bullet => {
                shapes.push(Shape::Area { x: left + 6.0, y: 9.5, w: 4.5, h: 4.5, fill: MUTED });
            }
            kind => {
                let mark = if kind == Kind::Numbered { format!("{number}.") } else { "›".to_string() };
                let text = Text::new(&mark, 0);
                let lines = self.lines(&text, Look { ink: MUTED, ..BODY }, 60.0);
                let first = lines.into_iter().next().unwrap_or_default();
                shapes.extend(first.into_iter().map(|shape| shape.moved(left, 0.0)));
            }
        }
        if let Some(strip) = self.strips.get_mut(from) {
            strip.shapes.extend(shapes);
        }
    }

    fn picture(&mut self, file: &str, name: &str, left: f32, width: Option<f32>, crop: Option<[f32; 4]>) {
        let pixels = (self.read)(file).map(|pixels| match crop {
            Some(part) => cut_out(pixels, part),
            None => pixels,
        });
        let Some(pixels) = pixels else {
            return self.words(&format!("(Picture: {name})"), Look { ink: MUTED, ..BODY }, left, 6.0, false);
        };
        let (own_w, own_h) = (pixels.w.max(1) as f32, pixels.h.max(1) as f32);
        // Never higher than most of a sheet.
        let w = width.unwrap_or(own_w).min(WIDTH - left).min(860.0 * own_w / own_h).max(1.0);
        let h = w * own_h / own_w;
        self.pictures.push(pixels);
        let shape = Shape::Picture { at: self.pictures.len() - 1, x: left, y: 0.0, w, h };
        self.strips.push(Strip { gap: 10.0, height: h, sticks: false, shapes: vec![shape] });
    }

    /// Lines with the same place in their cells are one strip, so that a long row can go on on
    /// the next sheet.
    fn table(&mut self, rows: &[Vec<String>], widths: &[f32], header: bool, left: f32) {
        const PAD: f32 = 6.0;
        let count = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let all: f32 = widths.iter().take(count).sum::<f32>().max(1.0);
        let most = WIDTH - left;
        // Small tables keep their size.
        let factor = if all < count as f32 * 10.0 { most / all } else { (most / all).min(1.0) };
        let widths: Vec<f32> =
            (0..count).map(|i| widths.get(i).copied().unwrap_or(all / count as f32) * factor).collect();
        let wide: f32 = widths.iter().sum();
        for (i, row) in rows.iter().enumerate() {
            let look = Look { bold: header && i == 0, ..CELL };
            let mut cells: Vec<Vec<Vec<Shape>>> = Vec::new();
            for (cell, width) in row.iter().zip(&widths) {
                cells.push(self.lines(&Text::new(cell, 0), look, (width - 2.0 * PAD).max(8.0)));
            }
            let high = cells.iter().map(Vec::len).max().unwrap_or(1).max(1);
            for line in 0..high {
                let (first, last) = (line == 0, line + 1 == high);
                let top = if first { PAD } else { 0.0 };
                let height = top + CELL.line + if last { PAD } else { 0.0 };
                let area = |x: f32, y: f32, w: f32, h: f32| Shape::Area { x, y, w, h, fill: LINE };
                let mut shapes = Vec::new();
                if header && i == 0 {
                    shapes.push(Shape::Area { x: left, y: 0.0, w: wide, h: height, fill: BOX });
                }
                if first {
                    shapes.push(area(left, 0.0, wide, 1.0));
                }
                if last && i + 1 == rows.len() {
                    shapes.push(area(left, height, wide + 1.0, 1.0));
                }
                let mut x = left;
                for (at, width) in widths.iter().enumerate() {
                    shapes.push(area(x, 0.0, 1.0, height));
                    if let Some(line) = cells.get_mut(at).and_then(|cell| cell.get_mut(line)) {
                        shapes.extend(std::mem::take(line).into_iter().map(|s| s.moved(x + PAD, top)));
                    }
                    x += width;
                }
                shapes.push(area(x, 0.0, 1.0, height));
                let gap = if first && i == 0 { 10.0 } else { 0.0 };
                self.strips.push(Strip { gap, height, sticks: header && i == 0, shapes });
            }
        }
    }

    fn words(&mut self, text: &str, look: Look, left: f32, gap: f32, sticks: bool) {
        self.text(&Text::new(text, 0), look, left, gap, sticks);
    }

    fn text(&mut self, text: &Text, look: Look, left: f32, gap: f32, sticks: bool) {
        let lines = self.lines(text, look, (WIDTH - left).max(40.0));
        for (i, line) in lines.into_iter().enumerate() {
            let shapes = line.into_iter().map(|shape| shape.moved(left, 0.0)).collect();
            self.strips.push(Strip { gap: if i == 0 { gap } else { 0.0 }, height: look.line, sticks, shapes });
        }
    }

    /// The pieces of each line, from its own top left corner.
    fn lines(&mut self, text: &Text, look: Look, width: f32) -> Vec<Vec<Shape>> {
        // The number of a footnote takes the place of its mark.
        let mut s = String::new();
        let mut runs: Vec<(Range<usize>, Style)> = Vec::new();
        for (range, style) in text.runs() {
            let from = s.len();
            match note_of(style).filter(|_| style & NOTE != 0).and_then(|id| self.notes.get(&*id)) {
                Some(number) => s.push_str(&format!("[{number}]")),
                None => s.push_str(&text.as_str()[range]),
            }
            runs.push((from..s.len(), style));
        }
        let mut builder = self.context.ranged_builder(&mut self.fonts, &s, 1.0, false);
        builder.push_default(StyleProperty::FontSize(look.size));
        builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(look.line)));
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        if look.bold && look.size >= HEAD {
            builder.push_default(StyleProperty::FontFamily(head_family()));
            builder.push_default(StyleProperty::LetterSpacing(look.size * crate::layout::HEAD_TRACK));
        } else {
            builder.push_default(StyleProperty::FontFamily(family(look.mono)));
        }
        if look.bold {
            builder.push_default(StyleProperty::FontWeight(FontWeight::new(700.0)));
        }
        for (range, style) in &runs {
            if style & BOLD != 0 {
                builder.push(StyleProperty::FontWeight(FontWeight::new(700.0)), range.clone());
            }
            if style & ITALIC != 0 {
                builder.push(StyleProperty::FontStyle(FontStyle::Italic), range.clone());
            }
            if style & CODE != 0 {
                builder.push(StyleProperty::FontFamily(family(true)), range.clone());
                builder.push(StyleProperty::FontSize(look.size * 0.87), range.clone());
            }
        }
        let mut layout = builder.build(&s);
        layout.break_all_lines(Some(width));
        layout.align(Alignment::Start, AlignmentOptions::default());

        let whole: Rc<str> = s.as_str().into();
        let style_at = |at: usize| -> Style {
            let i = runs.partition_point(|(range, _)| range.end <= at);
            runs.get(i).map_or(0, |run| run.1)
        };
        let mut out = Vec::new();
        for line in layout.lines() {
            let metrics = line.metrics();
            let base = metrics.baseline - metrics.block_min_coord;
            let mut x = metrics.inline_min_coord + metrics.offset;
            let mut behind = Vec::new();
            let mut front = Vec::new();
            for run in line.runs() {
                // Cut where the style changes.
                let mut pieces: Vec<(Style, f32, f32, Vec<Glyph>)> = Vec::new();
                for cluster in run.visual_clusters() {
                    let range = cluster.text_range();
                    let style = style_at(range.start);
                    if pieces.last().is_none_or(|piece| piece.0 != style) {
                        pieces.push((style, x, 0.0, Vec::new()));
                    }
                    let Some(piece) = pieces.last_mut() else { continue };
                    if cluster.is_ligature_continuation() {
                        if let Some(glyph) = piece.3.last_mut() {
                            glyph.range.end = glyph.range.end.max(range.end);
                        }
                        continue;
                    }
                    for glyph in cluster.glyphs() {
                        piece.3.push(Glyph {
                            id: glyph.id as u32,
                            advance: glyph.advance,
                            x: glyph.x,
                            y: glyph.y,
                            range: range.clone(),
                        });
                        piece.2 += glyph.advance;
                        x += glyph.advance;
                    }
                }
                for (style, x, w, glyphs) in pieces {
                    if glyphs.is_empty() || w <= 0.0 {
                        continue;
                    }
                    let pick = |list: &[Rgb; 8], n: u32| (n as usize).checked_sub(1).and_then(|n| list.get(n)).copied();
                    // Links between pages lead nowhere outside the app.
                    let url = link_of(style).filter(|url| !url.starts_with("page:"));
                    let ink = pick(&INKS, ink_of(style)).unwrap_or(if url.is_some() { LINK } else { look.ink });
                    let area = |y: f32, h: f32, fill: Rgb| Shape::Area { x, y, w, h, fill };
                    if let Some(fill) = pick(&MARKS, mark_of(style)) {
                        behind.push(area(1.0, look.line - 2.0, fill));
                    } else if style & CODE != 0 && !look.mono {
                        behind.push(area(1.0, look.line - 2.0, BOX));
                    }
                    if style & UNDERLINE != 0 || url.is_some() {
                        front.push(area(base + 2.0, 0.8, ink));
                    }
                    if style & STRIKE != 0 {
                        front.push(area(base - look.size * 0.3, 0.8, ink));
                    }
                    if let Some(url) = url {
                        front.push(Shape::Link { x, y: 0.0, w, h: look.line, url });
                    }
                    front.push(Shape::Letters {
                        font: run.font().clone(),
                        size: run.font_size(),
                        ink,
                        x,
                        y: base,
                        glyphs,
                        text: whole.clone(),
                    });
                }
            }
            behind.append(&mut front);
            out.push(behind);
        }
        if out.is_empty() {
            out.push(Vec::new());
        }
        out
    }

    // ---- PDF ----

    /// Sheets of A4.
    pub fn pdf(self, title: &str) -> Result<Vec<u8>, String> {
        const SHEET: (f32, f32) = (595.28, 841.89);
        const EDGE: f32 = 54.0;
        let factor = (SHEET.0 - 2.0 * EDGE) / WIDTH;
        let room = (SHEET.1 - 2.0 * EDGE) / factor;

        // Which strips are on which sheet, and how far down each one is.
        let mut sheets: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
        let mut y = 0.0;
        let mut at = 0;
        while at < self.strips.len() {
            // Headings go along with what follows them.
            let mut end = at;
            while end + 1 < self.strips.len() && self.strips[end].sticks && end - at < 6 {
                end += 1;
            }
            let group: f32 = self.strips[at..=end].iter().map(|strip| strip.gap + strip.height).sum();
            if y > 0.0 && y + group > room {
                sheets.push(Vec::new());
                y = 0.0;
            }
            for i in at..=end {
                let strip = &self.strips[i];
                if y > 0.0 && y + strip.gap + strip.height > room {
                    sheets.push(Vec::new());
                    y = 0.0;
                }
                y += if y > 0.0 { strip.gap } else { 0.0 };
                if let Some(sheet) = sheets.last_mut() {
                    sheet.push((i, y));
                }
                y += strip.height;
            }
            at = end + 1;
        }

        let mut document = krilla::Document::new();
        document.set_metadata(Metadata::new().title(title.to_string()));
        let mut fonts: HashMap<(u64, u32), Option<Font>> = HashMap::new();
        let images: Vec<Image> =
            self.pictures.iter().map(|p| Image::from_rgba8(p.bytes.clone(), p.w, p.h)).collect();
        let settings = PageSettings::from_wh(SHEET.0, SHEET.1).ok_or("no such paper")?;
        for sheet in &sheets {
            let mut page = document.start_page_with(settings.clone());
            let mut links = Vec::new();
            let mut surface = page.surface();
            surface.push_transform(&Transform::from_row(factor, 0.0, 0.0, factor, EDGE, EDGE));
            for (i, top) in sheet {
                for shape in &self.strips[*i].shapes {
                    match shape {
                        Shape::Area { x, y, w, h, fill } => {
                            // Not above the sheet's own top, where a gap fell away.
                            let from = (top + y).max(0.0);
                            let Some(rect) = Rect::from_ltrb(*x, from, x + w, top + y + h) else { continue };
                            let mut path = PathBuilder::new();
                            path.push_rect(rect);
                            surface.set_fill(Some(filled(*fill)));
                            if let Some(path) = path.finish() {
                                surface.draw_path(&path);
                            }
                        }
                        Shape::Picture { at, x, y, w, h } => {
                            let Some(size) = Size::from_wh(*w, *h) else { continue };
                            surface.push_transform(&Transform::from_translate(*x, top + y));
                            surface.draw_image(images[*at].clone(), size);
                            surface.pop();
                        }
                        Shape::Link { x, y, w, h, url } => {
                            let place = |v: f32| EDGE + v * factor;
                            let (l, t) = (place(*x), place(top + y));
                            links.extend(Rect::from_xywh(l, t, w * factor, h * factor).map(|r| (r, url.clone())));
                        }
                        Shape::Letters { font, size, ink, x, y, glyphs, text } => {
                            let known = fonts.entry((font.data.id(), font.index)).or_insert_with(|| {
                                let (data, _) = font.data.clone().into_raw_parts();
                                Font::new(data.into(), font.index)
                            });
                            let Some(known) = known else { continue };
                            let glyphs: Vec<KrillaGlyph> = glyphs
                                .iter()
                                .map(|g| {
                                    let id = GlyphId::new(g.id);
                                    let (a, x, y) = (g.advance / size, g.x / size, g.y / size);
                                    KrillaGlyph::new(id, a, x, y, 0.0, g.range.clone(), None)
                                })
                                .collect();
                            surface.set_fill(Some(filled(*ink)));
                            let at = Point::from_xy(*x, top + y);
                            surface.draw_glyphs(at, &glyphs, known.clone(), text, *size, false);
                        }
                    }
                }
            }
            surface.pop();
            surface.finish();
            for (rect, url) in links {
                let target = Target::Action(Action::Link(LinkAction::new(url.to_string())));
                page.add_annotation(LinkAnnotation::new(rect, target).into());
            }
            page.finish();
        }
        document.finish().map_err(|error| format!("the PDF could not be made: {error:?}"))
    }

    // ---- picture ----

    /// Everything below each other, twice as large as on the screen. Returns a PNG.
    pub fn png(self) -> Result<Vec<u8>, String> {
        const EDGE: f32 = 48.0;
        /// Picture viewers give up on much more.
        const MOST: f32 = 30_000.0;
        let height: f32 = self.strips.iter().map(|strip| strip.gap + strip.height).sum::<f32>() + 2.0 * EDGE;
        let scale = if height * 2.0 <= MOST { 2.0 } else { 1.0 };
        if height * scale > MOST {
            return Err("this page is too long for one picture; a PDF can hold it".into());
        }
        let size = ((WIDTH + 2.0 * EDGE) * scale, (height * scale).ceil());
        let mut out = tiny_skia::Pixmap::new(size.0 as u32, size.1 as u32).ok_or("the picture is too large")?;
        out.fill(tiny_skia::Color::WHITE);
        let whole = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, EDGE * scale, EDGE * scale);
        let paint = |fill: Rgb| {
            let mut paint = tiny_skia::Paint { anti_alias: true, ..Default::default() };
            paint.set_color_rgba8(fill[0], fill[1], fill[2], 0xff);
            paint
        };
        let winding = tiny_skia::FillRule::Winding;
        let mut top = 0.0;
        for strip in &self.strips {
            top += strip.gap;
            for shape in &strip.shapes {
                match shape {
                    Shape::Area { x, y, w, h, fill } => {
                        if let Some(rect) = tiny_skia::Rect::from_xywh(*x, top + y, *w, *h) {
                            out.fill_rect(rect, &paint(*fill), whole, None);
                        }
                    }
                    Shape::Picture { at, x, y, w, h } => {
                        let picture = &self.pictures[*at];
                        // Tiny-skia wants colours that are already multiplied with their opacity.
                        let mut bytes = picture.bytes.clone();
                        for pixel in bytes.chunks_exact_mut(4) {
                            let alpha = u16::from(pixel[3]);
                            for color in &mut pixel[..3] {
                                *color = (u16::from(*color) * alpha / 255) as u8;
                            }
                        }
                        let Some(source) = tiny_skia::PixmapRef::from_bytes(&bytes, picture.w, picture.h) else {
                            continue;
                        };
                        let place = whole
                            .pre_translate(*x, top + y)
                            .pre_scale(w / picture.w as f32, h / picture.h as f32);
                        let look = tiny_skia::PixmapPaint {
                            quality: tiny_skia::FilterQuality::Bilinear,
                            ..Default::default()
                        };
                        out.draw_pixmap(0, 0, source, &look, place, None);
                    }
                    Shape::Link { .. } => {}
                    Shape::Letters { font, size, ink, x, y, glyphs, .. } => {
                        let Ok(font) = skrifa::FontRef::from_index(font.data.as_ref(), font.index) else {
                            continue;
                        };
                        let outlines = font.outline_glyphs();
                        let mut pen = Pen { path: tiny_skia::PathBuilder::new(), x: *x, y: top + y };
                        for glyph in glyphs {
                            if let Some(outline) = outlines.get(skrifa::GlyphId::new(glyph.id)) {
                                let left = pen.x;
                                pen.x += glyph.x;
                                pen.y -= glyph.y;
                                let how = DrawSettings::unhinted(FontSize::new(*size), LocationRef::default());
                                let _ = outline.draw(how, &mut pen);
                                pen.x = left;
                                pen.y += glyph.y;
                            }
                            pen.x += glyph.advance;
                        }
                        if let Some(path) = pen.path.finish() {
                            out.fill_path(&path, &paint(*ink), winding, whole, None);
                        }
                    }
                }
            }
            top += strip.height;
        }
        let (w, h) = (out.width(), out.height());
        let picture = image::RgbaImage::from_raw(w, h, out.take()).ok_or("the picture is too large")?;
        let mut png = std::io::Cursor::new(Vec::new());
        // Everything is on white, so there is nothing to see through.
        let picture = image::DynamicImage::ImageRgba8(picture).into_rgb8();
        picture.write_to(&mut png, image::ImageFormat::Png).map_err(|error| error.to_string())?;
        Ok(png.into_inner())
    }
}

fn filled(color: Rgb) -> Fill {
    let paint = rgb::Color::new(color[0], color[1], color[2]).into();
    Fill { paint, opacity: NormalizedF32::ONE, rule: Default::default() }
}

/// Collects letters as one path. Fonts count upwards, pictures downwards.
struct Pen {
    path: tiny_skia::PathBuilder,
    x: f32,
    y: f32,
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.x + x, self.y - y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.x + x, self.y - y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.path.quad_to(self.x + cx, self.y - cy, self.x + x, self.y - y);
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (left, base) = (self.x, self.y);
        self.path.cubic_to(left + ax, base - ay, left + bx, base - by, left + x, base - y);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

/// The part of a picture that a crop leaves.
fn cut_out(pixels: Pixels, [x, y, w, h]: [f32; 4]) -> Pixels {
    let at = |part: f32, whole: u32| ((part * whole as f32).round() as u32).min(whole.saturating_sub(1));
    let (left, top) = (at(x, pixels.w), at(y, pixels.h));
    let (wide, high) = (at(w, pixels.w).max(1).min(pixels.w - left), at(h, pixels.h).max(1).min(pixels.h - top));
    let line = (pixels.w as usize * 4).max(4);
    let rows = pixels.bytes.chunks_exact(line).skip(top as usize).take(high as usize);
    let bytes = rows.flat_map(|row| &row[left as usize * 4..(left + wide) as usize * 4]).copied().collect();
    Pixels { bytes, w: wide, h: high }
}
