//! Choosing and saving files: not in the browser yet. Addresses open in a new tab.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub fn folder(_: usize) -> Option<PathBuf> {
    None
}

pub fn open(_: usize, _: &str, _: &str) -> Option<PathBuf> {
    None
}

pub fn save(_: usize, _: &str, _: &str, _: &str) -> Option<PathBuf> {
    None
}

pub fn save_drawing(_: usize, _: &str) -> Option<PathBuf> {
    None
}

pub fn front_window() -> usize {
    0
}

pub fn choose(_: usize, _: bool) -> Option<PathBuf> {
    None
}

/// media.rs has checked that it is a web or mail address. A file has no program here.
pub fn open_with_its_program(what: &OsStr) {
    let what = what.to_string_lossy();
    let known = ["https://", "http://", "mailto:"].iter().any(|start| what.starts_with(start));
    if let Some(window) = web_sys::window().filter(|_| known) {
        // The other page learns nothing about this one.
        let _ = window.open_with_url_and_target_and_features(&what, "_blank", "noopener,noreferrer");
    }
}

pub fn show_in_folder(_: &Path) {}
