//! Equations. RaTeX parses LaTeX and works out where everything goes, as KaTeX does; the
//! letters come from KaTeX's fonts and are drawn here as outlines.

use std::collections::HashMap;

use ratex_font::{FontId, katex_ttf_glyph_char};
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_types::color::Color;
use ratex_types::display_item::DisplayItem;
use ratex_types::math_style::MathStyle;
use ratex_types::path_command::PathCommand;
use resvg::tiny_skia::{
    FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, StrokeDash, Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::{Order, Picture, What, pixels};

pub const MOST_SOURCE: usize = 10_000;
/// Room for parts of letters that reach over their box, in logical pixels.
const PAD: f32 = 2.0;

pub fn draw(order: &Order) -> Result<Picture, String> {
    let source = order.source.trim();
    if source.is_empty() {
        return Err("Type an equation".into());
    }
    if source.len() > MOST_SOURCE {
        return Err("This equation is too long to show".into());
    }
    let nodes = ratex_parser::parse(source).map_err(|error| plain(&error.message))?;
    let style = if order.what == What::Inline { MathStyle::Text } else { MathStyle::Display };
    let ink = if order.dark { 0.98 } else { 0.09 };
    let options = LayoutOptions::default().with_style(style).with_color(Color::rgb(ink, ink, ink));
    let root = layout(&nodes, &options);
    validate_layout(&root).map_err(|_| "This equation is too large to show".to_string())?;
    let list = to_display_list(&root);

    let em = order.size as f32 / 100.0;
    let scale = order.scale as f32 / 100.0;
    let wide = list.width as f32 * em + 2.0 * PAD;
    let high = (list.height + list.depth) as f32 * em + 2.0 * PAD;
    let (w, h) = pixels(wide, high, scale)?;
    let mut map = Pixmap::new(w, h).ok_or("This equation is too large to show")?;
    // From em to pixels.
    let k = em * scale;
    let pad = PAD * scale;
    let at = |x: f64, y: f64| (x as f32 * k + pad, y as f32 * k + pad);
    let mut fonts = Fonts::default();

    for item in &list.items {
        match item {
            DisplayItem::GlyphPath { x, y, scale, font, char_code, color } => {
                let (x, y) = at(*x, *y);
                let place = Transform::from_row(1.0, 0.0, 0.0, 1.0, x, y);
                if let Some(path) = fonts.outline(font, *char_code, *scale as f32 * k)? {
                    map.fill_path(&path, &paint(color), FillRule::Winding, place, None);
                }
            }
            DisplayItem::Line { x, y, width, thickness, color, dashed } => {
                let (x, y) = at(*x, *y);
                let (w, t) = (*width as f32 * k, (*thickness as f32 * k).max(1.0));
                if *dashed {
                    let mut line = PathBuilder::new();
                    line.move_to(x, y);
                    line.line_to(x + w, y);
                    if let Some(path) = line.finish() {
                        let dash = StrokeDash::new(vec![t * 3.0, t * 3.0], 0.0);
                        let stroke = Stroke { width: t, dash, ..Stroke::default() };
                        let place = Transform::identity();
                        map.stroke_path(&path, &paint(color), &stroke, place, None);
                    }
                } else if let Some(bar) =
                    // On whole pixels, so that a fraction's line is sharp.
                    Rect::from_xywh(x, (y - t / 2.0).round(), w, t.round().max(1.0))
                {
                    map.fill_rect(bar, &paint(color), Transform::identity(), None);
                }
            }
            DisplayItem::Rect { x, y, width, height, color } => {
                let (x, y) = at(*x, *y);
                if let Some(area) =
                    Rect::from_xywh(x, y, *width as f32 * k, *height as f32 * k)
                {
                    map.fill_rect(area, &paint(color), Transform::identity(), None);
                }
            }
            DisplayItem::Path { x, y, commands, fill, color } => {
                let (x, y) = at(*x, *y);
                let mut parts: Vec<PathBuilder> = Vec::new();
                for command in commands {
                    let starts = matches!(command, PathCommand::MoveTo { .. });
                    // Filled one by one: two parts that overlap must not cut each other out.
                    if parts.is_empty() || (starts && *fill) {
                        parts.push(PathBuilder::new());
                    }
                    if let Some(part) = parts.last_mut() {
                        add(part, command, x, y, k);
                    }
                }
                for path in parts.into_iter().filter_map(PathBuilder::finish) {
                    let place = Transform::identity();
                    if *fill {
                        map.fill_path(&path, &paint(color), FillRule::Winding, place, None);
                    } else {
                        let stroke = Stroke { width: k * 0.0375, ..Stroke::default() };
                        map.stroke_path(&path, &paint(color), &stroke, place, None);
                    }
                }
            }
        }
    }
    let baseline = list.height as f32 * em + PAD;
    // The size that the whole pixels stand for, so that nothing is stretched.
    let (wide, high) = (w as f32 / scale, h as f32 / scale);
    Ok(Picture { rgba: map.take(), w, h, wide, high, baseline })
}

fn plain(message: &str) -> String {
    let message: String = message.chars().take(160).collect();
    format!("Not finished or not LaTeX: {message}")
}

fn paint(color: &Color) -> Paint<'static> {
    let part = |v: f32| if v.is_finite() { (v.clamp(0.0, 1.0) * 255.0).round() as u8 } else { 255 };
    let mut paint = Paint::default();
    paint.set_color_rgba8(part(color.r), part(color.g), part(color.b), part(color.a));
    paint.anti_alias = true;
    paint
}

fn add(path: &mut PathBuilder, command: &PathCommand, x: f32, y: f32, k: f32) {
    let px = |v: f64| x + v as f32 * k;
    let py = |v: f64| y + v as f32 * k;
    match *command {
        PathCommand::MoveTo { x, y } => path.move_to(px(x), py(y)),
        PathCommand::LineTo { x, y } => path.line_to(px(x), py(y)),
        PathCommand::QuadTo { x1, y1, x, y } => path.quad_to(px(x1), py(y1), px(x), py(y)),
        PathCommand::CubicTo { x1, y1, x2, y2, x, y } => {
            path.cubic_to(px(x1), py(y1), px(x2), py(y2), px(x), py(y));
        }
        PathCommand::Close => path.close(),
    }
}

#[derive(Default)]
struct Fonts {
    faces: HashMap<FontId, Option<Face<'static>>>,
}

impl Fonts {
    /// The outline of a letter, with its origin at 0, 0. `None` for a space.
    fn outline(
        &mut self,
        font: &str,
        code: u32,
        size: f32,
    ) -> Result<Option<resvg::tiny_skia::Path>, String> {
        let asked = FontId::parse(font).unwrap_or(FontId::MainRegular);
        for id in [asked, FontId::MainRegular, FontId::AmsRegular] {
            let letter = katex_ttf_glyph_char(id, code);
            let Some(face) = self.face(id) else { continue };
            let Some(glyph) = face.glyph_index(letter).filter(|glyph| *glyph != GlyphId(0)) else {
                continue;
            };
            let mut pen = Pen {
                path: PathBuilder::new(),
                k: size / f32::from(face.units_per_em().max(1)),
            };
            face.outline_glyph(glyph, &mut pen);
            return Ok(pen.path.finish());
        }
        match char::from_u32(code) {
            Some(c) if c.is_whitespace() || c.is_control() => Ok(None),
            Some(c) => Err(format!("The equation fonts have no \u{201c}{c}\u{201d}")),
            None => Ok(None),
        }
    }

    fn face(&mut self, id: FontId) -> Option<&Face<'static>> {
        let load = || {
            let bytes = ratex_katex_fonts::ttf_bytes(&format!("KaTeX_{}.ttf", id.as_str()))?;
            match bytes {
                std::borrow::Cow::Borrowed(bytes) => Face::parse(bytes, 0).ok(),
                std::borrow::Cow::Owned(_) => None, // They are built in, so never owned.
            }
        };
        self.faces.entry(id).or_insert_with(load).as_ref()
    }
}

struct Pen {
    path: PathBuilder,
    k: f32,
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(x * self.k, -y * self.k);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(x * self.k, -y * self.k);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path.quad_to(x1 * self.k, -y1 * self.k, x * self.k, -y * self.k);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let k = self.k;
        self.path.cubic_to(x1 * k, -y1 * k, x2 * k, -y2 * k, x * k, -y * k);
    }

    fn close(&mut self) {
        self.path.close();
    }
}
