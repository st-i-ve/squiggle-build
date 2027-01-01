//! In a browser the newest version is there each time the page is opened.

use crate::ui::{App, SettingRow};
use crate::workspace::settings;

pub const BUTTON: &str = "update";

pub fn start(_: &App, _: bool, _: bool) {}

pub fn opened() {}

pub fn rows() -> [SettingRow; 1] {
    let title = format!("Squiggle {}", env!("CARGO_PKG_VERSION"));
    [settings::button(BUTTON, &title, "Load the page again for the newest version", "Load again")]
}

pub fn pressed() {
    if let Some(window) = web_sys::window().filter(|_| crate::save_and_wait()) {
        let _ = window.location().reload();
    }
}
