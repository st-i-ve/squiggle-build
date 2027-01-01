//! Sounds do not play in the browser yet.

use std::path::Path;

use crate::ui::App;

pub fn connect(_: &App) {}

pub fn press(_: i32, _: &Path) -> bool {
    false
}
