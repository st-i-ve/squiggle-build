//! Backup to one .zip file, and choosing what comes back from one. What a backup holds and under
//! which names pages return is in notes-model/src/backup.rs. All work is on a thread of its own.
//!
//! Nothing that is here is ever written over: pages come back beside the ones that are here.
//! `account.json` stays out of the backup, so the file can be read without the app's password.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use notes_model::Doc;
use notes_model::backup::{Backup, State, Writer, compare, files_of, rename};
use notes_model::collections::{Collection, from_json};
use notes_model::library::{Library, NewPage, new_uid};
use notes_model::import::zip::Archive;
use slint::{ComponentHandle, Model, VecModel};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_EXPLORER, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PWSTR, w};

use super::list;
use crate::shell::name;
use crate::ui::{App, BackupStep, BackupUi, Host, RestoreRow};
use crate::{act, media, page_icon, pagetools, store, with_app, with_shell};

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

/// A backup that was opened, and how each of its pages compares with what is here.
struct Opened {
    backup: Backup,
    pages: Vec<(String, State)>,
}

thread_local! {
    static OPENED: RefCell<Option<Opened>> = const { RefCell::new(None) };
}

type Outcome<T> = Result<T, String>;

const STOPPED: &str = "Stopped";

fn words(error: io::Error) -> String {
    error.to_string()
}

// ---- the dialog ----

fn on_ui(f: impl FnOnce(&BackupUi) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        with_app(|app| f(&app.global::<BackupUi>()));
    });
}

fn working(title: &'static str) {
    with_app(|app| {
        let ui = app.global::<BackupUi>();
        ui.set_title(title.into());
        ui.set_text("".into());
        ui.set_progress(0.0);
        ui.set_step(BackupStep::Working);
    });
    super::open_overlay("backup");
}

fn tell(title: &str, text: &str) {
    let (title, text) = (title.to_string(), text.to_string());
    on_ui(move |ui| {
        ui.set_title(title.into());
        ui.set_text(text.into());
        ui.set_step(BackupStep::Done);
        super::open_overlay("backup");
    });
}

fn close() {
    OPENED.set(None);
    with_app(|app| {
        app.global::<BackupUi>().set_rows(Default::default());
        app.global::<Host>().invoke_close_overlay();
    });
}

/// Says how far it is, a hundred times at most. An error if the user stopped it.
struct Meter(u32);

impl Meter {
    fn step(&mut self, part: f64) -> Outcome<()> {
        let now = (part * 100.0) as u32;
        if now != self.0 {
            self.0 = now;
            on_ui(move |ui| ui.set_progress(now as f32 / 100.0));
        }
        if STOP.load(Ordering::SeqCst) { Err(STOPPED.into()) } else { Ok(()) }
    }
}

/// One job at a time. `job` may end with an error, which the dialog then shows.
fn work(failed: &'static str, job: impl FnOnce() -> Outcome<()> + Send + 'static) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    let started = std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        RUNNING.store(false, Ordering::SeqCst);
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) if error == STOPPED => {}
            Ok(Err(error)) => tell(failed, &error),
            Err(_) => tell(failed, "Something unexpected is in this file. Your notes are as they were."),
        }
    });
    if started.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        tell(failed, "Windows did not let it start.");
    }
}

pub fn connect(app: &App) {
    let ui = app.global::<BackupUi>();
    ui.on_cancel(|| {
        STOP.store(true, Ordering::SeqCst);
        close();
    });
    ui.on_toggle(|index| {
        with_app(|app| {
            let ui = app.global::<BackupUi>();
            let rows = ui.get_rows();
            if let Some(mut row) = rows.row_data(index.max(0) as usize) {
                row.on = !row.on;
                ui.set_chosen(ui.get_chosen() + if row.on { 1 } else { -1 });
                rows.set_row_data(index as usize, row);
            }
        });
    });
    ui.on_choose(|what| choose(&what));
    ui.on_restore(restore);
}

pub fn run(name: &str) -> bool {
    match name {
        "backup" => backup(),
        "restore" => open(),
        _ => return false,
    }
    true
}

// ---- making one ----

/// Windows' dialog for where to put it. `None` if it was cancelled.
fn ask_target(owner: usize, start: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut path: Vec<u16> = start.encode_utf16().collect();
    path.resize(32_768, 0);
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: w!("Zip files\0*.zip\0"),
        lpstrDefExt: w!("zip"),
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: on a thread of our own that does nothing else. The shell can load extensions that
    // need this. It ends with the thread.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // SAFETY: every pointer in `ask` stays valid until the call returns, and `w!` adds the
    // second zero that ends the filter.
    if !unsafe { GetSaveFileNameW(&mut ask) }.as_bool() {
        return None;
    }
    let end = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    Some(std::ffi::OsString::from_wide(&path[..end]).into())
}

fn backup() {
    let Some(dir) = super::folder() else {
        return super::say("This session saves nothing, so there is nothing to back up");
    };
    if RUNNING.load(Ordering::SeqCst) {
        return;
    }
    // What was typed a moment ago belongs in it too.
    if !crate::save_and_wait() {
        return super::say("Not backed up: your notes could not be saved first");
    }
    let start = format!("Squiggle backup{} {}.zip", crate::spaces::file_part(), list::clock().today);
    let owner = media::front_window();
    work("The backup was not made", move || {
        let Some(target) = ask_target(owner, &start) else { return Ok(()) };
        if target.starts_with(&dir) || crate::spaces::home().is_ok_and(|home| target.starts_with(home)) {
            return Err("Choose a place outside the folder of your notes.".into());
        }
        let _ = slint::invoke_from_event_loop(|| working("Making a backup"));
        // Beside its place until it is whole, so that an older backup stays if this one fails.
        let half = target.with_extension(format!("{}.part", std::process::id()));
        let result = write_all(&dir, &half);
        let result = result.and_then(|done| {
            fs::rename(&half, &target).map_err(words)?;
            Ok(done)
        });
        match result {
            Ok((pages, files, left)) => {
                let mut text = format!(
                    "{pages} pages and {files} pictures and files are in {}. It was read back once \
                     to make sure that it is whole. It has no password.",
                    target.display()
                );
                if !left.is_empty() {
                    text.push_str(&format!("\n\nThese are missing in it: {}", left.join(", ")));
                }
                tell("The backup is ready", &text);
                Ok(())
            }
            Err(error) => {
                let _ = fs::remove_file(&half); // Our own half file.
                Err(error)
            }
        }
    });
}

/// The number of pages and files, and what could not be read.
fn write_all(dir: &Path, half: &Path) -> Outcome<(usize, usize, Vec<String>)> {
    let list = fs::read_to_string(dir.join("library.json")).map_err(words)?;
    let library = Library::from_json(&list)?;
    let mut meter = Meter(u32::MAX);
    let file = File::create(half).map_err(words)?;
    let mut zip = Writer::new(io::BufWriter::new(file));
    zip.add("library.json", &mut list.as_bytes(), true).map_err(words)?;
    for name in ["collections.json", "settings.json", "stickies.json"] {
        if let Ok(text) = fs::read(dir.join(name)) {
            zip.add(name, &mut &text[..], true).map_err(words)?;
        }
    }
    let mut left = Vec::new();
    let mut pages = 0;
    let all = library.pages().len().max(1);
    for (i, page) in library.pages().iter().enumerate() {
        meter.step(0.2 * i as f64 / all as f64)?;
        match store::read_page(dir, &page.uid) {
            Ok(Some(json)) => {
                let path = format!("pages/{}.json", page.uid);
                zip.add(&path, &mut json.as_bytes(), true).map_err(words)?;
                pages += 1;
            }
            // A page without a file is an empty one.
            Ok(None) => {}
            Err(error) => left.push(format!("\"{}\" ({error})", name(&page.title))),
        }
    }
    let mut files = Vec::new();
    match fs::read_dir(dir.join("files")) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(words)?;
                let file = entry.file_name().to_string_lossy().into_owned();
                let info = entry.metadata().map_err(words)?;
                if info.is_file() && !file.ends_with(".tmp") && media::kept_path(dir, &file).is_some()
                {
                    files.push((file, info.len()));
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(words(error)),
    }
    let total = files.iter().map(|(_, size)| *size).sum::<u64>().max(1) as f64;
    let (mut done, mut kept) = (0u64, 0);
    for (file, size) in &files {
        let mut source = match File::open(dir.join("files").join(file)) {
            Ok(source) => source,
            Err(error) => {
                left.push(format!("{file} ({error})"));
                continue;
            }
        };
        if *size >= u64::from(u32::MAX) {
            left.push(format!("{file} (larger than 4 GB)"));
            continue;
        }
        let packed = ["txt", "csv", "md", "json", "bmp", "svg", "html", "tif", "wav"];
        let pack = packed.iter().any(|ending| file.ends_with(&format!(".{ending}")));
        let mut step = |bytes: u64| meter.step(0.2 + 0.6 * (done + bytes) as f64 / total);
        let mut source = Watched { source: &mut source, count: 0, step: &mut step };
        let added = zip.add(&format!("files/{file}"), &mut source, pack);
        meter.step(0.2 + 0.6 * done as f64 / total)?;
        added.map_err(|error| format!("{file}: {error}"))?;
        done += size;
        kept += 1;
    }
    let file = zip.finish().map_err(words)?.into_inner().map_err(|e| words(e.into_error()))?;
    file.sync_all().map_err(words)?;
    drop(file);
    let mut stopped = false;
    let mut backup = Backup::open(Archive::open(Box::new(File::open(half).map_err(words)?))?)?;
    backup.check(|part| stopped |= meter.step(0.8 + 0.2 * part).is_err())?;
    if stopped {
        return Err(STOPPED.into());
    }
    Ok((pages, kept, left))
}

/// Tells how far a long copy is, and ends it if the user stopped it.
struct Watched<'a> {
    source: &'a mut dyn Read,
    count: u64,
    step: &'a mut dyn FnMut(u64) -> Outcome<()>,
}

impl Read for Watched<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        (self.step)(self.count).map_err(io::Error::other)?;
        let count = self.source.read(out)?;
        self.count += count as u64;
        Ok(count)
    }
}

// ---- getting something back ----

fn open() {
    let Some(dir) = super::folder() else {
        return super::say("This session saves nothing, so nothing can be restored");
    };
    if RUNNING.load(Ordering::SeqCst) || !crate::save_and_wait() {
        return;
    }
    let owner = media::front_window();
    // The page list as it is now. It can only be looked at on this thread.
    let Some(here) = with_shell(|shell| shell.library().to_json()) else { return };
    work("The backup could not be opened", move || {
        let Some(path) = media::choose(owner, false) else { return Ok(()) };
        let _ = slint::invoke_from_event_loop(|| working("Reading the backup"));
        let here = Library::from_json(&here)?;
        let file = File::open(&path).map_err(words)?;
        let mut backup = Backup::open(Archive::open(Box::new(file))?)?;
        let mut meter = Meter(u32::MAX);
        let mut pages = Vec::new();
        let all = backup.pages();
        for (i, uid) in all.iter().enumerate() {
            meter.step(i as f64 / all.len() as f64)?;
            let state = match here.by_uid(uid) {
                Some(id) if here.in_trash(id) => State::Deleted,
                None if here.was_deleted(uid) => State::Deleted,
                None => State::Missing,
                Some(_) => {
                    let mine = store::read_page(&dir, uid).map_err(words)?;
                    compare(&backup.page(uid).unwrap_or_default(), Some(&mine.unwrap_or_default()))
                }
            };
            pages.push((uid.clone(), state));
        }
        let _ = slint::invoke_from_event_loop(move || show(Opened { backup, pages }));
        Ok(())
    });
}

fn show(opened: Opened) {
    if STOP.load(Ordering::SeqCst) {
        return;
    }
    let library = opened.backup.library();
    let rows: Vec<RestoreRow> = opened
        .pages
        .iter()
        .map(|(uid, state)| {
            let page = library.by_uid(uid).and_then(|id| library.get(id));
            let trashed = page.is_some_and(|page| library.in_trash(page.id));
            RestoreRow {
                title: page.map_or("", |page| name(&page.title)).into(),
                state: match state {
                    _ if trashed => "Was in the Trash",
                    State::Missing => "Missing here",
                    State::Deleted => "Deleted here",
                    State::Same => "The same here",
                    State::Different => "Different here",
                }
                .into(),
                depth: 0,
                on: false,
            }
        })
        .collect();
    let same = opened.pages.iter().filter(|(_, state)| *state == State::Same).count();
    let text = format!(
        "{} pages, {same} of them the same as here. Choose what comes back. Nothing here is \
         replaced: a page that is still here comes back as a second one, in a page called \
         \"Restored\".",
        rows.len()
    );
    OPENED.set(Some(opened));
    with_app(|app| {
        let ui = app.global::<BackupUi>();
        ui.set_rows(slint::ModelRc::new(VecModel::from(rows)));
        ui.set_title("Restore from a backup".into());
        ui.set_text(text.into());
        ui.set_step(BackupStep::Choose);
    });
    choose("missing");
}

fn choose(what: &str) {
    OPENED.with_borrow(|opened| {
        let Some(opened) = opened else { return };
        with_app(|app| {
            let ui = app.global::<BackupUi>();
            let rows = ui.get_rows();
            let library = opened.backup.library();
            let mut count = 0;
            for (i, (uid, state)) in opened.pages.iter().enumerate() {
                let trashed = library.by_uid(uid).is_some_and(|id| library.in_trash(id));
                let on = match what {
                    "missing" => *state == State::Missing && !trashed,
                    "different" => *state == State::Different && !trashed,
                    "all" => true,
                    _ => false,
                };
                count += i32::from(on);
                if let Some(mut row) = rows.row_data(i).filter(|row| row.on != on) {
                    row.on = on;
                    rows.set_row_data(i, row);
                }
            }
            ui.set_chosen(count);
        });
    });
}

/// What the thread made, for the page list.
struct Ready {
    pages: Vec<NewPage>,
    /// Old names to new ones.
    names: HashMap<String, String>,
    favourites: Vec<String>,
    collections: Vec<Collection>,
    stickies: Option<String>,
    lost: usize,
}

fn restore() {
    if RUNNING.load(Ordering::SeqCst) {
        return;
    }
    let Some(dir) = super::folder() else { return };
    let on: Vec<bool> = with_app(|app| {
        app.global::<BackupUi>().get_rows().iter().map(|row| row.on).collect()
    })
    .unwrap_or_default();
    let Some(opened) = OPENED.take() else { return };
    let chosen: Vec<String> = opened.pages.iter().zip(&on).filter(|(_, on)| **on)
        .map(|((uid, _), _)| uid.clone()).collect();
    if chosen.is_empty() {
        return close();
    }
    let Some(here) = with_shell(|shell| shell.library().to_json()) else { return };
    let title = format!("Restored {}", list::clock().today.short());
    working("Restoring");
    work("Nothing was restored", move || {
        let here = Library::from_json(&here)?;
        let mut backup = opened.backup;
        let mut written = Vec::new();
        let result = bring_back(&dir, &here, &mut backup, &chosen, &title, &mut written);
        match result {
            Ok(ready) => {
                let _ = slint::invoke_from_event_loop(move || finish(ready));
                Ok(())
            }
            Err(error) => {
                // Only what this restore wrote itself.
                for path in written {
                    let _ = fs::remove_file(path);
                }
                Err(error)
            }
        }
    });
}

fn bring_back(
    dir: &Path,
    here: &Library,
    backup: &mut Backup,
    chosen: &[String],
    title: &str,
    written: &mut Vec<PathBuf>,
) -> Outcome<Ready> {
    let mut meter = Meter(u32::MAX);
    let names = backup.names(chosen, here, new_uid);
    let mut jsons = Vec::new();
    for uid in chosen {
        jsons.push(backup.page(uid).ok_or("A page in the backup is damaged")?);
    }

    // Files first, so that no page ever names one that is not there.
    let folder = dir.join("files");
    fs::create_dir_all(&folder).map_err(words)?;
    let mut files: HashMap<String, String> = HashMap::new();
    let mut lost = 0;
    let mut wanted: HashSet<String> = files_of(&jsons);
    wanted.extend(backup.icon_files(chosen));
    for (i, file) in wanted.iter().enumerate() {
        meter.step(0.8 * i as f64 / wanted.len() as f64)?;
        let Some(path) = media::kept_path(&folder, file) else { continue };
        let there = path.exists();
        if there && same(backup, file, &path)? {
            continue;
        }
        let Some(source) = backup.file(file) else {
            lost += usize::from(!there);
            continue;
        };
        let mut source = source.map_err(words)?;
        // Under its own name if that is free, or else under a new one.
        let (name, path) = if there {
            let ending = file.rsplit_once('.').map_or("file", |(_, ending)| ending);
            let name = format!("{}.{ending}", new_uid());
            let path = folder.join(&name);
            (name, path)
        } else {
            (file.clone(), path)
        };
        let mut out = File::create_new(&path).map_err(words)?;
        written.push(path);
        io::copy(&mut source, &mut out).map_err(|error| format!("{file}: {error}"))?;
        out.sync_all().map_err(words)?;
        if name != *file {
            files.insert(file.clone(), name);
        }
    }

    let copies = chosen.iter().any(|uid| names[uid] != *uid);
    let beside = copies.then(new_uid);
    let mut pages = Vec::new();
    if let Some(uid) = &beside {
        let doc = Doc::new(title.into(), Vec::new());
        written.push(dir.join("pages").join(format!("{uid}.json")));
        store::write_page(dir, uid, &notes_model::to_json(&doc)).map_err(words)?;
        pages.push(NewPage {
            uid: uid.clone(),
            parent: None,
            title: title.into(),
            icon: Some("archive".into()),
        });
    }
    for (i, (uid, json)) in chosen.iter().zip(&jsons).enumerate() {
        meter.step(0.8 + 0.2 * i as f64 / chosen.len() as f64)?;
        // A page that is damaged comes back as it is, and says so when it is opened.
        let json = rename(json, &names, &files).unwrap_or_else(|| json.clone());
        let new = &names[uid];
        let path = dir.join("pages").join(format!("{new}.json"));
        if path.exists() {
            return Err("There is a page here already that is not in your page list.".into());
        }
        written.push(path);
        store::write_page(dir, new, &json).map_err(words)?;
    }
    let mut back = backup.new_pages(chosen, &names, here, beside.as_deref());
    for page in &mut back {
        let new = page.icon.as_deref().and_then(|icon| files.get(page_icon::file(icon)?));
        if let Some(new) = new {
            page.icon = Some(format!("{}{new}", notes_model::import::PICTURE_ICON));
        }
    }
    pages.extend(back);

    let library = backup.library();
    let favourites = library.favourites().into_iter().map(|page| page.uid.clone());
    let favourites = favourites.filter(|uid| names.get(uid) == Some(uid)).collect();
    let collections = backup.text("collections.json").and_then(|json| from_json(&json));
    let stickies = backup.text("stickies.json");
    Ok(Ready { pages, names, favourites, collections: collections.unwrap_or_default(), stickies, lost })
}

/// Whether the file here has the same content.
fn same(backup: &mut Backup, file: &str, path: &Path) -> Outcome<bool> {
    // Named after its content: see `media::keep_from`.
    let hash = file.split('.').next().unwrap_or_default();
    if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(true);
    }
    let Some(theirs) = backup.file(file) else { return Ok(true) };
    let mut theirs = io::BufReader::new(theirs.map_err(words)?).bytes();
    let mut mine = io::BufReader::new(File::open(path).map_err(words)?).bytes();
    loop {
        match (theirs.next(), mine.next()) {
            (None, None) => return Ok(true),
            (Some(Ok(a)), Some(Ok(b))) if a == b => {}
            (Some(Err(error)), _) | (_, Some(Err(error))) => return Err(words(error)),
            _ => return Ok(false),
        }
    }
}

/// The files are written: now the list learns of them.
fn finish(ready: Ready) {
    let uids: Vec<String> = ready.pages.iter().map(|page| page.uid.clone()).collect();
    let (count, first) = (ready.names.len(), uids[0].clone());
    act(|shell| {
        shell.add_pages(ready.pages);
        for uid in &ready.favourites {
            if let Some(id) = shell.library().by_uid(uid)
                && !shell.library().is_favourite(id)
            {
                shell.toggle_favourite(id as i32);
            }
        }
    });
    if let Some(dir) = super::folder() {
        pagetools::pages_written(dir, uids);
    }
    list::bring_back(ready.collections, &ready.names);
    if let Some(json) = &ready.stickies {
        super::stickies::bring_back(json);
    }
    close();
    act(|shell| {
        if let Some(id) = shell.library().by_uid(&first) {
            shell.open_page(id as i32);
        }
    });
    let pages = if count == 1 { "1 page is back".to_string() } else { format!("{count} pages are back") };
    super::say(&match ready.lost {
        0 => pages,
        lost => format!("{pages}. {lost} of their pictures or files were not in the backup"),
    });
}
