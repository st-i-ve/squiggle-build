//! Covers of pages: a colour or a gradient that `CoverArt` in ui/cover.slint draws, or a picture.
//! Stored in the page's "cover" field as {"gallery": name} or {"file", "name"}, with "y", the
//! part of the picture that shows: 0 is its top, 100 its bottom. A photo from Unsplash has "by" and
//! "by-url", its photographer.

use serde_json::{Value, json};

use crate::page_icon::COLORS;

/// These follow the ten colours, in the order of `Covers.gradients`.
const GRADIENTS: [&str; 12] = [
    "dawn", "sunset", "ember", "peach", "meadow", "forest", "lagoon", "ocean", "dusk", "berry",
    "night", "stone",
];

/// The number that `CoverArt` draws. 0: none. A name of a later version is gray.
pub fn art(name: &str) -> i32 {
    let mut names = COLORS.iter().chain(&GRADIENTS);
    if name.is_empty() { 0 } else { names.position(|known| *known == name).map_or(1, |i| i as i32 + 1) }
}

pub fn name(art: i32) -> Option<&'static str> {
    COLORS.iter().chain(&GRADIENTS).nth(usize::try_from(art).ok()?.checked_sub(1)?).copied()
}

pub struct Cover<'a> {
    pub art: i32,
    pub file: &'a str,
    /// Who took the photo, if it is from Unsplash.
    pub by: &'a str,
    pub place: i32,
}

/// Takes the "cover" field apart. `None` if there is no cover.
pub fn read(field: &Value) -> Option<Cover<'_>> {
    let text = |key: &str| field.get(key).and_then(Value::as_str).unwrap_or("");
    let file = text("file");
    let art = if file.is_empty() { art(text("gallery")) } else { 0 };
    let place = field.get("y").and_then(Value::as_f64).unwrap_or(50.0).clamp(0.0, 100.0) as i32;
    (art > 0 || !file.is_empty()).then_some(Cover { art, file, by: text("by"), place })
}

pub fn moved(field: &Value, place: i32) -> Value {
    let mut field = field.clone();
    if let Some(map) = field.as_object_mut() {
        map.insert("y".into(), json!(place.clamp(0, 100)));
    }
    field
}
