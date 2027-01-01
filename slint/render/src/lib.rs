//! Turns source text and files into pictures: LaTeX, Mermaid diagrams and PDF pages.
//!
//! What comes in can be broken or hostile. Everything runs on threads of its own with a large
//! stack, sizes are limited before and after, a panic becomes an error, and work that takes too
//! long is given up. One limit is missing: memory. A thread cannot be stopped or capped from
//! outside, so a file made to use up memory while it is drawn can still do so.

pub mod mermaid;
#[cfg_attr(target_family = "wasm", path = "pdf_web.rs")]
pub mod pdf;
pub mod tex;
#[cfg_attr(target_family = "wasm", path = "work_web.rs")]
mod work;

pub use work::Studio;

/// The longest side of a picture in pixels, and the most pixels it may have.
pub const MOST_SIDE: u32 = 8192;
pub const MOST_PIXELS: u32 = 16_000_000;

/// Four bytes for each pixel, colours already multiplied by their alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub rgba: Vec<u8>,
    /// Pixels.
    pub w: u32,
    pub h: u32,
    /// The size to draw it at, in logical pixels.
    pub wide: f32,
    pub high: f32,
    /// Only for equations: from the top to the line the letters stand on.
    pub baseline: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    /// An equation on lines of its own.
    Equation,
    /// An equation in a line of text.
    Inline,
    Mermaid,
}

/// Everything a picture depends on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Order {
    pub what: What,
    pub source: String,
    /// The size of the letters in hundredths of a logical pixel.
    pub size: u32,
    /// Pixels for one logical pixel, in hundredths: 125 on a screen at 125 %.
    pub scale: u32,
    /// Light letters for a dark page.
    pub dark: bool,
}

/// Draws one picture on this thread. Errors are plain sentences.
pub fn draw(order: &Order) -> Result<Picture, String> {
    match order.what {
        What::Equation | What::Inline => tex::draw(order),
        What::Mermaid => mermaid::draw(order),
    }
}

/// Pixels for a logical size, or an error if that is too much.
fn pixels(wide: f32, high: f32, scale: f32) -> Result<(u32, u32), String> {
    let side = |v: f32| (v * scale).ceil();
    let (w, h) = (side(wide), side(high));
    let most = MOST_SIDE as f32;
    if !(w >= 1.0 && h >= 1.0) {
        return Err("There is nothing to show yet".into());
    }
    if w > most || h > most || w * h > MOST_PIXELS as f32 {
        return Err("This would be too large to show".into());
    }
    Ok((w as u32, h as u32))
}
