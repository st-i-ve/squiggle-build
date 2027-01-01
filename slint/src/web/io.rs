//! The browser's side of files, the clipboard, printing and sound: see slint/web/io.js.
//!
//! A chosen file comes as its bytes. It is put into `/in` of the files in memory, so that the rest
//! of the program finds it where it would find a file of Windows. What the program writes into
//! `/out` is downloaded. Neither is kept: see notes-model/src/os/disk.rs.

use std::path::{Path, PathBuf};

use js_sys::{Array, Promise, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::os::fs;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn choose(accept: &str, folder: bool, tell: JsValue);
    #[wasm_bindgen(js_namespace = squiggleIo)]
    fn on_drop(tell: JsValue);
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn download(name: &str, bytes: Uint8Array);
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn show(name: &str, bytes: Uint8Array);
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn print(bytes: Uint8Array);
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn paste() -> Option<Array>;
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn copy(text: &str, html: &str, blocks: &str) -> bool;
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn sound_open(name: &str, bytes: Uint8Array) -> Promise;
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn sound_stop();
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn sound_press();
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn sound_seek(part: f32);
    #[wasm_bindgen(js_namespace = squiggleIo)]
    pub fn sound_now() -> Vec<f64>;
    #[wasm_bindgen(js_namespace = squiggleIo)]
    fn get(url: &str, names: Array, values: Array) -> Promise;
    /// Deletes everything that the app keeps in this browser, and loads the page again.
    #[wasm_bindgen(js_namespace = squiggleDisk)]
    pub fn forget();
}

/// The name and the bytes of each file, into a fresh `/in`. Returns where they are.
pub fn bring(files: &Array) -> Vec<PathBuf> {
    let _ = fs::remove_dir_all("/in");
    let mut out = Vec::new();
    for (number, file) in files.iter().enumerate() {
        let file = Array::from(&file);
        let Some(name) = file.get(0).as_string() else { continue };
        // Two files can have the same name, and the files of a folder belong together.
        let root = if name.contains('/') { PathBuf::from("/in") } else { PathBuf::from(format!("/in/{number}")) };
        let parts = name.split('/').filter(|part| !["", ".", ".."].contains(part));
        let path = parts.fold(root, |path, part| path.join(part));
        let bytes = Uint8Array::new(&file.get(1)).to_vec();
        let done = path.parent().map(fs::create_dir_all).is_some() && fs::write(&path, bytes).is_ok();
        if done {
            out.push(path);
        }
    }
    out
}

/// The folder that all these files came in.
pub fn folder_of(files: &[PathBuf]) -> Option<PathBuf> {
    files.first()?.components().nth(2).map(|name| Path::new("/in").join(name))
}

pub fn listen() {
    let drop = Closure::<dyn FnMut(Array)>::new(|files: Array| {
        if let Some(path) = bring(&files).first() {
            crate::import::dropped(path);
        }
    });
    on_drop(drop.into_js_value());
    crate::os::disk::on_out(|name, bytes| download(name, Uint8Array::from(bytes)));
}

/// The status and the answer. `None`: there was none.
pub async fn fetch(url: &str, headers: &[(&str, &str)]) -> Option<(u16, Vec<u8>)> {
    let names = headers.iter().map(|(name, _)| JsValue::from(*name)).collect();
    let values = headers.iter().map(|(_, value)| JsValue::from(*value)).collect();
    let answer = Array::from(&JsFuture::from(get(url, names, values)).await.ok()?);
    Some((answer.get(0).as_f64()? as u16, Uint8Array::new(&answer.get(1)).to_vec()))
}
