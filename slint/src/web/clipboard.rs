//! Copying and pasting inside the app. The text goes to the browser's clipboard as well.

use std::cell::RefCell;
use std::path::PathBuf;

#[allow(dead_code)] // The others come with pasting from outside.
pub enum Clip {
    Blocks(String),
    Files(Vec<PathBuf>),
    Html(String, String),
    Text(String),
    Picture(Vec<u8>),
}

thread_local! {
    /// The text, and the blocks or nothing.
    static LAST: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

pub fn read(plain: bool) -> Option<Clip> {
    let (text, blocks) = LAST.with_borrow(Clone::clone)?;
    Some(if plain || blocks.is_empty() { Clip::Text(text) } else { Clip::Blocks(blocks) })
}

pub fn write(text: &str, _: &str, blocks: &str) -> bool {
    LAST.set(Some((text.into(), blocks.into())));
    if let Some(window) = web_sys::window().filter(|window| window.is_secure_context()) {
        // The answer comes later, and ours has the text already.
        let _ = window.navigator().clipboard().write_text(text);
    }
    true
}
