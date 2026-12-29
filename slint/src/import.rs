//! The import dialog: reads an export on a thread of its own, shows what is in it, and writes
//! the new pages once the user says so.
//!
//! It only reads the chosen file, and only writes new files into the notes' folder. If anything
//! goes wrong before the end, those are removed again.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use image::{ImageDecoder, ImageReader};
use notes_model::library::{NewPage, new_uid};
use notes_model::import::{Export, Kind, Plan, Stored, guess};
use slint::{ComponentHandle, ModelRc};
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

use crate::ui::{App, Host, ImportLine, ImportSource, ImportStep, Importer};
use crate::{dialogs, icon, media, store};

/// Deeply nested pages are read with nested calls.
const STACK: usize = 32 << 20;
const REDRAW: Duration = Duration::from_millis(50);

/// What was read, until the user decides.
struct Ready {
    export: Export,
    plan: Plan,
}

static READY: Mutex<Option<Ready>> = Mutex::new(None);
/// The first page and the report of the last import.
static LAST: Mutex<Option<(String, String)>> = Mutex::new(None);
static STOP: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// How many minutes the clock of this PC is ahead of UTC today.
fn utc_offset() -> i64 {
    let mut zone = TIME_ZONE_INFORMATION::default();
    // SAFETY: the call only writes into `zone`.
    let season = unsafe { GetTimeZoneInformation(&mut zone) };
    let extra = match season {
        1 => zone.StandardBias,
        2 => zone.DaylightBias,
        _ => 0,
    };
    -i64::from(zone.Bias + extra)
}

/// Width and height the right way up. `None`: not a picture that this app can show.
fn picture_size(path: &Path) -> Option<(u32, u32)> {
    let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let turned = decoder.orientation().is_ok_and(|turn| {
        use image::metadata::Orientation::{Rotate90, Rotate90FlipH, Rotate270, Rotate270FlipH};
        matches!(turn, Rotate90 | Rotate90FlipH | Rotate270 | Rotate270FlipH)
    });
    Some(if turned { (h, w) } else { (w, h) })
}

struct Source {
    kind: Kind,
    hint: &'static str,
    icon: i32,
    /// The files to show in the dialog.
    files: &'static str,
}

static SOURCES: [Source; 6] = [
    Source {
        kind: Kind::Notion,
        hint: "The .zip from \"Export all workspace content\", best as HTML",
        icon: icon::DATABASE,
        files: "*.zip",
    },
    Source {
        kind: Kind::Markdown,
        hint: "A .md file, a .zip, or a folder with pictures",
        icon: icon::HASH,
        files: "*.md;*.markdown;*.zip",
    },
    Source { kind: Kind::Html, hint: "A page, a .zip, or a folder", icon: icon::GLOBE, files: "*.html;*.htm;*.zip" },
    Source { kind: Kind::Obsidian, hint: "The folder of a vault, or a .zip of it", icon: icon::LIBRARY, files: "*.zip;*.md" },
    Source {
        kind: Kind::Bear,
        hint: "A backup (.bear2bk), or exported notes",
        icon: icon::DOWNLOAD,
        files: "*.bear2bk;*.textpack;*.zip;*.md",
    },
    Source { kind: Kind::Word, hint: "A .docx file, a .zip, or a folder", icon: icon::FILE_TYPE, files: "*.docx;*.zip" },
];

/// The command in extend.rs.
pub fn show() {
    crate::with_app(|app| {
        let importer = app.global::<Importer>();
        if !RUNNING.load(Ordering::SeqCst) {
            importer.set_step(ImportStep::Choose);
        }
        app.global::<Host>().set_overlay("import".into());
    });
}

pub fn connect(app: &App) {
    let importer = app.global::<Importer>();
    importer.set_sources(ModelRc::from(
        SOURCES
            .iter()
            .map(|source| ImportSource {
                name: source.kind.name().into(),
                label: source.kind.name().into(),
                hint: source.hint.into(),
                icon: source.icon,
                folder: source.kind != Kind::Notion,
            })
            .collect::<Vec<_>>()
            .as_slice(),
    ));
    importer.on_pick(|name, folder| pick(&name, folder));
    importer.on_start(start);
    importer.on_cancel(cancel);
    importer.on_open_pages(|| open(false));
    importer.on_open_report(|| open(true));
}

fn ready() -> std::sync::MutexGuard<'static, Option<Ready>> {
    READY.lock().unwrap_or_else(|error| error.into_inner())
}

/// Runs on the thread of the window.
fn on_window(f: impl FnOnce(&Importer) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        crate::with_app(|app| f(&app.global::<Importer>()));
    });
}

/// A thread for one job. Nothing else starts until it is over.
fn work(job: impl FnOnce() + Send + 'static) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    let started = std::thread::Builder::new().name("import".into()).stack_size(STACK).spawn(move || {
        // A fault in here must not leave the dialog waiting for ever.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        RUNNING.store(false, Ordering::SeqCst);
        if result.is_err() {
            fail("Something in this file broke the import. Your notes were not changed.");
        }
    });
    if started.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        fail("Windows did not let the import start");
    }
}

fn fail(problem: &str) {
    let mut problem = problem.to_string();
    if let Some(first) = problem.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    on_window(move |importer| {
        importer.set_counts(ModelRc::default());
        importer.set_notes(ModelRc::default());
        importer.set_problem(problem.into());
        importer.set_step(ImportStep::Failed);
    });
}

/// Tells the dialog how far it is, but not more often than it can be seen.
struct Meter {
    last: Instant,
    doing: String,
}

impl Meter {
    fn new(doing: &str) -> Meter {
        let text = doing.to_string();
        on_window(move |importer| {
            importer.set_progress(0.0);
            importer.set_doing(text.into());
        });
        Meter { last: Instant::now(), doing: doing.into() }
    }

    /// False: the user wants to stop.
    fn step(&mut self, done: f64, all: f64, name: &str) -> bool {
        if self.last.elapsed() >= REDRAW {
            self.last = Instant::now();
            let part = if all > 0.0 { (done / all) as f32 } else { 0.0 };
            let text = if name.is_empty() { self.doing.clone() } else { format!("{}: {name}", self.doing) };
            on_window(move |importer| {
                importer.set_progress(part);
                importer.set_doing(text.into());
            });
        }
        !STOP.load(Ordering::SeqCst)
    }
}

/// A file was let go over the window. Only the import page and this dialog take it.
pub fn dropped(path: &Path) {
    let waits = crate::with_app(|app| {
        let host = app.global::<Host>();
        let choosing = app.global::<Importer>().get_step() == ImportStep::Choose;
        (host.get_overlay() == "import" && choosing)
            || (host.get_overlay() == "settings" && crate::workspace::settings::shows("Import"))
    });
    if waits != Some(true) || RUNNING.load(Ordering::SeqCst) {
        return;
    }
    show();
    let path = path.to_path_buf();
    work(move || match guess(&path) {
        Some(kind) => look_into(kind, &path),
        None => fail("Squiggle cannot tell what this file is. Choose its kind from the list."),
    });
}

fn pick(name: &str, folder: bool) {
    let Some(source) = SOURCES.iter().find(|source| source.kind.name() == name) else { return };
    let kind = source.kind;
    let owner = media::front_window();
    work(move || {
        let label = format!("{} files", kind.name());
        let path = if folder { dialogs::folder(owner) } else { dialogs::open(owner, &label, source.files) };
        if let Some(path) = path {
            look_into(kind, &path);
        }
    });
}

/// Reads an export and shows what is in it. On a thread of its own.
fn look_into(kind: Kind, path: &Path) {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    on_window(move |importer| {
        importer.set_file(name.into());
        importer.set_problem("".into());
        importer.set_step(ImportStep::Reading);
    });
    let mut meter = Meter::new("Reading the pages");
    match read(kind, path, &mut meter) {
        Ok(found) => {
            let (counts, notes) = (counts(&found.plan), notes(&found.plan));
            *ready() = Some(found);
            on_window(move |importer| {
                importer.set_counts(ModelRc::from(counts.as_slice()));
                importer.set_notes(ModelRc::from(notes.as_slice()));
                importer.set_step(ImportStep::Preview);
            });
        }
        Err(_) if STOP.load(Ordering::SeqCst) => {
            on_window(|importer| importer.set_step(ImportStep::Choose));
        }
        Err(error) => fail(&error),
    }
}

fn read(kind: Kind, path: &Path, meter: &mut Meter) -> Result<Ready, String> {
    let mut export = Export::open_path(kind, path)?;
    export.offset = utc_offset();
    let plan = export.plan(&mut new_uid, &mut |done, all| meter.step(done as f64, all as f64, ""))?;
    Ok(Ready { export, plan })
}

fn line(label: &str, value: impl ToString) -> ImportLine {
    ImportLine { label: label.into(), value: value.to_string().into() }
}

fn counts(plan: &Plan) -> Vec<ImportLine> {
    let counts = &plan.counts;
    let mut out = vec![line("Pages", counts.pages), line("Databases", counts.databases)];
    if counts.plain_rows > 0 {
        out.push(line("Rows without any text, which stay in their database", counts.plain_rows));
    }
    let size = match counts.file_bytes {
        0..=999_999 => format!("{} KB", counts.file_bytes.div_ceil(1000)),
        bytes => format!("{} MB", bytes / 1_000_000),
    };
    out.push(line(&format!("Pictures and files ({size})"), counts.files));
    out
}

fn notes(plan: &Plan) -> Vec<ImportLine> {
    plan.notes.iter().map(|note| line(&note.what, note.count)).collect()
}

fn cancel() {
    STOP.store(true, Ordering::SeqCst);
    if !RUNNING.load(Ordering::SeqCst) {
        *ready() = None;
        crate::with_app(|app| app.global::<Importer>().set_step(ImportStep::Choose));
    }
}

// ---- writing ----

/// Files made so far. Dropping it removes them, unless the list was emptied before.
#[derive(Default)]
struct Written {
    paths: Vec<PathBuf>,
}

impl Drop for Written {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = fs::remove_file(path);
        }
    }
}

fn start() {
    let folder = crate::with_shell(|shell| shell.folder()).flatten();
    let Some(folder) = folder else {
        return fail("This session saves nothing, so there is no place for the pages");
    };
    let Some(mut found) = ready().take() else { return };
    crate::with_app(|app| app.global::<Importer>().set_step(ImportStep::Working));
    work(move || {
        let mut written = Written::default();
        match write_all(&folder, &mut found, &mut written) {
            Ok(failed) => {
                let pages: Vec<NewPage> = found
                    .plan
                    .pages
                    .iter()
                    .map(|page| NewPage {
                        uid: page.uid.clone(),
                        parent: page.parent.clone(),
                        title: page.title.clone(),
                        icon: page.icon.clone(),
                    })
                    .collect();
                finish(pages, failed, found.plan, written);
            }
            Err(_) if STOP.load(Ordering::SeqCst) => {
                drop(written);
                on_window(|importer| importer.set_step(ImportStep::Choose));
            }
            Err(error) => {
                drop(written);
                fail(&format!("{error}. Your notes were not changed."));
            }
        }
    });
}

/// The pages go into the list in one step, on the thread of the window.
fn finish(pages: Vec<NewPage>, failed: usize, plan: Plan, mut written: Written) {
    let last = (pages[0].uid.clone(), pages[1].uid.clone());
    let _ = slint::invoke_from_event_loop(move || {
        let added = crate::act(|shell| {
            shell.add_pages(pages);
            let uid = &last.0;
            shell.library().by_uid(uid).is_some()
        });
        if added != Some(true) {
            drop(written);
            return fail("The pages could not be added to the list");
        }
        // They belong to pages now.
        written.paths.clear();
        *LAST.lock().unwrap_or_else(|error| error.into_inner()) = Some(last);
        let mut counts = counts(&plan);
        if failed > 0 {
            counts.push(line("Files that could not be copied: see the report", failed));
        }
        crate::with_app(|app| {
            let importer = app.global::<Importer>();
            importer.set_counts(ModelRc::from(counts.as_slice()));
            importer.set_notes(ModelRc::from(notes(&plan).as_slice()));
            importer.set_step(ImportStep::Done);
        });
    });
}

/// Copies the files, then writes the pages. Returns how many files could not be read.
fn write_all(folder: &Path, found: &mut Ready, written: &mut Written) -> Result<usize, String> {
    let Ready { export, plan } = found;
    let files = folder.join("files");
    let full = |error: io::Error| format!("The notes' folder could not be written: {error}");
    fs::create_dir_all(&files).map_err(full)?;
    // The names that were there before are never removed, not even if the import fails.
    let before: HashSet<PathBuf> =
        fs::read_dir(&files).map_err(full)?.filter_map(|entry| Some(entry.ok()?.path())).collect();

    let mut meter = Meter::new("Copying files");
    let all = plan.counts.file_bytes as f64;
    let mut done = 0.0;
    let mut stored = HashMap::new();
    let mut failed = Vec::new();
    for (i, file) in plan.files.iter().enumerate() {
        if !meter.step(done, all, &file.name) {
            return Err("Cancelled".into());
        }
        let icon = plan.is_icon(i);
        let copied = export.file(file.entry).map_err(Trouble::Reading).and_then(|mut source| {
            if icon {
                // Small, because it is drawn small and often.
                let mut bytes = Vec::new();
                source.read_to_end(&mut bytes).map_err(Trouble::Reading)?;
                let png = media::small(&bytes, crate::page_icon::SIDE)
                    .ok_or_else(|| Trouble::Reading(io::Error::other("not a picture that can be read")))?;
                return keep(&mut png.as_slice(), &files, "icon.png", &mut |_| true);
            }
            keep(&mut source, &files, &file.name, &mut |bytes| {
                meter.step(done + bytes as f64, all, &file.name)
            })
        });
        done += file.size as f64;
        match copied {
            Ok((name, size)) => {
                let path = files.join(&name);
                let picture = if file.picture { picture_size(&path) } else { None };
                if !before.contains(&path) {
                    written.paths.push(path);
                }
                stored.insert(i, Stored { file: name, size, picture });
            }
            Err(Trouble::Reading(error)) => failed.push((i, error.to_string())),
            Err(Trouble::Writing(error)) => return Err(full(error)),
            Err(Trouble::Stopped) => return Err("Cancelled".into()),
        }
    }

    plan.settle_icons(&stored);
    let mut meter = Meter::new("Writing the pages");
    for (i, page) in plan.pages.iter().enumerate() {
        if !meter.step(i as f64, plan.pages.len() as f64, &page.title) {
            return Err("Cancelled".into());
        }
        let json = plan.page_json(i, &stored, &failed, &mut new_uid);
        written.paths.push(folder.join("pages").join(format!("{}.json", page.uid)));
        store::write_page(folder, &page.uid, &json).map_err(full)?;
    }
    Ok(failed.len())
}

enum Trouble {
    /// Only this file is lost.
    Reading(io::Error),
    /// The disk is full or gone: the whole import stops.
    Writing(io::Error),
    Stopped,
}

/// Hears how much was read, and can stop it.
struct Watched<'a> {
    source: &'a mut dyn Read,
    done: u64,
    step: &'a mut dyn FnMut(u64) -> bool,
    /// Set if reading failed, which costs only this file.
    broken: bool,
}

impl Read for Watched<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if !(self.step)(self.done) {
            return Err(io::Error::other("Cancelled"));
        }
        let result = self.source.read(out);
        self.broken |= result.as_ref().is_err_and(|error| error.kind() != io::ErrorKind::Interrupted);
        self.done += *result.as_ref().unwrap_or(&0) as u64;
        result
    }
}

fn keep(
    source: &mut dyn Read,
    folder: &Path,
    name: &str,
    step: &mut dyn FnMut(u64) -> bool,
) -> Result<(String, u64), Trouble> {
    let mut source = Watched { source, done: 0, step, broken: false };
    match media::keep_from(name, &mut source, folder) {
        Ok(kept) => Ok((kept.file, kept.size)),
        Err(error) if source.broken => Err(Trouble::Reading(error)),
        Err(_) if STOP.load(Ordering::SeqCst) => Err(Trouble::Stopped),
        Err(error) => Err(Trouble::Writing(error)),
    }
}

/// `--import FILE`: the same without a window, for a script. Nothing else may have the notes open.
/// `into`: another folder than that of the notes, to look at the result first. `replaces`: the
/// page that goes to the Trash afterwards, such as an earlier import.
pub fn without_window(path: &Path, into: Option<PathBuf>, replaces: Option<&str>) -> Result<String, String> {
    let found = match into {
        Some(folder) => store::open(folder),
        None => crate::spaces::open(None),
    };
    let notes_store = found.store.ok_or_else(|| found.message.unwrap_or_else(|| "The notes are not there".into()))?;
    let mut library = found.library;
    let old = match replaces {
        Some(uid) => Some(library.by_uid(uid).ok_or("The page to replace is not in the list")?),
        None => None,
    };

    let mut ready = read(guess(path).unwrap_or(Kind::Notion), path, &mut Meter::new(""))?;
    let mut written = Written::default();
    let failed = write_all(notes_store.dir(), &mut ready, &mut written)?;
    let plan = ready.plan;
    let first = plan.pages[0].uid.clone();
    let new = plan.pages.iter().map(|page| NewPage {
        uid: page.uid.clone(),
        parent: page.parent.clone(),
        title: page.title.clone(),
        icon: page.icon.clone(),
    });
    library.add_all(new.collect());
    if let Some(old) = old {
        let _ = library.trash_page(old);
    }
    if library.in_trash(library.current) || library.get(library.current).is_none() {
        library.current = library.by_uid(&first).ok_or("The pages could not be added to the list")?;
    }
    library.settle();
    let (tell, told) = std::sync::mpsc::channel();
    let changes = store::Changes { list: Some(library.to_json()), ..Default::default() };
    notes_store.save(changes, Box::new(move |result| drop(tell.send(result))));
    told.recv().map_err(|error| error.to_string())??;
    written.paths.clear();

    let mut out = format!("root {first}\nnot copied {failed}\n");
    for line in counts(&plan).iter().chain(&notes(&plan)) {
        out += &format!("{}: {}\n", line.label, line.value);
    }
    Ok(out)
}

fn open(report: bool) {
    let last = LAST.lock().unwrap_or_else(|error| error.into_inner()).clone();
    let Some((first, second)) = last else { return };
    let uid = if report { second } else { first };
    crate::act(|shell| {
        if let Some(id) = shell.library().by_uid(&uid) {
            shell.open_page(id as i32);
        }
    });
}

// ---- pasting ----

/// Whether the caret is where only plain text belongs.
fn plain_here() -> bool {
    let plain = |e: &mut crate::editor::Editor| {
        let doc = e.doc();
        doc.blocks().get(doc.sel().focus.block).is_none_or(|block| block.kind == notes_model::Kind::Code)
    };
    crate::with_editor(plain).unwrap_or(true)
}

fn put(blocks: Vec<serde_json::Value>, text: &str) {
    // One plain paragraph is better as text in the line where the caret is.
    let plain = match blocks.as_slice() {
        [] => true,
        [one] => {
            let spans = one["text"].as_array().map_or(&[][..], Vec::as_slice);
            let looks = spans.iter().any(|span| span.as_object().is_some_and(|span| span.len() > 1));
            one["type"] == "p" && !looks
        }
        _ => false,
    };
    let blocks = notes_model::clip::blocks_from_json(&serde_json::Value::Array(blocks).to_string());
    crate::act(|shell| {
        if plain || blocks.is_empty() {
            shell.editor.typed(text);
        } else {
            shell.editor.paste(blocks);
        }
    });
}

pub fn paste_html(html: &str, text: &str) {
    // Programs for code copy their colours like this, line by line.
    let code = html.contains("white-space: pre;") || html.contains("white-space:pre;");
    if code || plain_here() || html.len() > 8 << 20 {
        return paste_text(text);
    }
    put(notes_model::import::blocks_from_html(html, &mut new_uid), text);
}

pub fn paste_text(text: &str) {
    let blocks = if !plain_here() && notes_model::import::is_markdown(text) {
        notes_model::import::blocks_from_markdown(text, &mut new_uid)
    } else {
        Vec::new()
    };
    put(blocks, text);
}
