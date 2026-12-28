//! Lays out one block with parley, the text crate Slint itself draws with, and turns the
//! result into positioned pieces that Slint can draw as plain `Text`.
//!
//! Slint 1.19 has no editable rich text. Owning the layout gives us what it does not offer:
//! caret positions, hit testing and selection for text with mixed styles.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use notes_model::highlight::{Language, Token, highlight};
use notes_model::{
    ATOM, BOLD, Block, CODE, ITALIC, Kind, LINK, NOTE, STRIKE, Style, UNDERLINE, comments_of,
    ink_of, mark_of,
};
use parley::fontique::SourceCache;
use parley::{
    Affinity, Alignment, AlignmentOptions, Cursor, FontContext, FontFamily, FontFamilyName,
    FontStyle, FontWeight, GenericFamily, Layout, LayoutContext, LineHeight, OverflowWrap,
    Selection, StyleProperty,
};
use serde_json::Value;
use slint::{Color, ModelRc, SharedString};

use crate::editor::rich::{Form, Shown};
use crate::ui::{Deco, Frag, Pic};

type Prop = StyleProperty<'static, ()>;

/// The checkbox square, which is also what a click has to hit.
pub const CHECKBOX: f32 = 16.0;
/// How far one level of nesting moves a block to the right.
pub const NEST: f32 = 24.0;
/// The line with the language and the copy button on top of code.
const CODE_BAR: f32 = 34.0;
/// Code longer than this stays in one colour, so that typing in it stays quick.
const MOST_COLOURED: usize = 40_000;
/// A few big tables. 16 bytes each.
const MOST_HEIGHTS: usize = 50_000;

const NONE: Color = Color::from_argb_u8(0, 0, 0, 0);

/// The colours of `Theme` in ui/theme.slint that Rust hands over, by the same names.
/// Never write a colour anywhere else: take it from `palette()`.
pub struct Palette {
    pub text: Color,
    pub quote_text: Color,
    pub muted: Color,
    pub surface1: Color,
    pub surface2: Color,
    pub border: Color,
    pub rule: Color,
    pub selection: Color,
    /// The colours in `notes_model::COLORS`: Theme.tint-1 to -8.
    pub tints: [Color; 8],
    /// Paseo's GitHub colours: packages/highlight/src/colors.ts.
    pub code_text: Color,
    pub keyword: Color,
    pub comment: Color,
    pub string: Color,
    pub number: Color,
    pub function: Color,
    pub kind: Color,
    pub tag: Color,
}

const fn argb(argb: u32) -> Color {
    let [a, r, g, b] = argb.to_be_bytes();
    Color::from_argb_u8(a, r, g, b)
}

static DARK: Palette = Palette {
    text: argb(0xfffafafa),
    quote_text: argb(0xccfafafa),
    muted: argb(0xffa1a1aa),
    surface1: argb(0xff0a0a0a),
    surface2: argb(0xff181818),
    border: argb(0x0ffafafa),
    rule: argb(0x26fafafa),
    selection: argb(0x33ffffff),
    tints: [
        argb(0xffa1a1aa),
        argb(0xfff87171),
        argb(0xfffb923c),
        argb(0xfffacc15),
        argb(0xff4ade80),
        argb(0xff2dd4bf),
        argb(0xff60a5fa),
        argb(0xffc084fc),
    ],
    code_text: argb(0xffc9d1d9),
    keyword: argb(0xffff7b72),
    comment: argb(0xff8b949e),
    string: argb(0xffa5d6ff),
    number: argb(0xff79c0ff),
    function: argb(0xffd2a8ff),
    kind: argb(0xffffa657),
    tag: argb(0xff7ee787),
};

static LIGHT: Palette = Palette {
    text: argb(0xff1a1a1e),
    quote_text: argb(0xcc1a1a1e),
    muted: argb(0xff71717a),
    surface1: argb(0xfffafafa),
    surface2: argb(0xfff4f4f5),
    border: argb(0x0f1a1a1e),
    rule: argb(0x261a1a1e),
    selection: argb(0x26000000),
    tints: [
        argb(0xff71717a),
        argb(0xffdc2626),
        argb(0xffea580c),
        argb(0xffca8a04),
        argb(0xff16a34a),
        argb(0xff0891b2),
        argb(0xff2563eb),
        argb(0xff9333ea),
    ],
    code_text: argb(0xff24292f),
    keyword: argb(0xffcf222e),
    comment: argb(0xff6e7781),
    string: argb(0xff0a3069),
    number: argb(0xff0550ae),
    function: argb(0xff8250df),
    kind: argb(0xff953800),
    tag: argb(0xff116329),
};

/// What the user chose in the settings about how pages look.
struct Chosen {
    light: Cell<bool>,
    /// Text sizes are multiplied by this.
    zoom: Cell<f32>,
    font: RefCell<FontFamily<'static>>,
    /// Of headings, with the space between the letters as a part of their size: `Theme.head-track`.
    head: RefCell<FontFamily<'static>>,
    track: Cell<f32>,
}

thread_local! {
    static CHOSEN: Chosen = Chosen {
        light: Cell::new(false),
        zoom: Cell::new(1.0),
        font: RefCell::new(sans("Inter")),
        head: RefCell::new(sans(HEAD_FONT)),
        track: Cell::new(HEAD_TRACK),
    };
}

/// The font of headings unless the user chose another, and the space between its letters.
pub const HEAD_FONT: &str = "Plus Jakarta Sans";
pub const HEAD_TRACK: f32 = -0.025;

/// Layouts made before this are out of date: see `Editor::restyle`.
pub fn choose_style(dark: bool, zoom: f32, font: &str, head: (&str, f32)) {
    CHOSEN.with(|chosen| {
        chosen.light.set(!dark);
        chosen.zoom.set(zoom);
        chosen.font.replace(sans(font));
        chosen.head.replace(sans(head.0));
        chosen.track.set(head.1);
    });
}

/// The colours of the theme that is on. For the thread of the interface.
pub fn palette() -> &'static Palette {
    if CHOSEN.with(|chosen| chosen.light.get()) { &LIGHT } else { &DARK }
}

pub fn is_dark() -> bool {
    CHOSEN.with(|chosen| !chosen.light.get())
}

pub fn zoom() -> f32 {
    CHOSEN.with(|chosen| chosen.zoom.get())
}

/// Those of `names` that this PC has.
pub fn known_fonts(names: &[&str]) -> Vec<String> {
    let mut fonts = slint::fontique_012::shared_collection();
    names.iter().filter(|name| fonts.family_id(name).is_some()).map(|s| s.to_string()).collect()
}

const LINK_TINT: u32 = 7;
const COMMENT_TINT: u32 = 4;

/// `color` counts from 1; 0 and anything unknown give `None`.
fn tint(color: u32, alpha: u8) -> Option<Color> {
    let color = *palette().tints.get((color as usize).checked_sub(1)?)?;
    Some(color.with_alpha(f32::from(alpha) / 255.0))
}

fn token_color(token: Token) -> Color {
    let colors = palette();
    match token {
        Token::Keyword => colors.keyword,
        Token::Comment => colors.comment,
        Token::Str => colors.string,
        Token::Number | Token::Property | Token::Operator => colors.number,
        Token::Function => colors.function,
        Token::Type => colors.kind,
        Token::Tag => colors.tag,
    }
}

/// How a kind of block looks. All sizes in logical pixels.
struct Look {
    size: f32,
    line: f32,
    bold: bool,
    mono: bool,
    indent: f32,
    top: f32,
    bottom: f32,
}

/// Room for the arrow of a toggle.
const FOLD: f32 = 26.0;
/// One line in the table of contents.
pub const CONTENTS_LINE: f32 = 28.0;

fn look_of(block: &Block) -> Look {
    let look = look(block.kind);
    if block.folds() { Look { indent: FOLD, ..look } } else { look }
}

/// How high the first line of a block is.
pub fn line_height(kind: Kind) -> f32 {
    look(kind).line
}

fn look(kind: Kind) -> Look {
    let zoom = zoom();
    let look = plain_look(kind);
    Look { size: look.size * zoom, line: (look.line * zoom).round(), ..look }
}

fn plain_look(kind: Kind) -> Look {
    let text = Look {
        size: 15.0,
        line: 23.0,
        bold: false,
        mono: false,
        indent: 0.0,
        top: 0.0,
        bottom: 0.0,
    };
    match kind {
        Kind::H1 => Look { size: 26.0, line: 34.0, bold: true, ..text },
        Kind::H2 => Look { size: 22.0, line: 29.0, bold: true, ..text },
        Kind::H3 => Look { size: 18.0, line: 25.0, bold: true, ..text },
        Kind::H4 => Look { size: 16.0, line: 23.0, bold: true, ..text },
        Kind::H5 => Look { size: 14.0, line: 21.0, bold: true, ..text },
        Kind::H6 => Look { size: 13.0, line: 19.0, bold: true, ..text },
        Kind::Bullet => Look { indent: 20.0, ..text },
        Kind::Numbered | Kind::Toggle => Look { indent: FOLD, ..text },
        Kind::Todo => Look { indent: 26.0, ..text },
        Kind::Quote => Look { indent: 15.0, top: 12.0, bottom: 12.0, ..text },
        Kind::Callout => Look { indent: 42.0, top: 12.0, bottom: 12.0, ..text },
        Kind::Equation => Look {
            size: 13.0,
            line: 20.0,
            mono: true,
            indent: 14.0,
            top: 12.0,
            bottom: 12.0,
            ..text
        },
        Kind::Code => Look {
            size: 13.0,
            line: 20.0,
            mono: true,
            indent: 14.0,
            top: CODE_BAR,
            bottom: 12.0,
            ..text
        },
        _ => text,
    }
}

/// The space between two blocks.
pub fn gap(kind: Kind, next: Option<Kind>) -> f32 {
    match next {
        Some(next) if next.is_list() && kind.is_list() => 4.0,
        Some(Kind::H1 | Kind::H2) => 28.0,
        Some(next) if next.is_heading() => 22.0,
        _ if kind.is_heading() => 8.0,
        _ => 12.0,
    }
}

/// The line below a picture.
const CAPTION: f32 = 28.0;

/// The size an image is drawn at: the one it was given, or else its own, but never wider than
/// the column.
pub fn image_size(block: &Block, width: f32) -> (f32, f32) {
    let side = |key: &str| block.data.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let (w, h) = (side("w"), side("h"));
    if w < 1.0 || h < 1.0 {
        return (width, 120.0); // Says that the image is missing.
    }
    let [_, _, part_w, part_h] = block.crop().unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (w, h) = (w * part_w, h * part_h);
    let given = side("width");
    let shown = if given >= 1.0 { given } else { w }.min(width);
    (shown, (h * shown / w).max(1.0))
}

/// The height of a block that is not text. Tables measure themselves: see editor.rs.
fn fixed_height(block: &Block, width: f32) -> Option<f32> {
    Some(match block.kind {
        Kind::Divider => 9.0,
        Kind::Image => {
            let caption = if block.data_str("caption").is_empty() { 0.0 } else { CAPTION };
            image_size(block, width).1 + caption
        }
        Kind::File => crate::editor::rich::file_height(block),
        Kind::Unknown => 46.0,
        Kind::Bookmark => 62.0,
        Kind::Page | Kind::Crumbs => 32.0,
        Kind::Table | Kind::Database => 160.0,
        _ => return None,
    })
}

/// Where the buttons beside a block stand, so that they line up with its first line.
pub fn first_line(kind: Kind) -> f32 {
    if kind.has_text() {
        let look = look(kind);
        let top = if kind == Kind::Code { 4.0 } else { look.top };
        return top + (look.line - 24.0) / 2.0;
    }
    match kind {
        Kind::Divider => -8.0,
        Kind::File | Kind::Unknown => 11.0,
        Kind::Bookmark => 19.0,
        Kind::Page | Kind::Crumbs | Kind::Contents => 4.0,
        Kind::Table | Kind::Database => 18.0,
        _ => 0.0,
    }
}

/// A cheap guess for blocks that have not been laid out yet.
pub fn estimate(block: &Block, width: f32) -> f32 {
    let width = width - f32::from(block.depth) * NEST;
    if let Some(height) = fixed_height(block, width) {
        return height;
    }
    let look = look_of(block);
    let per_line = ((width - 2.0 * look.indent) / (look.size * 0.5)).max(1.0);
    let lines: f32 = block
        .text
        .as_str()
        .split('\n')
        .map(|line| (line.len() as f32 / per_line).ceil().max(1.0))
        .sum();
    lines * look.line + look.top + look.bottom
}

/// One laid out block. Positions are logical pixels from the block's top left corner.
pub struct Laid {
    layout: Layout<()>,
    /// Bytes of text. An empty block is laid out as one space, which must not count.
    len: usize,
    scale: f32,
    text_x: f32,
    text_y: f32,
    /// How far long lines of code are scrolled to the left.
    pub shift: Cell<f32>,
    /// How far they can be, and the left edge and width of the window they are seen through.
    pub most_shift: f32,
    pub window: Option<(f32, f32)>,
    /// Without the gap below.
    pub height: f32,
    /// Equations and diagrams, and line numbers.
    pub pics: ModelRc<Pic>,
    pub numbers: ModelRc<Frag>,
    pub frags: ModelRc<Frag>,
    pub decos: ModelRc<Deco>,
    pub label: SharedString,
}

/// What decides how comments and footnotes look.
#[derive(Default)]
pub struct Annotations {
    /// By the footnote's part of the style.
    pub numbers: HashMap<Style, usize>,
    /// Comments that are not resolved.
    pub open: HashSet<String>,
    /// The comment that is open in the panel.
    pub active: Option<String>,
}

impl Annotations {
    /// How strongly commented text is coloured: 0, 1 or 2.
    pub fn shade(&self, style: Style) -> u8 {
        if self.open.is_empty() {
            return 0;
        }
        let shade = |id: &String| {
            if !self.open.contains(id) { 0 } else if self.active.as_ref() == Some(id) { 2 } else { 1 }
        };
        comments_of(style).iter().map(shade).max().unwrap_or(0)
    }
}

/// Where the caret stands inside a block.
pub struct CaretBox {
    pub x: f32,
    pub y: f32,
    pub h: f32,
}

pub struct Engine {
    fonts: FontContext,
    context: LayoutContext<()>,
    /// Heights of table cells, by a hash of all that decides them. Typing in one cell lays out
    /// its whole table, and measuring the text of the others again would be most of that work.
    heights: HashMap<u64, f32>,
}

impl Engine {
    /// Must run after Slint has started, because the font list is Slint's own.
    pub fn new() -> Self {
        let collection = slint::fontique_012::shared_collection();
        Engine {
            fonts: FontContext { collection, source_cache: SourceCache::new_shared() },
            context: LayoutContext::new(),
            heights: HashMap::new(),
        }
    }

    /// The height of text that wraps at `width`. For table cells.
    pub fn text_height(&mut self, s: &str, size: f32, bold: bool, width: f32) -> f32 {
        let mut hasher = DefaultHasher::new();
        (s, size.to_bits(), bold, width.to_bits()).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(height) = self.heights.get(&key) {
            return *height;
        }
        let height = self.measure(s, size, bold, width);
        if self.heights.len() >= MOST_HEIGHTS {
            self.heights.clear();
        }
        self.heights.insert(key, height);
        height
    }

    fn measure(&mut self, s: &str, size: f32, bold: bool, width: f32) -> f32 {
        let mut builder = self.context.ranged_builder(&mut self.fonts, s, 1.0, true);
        builder.push_default(Prop::FontSize(size));
        builder.push_default(Prop::OverflowWrap(OverflowWrap::Anywhere));
        builder.push_default(Prop::FontFamily(family(false, false)));
        if bold {
            builder.push_default(Prop::FontWeight(FontWeight::new(700.0)));
        }
        let mut layout = builder.build(s);
        layout.break_all_lines(Some(width.max(1.0)));
        layout.height().ceil()
    }

    /// `number` is what a numbered list item shows. `width` is what is left after nesting.
    /// `form` is how equations, diagrams and code are to look now: see rich.rs.
    pub fn lay_out(
        &mut self,
        block: &Block,
        number: usize,
        width: f32,
        scale: f32,
        annotations: &Annotations,
        form: &Form,
    ) -> Laid {
        let snap = |v: f32| (v * scale).round() / scale;
        let look = look_of(block);
        // An equation in the line takes the place of one letter, whose width and height are set
        // to those of its picture. The letter is a dash, as long in bytes as `ATOM` and in Inter.
        let shaped = if form.math.is_empty() {
            Cow::Borrowed(block.text.as_str())
        } else {
            Cow::Owned(block.text.as_str().replace(ATOM, "\u{2014}"))
        };
        let s: &str = &shaped;
        let runs = block.text.runs();
        let math_at = |at: usize| form.math.iter().find(|math| math.at == at);

        let mut builder = self.context.ranged_builder(&mut self.fonts, s, scale, true);
        builder.push_default(Prop::FontSize(look.size));
        builder.push_default(Prop::LineHeight(LineHeight::Absolute(look.line)));
        builder.push_default(Prop::OverflowWrap(OverflowWrap::Anywhere));
        let head = block.kind.is_heading();
        if head {
            let (font, track) = CHOSEN.with(|chosen| (chosen.head.borrow().clone(), chosen.track.get()));
            builder.push_default(Prop::FontFamily(font));
            builder.push_default(Prop::LetterSpacing(look.size * track));
        } else {
            builder.push_default(Prop::FontFamily(family(look.mono, true)));
        }
        if look.bold {
            builder.push_default(Prop::FontWeight(FontWeight::new(700.0)));
        }
        for (range, style) in &runs {
            if style & BOLD != 0 {
                let bold = Prop::FontWeight(FontWeight::new(700.0));
                builder.push(bold, range.clone());
            }
            if style & ITALIC != 0 {
                builder.push(Prop::FontStyle(FontStyle::Italic), range.clone());
            }
            if style & CODE != 0 {
                builder.push(Prop::FontFamily(family(true, true)), range.clone());
                builder.push(Prop::FontSize(look.size * 0.87), range.clone());
                if head {
                    builder.push(Prop::LetterSpacing(0.0), range.clone());
                }
            }
        }
        for math in &form.math {
            let range = math.at..math.at + ATOM.len_utf8();
            let size = math.letter_size();
            builder.push(Prop::FontFamily(family(false, false)), range.clone());
            builder.push(Prop::FontWeight(FontWeight::new(400.0)), range.clone());
            builder.push(Prop::FontStyle(FontStyle::Normal), range.clone());
            builder.push(Prop::FontSize(size), range.clone());
            builder.push(Prop::LetterSpacing(math.wide - size), range.clone());
            builder.push(Prop::LineHeight(LineHeight::Absolute(math.above + math.below)), range);
        }
        let mut layout = builder.build(s);
        let right_pad = if look.bottom > 0.0 { 12.0 } else { 0.0 };
        let gutter = if form.numbers { gutter(s) } else { 0.0 };
        let text_width = (width - look.indent - gutter - right_pad).max(40.0);
        layout.break_all_lines(form.wrap.then_some(text_width * scale));
        layout.align(Alignment::Start, AlignmentOptions::default());

        let (text_x, text_y) = (snap(look.indent + gutter), snap(look.top));
        let window = (!form.wrap).then_some((text_x - 2.0, text_width + 2.0));
        let most_shift = if form.wrap {
            0.0
        } else {
            (layout.width() / scale + 24.0 - text_width).max(0.0)
        };
        let source_h = if form.source { layout.height() / scale + look.bottom } else { 0.0 };
        let art_y = look.top + source_h;
        let art_h = form.art_height(width);
        let rows = form.rows.len() as f32 * CONTENTS_LINE;
        let height = snap(match fixed_height(block, width) {
            _ if block.kind == Kind::Contents => rows,
            Some(height) => height,
            None => art_y + art_h,
        });
        let mut pics = Vec::new();
        let mut numbers = Vec::new();

        let mut frags = Vec::new();
        let mut decos = Vec::new();
        if form.source || block.kind != Kind::Equation {
            block_decos(block, width, height, snap, &mut decos);
        }
        form.place_art(width, snap(art_y), &snap, &mut pics, &mut frags);
        form.place_rows(width, &mut frags);
        if block.kind == Kind::Numbered {
            frags.push(Frag {
                x: 0.0,
                y: snap((look.line - 21.0 * zoom()) / 2.0),
                w: 40.0,
                h: 22.0 * zoom(),
                text: format!("{number}.").into(),
                size: look.size,
                weight: 400,
                italic: false,
                mono: false,
                head: false,
                ink: palette().muted,
            });
        }

        let ink = match block.kind {
            Kind::Quote => palette().quote_text,
            Kind::Todo if block.done => palette().muted,
            Kind::H6 => palette().muted,
            Kind::Code => palette().code_text,
            _ => palette().text,
        };
        let tokens = if block.kind == Kind::Code && s.len() <= MOST_COLOURED {
            highlight(s, Language::from_name(block.data_str("lang")))
        } else {
            Vec::new()
        };
        let style_at = |at: usize| -> Style {
            let i = runs.partition_point(|(range, _)| range.end <= at);
            runs.get(i).map_or(0, |run| run.1)
        };
        let token_at = |at: usize| {
            let i = tokens.partition_point(|(range, _)| range.end <= at);
            tokens.get(i).filter(|(range, _)| range.contains(&at)).map(|(_, token)| *token)
        };
        let coloured = runs.len() > 1 || !tokens.is_empty();

        let coloured = coloured || !form.math.is_empty();
        let mut line_number = 0;
        let lines = layout.lines().take(if form.source { usize::MAX } else { 0 });
        for line in lines {
            let metrics = line.metrics();
            let start = line.text_range().start;
            if form.numbers && (start == 0 || s.as_bytes().get(start - 1) == Some(&b'\n')) {
                line_number += 1;
                numbers.push(number_frag(line_number, gutter, snap(metrics.block_min_coord / scale) + text_y));
            }
            let mut x = metrics.inline_min_coord + metrics.offset;
            for run in line.runs() {
                let advance = run.advance();
                let left = x;
                x += advance;
                let font = run.font_metrics();
                // Slint puts the baseline at ascent plus half the leading below the box's top.
                let top = metrics.baseline - (font.ascent + font.leading / 2.0);
                let frag_h = font.ascent + font.descent + font.leading;

                // Parley splits where the font changes. Colours need more cuts.
                let whole = run.text_range();
                let mut pieces: Vec<(Range<usize>, f32, f32)> = Vec::new();
                if !coloured || run.is_rtl() {
                    pieces.push((whole, left, advance));
                } else {
                    let mut at = left;
                    let mut last = None;
                    for cluster in run.clusters() {
                        let range = cluster.text_range();
                        let math = math_at(range.start).map(|math| math.at);
                        let look = Some((style_at(range.start), token_at(range.start), math));
                        match pieces.last_mut() {
                            Some(piece) if look == last => {
                                piece.0.end = piece.0.end.max(range.end);
                                piece.2 += cluster.advance();
                            }
                            _ => pieces.push((range, at, cluster.advance())),
                        }
                        last = look;
                        at += cluster.advance();
                    }
                }

                for (range, left, advance) in pieces {
                    let piece = s.get(range.clone()).unwrap_or("").trim_end_matches('\n');
                    if piece.is_empty() {
                        continue;
                    }
                    if let Some(math) = math_at(range.start) {
                        let base = text_y + metrics.baseline / scale;
                        let x = text_x + left / scale;
                        if let Some(fill) = tint(mark_of(style_at(range.start)), 0x40) {
                            let y = snap(base - math.above);
                            decos.push(plain(x, y, math.wide, math.above + math.below, 2.0, fill));
                        }
                        match &math.shown {
                            Shown::Picture(image) => pics.push(Pic {
                                x: snap(x + math.space),
                                y: snap(base - math.baseline),
                                w: math.pic_wide,
                                h: math.pic_high,
                                image: image.clone(),
                            }),
                            Shown::Source(text, wrong) => frags.push(Frag {
                                x: x + math.space,
                                y: snap(base - 13.0),
                                w: math.pic_wide + 4.0,
                                h: 19.0,
                                text: text.as_str().into(),
                                size: 13.0,
                                weight: 400,
                                italic: false,
                                mono: true,
                                head: false,
                                ink: if *wrong { palette().tints[1] } else { palette().muted },
                            }),
                        }
                        continue;
                    }
                    let style = style_at(range.start);
                    let code = style & CODE != 0;
                    let link = style & LINK != 0;
                    let ink = token_at(range.start)
                        .map(token_color)
                        .or_else(|| tint(ink_of(style), 0xff))
                        .or_else(|| tint(if link { LINK_TINT } else { 0 }, 0xff))
                        .unwrap_or(ink);
                    let (x, w) = (text_x + left / scale, advance / scale);
                    let line_y = text_y + snap(metrics.block_min_coord / scale);
                    let mut bar = |x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Color| {
                        decos.push(plain(x, y, w, h, radius, fill));
                    };
                    if style & NOTE != 0 {
                        let number = annotations.numbers.get(&(style & NOTE)).copied().unwrap_or(0);
                        let size = look.size * 0.65;
                        frags.push(Frag {
                            x: x + 1.0,
                            y: line_y + 1.0,
                            w: 40.0,
                            h: size * 1.4,
                            text: number.to_string().into(),
                            size,
                            weight: 400,
                            italic: false,
                            mono: false,
                            head: false,
                            ink: tint(LINK_TINT, 0xff).unwrap_or(ink),
                        });
                        continue;
                    }
                    let shade = annotations.shade(style);
                    if shade > 0 {
                        let fill = tint(COMMENT_TINT, if shade == 2 { 0x4d } else { 0x26 });
                        let line = tint(COMMENT_TINT, 0xb0);
                        bar(x, line_y + 1.0, w, look.line - 2.0, 0.0, fill.unwrap_or(NONE));
                        bar(x, line_y + look.line - 2.0, w, 1.0, 0.0, line.unwrap_or(NONE));
                    }
                    if let Some(fill) = tint(mark_of(style), 0x40) {
                        bar(x, line_y + 1.0, w, look.line - 2.0, 2.0, fill);
                    }
                    if code {
                        bar(x - 2.0, line_y + 1.0, w + 4.0, look.line - 2.0, 4.0, palette().surface2);
                    }
                    let base = text_y + metrics.baseline / scale;
                    let thin = snap(1.0).max(1.0 / scale);
                    if style & UNDERLINE != 0 || link {
                        let fill = if link { ink.with_alpha(0.4) } else { ink };
                        bar(x, snap(base + 2.0), w, thin, 0.0, fill);
                    }
                    if style & STRIKE != 0 {
                        bar(x, snap(base - look.size * 0.3), w, thin, 0.0, ink);
                    }
                    frags.push(Frag {
                        x,
                        y: text_y + snap(top / scale),
                        // A little spare room, so that rounding never clips the last letter.
                        w: w + 8.0,
                        h: frag_h / scale + 2.0,
                        text: piece.into(),
                        size: if code { look.size * 0.87 } else { look.size },
                        weight: if look.bold || style & BOLD != 0 { 700 } else { 400 },
                        italic: style & ITALIC != 0,
                        mono: look.mono || code,
                        head: head && !code,
                        ink,
                    });
                }
            }
        }

        Laid {
            layout,
            len: s.len(),
            scale,
            text_x,
            text_y,
            shift: Cell::new(form.shift.clamp(0.0, most_shift)),
            most_shift,
            window,
            height,
            pics: pics.as_slice().into(),
            numbers: numbers.as_slice().into(),
            frags: frags.as_slice().into(),
            decos: decos.as_slice().into(),
            label: if form.math.is_empty() { s.into() } else { block.text.plain(0..s.len()).into() },
        }
    }
}

/// Room for the line numbers beside code.
fn gutter(s: &str) -> f32 {
    let lines = s.split('\n').count();
    let digits = (lines.max(1).ilog10() + 1).max(2) as f32;
    (digits * 7.2 + 16.0).round()
}

fn number_frag(number: usize, gutter: f32, y: f32) -> Frag {
    let text = number.to_string();
    let w = text.len() as f32 * 7.2;
    Frag {
        // Right-aligned.
        x: 12.0 + gutter - 16.0 - w,
        y: y + 2.0,
        w: w + 8.0,
        h: 18.0,
        text: text.into(),
        size: 12.0,
        weight: 400,
        italic: false,
        mono: true,
        head: false,
        ink: palette().muted,
    }
}

/// `chosen`: the font of pages. Otherwise the one of the interface, which cells use too.
fn family(mono: bool, chosen: bool) -> FontFamily<'static> {
    const MONO: &[FontFamilyName<'static>] = &[
        FontFamilyName::named("JetBrains Mono"),
        FontFamilyName::Generic(GenericFamily::Monospace),
    ];
    match (mono, chosen) {
        (true, _) => FontFamily::List(Cow::Borrowed(MONO)),
        (false, true) => CHOSEN.with(|chosen| chosen.font.borrow().clone()),
        (false, false) => sans("Inter"),
    }
}

fn sans(name: &str) -> FontFamily<'static> {
    FontFamily::List(Cow::Owned(vec![
        FontFamilyName::Named(Cow::Owned(name.to_string())),
        FontFamilyName::Generic(GenericFamily::SystemUi),
    ]))
}

fn plain(x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Color) -> Deco {
    Deco { x, y, w, h, radius, fill, line: NONE, line_w: 0.0 }
}

/// Everything drawn behind or beside the text. What moves or can be clicked is in blocks.slint.
fn block_decos(
    block: &Block,
    width: f32,
    height: f32,
    snap: impl Fn(f32) -> f32,
    out: &mut Vec<Deco>,
) {
    let framed = |fill: Color| Deco {
        line: palette().border,
        line_w: 1.0,
        ..plain(0.0, 0.0, width, height, 8.0, fill)
    };
    let back = tint(block.back(), 0x26).filter(|_| block.kind.has_text());
    if let Some(fill) = back
        && !matches!(block.kind, Kind::Quote | Kind::Callout | Kind::Code | Kind::Equation)
    {
        out.push(plain(-6.0, -3.0, width + 12.0, height + 6.0, 5.0, fill));
    }
    match block.kind {
        Kind::Bullet => {
            // Filled, hollow and square, by depth.
            let dot = plain(6.0, snap(11.5 * zoom() - 2.5), 5.0, 5.0, 2.5, palette().muted);
            out.push(match block.depth % 3 {
                0 => dot,
                1 => Deco { fill: NONE, line: palette().muted, line_w: 1.0, ..dot },
                _ => Deco { radius: 1.0, ..dot },
            });
        }
        Kind::Quote => {
            out.push(plain(0.0, 0.0, width, height, 0.0, back.unwrap_or(palette().surface1)));
            out.push(plain(0.0, 0.0, 3.0, height, 0.0, palette().surface2));
        }
        Kind::Callout | Kind::Code | Kind::Equation => {
            out.push(framed(back.unwrap_or(palette().surface2)));
        }
        Kind::File | Kind::Bookmark | Kind::Unknown => out.push(framed(palette().surface1)),
        Kind::Divider => {
            let thin = snap(1.0);
            out.push(plain(0.0, snap(4.0), width, thin, 0.0, palette().rule));
        }
        _ => {}
    }
}

impl Laid {
    fn cursor(&self, off: usize, affinity: Affinity) -> Cursor {
        Cursor::from_byte_index(&self.layout, off, affinity)
    }

    /// Whether something at `x` is in the window that long lines of code are seen through.
    pub fn sees(&self, x: f32) -> bool {
        self.window.is_none_or(|(left, width)| (left - 1.0..=left + width + 1.0).contains(&x))
    }

    pub fn caret_box(&self, off: usize, affinity: Affinity) -> CaretBox {
        let rect = self.cursor(off, affinity).geometry(&self.layout, 0.0);
        CaretBox {
            x: self.text_x + rect.x0 as f32 / self.scale - self.shift.get(),
            y: self.text_y + rect.y0 as f32 / self.scale,
            h: (rect.y1 - rect.y0) as f32 / self.scale,
        }
    }

    /// The text position nearest to a point.
    pub fn hit(&self, x: f32, y: f32) -> (usize, Affinity) {
        let x = (x - self.text_x + self.shift.get()) * self.scale;
        let y = (y - self.text_y).max(0.0) * self.scale;
        let cursor = Cursor::from_point(&self.layout, x, y);
        (cursor.index().min(self.len), cursor.affinity())
    }

    pub fn word_at(&self, x: f32, y: f32) -> Range<usize> {
        let x = (x - self.text_x + self.shift.get()) * self.scale;
        let y = (y - self.text_y).max(0.0) * self.scale;
        let word = Selection::word_from_point(&self.layout, x, y).text_range();
        word.start.min(self.len)..word.end.min(self.len)
    }

    /// The end of the character after `off`, or `None` at the end of the block.
    pub fn next(&self, off: usize) -> Option<usize> {
        let cluster = self.cursor(off, Affinity::Downstream).downstream_cluster(&self.layout)?;
        let end = cluster.text_range().end.min(self.len);
        (end > off).then_some(end)
    }

    /// The start of the character before `off`, or `None` at the start of the block.
    pub fn prev(&self, off: usize) -> Option<usize> {
        let cluster = self.cursor(off, Affinity::Downstream).upstream_cluster(&self.layout)?;
        let start = cluster.text_range().start;
        (start < off).then_some(start)
    }

    pub fn next_word(&self, off: usize) -> Option<usize> {
        let to = self.cursor(off, Affinity::Downstream).next_logical_word(&self.layout).index();
        let to = to.min(self.len);
        (to > off).then_some(to)
    }

    pub fn prev_word(&self, off: usize) -> Option<usize> {
        let to = self.cursor(off, Affinity::Downstream).previous_logical_word(&self.layout).index();
        (to < off).then_some(to)
    }

    pub fn line_edge(&self, off: usize, affinity: Affinity, end: bool) -> (usize, Affinity) {
        let at = Selection::from_byte_index(&self.layout, off, affinity);
        let to = if end {
            at.line_end(&self.layout, false)
        } else {
            at.line_start(&self.layout, false)
        };
        (to.focus().index().min(self.len), to.focus().affinity())
    }

    /// The position one line up or down at `x`, or `None` if that leaves the block.
    pub fn line_step(
        &self,
        off: usize,
        affinity: Affinity,
        x: f32,
        down: bool,
    ) -> Option<(usize, Affinity)> {
        let caret = self.caret_box(off, affinity);
        let middle = caret.y + caret.h / 2.0;
        let y = if down { middle + caret.h } else { middle - caret.h };
        let bottom = self.text_y + self.layout.height() / self.scale;
        (y > self.text_y && y < bottom).then(|| self.hit(x, y))
    }

    /// First or last line at `x`, for a caret that comes in from another block.
    pub fn enter(&self, x: f32, from_top: bool) -> (usize, Affinity) {
        let bottom = self.text_y + self.layout.height() / self.scale;
        self.hit(x, if from_top { self.text_y + 1.0 } else { bottom - 1.0 })
    }

    /// A thin line under a misspelled word.
    pub fn wrong(&self, range: Range<usize>, out: &mut Vec<Deco>) {
        if range.end > self.len {
            return;
        }
        let selection = Selection::new(
            self.cursor(range.start, Affinity::Downstream),
            self.cursor(range.end, Affinity::Upstream),
        );
        for (rect, _) in selection.geometry(&self.layout) {
            out.push(plain(
                self.text_x + rect.x0 as f32 / self.scale,
                self.text_y + rect.y1 as f32 / self.scale - 3.0,
                (rect.x1 - rect.x0) as f32 / self.scale,
                1.5,
                0.75,
                tint(2, 0xc0).unwrap_or(palette().selection),
            ));
        }
    }

    /// Boxes for a place that a search found.
    pub fn found(&self, range: Range<usize>, current: bool, out: &mut Vec<Deco>) {
        if range.end > self.len {
            return;
        }
        let fill = tint(if current { 3 } else { 4 }, if current { 0x99 } else { 0x40 });
        let selection = Selection::new(
            self.cursor(range.start, Affinity::Downstream),
            self.cursor(range.end, Affinity::Upstream),
        );
        for (rect, _) in selection.geometry(&self.layout) {
            out.push(plain(
                self.text_x + rect.x0 as f32 / self.scale,
                self.text_y + rect.y0 as f32 / self.scale,
                (rect.x1 - rect.x0) as f32 / self.scale,
                (rect.y1 - rect.y0) as f32 / self.scale,
                2.0,
                fill.unwrap_or(palette().selection),
            ));
        }
    }

    /// Highlight boxes for a selected range. `past_end` marks a selection that runs on into
    /// the next block, so that empty blocks show something too.
    pub fn marks(&self, range: Range<usize>, past_end: bool) -> ModelRc<Deco> {
        let mark = |x: f32, y: f32, w: f32, h: f32| plain(x, y, w, h, 0.0, palette().selection);
        let mut out = Vec::new();
        if !range.is_empty() {
            let selection = Selection::new(
                self.cursor(range.start, Affinity::Downstream),
                self.cursor(range.end, Affinity::Upstream),
            );
            for (rect, _) in selection.geometry(&self.layout) {
                out.push(mark(
                    self.text_x + rect.x0 as f32 / self.scale,
                    self.text_y + rect.y0 as f32 / self.scale,
                    (rect.x1 - rect.x0) as f32 / self.scale,
                    (rect.y1 - rect.y0) as f32 / self.scale,
                ));
            }
        } else if past_end {
            let caret = self.caret_box(range.end, Affinity::Downstream);
            out.push(mark(caret.x + self.shift.get(), caret.y, 5.0, caret.h));
        }
        out.as_slice().into()
    }
}
