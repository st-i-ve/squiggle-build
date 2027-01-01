//! The browser version does not sync yet.

use crate::ui::App;

pub fn connect(_: &App) {}

pub fn opened() {}

pub fn saved() {}

pub fn run(_: &str, _: u32) {
    crate::say("The browser version does not sync yet");
}
