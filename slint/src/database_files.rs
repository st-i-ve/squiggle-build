//! What a database wants from outside its block: pictures, CSV files, addresses and pages.

use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notes_model::database::compute;
use serde_json::Value;
use slint::{Image, Timer, TimerMode};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_EXPLORER, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PWSTR, w};

use crate::database::{self, Face, Wish};
use crate::media::{self, Pixels};
use crate::workspace::settings;
use crate::{act, files, focus_page, input, say, store, to_image, with_shell};

/// Twice the size of the preview in a card.
const PREVIEW: (u32, u32) = (640, 480);
const MOST_CSV: u64 = 50_000_000;

/// Tells the model how far the user's clock is from UTC.
pub fn start_clock() {
    // SAFETY: no arguments, cannot fail.
    let (local, utc) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let minutes = |t: &windows::Win32::Foundation::SYSTEMTIME| {
        i32::from(t.wHour) * 60 + i32::from(t.wMinute)
    };
    let mut ahead = minutes(&local) - minutes(&utc);
    let date = |t: &windows::Win32::Foundation::SYSTEMTIME| (t.wYear, t.wMonth, t.wDay);
    ahead += match date(&local).cmp(&date(&utc)) {
        std::cmp::Ordering::Less => -1440,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1440,
    };
    // No clock is off by a part of a quarter; a minute may just have passed between the two.
    notes_model::database::set_offset((f64::from(ahead) / 15.0).round() as i32 * 15);
}

// ---- reminders ----

/// Up to when reminders were given, in milliseconds since 1970.
const REMINDED: &str = "reminded-until";
const REMIND_EVERY: Duration = Duration::from_secs(20);

thread_local! {
    static REMINDERS: Timer = Timer::default();
}

/// Says when the time of a date with a reminder has come, also for those that came while the
/// program was closed, up to a day back.
pub fn start_reminders() {
    REMINDERS.with(|timer| timer.start(TimerMode::Repeated, REMIND_EVERY, remind));
}

fn remind() {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = since.map_or(0, |time| time.as_millis() as i64);
    let until = settings::get(|s| s.text(&crate::spaces::own_key(REMINDED), "")).parse::<i64>().unwrap_or(now);
    let from = until.max(now - 86_400_000);
    let mut due = compute::reminders();
    due.retain(|one| one.at > from && one.at <= now);
    due.sort_by_key(|one| one.at);
    if let Some(last) = due.last() {
        let more = match due.len() {
            1 => String::new(),
            count => format!(" and {} more", count - 1),
        };
        say(&format!("Reminder: {}, {}{more}", last.title, last.text));
    }
    // The settings are a file: not written every time.
    if !due.is_empty() || now - until > 600_000 || until == now {
        settings::set(&crate::spaces::own_key(REMINDED), now.to_string());
    }
}

/// Does what was asked for since the last call. Nothing may hold on to the shell here.
pub fn run() {
    for wish in database::take_wishes() {
        match wish {
            Wish::LoadPicture(file) => load(file),
            Wish::ReadPage(page) => read_page(page),
            Wish::AddPicture { uid, row, property } => add_picture(uid, row, property),
            Wish::AddFile { uid, row, property } => add_file(uid, row, property),
            Wish::WriteSource { uid, new, before, step } => {
                let done = act(|s| s.write_database(&uid, &new, &before, step)).unwrap_or(false);
                if !done {
                    say("The page with the original database could not be changed");
                }
            }
            Wish::OpenDatabase(page) => open_page(&Value::String(page)),
            Wish::OpenPicture(file) => {
                let path = files().and_then(|folder| media::kept_path(&folder, &file));
                match path.filter(|path| path.is_file()) {
                    Some(path) => drop(std::thread::spawn(move || media::open_file(&path))),
                    None => say("The copy of this file is gone"),
                }
            }
            Wish::OpenAddress(url) => match notes_model::address(&url) {
                Some(url) => drop(std::thread::spawn(move || media::open_address(&url))),
                None => say("This is not a web address"),
            },
            Wish::OpenPage(page) => open_page(&page),
            Wish::MakePage { block, row, title } => {
                act(|s| s.page_for_row(block, row, &title));
                focus_page();
            }
            Wish::TrashPage(uid) => {
                act(|s| s.library().by_uid(&uid).map(|id| s.trash_page(id as i32)));
            }
            Wish::NamePage { uid, title } => {
                act(|s| s.library().by_uid(&uid).map(|id| s.set_title(id as i32, &title)));
            }
            Wish::SaveCsv { name, text } => save_csv(name, text),
            Wish::ReadCsv { block } => read_csv(block),
        }
    }
}

fn open_page(page: &Value) {
    let Some(uid) = page.as_str() else { return };
    let found = act(|s| {
        let id = s.library().by_uid(uid)?;
        // Its row was deleted, and is back because that was undone.
        let trashed = s.library().in_trash(id);
        if trashed {
            s.restore_page(id as i32);
        }
        s.open_page(id as i32);
        Some(trashed)
    });
    match found.flatten() {
        Some(true) => say("Taken out of the Trash"),
        Some(false) => {}
        None => return say("This page is gone"),
    }
    focus_page();
}

/// Finds out what a card can show of a page. The editor knows the pages it has loaded better than
/// the disk does.
fn read_page(page: String) {
    let (folder, open, icon) = with_shell(|s| {
        let icon = s.library().by_uid(&page).map_or(0, |id| s.icon(id));
        (s.folder(), s.page_json(&page), icon)
    })
    .unwrap_or_default();
    std::thread::spawn(move || {
        let json = open.or_else(|| store::read_page(&folder?, &page).ok()?);
        let read = json.and_then(|json| serde_json::from_str::<Value>(&json).ok());
        let mut face = read.map(|value| face_of(&value)).unwrap_or_default();
        face.icon = icon;
        let _ = slint::invoke_from_event_loop(move || database::face_ready(page, face));
    });
}

fn face_of(page: &Value) -> Face {
    let mut face = Face { place: 50, ..Face::default() };
    let cover = &page["cover"];
    if let Some(file) = cover["file"].as_str() {
        face.file = file.to_string();
        face.place = crate::cover::read(cover).map_or(50, |cover| cover.place);
        return face;
    }
    if let Some(name) = cover["gallery"].as_str() {
        face.color = crate::cover::art(name);
        return face;
    }
    let blocks = page["blocks"].as_array();
    for block in blocks.into_iter().flatten() {
        if face.file.is_empty() && block["type"] == "image" {
            face.file = block["data"]["file"].as_str().unwrap_or_default().to_string();
        }
        if face.text.len() < 300 {
            let spans = block["text"].as_array();
            let line: String =
                spans.into_iter().flatten().filter_map(|span| span["t"].as_str()).collect();
            if !line.trim().is_empty() {
                face.text.push_str(line.trim());
                face.text.push('\n');
            }
        }
    }
    face
}

fn small(pixels: Pixels) -> Pixels {
    if pixels.w <= PREVIEW.0 && pixels.h <= PREVIEW.1 {
        return pixels;
    }
    let (w, h) = (pixels.w, pixels.h);
    let Some(picture) = image::RgbaImage::from_raw(w, h, pixels.bytes) else {
        return Pixels { bytes: Vec::new(), w: 0, h: 0 };
    };
    let picture = image::DynamicImage::from(picture).thumbnail(PREVIEW.0, PREVIEW.1);
    let (w, h) = (picture.width(), picture.height());
    Pixels { bytes: picture.into_rgba8().into_raw(), w, h }
}

fn image_of(pixels: &Pixels) -> Option<Image> {
    (pixels.w > 0 && pixels.h > 0).then(|| to_image(pixels))
}

fn load(file: String) {
    let path = files().and_then(|folder| media::kept_path(&folder, &file));
    std::thread::spawn(move || {
        let read = path.and_then(|path| media::read_picture(&path));
        let read = read.map(|(pixels, _)| small(pixels));
        let _ = slint::invoke_from_event_loop(move || {
            database::picture_ready(file, read.as_ref().and_then(image_of));
        });
    });
}

fn add_picture(uid: String, row: i32, property: i32) {
    let Some(folder) = files() else {
        return say("This session saves nothing, so it cannot keep files");
    };
    let owner = media::front_window();
    std::thread::spawn(move || {
        let Some(from) = media::choose(owner, true) else { return };
        // Read before it is copied, so that nothing is kept that is not a picture.
        let Some((pixels, _)) = media::read_picture(&from) else {
            let _ = slint::invoke_from_event_loop(|| say("This file is not a picture I can read"));
            return;
        };
        let pixels = small(pixels);
        let kept = media::keep(&from, &folder);
        let _ = slint::invoke_from_event_loop(move || match kept {
            Ok(kept) => {
                database::picture_ready(kept.file.clone(), image_of(&pixels));
                let text = format!("{}\t{}", kept.file, kept.name);
                act(|s| s.act_on_database(&uid, "picture-add", row, property, &text));
            }
            Err(error) => say(&format!("The file could not be copied: {error}")),
        });
    });
}

fn add_file(uid: String, row: i32, property: i32) {
    let Some(folder) = files() else {
        return say("This session saves nothing, so it cannot keep files");
    };
    let owner = media::front_window();
    std::thread::spawn(move || {
        let Some(from) = media::choose(owner, false) else { return };
        let kept = media::keep(&from, &folder);
        let _ = slint::invoke_from_event_loop(move || match kept {
            Ok(kept) => {
                let text = format!("{}\t{}", kept.file, kept.name);
                act(|s| s.act_on_database(&uid, "picture-add", row, property, &text));
            }
            Err(error) => say(&format!("The file could not be copied: {error}")),
        });
    });
}

// ---- CSV ----

fn save_csv(name: String, text: String) {
    let owner = media::front_window();
    std::thread::spawn(move || {
        let Some(path) = ask_where(owner, &name) else { return };
        // The mark at the start tells Excel that this is UTF-8.
        let result = fs::write(&path, format!("\u{feff}{text}"));
        let _ = slint::invoke_from_event_loop(move || match result {
            Ok(()) => say("Saved the CSV file"),
            Err(error) => say(&format!("The file could not be saved: {error}")),
        });
    });
}

fn read_csv(block: i32) {
    let owner = media::front_window();
    std::thread::spawn(move || {
        let Some(path) = media::choose(owner, false) else { return };
        let small = fs::metadata(&path).is_ok_and(|about| about.len() <= MOST_CSV);
        let bytes = if small { fs::read(&path).ok() } else { None };
        // Old spreadsheets write one byte for each letter.
        let text = bytes.map(|bytes| match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => error.into_bytes().iter().map(|byte| char::from(*byte)).collect(),
        });
        let _ = slint::invoke_from_event_loop(move || match text {
            Some(text) if !text.contains('\0') => {
                input(|e| e.block_action(block, "csv-add", 0, 0, &text));
            }
            _ => say("This is not a CSV file I can read"),
        });
    });
}

/// Windows' own dialog. `None` if it was cancelled.
fn ask_where(owner: usize, name: &str) -> Option<PathBuf> {
    let mut path = vec![0u16; 32_768];
    let plain: String =
        name.chars().filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c)).take(100).collect();
    let start: Vec<u16> = format!("{}.csv", plain.trim()).encode_utf16().collect();
    path[..start.len()].copy_from_slice(&start);
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: w!("CSV\0*.csv\0"),
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrDefExt: w!("csv"),
        Flags: OFN_EXPLORER
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: every pointer in `ask` stays valid until the call returns, and `w!` adds the
    // second zero that ends the filter.
    if !unsafe { GetSaveFileNameW(&mut ask) }.as_bool() {
        return None;
    }
    let end = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    Some(OsString::from_wide(&path[..end]).into())
}
