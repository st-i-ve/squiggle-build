//! Pictures and other files from this PC: choosing, copying, reading and opening them.
//!
//! Everything here can take a while, so main.rs calls it from threads of its own.

use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use image::{DynamicImage, ImageDecoder, ImageReader};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{PCWSTR, PWSTR, w};

/// Pictures are kept no larger than this in memory: the column at twice its size.
const MOST_WIDE: u32 = 1640;
const MOST_HIGH: u32 = 4096;

/// Files that open in their own program. Anything else is only shown in its folder, because a
/// page file can come from somewhere else and must not be able to start a program.
const OPENS: [&str; 33] = [
    "pdf", "txt", "md", "csv", "rtf", "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff",
    "heic", "mp3", "wav", "flac", "ogg", "m4a", "mp4", "mov", "avi", "mkv", "webm", "docx",
    "xlsx", "pptx", "odt", "ods", "odp", "epub", "zip", "7z",
];

/// A picture as Slint wants it: four bytes for each pixel.
pub struct Pixels {
    pub bytes: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

/// A file that was copied into the notes' own folder.
pub struct Kept {
    /// Its name in there.
    pub file: String,
    /// The name it came with.
    pub name: String,
    pub size: u64,
}

/// The window that a dialog belongs to, as a number, because a handle cannot change threads.
pub fn front_window() -> usize {
    // SAFETY: no arguments. The answer can be null, which the dialog accepts.
    unsafe { GetForegroundWindow() }.0 as usize
}

/// Windows' own dialog. `None` if it was cancelled.
pub fn choose(owner: usize, picture: bool) -> Option<PathBuf> {
    let filter = if picture {
        w!("Pictures\0*.png;*.jpg;*.jpeg;*.gif;*.webp;*.bmp\0")
    } else {
        w!("All files\0*.*\0")
    };
    let mut path = vec![0u16; 32_768];
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: filter,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    start_com();
    // SAFETY: every pointer in `ask` stays valid until the call returns, and `w!` adds the
    // second zero that ends the filter.
    if !unsafe { GetOpenFileNameW(&mut ask) }.as_bool() {
        return None;
    }
    let end = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    Some(std::ffi::OsString::from_wide(&path[..end]).into())
}

/// The shell can load extensions that need this. It ends with the thread.
fn start_com() {
    // SAFETY: called on a thread of our own that does nothing else.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

/// Copies a file into `folder`.
pub fn keep(from: &Path, folder: &Path) -> io::Result<Kept> {
    let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
    keep_from(&name, &mut fs::File::open(from)?, folder)
}

/// Keeps whatever `source` gives under a name made from its content, so that equal files are
/// kept once and two devices never use one name for different files.
pub fn keep_from(name: &str, source: &mut dyn Read, folder: &Path) -> io::Result<Kept> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    fs::create_dir_all(folder)?;
    let number = COUNT.fetch_add(1, Ordering::Relaxed);
    let half = folder.join(format!("new{}-{number}.tmp", std::process::id()));
    let copied = copy_and_hash(source, &half).and_then(|(hash, size)| {
        let ending: String = Path::new(name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(8)
            .collect::<String>()
            .to_lowercase();
        let file = format!("{hash}.{}", if ending.is_empty() { "file" } else { &ending });
        let target = folder.join(&file);
        if !target.is_file() {
            fs::rename(&half, &target)?;
        }
        Ok(Kept { file, name: name.to_string(), size })
    });
    let _ = fs::remove_file(&half); // Our own copy. It is gone if it was renamed.
    copied
}

fn copy_and_hash(source: &mut dyn Read, to: &Path) -> io::Result<(String, u64)> {
    let mut out = fs::File::create(to)?;
    let mut hasher = Sha256::new();
    let mut part = vec![0; 1 << 16];
    let mut size = 0;
    loop {
        let count = source.read(&mut part)?;
        if count == 0 {
            break;
        }
        hasher.update(&part[..count]);
        out.write_all(&part[..count])?;
        size += count as u64;
    }
    out.sync_all()?;
    let hash = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    Ok((hash, size))
}

/// The path of a kept file. `None` for anything that is not a plain name in our folder.
pub fn kept_path(folder: &Path, file: &str) -> Option<PathBuf> {
    let plain = !file.is_empty()
        && !file.starts_with('.')
        && file.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    plain.then(|| folder.join(file))
}

/// Reads a picture, turned the right way up. Also returns the size it had in its file.
pub fn read_picture(path: &Path) -> Option<(Pixels, (u32, u32))> {
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let turn = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(turn) = turn {
        picture.apply_orientation(turn);
    }
    let size = (picture.width(), picture.height());
    if size.0 > MOST_WIDE || size.1 > MOST_HIGH {
        picture = picture.thumbnail(MOST_WIDE, MOST_HIGH);
    }
    let (w, h) = (picture.width(), picture.height());
    Some((Pixels { bytes: picture.into_rgba8().into_raw(), w, h }, size))
}

/// The middle of a picture, as a square PNG file of `side` pixels.
pub fn square(path: &Path, side: u32) -> Option<Vec<u8>> {
    let (pixels, _) = read_picture(path)?;
    let whole = DynamicImage::ImageRgba8(image::RgbaImage::from_raw(pixels.w, pixels.h, pixels.bytes)?);
    let least = pixels.w.min(pixels.h);
    let middle = whole.crop_imm((pixels.w - least) / 2, (pixels.h - least) / 2, least, least);
    let mut out = io::Cursor::new(Vec::new());
    middle
        .resize_exact(side, side, image::imageops::FilterType::Lanczos3)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

/// A picture as a PNG file whose longer side has at most `side` pixels.
pub fn small(bytes: &[u8], side: u32) -> Option<Vec<u8>> {
    let mut picture = image::load_from_memory(bytes).ok()?;
    if picture.width().max(picture.height()) > side {
        picture = picture.resize(side, side, image::imageops::FilterType::Lanczos3);
    }
    let mut out = io::Cursor::new(Vec::new());
    picture.into_rgba8().write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Whether the ending says that it is a picture that can be shown.
pub fn is_picture(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&ending.as_str())
}

/// A picture from the clipboard as a PNG file, which is much smaller than what Windows hands over.
pub fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = io::Cursor::new(Vec::new());
    image::load_from_memory(bytes).ok()?.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Opens a web or mail address in the user's own program for it.
pub fn open_address(url: &str) {
    if let Some(url) = notes_model::address(url) {
        shell_open(url.encode_utf16().chain([0]).collect());
    }
}

/// Opens a kept file, or shows it in its folder if it could be a program.
pub fn open_file(path: &Path) {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if OPENS.contains(&ending.as_str()) {
        shell_open(path.as_os_str().encode_wide().chain([0]).collect());
    } else {
        let mut place = std::ffi::OsString::from("/select,\"");
        place.push(path);
        place.push("\"");
        let _ = Command::new("explorer.exe").raw_arg(place).spawn();
    }
}

fn shell_open(what: Vec<u16>) {
    start_com();
    // SAFETY: `what` ends in a zero and outlives the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(what.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
