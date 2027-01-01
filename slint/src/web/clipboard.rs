//! The browser's clipboard: see web/io.js, which knows it while the user pastes.

use std::path::PathBuf;

use js_sys::Array;
use wasm_bindgen::JsCast;

use crate::io;
use crate::os::fs;

pub enum Clip {
    Blocks(String),
    Files(Vec<PathBuf>),
    Html(String, String),
    Text(String),
    Picture(Vec<u8>),
}

pub fn read(plain: bool) -> Option<Clip> {
    let clip = io::paste()?;
    let part = |at: u32| clip.get(at).as_string();
    let text = part(2).map(|text| text.replace("\r\n", "\n"));
    if plain {
        return text.map(Clip::Text);
    }
    if let Some(blocks) = part(0) {
        return Some(Clip::Blocks(blocks));
    }
    if let Some(text) = text {
        return Some(match part(1).as_deref().and_then(fragment) {
            Some(html) => Clip::Html(html.into(), text),
            None => Clip::Text(text),
        });
    }
    let files = io::bring(clip.get(3).dyn_ref::<Array>()?);
    // A picture without a name of its own, such as one of the screen.
    if let [one] = files.as_slice()
        && one.file_name().is_some_and(|name| name == "image.png")
    {
        return fs::read(one).ok().map(Clip::Picture);
    }
    (!files.is_empty()).then_some(Clip::Files(files))
}

pub fn write(text: &str, html: &str, blocks: &str) -> bool {
    // Inside the app it works even if the browser refuses.
    let _ = io::copy(text, html, blocks);
    true
}

/// What was copied, without the rest of its page.
fn fragment(html: &str) -> Option<&str> {
    let start = html.find("<!--StartFragment").map(|at| at + html[at..].find('>').unwrap_or(0) + 1);
    let start = start.or_else(|| html.find('<'))?;
    let end = html.find("<!--EndFragment").unwrap_or(html.len());
    html.get(start..end).filter(|part| !part.trim().is_empty())
}
