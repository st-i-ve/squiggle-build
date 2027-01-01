//! Local files of one workspace. The first one is in `%APPDATA%\notes-speedtest-slint`, for the
//! others see spaces.rs:
//!
//! - `library.json`: the page tree, titles, icons, favourites and the Trash
//! - `pages\<name>.json`: one file per page. The name is the page's `uid` in `library.json`.
//! - `files\`: copies of the pictures and other files that were put into pages
//! - `account.json`: see login.rs
//! - `pages\<number>.json`, `library.v1.json`: from version 0.3, see `Store::convert`
//! - `page.json`: the single page of version 0.1. It is read once and never changed.
//!
//! Only deleting a page for good deletes files, and a file that cannot be read is never written
//! over. All saving happens on one thread, so that typing never waits for the disk.

use crate::os::OnDisk;
use std::collections::{BTreeMap, HashSet};
use crate::os::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use notes_model::Doc;
use notes_model::library::{Library, PageInfo, is_uid};

use crate::os::{Line, line};

pub struct Store {
    dir: PathBuf,
    /// Held open for as long as the program runs, so that a second window cannot save over us.
    _lock: File,
    /// To the saving thread.
    jobs: Line<Job>,
    open: OpenPages,
}

/// The uids of the pages that the editor has loaded. Only the editor may change those. Whoever
/// reads or writes a file of the notes holds the lock meanwhile.
pub type OpenPages = Arc<Mutex<HashSet<String>>>;

/// What has to go to disk.
#[derive(Default)]
pub struct Changes {
    /// Name and JSON of every changed page.
    pub pages: Vec<(String, String)>,
    /// `library.json`, if it changed.
    pub list: Option<String>,
    /// Pages that were deleted for good, and the pictures and files that go with them.
    pub gone: Vec<PageInfo>,
    pub files: Vec<String>,
}

/// Runs on the saving thread once the job is done, with what went wrong.
pub type Done = Box<dyn FnOnce(Result<(), String>) + Send>;

struct Job {
    saves: Vec<(PathBuf, String)>,
    list: Option<String>,
    deletes: Vec<PathBuf>,
    done: Done,
}

/// What was on disk at the start.
#[derive(Default)]
pub struct Found {
    /// `None`: nothing can be saved in this session.
    pub store: Option<Store>,
    /// Empty on the first run.
    pub library: Library,
    pub old_page: Option<Doc>,
    /// Something the user has to know.
    pub message: Option<String>,
}

pub fn open(dir: PathBuf) -> Found {
    let mut found = Found::default();
    match Store::open(dir) {
        Ok(store) => {
            if let Err(error) = store.read_all(&mut found) {
                found.library = Library::default();
                found.message = Some(format!("Not saving: your pages could not be read ({error})"));
            } else {
                found.store = Some(store);
            }
        }
        Err(error) => found.message = Some(format!("Not saving: {error}")),
    }
    found
}

/// Nobody else can have it for as long as it is held.
#[cfg(not(target_family = "wasm"))]
fn take_lock(dir: &Path) -> io::Result<File> {
    let mut how = fs::OpenOptions::new();
    how.write(true).create(true).truncate(false);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut how, 0);
    how.open(dir.join("lock"))
}

/// Only one tab has the notes: see web/start.js.
#[cfg(target_family = "wasm")]
fn take_lock(dir: &Path) -> io::Result<File> {
    File::create(dir.join("lock"))
}

/// Whether a window has these notes open.
pub fn is_open(dir: &Path) -> bool {
    !crate::win::in_browser() && take_lock(dir).is_err()
}

impl Store {
    fn open(dir: PathBuf) -> io::Result<Store> {
        fs::create_dir_all(dir.join("pages"))?;
        let lock = take_lock(&dir)
            .map_err(|_| io::Error::other("the notes are already open in another window"))?;
        let list = dir.join("library.json");
        let open = OpenPages::default();
        let pages = open.clone();
        let jobs = keep_saving(list, pages);
        Ok(Store { dir, _lock: lock, jobs, open })
    }

    pub fn open_pages(&self) -> OpenPages {
        self.open.clone()
    }

    /// Call it before the page is read, and after it was closed.
    pub fn set_open(&self, uid: &str, open: bool) {
        let mut pages = hold(&self.open);
        if open {
            pages.insert(uid.to_string());
        } else {
            pages.remove(uid);
        }
    }

    /// The folder of this workspace.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Copies of the pictures and files in pages.
    pub fn files(&self) -> PathBuf {
        self.dir.join("files")
    }

    /// An error means a file is there but Windows would not let us read or write it.
    fn read_all(&self, found: &mut Found) -> io::Result<()> {
        let list = self.dir.join("library.json");
        let mut renamed = false;
        if let Some(json) = read(&list)? {
            match Library::from_json(&json) {
                Ok(library) => {
                    renamed = Library::is_old(&json);
                    if renamed {
                        keep_copy(&list, "v1")?;
                    }
                    found.library = library;
                }
                Err(_) => {
                    keep_copy(&list, "bad")?;
                    found.message =
                        Some("The page list was damaged and was rebuilt; a copy was kept".into());
                }
            }
        }
        if self.adopt(&mut found.library)? || renamed {
            // The new names of old pages must be on disk before any file is written under them.
            write(&list, &found.library.to_json())?;
        }
        self.convert(&found.library)?;
        if found.library.pages().is_empty()
            && let Some(json) = read(&self.dir.join("page.json"))?
        {
            match notes_model::from_json(&json) {
                Ok(doc) => found.old_page = Some(doc),
                Err(_) => {
                    found.message =
                        Some("page.json could not be read, so it was left as it is".into());
                }
            }
        }
        Ok(())
    }

    /// Page files that the list does not know come back as pages at the top level. Returns
    /// whether there were any.
    fn adopt(&self, library: &mut Library) -> io::Result<bool> {
        let mut names = Vec::new();
        for entry in fs::read_dir(self.dir.join("pages"))? {
            let entry = entry?;
            let file = entry.file_name();
            let Some(name) = file.to_str().and_then(|name| name.strip_suffix(".json")) else {
                continue;
            };
            if library.was_deleted(name) {
                let _ = fs::remove_file(entry.path()); // This did not work when it was deleted.
            } else if !library.knows_file(name) {
                names.push(name.to_string());
            }
        }
        names.sort_unstable();
        let before = library.pages().len();
        for name in names {
            let json = read(&self.page_path(&name)).ok().flatten().unwrap_or_default();
            let title = notes_model::from_json(&json).map(|doc| doc.title);
            library.adopt(&name, &title.unwrap_or_else(|_| format!("Unreadable page {name}")));
        }
        Ok(library.pages().len() > before)
    }

    /// Copies pages that were files with a number to files with their new name. The old files
    /// stay as they are until their page is deleted for good. If the program stops halfway, the
    /// next start does the rest.
    fn convert(&self, library: &Library) -> io::Result<()> {
        for page in library.pages() {
            let Some(old) = page.old else { continue };
            let to = self.page_path(&page.uid);
            if to.on_disk() {
                continue;
            }
            let from = self.page_path(&old.to_string());
            let Some(json) = read(&from)? else { continue };
            match library.convert_page(&json) {
                Some(json) => write(&to, &json)?,
                // Damaged. It keeps its content and stays a page that cannot be edited.
                None => {
                    fs::copy(&from, &to)?;
                }
            }
        }
        Ok(())
    }

    fn page_path(&self, name: &str) -> PathBuf {
        page_path(&self.dir, name)
    }

    /// `Ok(None)`: there is no such file.
    pub fn page(&self, uid: &str) -> Result<Option<Doc>, String> {
        match read_page(&self.dir, uid) {
            Ok(Some(json)) => notes_model::from_json(&json).map(Some),
            Ok(None) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Keeps a copy of a page file as it is now, once, in a folder of its own.
    pub fn keep_before(&self, uid: &str, folder: &str) {
        let (from, to) = (self.page_path(uid), self.dir.join(folder));
        let copy = to.join(format!("{uid}.json"));
        if from.is_a_file() && !copy.on_disk() && fs::create_dir_all(&to).is_ok() {
            let _ = fs::copy(from, copy);
        }
    }

    /// Writes on the saving thread. What fails is kept there and tried again with the next job.
    pub fn save(&self, changes: Changes, done: Done) {
        let mut deletes: Vec<PathBuf> = Vec::new();
        for page in &changes.gone {
            deletes.extend(page.file_names().map(|name| self.page_path(&name)));
        }
        let folder = self.files();
        deletes.extend(changes.files.iter().filter_map(|f| crate::media::kept_path(&folder, f)));
        let pages = changes.pages.into_iter();
        let saves = pages.map(|(uid, json)| (self.page_path(&uid), json)).collect();
        self.jobs.send(Job { saves, list: changes.list, deletes, done });
    }
}

/// The saving thread. It ends together with the `Store`.
fn keep_saving(list_path: PathBuf, open: OpenPages) -> Line<Job> {
    let mut saves: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut list: Option<String> = None;
    let mut deletes: Vec<PathBuf> = Vec::new();
    line(move |all: Vec<Job>| {
        for job in all {
            saves.extend(job.saves);
            list = job.list.or_else(|| list.take());
            deletes.extend(job.deletes);
            saves.retain(|path, _| !deletes.contains(path));

            let held = hold(&open);
            let mut result = Ok(());
            saves.retain(|path, json| match write(path, json) {
                Ok(()) => false,
                Err(error) => {
                    result = Err(error.to_string());
                    true
                }
            });
            // After the pages, so that the list never names a page that is not there yet.
            if let Some(json) = &list {
                match write(&list_path, json) {
                    Ok(()) => list = None,
                    Err(error) => result = Err(error.to_string()),
                }
            }
            // Nothing is deleted while the list on disk still has it.
            if list.is_none() {
                for path in deletes.drain(..) {
                    // A page file that stays behind is deleted at the next start: see `adopt`.
                    let _ = fs::remove_file(path);
                }
            }
            drop(held);
            (job.done)(result);
        }
    })
}

/// Also when another thread stopped while it held the lock: the set itself is always whole.
pub fn hold(open: &OpenPages) -> MutexGuard<'_, HashSet<String>> {
    open.lock().unwrap_or_else(PoisonError::into_inner)
}

fn page_path(dir: &Path, name: &str) -> PathBuf {
    dir.join("pages").join(format!("{name}.json"))
}

/// The JSON of a page. `Ok(None)`: there is no such file. Works on any thread.
pub fn read_page(dir: &Path, uid: &str) -> io::Result<Option<String>> {
    read(&page_path(dir, uid))
}

/// Writes the file of a page that is not in the list yet. Works on any thread.
#[allow(dead_code)] // For the Notion import.
pub fn write_page(dir: &Path, uid: &str, json: &str) -> io::Result<()> {
    if !is_uid(uid) {
        return Err(io::Error::from(ErrorKind::InvalidInput));
    }
    write(&page_path(dir, uid), json)
}

/// `Ok(None)`: there is no such file. Bytes that are not text become a text that is not JSON.
fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes).unwrap_or_default();
            // Notepad can put this mark at the start of a file.
            Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Copies a file to the first free name.
fn keep_copy(path: &Path, why: &str) -> io::Result<()> {
    let mut copy = path.with_extension(format!("{why}.json"));
    let mut number = 2;
    while copy.on_disk() {
        copy = path.with_extension(format!("{why}{number}.json"));
        number += 1;
    }
    fs::copy(path, copy)?;
    Ok(())
}

/// Writes a second file and swaps it in, so a crash cannot leave half a file behind.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    let fresh = path.with_extension("tmp");
    let mut file = File::create(&fresh)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&fresh, path)
}
