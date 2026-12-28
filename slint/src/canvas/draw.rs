//! Turns items into simple shapes, and those into pixels. The screen, exports and small
//! previews all come through here, so they always look the same.
//!
//! `Artist` runs on the main thread and needs the fonts. What it makes can be painted on any
//! thread with `paint`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use notes_model::canvas::nodes::Spot;
use notes_model::canvas::path::{Path, Seg, form_path, pen_path, text_area};
use notes_model::canvas::{
    Align, Body, Canvas, Color, Dash, Form, Item, Line, Look, Point, Rect, hooks, links, pt,
};
use notes_model::{BOLD, Block, CODE, ITALIC, Kind, LINK, STRIKE, Style, Text, UNDERLINE, ink_of, mark_of};
use parley::fontique::SourceCache;
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontFamilyName, FontStyle, FontWeight,
    GenericFamily, Layout, LayoutContext, LineHeight, OverflowWrap, StyleProperty,
};
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia as sk;

type Prop = StyleProperty<'static, ()>;

/// The space between the edge of a note and its text. The same in ui/board.slint.
pub const NOTE_PAD: f32 = 20.0;
pub const NOTE_SIZE: f32 = 15.0;
const NEST: f32 = 24.0;
/// Text smaller than this many pixels is not drawn: nobody can read it.
const LEAST_TEXT: f32 = 2.0;

/// Red, green, blue and how solid it is.
pub type Rgba = [u8; 4];

/// The theme's colours.
#[derive(Clone, PartialEq)]
pub struct Palette {
    pub paper: Rgba,
    pub ink: Rgba,
    pub muted: Rgba,
    pub card: Rgba,
    pub border: Rgba,
    pub tints: [Rgba; 8],
}

impl Palette {
    /// For lines and text.
    pub fn strong(&self, color: Color) -> Rgba {
        match color {
            Color::INK => self.ink,
            Color::PAPER => self.paper,
            Color(n) => {
                (n as usize).checked_sub(1).and_then(|i| self.tints.get(i)).copied().unwrap_or([0; 4])
            }
        }
    }

    /// For areas with something written on them: the tint, mostly covered by the page's colour.
    pub fn soft(&self, color: Color) -> Rgba {
        match color {
            Color::NONE => [0; 4],
            Color::INK => mix(self.paper, self.ink, 0.2),
            Color::PAPER => self.card,
            _ => mix(self.paper, self.strong(color), 0.3),
        }
    }
}

pub(super) fn mix(a: Rgba, b: Rgba, part: f32) -> Rgba {
    let one = |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * part) as u8;
    [one(0), one(1), one(2), 255]
}

pub enum Op {
    Fill { path: sk::Path, color: Rgba },
    Stroke { path: sk::Path, color: Rgba, width: f32, dashed: bool },
    /// Letters `size` high as one path.
    Letters { path: sk::Path, color: Rgba, size: f32 },
    Picture { picture: Arc<Picture>, area: Rect },
}

/// A picture and smaller and smaller copies of it, each half as large as the one before.
pub struct Picture {
    sizes: Vec<sk::Pixmap>,
}

impl Picture {
    /// `bytes` are red, green, blue and alpha, not multiplied. Takes a while for large ones.
    pub fn new(mut bytes: Vec<u8>, w: u32, h: u32) -> Option<Picture> {
        for pixel in bytes.chunks_exact_mut(4) {
            let color = sk::ColorU8::from_rgba(pixel[0], pixel[1], pixel[2], pixel[3]).premultiply();
            pixel.copy_from_slice(&[color.red(), color.green(), color.blue(), color.alpha()]);
        }
        let mut sizes = vec![sk::Pixmap::from_vec(bytes, sk::IntSize::from_wh(w, h)?)?];
        while let Some(last) = sizes.last()
            && last.width().min(last.height()) > 64
        {
            let half = halve(last)?;
            sizes.push(half);
        }
        Some(Picture { sizes })
    }

    /// All of it, for files.
    pub fn whole(&self) -> &sk::Pixmap {
        &self.sizes[0]
    }

    /// The smallest copy that still has a pixel for each one on the screen.
    fn for_width(&self, width: f32) -> &sk::Pixmap {
        let enough = self.sizes.iter().rev().find(|size| size.width() as f32 >= width);
        enough.unwrap_or(&self.sizes[0])
    }
}

fn halve(from: &sk::Pixmap) -> Option<sk::Pixmap> {
    let (w, h) = (from.width() as usize, from.height() as usize);
    let (nw, nh) = (w / 2, h / 2);
    let mut to = sk::Pixmap::new(nw as u32, nh as u32)?;
    let source = from.data();
    for (y, row) in to.data_mut().chunks_exact_mut(nw * 4).enumerate() {
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            let at = (y * 2 * w + x * 2) * 4;
            for (i, value) in pixel.iter_mut().enumerate() {
                let sum = u32::from(source[at + i])
                    + u32::from(source[at + 4 + i])
                    + u32::from(source[at + w * 4 + i])
                    + u32::from(source[at + w * 4 + 4 + i]);
                *value = (sum / 4) as u8;
            }
        }
    }
    Some(to)
}

/// What one item looks like.
#[derive(Default)]
pub struct Drawing {
    pub ops: Vec<Op>,
}

/// A drawing at its place.
#[derive(Clone)]
pub struct Placed {
    pub drawing: Arc<Drawing>,
    /// Where the drawing's 0, 0 is on the board.
    pub at: Point,
    /// Degrees around `middle`, a point on the board.
    pub turn: f32,
    pub middle: Point,
    /// Everything it covers on the board.
    pub bounds: Rect,
}

/// Paints the part `area` of the board, `scale` pixels for each unit, onto `pixels`: four bytes
/// each, colour multiplied by alpha, all zero to begin with. False if there is nothing on it.
pub fn paint(items: &[Placed], area: Rect, scale: f32, pixels: &mut [u8], w: u32, h: u32) -> bool {
    let Some(mut target) = sk::PixmapMut::from_bytes(pixels, w, h) else { return false };
    let mut any = false;
    for item in items.iter().filter(|item| item.bounds.touches(&area)) {
        any = true;
        let transform = sk::Transform::from_translate(item.at.x, item.at.y)
            .post_concat(sk::Transform::from_rotate_at(item.turn, item.middle.x, item.middle.y))
            .post_translate(-area.x, -area.y)
            .post_scale(scale, scale);
        for op in &item.drawing.ops {
            draw(op, transform, scale, &mut target);
        }
    }
    any
}

fn draw(op: &Op, transform: sk::Transform, scale: f32, target: &mut sk::PixmapMut) {
    let solid = |color: &Rgba| {
        let mut paint = sk::Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
        paint
    };
    match op {
        Op::Fill { path, color } => {
            target.fill_path(path, &solid(color), sk::FillRule::Winding, transform, None);
        }
        Op::Letters { path, color, size } => {
            if size * scale >= LEAST_TEXT {
                target.fill_path(path, &solid(color), sk::FillRule::Winding, transform, None);
            }
        }
        Op::Stroke { path, color, width, dashed } => {
            let stroke = sk::Stroke {
                width: *width,
                line_cap: sk::LineCap::Round,
                line_join: sk::LineJoin::Round,
                dash: dashed
                    .then(|| sk::StrokeDash::new(vec![width * 3.0, width * 3.0], 0.0))
                    .flatten(),
                ..sk::Stroke::default()
            };
            target.stroke_path(path, &solid(color), &stroke, transform, None);
        }
        Op::Picture { picture, area } => {
            let source = picture.for_width(area.w * scale);
            let fit = sk::Transform::from_scale(
                area.w / source.width() as f32,
                area.h / source.height() as f32,
            )
            .post_translate(area.x, area.y)
            .post_concat(transform);
            let paint =
                sk::PixmapPaint { quality: sk::FilterQuality::Bilinear, ..Default::default() };
            target.draw_pixmap(0, 0, source.as_ref(), &paint, fit, None);
        }
    }
}

pub fn to_path(path: &Path) -> Option<sk::Path> {
    let mut out = sk::PathBuilder::new();
    for seg in &path.0 {
        match seg {
            Seg::Move(p) => out.move_to(p.x, p.y),
            Seg::Line(p) => out.line_to(p.x, p.y),
            Seg::Curve(a, b, p) => out.cubic_to(a.x, a.y, b.x, b.y, p.x, p.y),
            Seg::Close => out.close(),
        }
    }
    out.finish()
}

impl Drawing {
    pub fn fill(&mut self, path: &Path, color: Rgba) {
        if color[3] > 0
            && let Some(path) = to_path(path)
        {
            self.ops.push(Op::Fill { path, color });
        }
    }

    pub fn line(&mut self, path: &Path, color: Rgba, width: f32, dash: Dash) {
        if color[3] > 0
            && width > 0.0
            && dash != Dash::None
            && let Some(path) = to_path(path)
        {
            self.ops.push(Op::Stroke { path, color, width, dashed: dash == Dash::Dashed });
        }
    }

    fn outline(&mut self, path: &Path, line: &Line, palette: &Palette) {
        self.line(path, palette.strong(line.color), line.width, line.dash);
    }
}

/// How a run of text is set.
#[derive(Clone, Copy)]
pub struct Setting {
    pub size: f32,
    /// How high a line is. 0: as the font says, which is also what a text field does.
    pub line: f32,
    pub bold: bool,
    pub mono: bool,
    pub align: Align,
    pub ink: Rgba,
}

/// Collects the outlines of letters, which fonts draw with y growing upwards.
struct Letters<'a> {
    out: &'a mut sk::PathBuilder,
    x: f32,
    y: f32,
    /// How far slanted letters lean, for fonts that have no slanted ones.
    lean: f32,
}

impl Letters<'_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x + y * self.lean, self.y - y)
    }
}

impl OutlinePen for Letters<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.out.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.out.line_to(x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let ((cx, cy), (x, y)) = (self.at(cx, cy), self.at(x, y));
        self.out.quad_to(cx, cy, x, y);
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let ((ax, ay), (bx, by), (x, y)) = (self.at(ax, ay), self.at(bx, by), self.at(x, y));
        self.out.cubic_to(ax, ay, bx, by, x, y);
    }

    fn close(&mut self) {
        self.out.close();
    }
}

pub struct Artist {
    fonts: FontContext,
    context: LayoutContext<()>,
    pub palette: Palette,
    /// By their names in the `files` folder. `None`: on its way, or missing.
    pub pictures: HashMap<String, Option<Arc<Picture>>>,
    /// Which text of a node is hidden while it is being written.
    pub writing: Spot,
}

impl Artist {
    /// Must run after Slint has started, because the font list is Slint's own.
    pub fn new(palette: Palette) -> Artist {
        let collection = slint::fontique_012::shared_collection();
        Artist {
            fonts: FontContext { collection, source_cache: SourceCache::new_shared() },
            context: LayoutContext::new(),
            palette,
            pictures: HashMap::new(),
            writing: Spot::Title,
        }
    }

    fn lay_out(&mut self, text: &Text, set: &Setting, width: Option<f32>) -> Layout<()> {
        // Without any text there would be no line either.
        let s = if text.is_empty() { " " } else { text.as_str() };
        let mut builder = self.context.ranged_builder(&mut self.fonts, s, 1.0, false);
        builder.push_default(Prop::FontSize(set.size));
        if set.line > 0.0 {
            builder.push_default(Prop::LineHeight(LineHeight::Absolute(set.line)));
        }
        builder.push_default(Prop::OverflowWrap(OverflowWrap::Anywhere));
        builder.push_default(Prop::FontFamily(family(set.mono)));
        if set.bold {
            builder.push_default(Prop::FontWeight(FontWeight::new(700.0)));
        }
        for (range, style) in text.runs() {
            if style & BOLD != 0 {
                builder.push(Prop::FontWeight(FontWeight::new(700.0)), range.clone());
            }
            if style & ITALIC != 0 {
                builder.push(Prop::FontStyle(FontStyle::Italic), range.clone());
            }
            if style & CODE != 0 {
                builder.push(Prop::FontFamily(family(true)), range.clone());
            }
        }
        let mut layout = builder.build(s);
        layout.break_all_lines(width.map(|w| w.max(1.0)));
        let align = match set.align {
            Align::Left => Alignment::Start,
            Align::Center => Alignment::Center,
            Align::Right => Alignment::End,
        };
        layout.align(align, AlignmentOptions::default());
        layout
    }

    /// The size of free text. An empty one is as high as a line.
    pub fn measure(&mut self, text: &Text, look: &Look, width: Option<f32>) -> (f32, f32) {
        let set = self.setting(look);
        let layout = self.lay_out(text, &set, width);
        // A little more, so that rounding never breaks the last word off.
        (layout.full_width().ceil() + 1.0, layout.height().ceil())
    }

    fn setting(&self, look: &Look) -> Setting {
        Setting {
            size: look.size,
            line: 0.0,
            bold: false,
            mono: false,
            align: look.align,
            ink: self.palette.strong(look.color),
        }
    }

    /// Writes text into `area`, from its top. Returns how high it is.
    pub fn write(&mut self, to: &mut Drawing, text: &Text, set: &Setting, area: Rect) -> f32 {
        let layout = self.lay_out(text, set, Some(area.w));
        self.put(to, &layout, text, set, pt(area.x, area.y));
        layout.height()
    }

    fn put(&self, to: &mut Drawing, layout: &Layout<()>, text: &Text, set: &Setting, at: Point) {
        let runs = text.runs();
        let style_at = |byte: usize| -> Style {
            let i = runs.partition_point(|(range, _)| range.end <= byte);
            runs.get(i).map_or(0, |run| run.1)
        };
        // One path for each colour.
        let mut inks: Vec<(Rgba, sk::PathBuilder)> = Vec::new();
        let mut bars: Vec<(Rect, Rgba)> = Vec::new();
        for line in layout.lines() {
            let metrics = *line.metrics();
            let mut x = at.x + metrics.inline_min_coord + metrics.offset;
            let baseline = at.y + metrics.baseline;
            for run in line.runs() {
                let font = run.font();
                let Ok(face) = FontRef::from_index(font.data.data(), font.index) else { continue };
                let outlines = face.outline_glyphs();
                let place: Vec<NormalizedCoord> =
                    run.normalized_coords().iter().map(|c| NormalizedCoord::from_bits(c.to_bits())).collect();
                let lean =
                    run.synthesis().skew().map_or(0.0, |degrees| degrees.to_radians().tan());
                // The clusters say which letters a colour or a mark belongs to.
                for cluster in run.visual_clusters() {
                    let style = style_at(cluster.text_range().start);
                    let left = x;
                    let ink = self.ink(style, set.ink);
                    let i = inks.iter().position(|(color, _)| *color == ink).unwrap_or_else(|| {
                        inks.push((ink, sk::PathBuilder::new()));
                        inks.len() - 1
                    });
                    for glyph in cluster.glyphs() {
                        if let Some(outline) = outlines.get(GlyphId::new(glyph.id)) {
                            let settings = DrawSettings::unhinted(
                                Size::new(run.font_size()),
                                LocationRef::new(&place),
                            );
                            let mut pen = Letters {
                                out: &mut inks[i].1,
                                x: x + glyph.x,
                                y: baseline + glyph.y,
                                lean,
                            };
                            // A letter that a broken font cannot draw is left out.
                            let _ = outline.draw(settings, &mut pen);
                        }
                        x += glyph.advance;
                    }
                    x = left + cluster.advance();
                    let mut bar = |y: f32, h: f32, color: Rgba| {
                        bars.push((Rect::new(left, y, x - left, h), color));
                    };
                    let thin = (set.size / 14.0).max(1.0);
                    if mark_of(style) != 0 {
                        let color = self.palette.soft(Color(mark_of(style) as u8));
                        bar(at.y + metrics.block_min_coord, metrics.line_height, color);
                    }
                    if style & (UNDERLINE | LINK) != 0 {
                        bar(baseline + thin * 1.5, thin, ink);
                    }
                    if style & STRIKE != 0 {
                        bar(baseline - set.size * 0.3, thin, ink);
                    }
                }
            }
        }
        for (rect, color) in bars {
            to.fill(&Path::rect(rect), color);
        }
        for (color, path) in inks {
            if let Some(path) = path.finish() {
                to.ops.push(Op::Letters { path, color, size: set.size });
            }
        }
    }

    fn ink(&self, style: Style, plain: Rgba) -> Rgba {
        match (ink_of(style), style & LINK != 0) {
            (0, false) => plain,
            (0, true) => self.palette.strong(Color(7)),
            (n, _) => self.palette.strong(Color(n as u8)),
        }
    }

    /// Text in the middle of its area, from top to bottom.
    pub fn write_middle(&mut self, to: &mut Drawing, text: &Text, look: &Look, area: Rect) {
        if text.is_empty() {
            return;
        }
        let set = self.setting(look);
        let layout = self.lay_out(text, &set, Some(area.w));
        let y = area.y + (area.h - layout.height()) / 2.0;
        self.put(to, &layout, text, &set, pt(area.x, y));
    }

    /// The item with its top left corner at 0, 0 and not turned. `hide_text`: its text is being
    /// written right now, in a field on top of it.
    pub fn draw(&mut self, item: &Item, hide_text: bool) -> Drawing {
        let mut to = Drawing::default();
        let area = Rect::new(0.0, 0.0, item.rect.w, item.rect.h);
        match &item.body {
            Body::Shape(shape) => {
                let path = form_path(shape.form, area);
                to.fill(&path, self.palette.soft(shape.fill));
                to.outline(&path, &shape.line, &self.palette);
                if !hide_text {
                    self.write_middle(&mut to, &shape.text, &shape.look, text_area(shape.form, area));
                }
            }
            Body::Pen(pen) => {
                let mut color = self.palette.strong(pen.color);
                if pen.marker {
                    color[3] = 90;
                }
                to.line(&pen_path(pen), color, pen.width, Dash::Solid);
            }
            Body::Text(free) if !hide_text => {
                let set = self.setting(&free.look);
                let layout = self.lay_out(&free.text, &set, Some(area.w));
                self.put(&mut to, &layout, &free.text, &set, pt(0.0, 0.0));
            }
            Body::Note(note) => {
                let path = form_path(Form::Rounded, area);
                to.fill(&path, self.palette.soft(note.fill));
                to.line(&path, self.palette.border, 1.0, Dash::Solid);
                if !hide_text {
                    self.write_blocks(&mut to, &note.blocks, area);
                }
            }
            Body::Picture(picture) => match self.pictures.get(&picture.file) {
                Some(Some(picture)) => to.ops.push(Op::Picture { picture: picture.clone(), area }),
                _ => {
                    to.fill(&Path::rounded(area, 8.0), self.palette.card);
                    let look = Look { size: 13.0, color: Color(1), align: Align::Center };
                    self.write_middle(&mut to, &Text::new(&picture.name, 0), &look, area.grown(-8.0));
                }
            },
            Body::Link(link) => {
                let path = Path::rounded(area, 8.0);
                to.fill(&path, self.palette.card);
                to.line(&path, self.palette.border, 1.0, Dash::Solid);
                let address = link.url.split_once("://").map_or(link.url.as_str(), |(_, rest)| rest);
                let host = address.split('/').next().unwrap_or(address);
                let title = if link.title.is_empty() { host } else { &link.title };
                let set = Setting {
                    size: 15.0,
                    line: 21.0,
                    bold: false,
                    mono: false,
                    align: Align::Left,
                    ink: self.palette.ink,
                };
                let inside = Rect::new(14.0, 11.0, (area.w - 28.0).max(1.0), 21.0);
                self.write_line(&mut to, title, &set, inside);
                let set = Setting { size: 12.0, line: 17.0, ink: self.palette.muted, ..set };
                self.write_line(&mut to, address, &set, Rect { y: 34.0, ..inside });
            }
            Body::Node(node) => {
                let hide = hide_text.then_some(self.writing);
                self.draw_node(&mut to, node, area, hide);
            }
            Body::Unknown => {
                to.line(&Path::rounded(area, 8.0), self.palette.border, 1.5, Dash::Dashed);
            }
            // These depend on other items: see `draw_linked`.
            Body::Connector(_) | Body::MindMap(_) | Body::Frame(_) => {}
            Body::Text(_) | Body::Group(_) => {}
        }
        to
    }

    /// Connectors, frames and mind maps, drawn where they are on the board and not at 0, 0.
    pub fn draw_linked(&mut self, canvas: &Canvas, item: &Item, hide_text: bool) -> Drawing {
        let mut to = Drawing::default();
        for part in hooks::drawn(canvas, item) {
            // Solid parts of a line have its full colour, areas the soft one.
            let fill = match item.body {
                Body::Connector(_) => self.palette.strong(part.fill),
                _ => self.palette.soft(part.fill),
            };
            to.fill(&part.path, fill);
            to.outline(&part.path, &part.line, &self.palette);
        }
        match &item.body {
            Body::Connector(line) if !line.label.is_empty() && !hide_text => {
                let area = links::label_box(line);
                to.fill(&Path::rounded(area, 4.0), self.palette.paper);
                self.write_middle(&mut to, &line.label, &line.look, area);
            }
            Body::Frame(frame) if !hide_text => {
                let set = Setting {
                    size: 14.0,
                    line: 20.0,
                    bold: false,
                    mono: false,
                    align: Align::Left,
                    ink: self.palette.muted,
                };
                let area = Rect::new(item.rect.x, item.rect.y - 24.0, item.rect.w.max(40.0), 20.0);
                self.write_line(&mut to, &frame.title, &set, area);
            }
            _ => {}
        }
        to
    }

    /// An item at its place, ready to paint.
    pub fn place(&mut self, canvas: &Canvas, item: &Item, hide_text: bool) -> Placed {
        let linked = is_linked(item);
        let drawing = if linked {
            self.draw_linked(canvas, item, hide_text)
        } else {
            self.draw(item, hide_text)
        };
        placed(item, Arc::new(drawing))
    }

    /// How high a note has to be.
    pub fn note_height(&mut self, blocks: &[Block], width: f32) -> f32 {
        let area = Rect::new(0.0, 0.0, width, 1.0e6);
        self.write_blocks(&mut Drawing::default(), blocks, area) + NOTE_PAD - 8.0
    }

    /// How wide a text is on one line.
    pub(super) fn wide(&mut self, text: &str, set: &Setting) -> f32 {
        self.lay_out(&Text::new(text, 0), set, None).full_width()
    }

    /// One line, cut off where it does not fit.
    pub(super) fn write_line(&mut self, to: &mut Drawing, text: &str, set: &Setting, area: Rect) {
        let width = |artist: &mut Artist, text: &str| {
            artist.lay_out(&Text::new(text, 0), set, None).full_width()
        };
        let mut shown = text.to_string();
        if width(self, text) > area.w {
            let mut ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
            ends.truncate(300);
            let fits = ends.partition_point(|end| {
                width(self, &format!("{}\u{2026}", &text[..*end])) <= area.w
            });
            shown = format!("{}\u{2026}", &text[..ends[fits.saturating_sub(1)]]);
        }
        self.write(to, &Text::new(&shown, 0), set, Rect { w: area.w + 40.0, ..area });
    }

    /// Blocks as in a page. What does not fit is cut off at the last whole block.
    fn write_blocks(&mut self, to: &mut Drawing, blocks: &[Block], area: Rect) -> f32 {
        let mut y = area.y + NOTE_PAD;
        let mut number = 0;
        for block in blocks {
            let x = area.x + NOTE_PAD + f32::from(block.depth) * NEST;
            let mut set = Setting {
                size: NOTE_SIZE,
                line: 23.0,
                bold: false,
                mono: false,
                align: Align::Left,
                ink: self.palette.ink,
            };
            number = if block.kind == Kind::Numbered { number + 1 } else { 0 };
            let mut indent = 0.0;
            match block.kind {
                Kind::H1 => (set.size, set.line, set.bold) = (26.0, 34.0, true),
                Kind::H2 => (set.size, set.line, set.bold) = (22.0, 29.0, true),
                Kind::H3 => (set.size, set.line, set.bold) = (18.0, 25.0, true),
                Kind::H4 | Kind::H5 | Kind::H6 => set.bold = true,
                Kind::Bullet | Kind::Todo | Kind::Toggle | Kind::Quote | Kind::Callout => indent = 22.0,
                Kind::Numbered => indent = 26.0,
                Kind::Code => (set.size, set.line, set.mono) = (13.0, 20.0, true),
                _ => {}
            }
            if block.kind == Kind::Todo && block.done {
                set.ink = self.palette.muted;
            }
            let room = Rect::new(x + indent, y, (area.right() - NOTE_PAD - x - indent).max(20.0), 0.0);
            let other = match block.kind {
                kind if kind.has_text() => None,
                Kind::Divider => {
                    let line = Path::rect(Rect::new(x, y + 5.0, room.w, 1.0));
                    to.fill(&line, self.palette.border);
                    y += 16.0;
                    continue;
                }
                Kind::Image | Kind::File => Some(block.data_str("name").to_string()),
                Kind::Bookmark => Some(block.data_str("url").to_string()),
                Kind::Table => Some("Table".into()),
                Kind::Database => Some("Database".into()),
                Kind::Page => Some("Page".into()),
                _ => Some("Something from a newer version".into()),
            };
            let text = match &other {
                Some(name) => {
                    set.ink = self.palette.muted;
                    Text::new(name, 0)
                }
                None => block.text.clone(),
            };
            let layout = self.lay_out(&text, &set, Some(room.w));
            let height = layout.height().max(set.line);
            if y + height > area.bottom() - 4.0 && y > area.y + NOTE_PAD {
                break;
            }
            let muted = self.palette.muted;
            match block.kind {
                Kind::Bullet => {
                    to.fill(&Path::ellipse(Rect::new(x + 6.0, y + 9.0, 5.0, 5.0)), muted);
                }
                Kind::Numbered => {
                    let mark = Setting { ink: muted, ..set };
                    let place = Rect::new(x, y, 40.0, 0.0);
                    self.write(to, &Text::new(&format!("{number}."), 0), &mark, place);
                }
                Kind::Todo => {
                    let square = Path::rounded(Rect::new(x + 0.5, y + 4.5, 14.0, 14.0), 3.0);
                    to.line(&square, muted, 1.5, Dash::Solid);
                    if block.done {
                        let tick =
                            [pt(x + 4.0, y + 11.5), pt(x + 7.0, y + 14.5), pt(x + 11.5, y + 8.5)];
                        to.line(&Path::lines(&tick, false), set.ink, 1.5, Dash::Solid);
                    }
                }
                Kind::Toggle => {
                    let arrow =
                        [pt(x + 5.0, y + 8.0), pt(x + 9.0, y + 12.0), pt(x + 13.0, y + 8.0)];
                    to.line(&Path::lines(&arrow, false), muted, 1.5, Dash::Solid);
                }
                Kind::Quote | Kind::Callout => {
                    to.fill(&Path::rect(Rect::new(x, y, 3.0, height)), muted);
                }
                _ => {}
            }
            self.put(to, &layout, &text, &set, pt(room.x, room.y));
            y += height + if block.kind.is_list() { 4.0 } else { 8.0 };
        }
        y
    }
}

/// Whether its drawing is made of board points, not of points from its own corner.
pub fn is_linked(item: &Item) -> bool {
    matches!(item.body, Body::Connector(_) | Body::MindMap(_) | Body::Frame(_))
}

pub fn placed(item: &Item, drawing: Arc<Drawing>) -> Placed {
    let linked = is_linked(item);
    Placed {
        drawing,
        at: if linked { pt(0.0, 0.0) } else { pt(item.rect.x, item.rect.y) },
        turn: if linked { 0.0 } else { item.turn },
        middle: item.rect.center(),
        bounds: item.covers(),
    }
}

fn family(mono: bool) -> FontFamily<'static> {
    const SANS: &[FontFamilyName<'static>] =
        &[FontFamilyName::named("Inter"), FontFamilyName::Generic(GenericFamily::SystemUi)];
    const MONO: &[FontFamilyName<'static>] = &[
        FontFamilyName::named("JetBrains Mono"),
        FontFamilyName::Generic(GenericFamily::Monospace),
    ];
    FontFamily::List(Cow::Borrowed(if mono { MONO } else { SANS }))
}
