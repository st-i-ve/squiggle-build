//! Choosing and saving files in a browser: see web/io.rs.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use js_sys::{Array, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::io;
use crate::os::fs;

/// The browser saves it where it saves everything, and says so itself.
pub fn save(_: usize, name: &str, _: &str, ending: &str) -> Option<PathBuf> {
    let clean: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let clean = clean.trim().trim_end_matches('.').chars().take(120).collect::<String>();
    fs::create_dir_all("/out").ok()?;
    Some(Path::new("/out").join(format!("{}.{ending}", if clean.is_empty() { "Untitled" } else { &clean })))
}

pub fn save_drawing(owner: usize, name: &str) -> Option<PathBuf> {
    save(owner, name, "", "png")
}

pub fn front_window() -> usize {
    0
}

fn ask(accept: &str, folder: bool, work: impl FnOnce(PathBuf) + 'static) {
    let tell = Closure::once_into_js(move |files: Array| {
        let files = io::bring(&files);
        let path = if folder { io::folder_of(&files) } else { files.into_iter().next() };
        if let Some(path) = path {
            work(path);
        }
    });
    io::choose(accept, folder, tell);
}

pub fn chosen(picture: bool, work: impl FnOnce(PathBuf) + Send + 'static) {
    ask(if picture { ".png,.jpg,.jpeg,.gif,.webp,.bmp" } else { "" }, false, work);
}

pub fn folder_chosen(work: impl FnOnce(PathBuf) + Send + 'static) {
    ask("", true, work);
}

/// `endings` such as "*.zip;*.md".
pub fn file_chosen(_: &str, endings: &'static str, work: impl FnOnce(PathBuf) + Send + 'static) {
    ask(&endings.replace('*', "").replace(';', ","), false, work);
}

/// media.rs has checked that it is a web or mail address, or a file that is no program.
pub fn open_with_its_program(what: &OsStr) {
    let text = what.to_string_lossy();
    if !["https://", "http://", "mailto:"].iter().any(|start| text.starts_with(start)) {
        return hand_out(Path::new(what), io::show);
    }
    if let Some(window) = web_sys::window() {
        // The other page learns nothing about this one.
        let _ = window.open_with_url_and_target_and_features(&text, "_blank", "noopener,noreferrer");
    }
}

pub fn show_in_folder(path: &Path) {
    hand_out(path, io::download);
}

fn hand_out(path: &Path, how: fn(&str, Uint8Array)) {
    if let Ok(bytes) = fs::read(path) {
        how(&path.file_name().unwrap_or_default().to_string_lossy(), Uint8Array::from(bytes.as_slice()));
    }
}
