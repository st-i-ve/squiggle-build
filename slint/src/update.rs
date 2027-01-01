//! Newer versions of the app. GitHub's machines build and try one, and put it on the page
//! "Releases" (.github/workflows/package.yml) with `update.json`, which says what it is:
//!
//! `{ "version": "1.2.3", "file": "Squiggle-1.2.3.exe", "size": 1, "sha256": "..." }`
//!
//! The app reads that file now and then, downloads a newer version into a folder of its own, and
//! shows a button. Only a click on it changes the program, and the notes are saved first. Nothing
//! about the user or the notes is sent. The switch is in the settings, under "About".

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};
use slint::{ComponentHandle, Timer, TimerMode};
use ureq::Agent;

use crate::ui::{App, SettingRow, UpdateUi};
use crate::workspace::{self, settings};
use crate::{save_and_wait, say, spaces, unsplash, win, with_app};

const FROM: &str = "https://github.com/st-i-ve/squiggle-build/releases/latest/download/";
/// For the test on the build machine: another place to look, on the same machine only.
const ELSEWHERE: &str = "SQUIGGLE_UPDATES";
const HERE: &str = "http://127.0.0.1:";
const SETTING: &str = "updates";
/// The button in the settings.
pub const BUTTON: &str = "update";
/// Not while the window is still opening.
const FIRST: Duration = Duration::from_secs(10);
const EVERY: Duration = Duration::from_secs(4 * 60 * 60);
const MOST: u64 = 300 * 1024 * 1024;

#[derive(Clone)]
enum State {
    /// Did not look yet, or found nothing, which is what it says.
    Quiet(&'static str),
    Looking,
    Loading(String),
    Ready(Fresh),
    Problem(String),
}

/// A downloaded version.
#[derive(Clone)]
struct Fresh {
    version: String,
    file: PathBuf,
    sha256: String,
}

struct News {
    version: String,
    file: String,
    size: u64,
    sha256: String,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::Quiet("")) };
    static CLOCK: Timer = Timer::default();
    /// Changes to a newer version without a click: `--update now`.
    static AT_ONCE: Cell<bool> = const { Cell::new(false) };
    /// This is the first start after a change.
    static CHANGED: Cell<bool> = const { Cell::new(false) };
}

// ---- hooks ----

/// `after`: the process that was the version before.
pub fn start(app: &App, after: bool, at_once: bool) {
    app.global::<UpdateUi>().on_install(install);
    CHANGED.set(after);
    AT_ONCE.set(at_once);
    crate::os::thread::spawn(clean_up);
    Timer::single_shot(if at_once { Duration::ZERO } else { FIRST }, || look(AT_ONCE.get()));
    CLOCK.with(|clock| clock.start(TimerMode::Repeated, EVERY, || look(false)));
}

/// The notes are on the screen.
pub fn opened() {
    if CHANGED.take() {
        say(&format!("This is Squiggle {} now", env!("CARGO_PKG_VERSION")));
    }
}

pub fn rows() -> [SettingRow; 2] {
    let (note, button) = STATE.with_borrow(|state| match state {
        State::Quiet(text) => (text.to_string(), "Look now"),
        State::Looking => ("Looking for a newer version".into(), "Look now"),
        State::Loading(version) => (format!("Downloading {version}"), "Look now"),
        State::Ready(fresh) => {
            (format!("{} is downloaded. Your notes are saved first", fresh.version), "Restart to update")
        }
        State::Problem(why) => (why.clone(), "Try again"),
    });
    let title = format!("Squiggle {}", env!("CARGO_PKG_VERSION"));
    [
        settings::button(BUTTON, &title, &note, button),
        settings::toggle(
            SETTING,
            "Look for newer versions",
            "Every few hours, on github.com. Nothing about you or your notes is sent.",
            true,
        ),
    ]
}

/// The button in the settings.
pub fn pressed() {
    if STATE.with_borrow(|state| matches!(state, State::Ready(_))) { install() } else { look(true) }
}

fn set(state: State) {
    let ready = match &state {
        State::Ready(fresh) => fresh.version.clone(),
        _ => String::new(),
    };
    STATE.set(state);
    with_app(|app| app.global::<UpdateUi>().set_ready(ready.into()));
    settings::refresh();
}

// ---- looking ----

fn look(asked: bool) {
    let busy = STATE.with_borrow(|state| matches!(state, State::Looking | State::Loading(_)));
    if busy || !(asked || settings::get(|s| s.on(SETTING, true))) {
        return;
    }
    // One that is there already stays, unless there is a newer one still.
    let had = STATE.with_borrow(|state| match state {
        State::Ready(fresh) => Some(fresh.clone()),
        _ => None,
    });
    if had.is_none() {
        set(State::Looking);
    }
    crate::os::thread::spawn(move || {
        let found = find(had.as_ref());
        let _ = slint::invoke_from_event_loop(move || arrived(found, had.is_some(), asked));
    });
}

fn arrived(found: Result<Option<Fresh>, String>, had: bool, asked: bool) {
    match found {
        Ok(Some(fresh)) => {
            set(State::Ready(fresh));
            if AT_ONCE.take() {
                install();
            }
        }
        // The one from before is still good.
        _ if had => {}
        Ok(None) => set(State::Quiet("This is the newest version")),
        // Without the internet there is nothing to say, unless somebody asked.
        Err(why) => set(if asked { State::Problem(why) } else { State::Quiet("") }),
    }
}

/// Downloads the newest version, if it is newer than this one and than `had`.
fn find(had: Option<&Fresh>) -> Result<Option<Fresh>, String> {
    let from = place();
    let mut answer = match agent().get(format!("{from}update.json")).call() {
        // No version that can be changed to was published yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        answer => answer.map_err(offline)?,
    };
    let text = answer.body_mut().with_config().limit(64 * 1024).read_to_vec().map_err(offline)?;
    let news = read(&text).ok_or("The answer about newer versions makes no sense")?;
    let newest = had.map_or(env!("CARGO_PKG_VERSION"), |fresh| &fresh.version);
    if numbers(&news.version) <= numbers(newest) {
        return Ok(None);
    }
    let version = news.version.clone();
    if had.is_none() {
        let _ = slint::invoke_from_event_loop(move || set(State::Loading(version)));
    }
    download(&from, &news).map(Some)
}

fn place() -> String {
    std::env::var(ELSEWHERE).ok().filter(|place| place.starts_with(HERE)).unwrap_or_else(|| FROM.into())
}

fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        Agent::config_builder()
            .https_only(!place().starts_with(HERE))
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(40)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .tls_config(unsplash::tls())
            .user_agent("squiggle")
            .build()
            .into()
    })
}

fn offline(error: ureq::Error) -> String {
    format!("Could not look for a newer version: {error}")
}

/// Takes nothing that is not exactly as expected: the names become names of files here.
fn read(text: &[u8]) -> Option<News> {
    let json: Value = serde_json::from_slice(text).ok()?;
    let word = |key: &str| json[key].as_str().map(String::from);
    let (version, file, sha256) = (word("version")?, word("file")?, word("sha256")?);
    numbers(&version)?;
    let size = json["size"].as_u64().filter(|size| (1..=MOST).contains(size))?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    let good = file == format!("Squiggle-{version}.exe") && sha256.len() == 64 && sha256.bytes().all(hex);
    good.then_some(News { version, file, size, sha256 })
}

/// "1.2.3", and nothing else.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let plain = |part: &&str| part.len() <= 6 && part.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<u32> = version.split('.').filter(plain).filter_map(|part| part.parse().ok()).collect();
    let three: [u32; 3] = parts.try_into().ok()?;
    (version == format!("{}.{}.{}", three[0], three[1], three[2])).then_some(three)
}

// ---- downloading ----

/// Newer versions, and the one before until it has ended.
fn folder() -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?;
    let folder = Path::new(&local).join("Squiggle").join("updates");
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

fn download(from: &str, news: &News) -> Result<Fresh, String> {
    let local = |error: io::Error| format!("The newer version could not be saved: {error}");
    let file = folder().map_err(local)?.join(&news.file);
    let fresh = Fresh { version: news.version.clone(), file: file.clone(), sha256: news.sha256.clone() };
    if hash(&file).is_ok_and(|hash| hash == news.sha256) {
        return Ok(fresh);
    }
    let answer = agent().get(format!("{from}{}", news.file)).call().map_err(offline)?;
    let mut body = answer.into_body().into_with_config().limit(MOST).reader();
    // Each window has its own, in case two of them download at the same time.
    let part = file.with_extension(format!("{}.part", crate::os::process_id()));
    let result = (|| {
        let mut out = File::create(&part).map_err(local)?;
        let read = io::copy(&mut body, &mut out).map_err(|error| offline(ureq::Error::Io(error)))?;
        out.sync_all().map_err(local)?;
        drop(out);
        if read != news.size || hash(&part).map_err(local)? != news.sha256 {
            return Err("The newer version did not arrive whole, so it is not used".into());
        }
        fs::rename(&part, &file).map_err(local)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result.map(|()| fresh)
}

fn hash(path: &Path) -> io::Result<String> {
    let (mut file, mut hasher, mut part) = (File::open(path)?, Sha256::new(), vec![0; 256 * 1024]);
    loop {
        match file.read(&mut part)? {
            0 => break,
            size => hasher.update(&part[..size]),
        }
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// What is left of earlier changes. What another window still runs stays until later.
fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(beside(&exe));
    }
    let Ok(files) = folder().and_then(fs::read_dir) else { return };
    for file in files.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let version = name.strip_prefix("Squiggle-").and_then(|name| name.strip_suffix(".exe"));
        let newer = version.and_then(numbers) > numbers(env!("CARGO_PKG_VERSION"));
        // A download of another window may be on its way.
        let fresh = file.metadata().and_then(|data| data.modified()).is_ok_and(|when| {
            when.elapsed().is_ok_and(|age| age < Duration::from_secs(60 * 60))
        });
        if !newer && !(name.ends_with(".part") && fresh) {
            let _ = fs::remove_file(file.path());
        }
    }
}

// ---- changing ----

fn beside(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

/// Puts the newer version in the place of this one, starts it, and ends this one.
fn install() {
    let State::Ready(fresh) = STATE.with_borrow(State::clone) else { return };
    if !save_and_wait() {
        return say("Your notes could not be saved, so Squiggle stays open");
    }
    workspace::settle();
    let result = std::env::current_exe().map_err(|error| error.to_string()).and_then(|exe| {
        let old = swap(&exe, &fresh)?;
        let started = spaces::again(&exe).and_then(|mut command| command.spawn());
        if let Err(error) = started {
            put_back(&exe, &old);
            return Err(format!("the newer version does not start: {error}"));
        }
        win::set_installed_version(&exe, &fresh.version);
        Ok(())
    });
    match result {
        Ok(()) => drop(slint::quit_event_loop()),
        Err(why) => {
            let why = format!("Squiggle could not be updated: {why}");
            say(&why);
            // Without a page on the screen there is no message. The settings have it, too.
            set(State::Problem(why));
        }
    }
}

/// Windows lets nobody write to a program that runs, but it may get another name or folder.
/// Returns where the one before is.
fn swap(exe: &Path, fresh: &Fresh) -> Result<PathBuf, String> {
    let text = |error: io::Error| error.to_string();
    if hash(&fresh.file).map_err(text)? != fresh.sha256 {
        return Err("the downloaded file was changed".into());
    }
    let away = folder().map_err(text)?.join(format!("before-{}.exe", crate::os::process_id()));
    let _ = fs::remove_file(&away);
    // Another drive is no place to move a running program to.
    let old = match fs::rename(exe, &away) {
        Ok(()) => away,
        Err(_) => {
            let old = beside(exe);
            let _ = fs::remove_file(&old);
            fs::rename(exe, &old).map_err(text)?;
            old
        }
    };
    let copied = copy(&fresh.file, exe).and_then(|()| hash(exe));
    match copied {
        Ok(hash) if hash == fresh.sha256 => Ok(old),
        other => {
            put_back(exe, &old);
            Err(other.map_or_else(text, |_| "the copy is damaged".into()))
        }
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut out = File::create(to)?;
    io::copy(&mut File::open(from)?, &mut out)?;
    out.flush()?;
    out.sync_all()
}

fn put_back(exe: &Path, old: &Path) {
    let _ = fs::remove_file(exe);
    let _ = fs::rename(old, exe);
}
