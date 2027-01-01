//! Files in a browser. All of them are in memory, and every change goes to the browser's own
//! database (IndexedDB) a moment later: see slint/web/disk.js, which also reads them before the
//! program starts. It looks like `std::fs`, as far as that is used.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use js_sys::{Array, Uint8Array};
use wasm_bindgen::prelude::*;

use super::SystemTime;

#[wasm_bindgen]
extern "C" {
    /// For each file: its path, when it was changed, its bytes.
    #[wasm_bindgen(js_namespace = squiggleDisk)]
    fn take() -> Array;
    /// Why nothing can be kept, or nothing.
    #[wasm_bindgen(js_namespace = squiggleDisk)]
    fn problem() -> Option<String>;
    /// All or nothing. `done` gets the error, or nothing.
    #[wasm_bindgen(js_namespace = squiggleDisk)]
    fn keep(puts: Array, gone: Array, done: JsValue);
}

#[derive(Clone)]
enum Node {
    Folder,
    File(Arc<Vec<u8>>, SystemTime),
}

#[derive(Default)]
struct Disk {
    nodes: BTreeMap<PathBuf, Node>,
    /// Not in the browser's database yet.
    changed: BTreeSet<PathBuf>,
    /// What is on its way there.
    going: BTreeSet<PathBuf>,
    planned: bool,
    /// Run once everything is there.
    waiting: Vec<Box<dyn FnOnce() + Send>>,
    trouble: Option<fn(String)>,
    out: Option<fn(&str, &[u8])>,
}

static DISK: Mutex<Option<Disk>> = Mutex::new(None);

struct Held(MutexGuard<'static, Option<Disk>>);

impl std::ops::Deref for Held {
    type Target = Disk;
    fn deref(&self) -> &Disk {
        self.0.as_ref().expect("filled by `disk`")
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Disk {
        self.0.as_mut().expect("filled by `disk`")
    }
}

fn time(ms: f64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms.max(0.0) as u64)
}

fn disk() -> Held {
    let mut disk = DISK.lock().unwrap_or_else(PoisonError::into_inner);
    if disk.is_none() {
        let mut new = Disk::default();
        for entry in take().iter() {
            let entry = Array::from(&entry);
            let Some(path) = entry.get(0).as_string().map(PathBuf::from) else { continue };
            new.folders(path.parent());
            let bytes = Uint8Array::new(&entry.get(2)).to_vec();
            new.nodes.insert(path, Node::File(Arc::new(bytes), time(entry.get(1).as_f64().unwrap_or(0.0))));
        }
        *disk = Some(new);
    }
    Held(disk)
}

/// Why nothing can be kept in this browser.
pub fn refuses() -> Option<String> {
    problem()
}

/// Called when the browser does not take something, for example because its disk is full. It is
/// tried again.
pub fn on_trouble(tell: fn(String)) {
    disk().trouble = Some(tell);
}

/// Called with the name and the bytes of every file that was written into `/out`.
pub fn on_out(tell: fn(&str, &[u8])) {
    disk().out = Some(tell);
}

/// Files that were chosen, and files on their way out.
fn is_kept(path: &Path) -> bool {
    !path.starts_with("/in") && !path.starts_with("/out")
}

/// Hands out what is finished.
fn hand_out() {
    let (tell, all) = {
        let mut disk = disk();
        let done = |path: &PathBuf| !path.extension().is_some_and(|ending| ending == "tmp" || ending == "part");
        let ready: Vec<PathBuf> = disk.below(Path::new("/out")).into_iter().filter(done).collect();
        let mut all = Vec::new();
        for path in ready {
            if let Ok((bytes, _)) = disk.file(&path) {
                disk.nodes.remove(&path);
                all.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), bytes));
            }
        }
        (disk.out, all)
    };
    for (name, bytes) in all {
        if let Some(tell) = tell {
            tell(&name, &bytes);
        }
    }
}

/// Runs `then` once everything is in the browser's database.
pub fn when_kept(then: impl FnOnce() + Send + 'static) {
    disk().waiting.push(Box::new(then));
    plan(0);
}

/// Several changes within a moment go together.
fn plan(ms: u32) {
    if !std::mem::replace(&mut disk().planned, true) {
        gloo_timers::callback::Timeout::new(ms, send).forget();
    }
}

fn send() {
    hand_out();
    let (puts, gone) = (Array::new(), Array::new());
    let waiting = {
        let mut disk = disk();
        disk.planned = false;
        if !disk.going.is_empty() {
            return; // `kept` goes on.
        }
        disk.going = std::mem::take(&mut disk.changed).into_iter().filter(|path| is_kept(path)).collect();
        for path in &disk.going {
            let name = JsValue::from(path.to_string_lossy().as_ref());
            match disk.nodes.get(path) {
                Some(Node::File(bytes, time)) => {
                    let since = time.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
                    let bytes = Uint8Array::from(bytes.as_slice());
                    puts.push(&Array::of3(&name, &(since.as_millis() as f64).into(), &bytes));
                }
                _ => drop(gone.push(&name)),
            }
        }
        if disk.going.is_empty() { std::mem::take(&mut disk.waiting) } else { Vec::new() }
    };
    for then in waiting {
        then();
    }
    if puts.length() + gone.length() > 0 {
        keep(puts, gone, Closure::once_into_js(kept));
    }
}

fn kept(error: Option<String>) {
    let (tell, again) = {
        let mut disk = disk();
        let sent = std::mem::take(&mut disk.going);
        if error.is_some() {
            disk.changed.extend(sent);
        }
        (disk.trouble, !disk.changed.is_empty() || !disk.waiting.is_empty())
    };
    if again {
        plan(if error.is_some() { 5000 } else { 0 });
    }
    if let (Some(tell), Some(error)) = (tell, error) {
        tell(error);
    }
}

fn missing() -> io::Error {
    io::Error::from(ErrorKind::NotFound)
}

impl Disk {
    fn folders(&mut self, path: Option<&Path>) {
        for path in path.into_iter().flat_map(Path::ancestors) {
            if !path.as_os_str().is_empty() {
                self.nodes.entry(path.into()).or_insert(Node::Folder);
            }
        }
    }

    fn file(&self, path: &Path) -> io::Result<(Arc<Vec<u8>>, SystemTime)> {
        match self.nodes.get(path) {
            Some(Node::File(bytes, time)) => Ok((bytes.clone(), *time)),
            Some(Node::Folder) => Err(io::Error::other("this is a folder")),
            None => Err(missing()),
        }
    }

    fn put(&mut self, path: &Path, bytes: Arc<Vec<u8>>) -> io::Result<()> {
        if !path.parent().is_some_and(|folder| matches!(self.nodes.get(folder), Some(Node::Folder))) {
            return Err(missing());
        }
        if let Some(Node::Folder) = self.nodes.get(path) {
            return Err(io::Error::other("this is a folder"));
        }
        self.nodes.insert(path.into(), Node::File(bytes, SystemTime::now()));
        self.changed.insert(path.into());
        Ok(())
    }

    fn drop_node(&mut self, path: &Path) {
        if let Some(Node::File(..)) = self.nodes.remove(path) {
            self.changed.insert(path.into());
        }
    }

    /// A folder and everything in it.
    fn below(&self, path: &Path) -> Vec<PathBuf> {
        self.nodes.range(path.to_path_buf()..).map(|(own, _)| own).filter(|own| own.starts_with(path)).cloned().collect()
    }
}

// ---- like std::fs ----

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    Ok(disk().file(path.as_ref())?.0.to_vec())
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|_| io::Error::from(ErrorKind::InvalidData))
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    disk().put(path.as_ref(), Arc::new(bytes.as_ref().to_vec()))?;
    plan(0);
    Ok(())
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    let mut disk = disk();
    let (bytes, _) = disk.file(from.as_ref())?;
    let size = bytes.len() as u64;
    disk.put(to.as_ref(), bytes)?;
    drop(disk);
    plan(0);
    Ok(size)
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    let mut disk = disk();
    if let Some(Node::Folder) = disk.nodes.get(from) {
        for path in disk.below(from) {
            let new = path.strip_prefix(from).map_or_else(|_| to.into(), |rest| to.join(rest));
            match disk.nodes.get(&path).cloned() {
                Some(Node::File(bytes, _)) => {
                    disk.folders(new.parent());
                    disk.put(&new, bytes)?;
                }
                _ => disk.folders(Some(&new)),
            }
            disk.drop_node(&path);
        }
    } else {
        let (bytes, _) = disk.file(from)?;
        if from != to {
            disk.put(to, bytes)?;
            disk.drop_node(from);
        }
    }
    drop(disk);
    plan(0);
    Ok(())
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let mut disk = disk();
    disk.file(path.as_ref())?;
    disk.drop_node(path.as_ref());
    drop(disk);
    plan(0);
    Ok(())
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let mut disk = disk();
    if !matches!(disk.nodes.get(path.as_ref()), Some(Node::Folder)) {
        return Err(missing());
    }
    for path in disk.below(path.as_ref()) {
        disk.drop_node(&path);
    }
    drop(disk);
    plan(0);
    Ok(())
}

/// A folder is only kept with something in it.
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    disk().folders(Some(path.as_ref()));
    Ok(())
}

pub struct Metadata {
    /// `None`: a folder.
    len: Option<u64>,
    time: SystemTime,
}

#[allow(clippy::len_without_is_empty)]
impl Metadata {
    pub fn len(&self) -> u64 {
        self.len.unwrap_or(0)
    }

    pub fn is_file(&self) -> bool {
        self.len.is_some()
    }

    pub fn is_dir(&self) -> bool {
        self.len.is_none()
    }

    pub fn modified(&self) -> io::Result<SystemTime> {
        Ok(self.time)
    }

    pub fn created(&self) -> io::Result<SystemTime> {
        Ok(self.time)
    }
}

pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    match disk().nodes.get(path.as_ref()) {
        Some(Node::File(bytes, time)) => Ok(Metadata { len: Some(bytes.len() as u64), time: *time }),
        Some(Node::Folder) => Ok(Metadata { len: None, time: SystemTime::UNIX_EPOCH }),
        None => Err(missing()),
    }
}

pub use metadata as symlink_metadata;

pub struct DirEntry(PathBuf);

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.0.clone()
    }

    pub fn file_name(&self) -> OsString {
        self.0.file_name().unwrap_or_default().into()
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        metadata(&self.0)
    }
}

pub type ReadDir = std::vec::IntoIter<io::Result<DirEntry>>;

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    let path = path.as_ref();
    let disk = disk();
    if !matches!(disk.nodes.get(path), Some(Node::Folder)) {
        return Err(missing());
    }
    let inside = disk.below(path).into_iter().filter(|own| own.parent() == Some(path));
    Ok(inside.map(|own| Ok(DirEntry(own))).collect::<Vec<_>>().into_iter())
}

/// What is written arrives with `sync_all`, or when it is closed.
pub struct File {
    path: PathBuf,
    bytes: Arc<Vec<u8>>,
    at: usize,
    new: bool,
}

impl File {
    pub fn open(path: impl AsRef<Path>) -> io::Result<File> {
        let (bytes, _) = disk().file(path.as_ref())?;
        Ok(File { path: path.as_ref().into(), bytes, at: 0, new: false })
    }

    pub fn create(path: impl AsRef<Path>) -> io::Result<File> {
        write(path.as_ref(), [])?;
        File::open(path)
    }

    pub fn create_new(path: impl AsRef<Path>) -> io::Result<File> {
        if disk().nodes.contains_key(path.as_ref()) {
            return Err(io::Error::from(ErrorKind::AlreadyExists));
        }
        File::create(path)
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(Metadata { len: Some(self.bytes.len() as u64), time: SystemTime::now() })
    }

    fn arrive(&mut self) -> io::Result<()> {
        if std::mem::take(&mut self.new) {
            disk().put(&self.path, self.bytes.clone())?;
            plan(0);
        }
        Ok(())
    }

    pub fn sync_all(&self) -> io::Result<()> {
        if self.new {
            disk().put(&self.path, self.bytes.clone())?;
            plan(0);
        }
        Ok(())
    }
}

impl Drop for File {
    fn drop(&mut self) {
        // After a `sync_all` it is there already, perhaps under another name.
        let same = disk().file(&self.path).is_ok_and(|(bytes, _)| !Arc::ptr_eq(&bytes, &self.bytes));
        if same {
            let _ = self.arrive();
        }
    }
}

impl Read for File {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let count = self.bytes.get(self.at..).unwrap_or_default().read(out)?;
        self.at += count;
        Ok(count)
    }
}

impl Write for File {
    fn write(&mut self, new: &[u8]) -> io::Result<usize> {
        self.new = true;
        let bytes = Arc::make_mut(&mut self.bytes);
        let end = self.at + new.len();
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        bytes[self.at..end].copy_from_slice(new);
        self.at = end;
        Ok(new.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for File {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(at) => i128::from(at),
            SeekFrom::End(by) => self.bytes.len() as i128 + i128::from(by),
            SeekFrom::Current(by) => self.at as i128 + i128::from(by),
        };
        self.at = usize::try_from(to).map_err(|_| io::Error::from(ErrorKind::InvalidInput))?;
        Ok(self.at as u64)
    }
}
