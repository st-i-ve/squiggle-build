//! The clipboard, read only when the user pastes. Slint only knows its text.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{PCWSTR, w};

const TEXT: u32 = 13; // CF_UNICODETEXT
const PICTURE: u32 = 8; // CF_DIB
const FILES: u32 = 15; // CF_HDROP
/// Blocks as JSON: see notes-model/src/clip.rs.
const BLOCKS: PCWSTR = w!("Notes speed test blocks");

pub enum Clip {
    Blocks(String),
    Files(Vec<PathBuf>),
    /// The HTML, and the same as plain text.
    Html(String, String),
    Text(String),
    /// A PNG or BMP file.
    Picture(Vec<u8>),
}

/// Closes the clipboard again, whatever happens in between.
struct Open;

impl Open {
    fn new() -> Option<Open> {
        // Another program can have it open for a moment.
        for _ in 0..10 {
            // SAFETY: closed by `drop`.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }

    fn bytes(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the memory belongs to the clipboard, which stays open for as long as `self`
        // lives, and GlobalSize says how much of it there is.
        unsafe {
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let start = GlobalLock(memory).cast::<u8>().cast_const();
            if start.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(start, GlobalSize(memory)).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        }
    }

    fn text(&self) -> Option<String> {
        let bytes = self.bytes(TEXT)?;
        let units: Vec<u16> =
            bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end])).filter(|text| !text.is_empty())
    }

    fn files(&self) -> Option<Vec<PathBuf>> {
        // SAFETY: the handle stays valid while the clipboard is open.
        unsafe {
            let drop = HDROP(GetClipboardData(FILES).ok()?.0);
            let count = DragQueryFileW(drop, u32::MAX, None);
            let files = (0..count).map(|i| {
                let mut path = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let length = DragQueryFileW(drop, i, Some(&mut path)) as usize;
                PathBuf::from(OsString::from_wide(&path[..length.min(path.len())]))
            });
            Some(files.collect())
        }
    }

    fn put(&self, format: u32, bytes: &[u8]) {
        // SAFETY: the memory is as large as `bytes`, and belongs to the clipboard afterwards.
        unsafe {
            let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return };
            let to = GlobalLock(memory).cast::<u8>();
            if to.is_null() {
                return;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
            let _ = GlobalUnlock(memory);
            let _ = SetClipboardData(format, Some(HANDLE(memory.0 as *mut c_void)));
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: it was opened by `new`.
        let _ = unsafe { CloseClipboard() };
    }
}

fn register(name: PCWSTR) -> u32 {
    // SAFETY: `name` is a constant that ends in a zero.
    unsafe { RegisterClipboardFormatW(name) }
}

/// Up to the zero at the end. Clipboard memory can be longer than what is in it.
fn string(bytes: Vec<u8>) -> String {
    let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// `plain`: text only.
pub fn read(plain: bool) -> Option<Clip> {
    let open = Open::new()?;
    let text = open.text();
    if plain {
        return text.map(Clip::Text);
    }
    if let Some(blocks) = open.bytes(register(BLOCKS)) {
        return Some(Clip::Blocks(string(blocks)));
    }
    if let Some(files) = open.files().filter(|files| !files.is_empty()) {
        return Some(Clip::Files(files));
    }
    if let Some(text) = text {
        let html = open.bytes(register(w!("HTML Format"))).map(string);
        return Some(match html.as_deref().and_then(fragment) {
            Some(html) => Clip::Html(html.to_string(), text),
            None => Clip::Text(text),
        });
    }
    let png = open.bytes(register(w!("PNG")));
    png.or_else(|| open.bytes(PICTURE).and_then(bmp)).map(Clip::Picture)
}

/// Text and HTML (if there is any) for every program, and the blocks for this one.
pub fn write(text: &str, html: &str, blocks: &str) -> bool {
    let Some(open) = Open::new() else { return false };
    // SAFETY: the clipboard is open.
    if unsafe { EmptyClipboard() }.is_err() {
        return false;
    }
    let text = text.replace('\n', "\r\n");
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    open.put(TEXT, &units);
    if !html.is_empty() {
        let mut page = html_format(html).into_bytes();
        page.push(0);
        open.put(register(w!("HTML Format")), &page);
    }
    let mut blocks = blocks.as_bytes().to_vec();
    blocks.push(0);
    open.put(register(BLOCKS), &blocks);
    true
}

/// What Windows calls "HTML Format": the HTML, and before it where its parts are in bytes.
fn html_format(html: &str) -> String {
    let head = |numbers: [usize; 4]| {
        let [all, end, from, to] = numbers;
        format!(
            "Version:0.9\r\nStartHTML:{all:010}\r\nEndHTML:{end:010}\r\nStartFragment:{from:010}\r\nEndFragment:{to:010}\r\n"
        )
    };
    let (before, after) = ("<html><body><!--StartFragment-->", "<!--EndFragment--></body></html>");
    let all = head([0; 4]).len();
    let from = all + before.len();
    let to = from + html.len();
    format!("{}{before}{html}{after}", head([all, to + after.len(), from, to]))
}

/// The copied part of what Windows calls "HTML Format", which starts with a few numbers.
fn fragment(html: &str) -> Option<&str> {
    let start = html.find("<!--StartFragment").map(|at| at + html[at..].find('>').unwrap_or(0) + 1);
    let start = start.or_else(|| html.find('<'))?;
    let end = html.find("<!--EndFragment").unwrap_or(html.len());
    html.get(start..end).filter(|part| !part.trim().is_empty())
}

/// Puts the start of a BMP file before a picture as Windows keeps it.
fn bmp(picture: Vec<u8>) -> Option<Vec<u8>> {
    let number = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(picture.get(at..at + 4)?.try_into().ok()?))
    };
    let header = number(0)?;
    let bits = number(12)? >> 16;
    let kind = number(16)?;
    let colors = match number(32)? {
        0 if bits <= 8 => 1 << bits,
        colors => colors,
    };
    // Masks for the colours follow the oldest kind of header.
    let masks = if header == 40 && kind == 3 { 12 } else { 0 };
    let offset = 14 + header + masks + colors * 4;
    let mut file = b"BM".to_vec();
    file.extend((14 + picture.len() as u32).to_le_bytes());
    file.extend([0; 4]);
    file.extend(offset.to_le_bytes());
    file.extend(picture);
    Some(file)
}
