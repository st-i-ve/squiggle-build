//! A board, or a part of it, as a PNG or SVG file. Everything here can run on its own thread.

use std::fmt::Write;
use std::io::Cursor;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use image::{ImageFormat, RgbaImage};
use notes_model::canvas::Rect;
use tiny_skia as sk;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_EXPLORER, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PCWSTR, PWSTR, w};

use crate::canvas::draw::{Op, Placed, Rgba, paint};

/// No side of a picture gets longer than this, and no picture larger than the second number.
const MOST_SIDE: f32 = 12_000.0;
const MOST_PIXELS: f32 = 60_000_000.0;

/// Pixels as they are kept in files, not multiplied by alpha. `paper`: the colour behind.
pub fn pixels(items: &[Placed], area: Rect, scale: f32, paper: Option<Rgba>) -> Option<RgbaImage> {
    let (w, h) = (area.w.max(1.0), area.h.max(1.0));
    let scale = scale.min(MOST_SIDE / w).min(MOST_SIDE / h).min((MOST_PIXELS / (w * h)).sqrt());
    let (wide, high) = ((w * scale).ceil().max(1.0) as u32, (h * scale).ceil().max(1.0) as u32);
    let mut target = sk::Pixmap::new(wide, high)?;
    if let Some([r, g, b, a]) = paper {
        target.fill(sk::Color::from_rgba8(r, g, b, a));
    }
    paint(items, area, scale, target.data_mut(), wide, high);
    let (bytes, _, _) = plain(target);
    RgbaImage::from_raw(wide, high, bytes)
}

/// The bytes of a picture, no longer multiplied by alpha.
fn plain(picture: sk::Pixmap) -> (Vec<u8>, u32, u32) {
    let (w, h) = (picture.width(), picture.height());
    let mut bytes = picture.take();
    for pixel in bytes.chunks_exact_mut(4).filter(|pixel| pixel[3] < 255) {
        let alpha = u32::from(pixel[3]);
        for value in &mut pixel[..3] {
            *value = (u32::from(*value) * 255).checked_div(alpha).unwrap_or(0).min(255) as u8;
        }
    }
    (bytes, w, h)
}

fn png_of(picture: &sk::Pixmap) -> Option<Vec<u8>> {
    let (bytes, w, h) = plain(picture.clone());
    let mut out = Cursor::new(Vec::new());
    RgbaImage::from_raw(w, h, bytes)?.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

pub fn png(items: &[Placed], area: Rect, scale: f32, paper: Option<Rgba>) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    pixels(items, area, scale, paper)?.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Letters become outlines, so that it looks the same without our fonts.
pub fn svg(items: &[Placed], area: Rect, paper: Option<Rgba>) -> String {
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{0}\" height=\"{1}\" viewBox=\"0 0 {0} {1}\">\n",
        area.w.ceil(),
        area.h.ceil()
    );
    if let Some(color) = paper {
        let _ = writeln!(out, "<rect width=\"100%\" height=\"100%\" {}/>", tint("fill", color));
    }
    for item in items.iter().filter(|item| item.bounds.touches(&area)) {
        let _ = write!(out, "<g transform=\"translate({:.2} {:.2})", item.at.x - area.x, item.at.y - area.y);
        if item.turn != 0.0 {
            let middle = item.middle - item.at;
            let _ = write!(out, " rotate({:.3} {:.2} {:.2})", item.turn, middle.x, middle.y);
        }
        out.push_str("\">\n");
        for op in &item.drawing.ops {
            match op {
                Op::Fill { path, color } | Op::Letters { path, color, .. } => {
                    let _ = writeln!(out, "<path d=\"{}\" {}/>", commands(path), tint("fill", *color));
                }
                Op::Stroke { path, color, width, dashed } => {
                    let _ = write!(
                        out,
                        "<path d=\"{}\" fill=\"none\" {} stroke-width=\"{width}\" \
                         stroke-linecap=\"round\" stroke-linejoin=\"round\"",
                        commands(path),
                        tint("stroke", *color)
                    );
                    if *dashed {
                        let _ = write!(out, " stroke-dasharray=\"{0} {0}\"", width * 3.0);
                    }
                    out.push_str("/>\n");
                }
                Op::Picture { picture, area } => {
                    let Some(data) = png_of(picture.whole()) else { continue };
                    let _ = writeln!(
                        out,
                        "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" \
                         preserveAspectRatio=\"none\" href=\"data:image/png;base64,{}\"/>",
                        area.x,
                        area.y,
                        area.w,
                        area.h,
                        base64(&data)
                    );
                }
            }
        }
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    out
}

fn tint(what: &str, [r, g, b, a]: Rgba) -> String {
    let mut out = format!("{what}=\"#{r:02x}{g:02x}{b:02x}\"");
    if a < 255 {
        let _ = write!(out, " {what}-opacity=\"{:.3}\"", f32::from(a) / 255.0);
    }
    out
}

fn commands(path: &sk::Path) -> String {
    use sk::PathSegment::*;
    let mut out = String::new();
    for segment in path.segments() {
        // Writing into a String cannot fail.
        let _ = match segment {
            MoveTo(p) => write!(out, "M{:.2} {:.2}", p.x, p.y),
            LineTo(p) => write!(out, "L{:.2} {:.2}", p.x, p.y),
            QuadTo(a, p) => write!(out, "Q{:.2} {:.2} {:.2} {:.2}", a.x, a.y, p.x, p.y),
            CubicTo(a, b, p) => write!(
                out,
                "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                a.x, a.y, b.x, b.y, p.x, p.y
            ),
            Close => write!(out, "Z"),
        };
    }
    out
}

fn base64(data: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let all = three.iter().fold(0u32, |all, byte| all << 8 | u32::from(*byte));
        let all = all << (8 * (3 - three.len()));
        for i in 0..4 {
            if i <= three.len() {
                out.push(SIGNS[(all >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Windows' dialog for a new file. The ending says what kind it is. `None` if it was cancelled.
pub fn ask_where(owner: usize, name: &str) -> Option<PathBuf> {
    let mut path = vec![0u16; 32_768];
    // Signs that Windows does not allow in names, and a length it can take.
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c })
        .take(80)
        .collect();
    let clean = clean.trim().trim_end_matches('.');
    let clean = if clean.is_empty() { "Whiteboard" } else { clean };
    for (place, unit) in path.iter_mut().zip(clean.encode_utf16()) {
        *place = unit;
    }
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: w!("PNG picture (*.png)\0*.png\0SVG drawing (*.svg)\0*.svg\0"),
        nFilterIndex: 1,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrDefExt: w!("png"),
        lpstrTitle: PCWSTR::null(),
        Flags: OFN_EXPLORER
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: every pointer in `ask` stays valid until the call returns, and `w!` adds the
    // second zero that ends the filter.
    if !unsafe { GetSaveFileNameW(&mut ask) }.as_bool() {
        return None;
    }
    let end = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
    // The dialog puts ".png" on a name without an ending, whatever kind was picked.
    let svg = ask.nFilterIndex == 2;
    let right = path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("svg") || ending.eq_ignore_ascii_case("png")
    });
    match (right, svg) {
        (true, true) if path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("png")) => {
            Some(path.with_extension("svg"))
        }
        (true, _) => Some(path),
        (false, true) => Some(path.with_extension("svg")),
        (false, false) => Some(path.with_extension("png")),
    }
}
