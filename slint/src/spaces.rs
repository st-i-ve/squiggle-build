//! The workspaces: where each one is, going from one to another, and their pictures. The list
//! itself is notes-model/src/spaces.rs, the drawing ui/spaces.slint.
//!
//! Each has a folder of its own, laid out like the first one, and a process of this program only
//! ever has one of them. Going to another one starts the program again on that folder: this one
//! stays on the screen until the new one says that it is there. So nothing in memory can end up in
//! the wrong workspace.
//!
//! In the first folder, for all of them: `spaces.json`, `pictures\`, `account.json` and
//! `settings.json`.

use crate::os::OnDisk;
use std::cell::{Cell, RefCell};
use crate::os::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::channel;
use crate::os::thread;
use std::time::Duration;

use notes_model::library::{Library, new_uid};
use notes_model::spaces::{HOME, Space, Spaces, is_id, letter};
use serde_json::{Value, json};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, PhysicalPosition, PhysicalSize, Timer};

use crate::ui::{Account, App, SpaceItem, SpacesUi};
use crate::{login, media, save_and_wait, say, store, to_image, welcome, with_app, workspace};

const LIST: &str = "spaces.json";
const FOLDERS: &str = "workspaces";
const PICTURES: &str = "pictures";
/// Pictures are kept this large: twice the size of the largest place for one, on a sharp screen.
const PICTURE: u32 = 256;
/// How long the new window may take. A slow disk with many pages needs a few seconds.
const PATIENCE: Duration = Duration::from_secs(30);
/// From the first frame of the new window until the old one goes, so that nothing shines through.
const SETTLE: Duration = Duration::from_millis(80);
const READY: &str = "ready";

/// The workspace of this process, and the renderer it draws with.
static HERE: OnceLock<String> = OnceLock::new();
static RENDERER: OnceLock<String> = OnceLock::new();

thread_local! {
    /// Another window waits to hear that this one is there.
    static AWAITED: Cell<bool> = const { Cell::new(false) };
    /// The other window filled the screen.
    static LARGE: Cell<bool> = const { Cell::new(false) };
    static OPENING: Cell<bool> = const { Cell::new(false) };
    /// The workspace that the open question is about.
    static ASKED: RefCell<Option<String>> = const { RefCell::new(None) };
}

// ---- folders ----

/// The program's own folder, which is also the first workspace.
pub fn home() -> io::Result<PathBuf> {
    let base = crate::os::app_data().map_err(io::Error::other)?;
    Ok(base.join("notes-speedtest-slint"))
}

/// `None` for anything that is not the id of a workspace.
fn folder(id: &str) -> Option<PathBuf> {
    let home = home().ok().filter(|_| is_id(id))?;
    Some(if id == HOME { home } else { home.join(FOLDERS).join(id) })
}

/// The one that this window shows.
pub fn here() -> &'static str {
    HERE.get().map_or(HOME, String::as_str)
}

/// A name for something that is kept with the settings of all, but belongs to this workspace.
pub fn own_key(name: &str) -> String {
    if here() == HOME { name.into() } else { format!("{name}-{}", here()) }
}

pub fn set_renderer(name: &str) {
    let _ = RENDERER.set(name.into());
}

// ---- the list ----

fn load() -> Spaces {
    let Ok(home) = home() else { return Spaces::default() };
    let file = home.join(LIST);
    let mut spaces = match fs::read_to_string(&file) {
        Ok(json) => Spaces::from_json(json.trim_start_matches('\u{feff}')).unwrap_or_else(|_| {
            let _ = fs::copy(&file, home.join("spaces.bad.json"));
            Spaces::default()
        }),
        Err(_) => Spaces::default(),
    };
    // A list that was lost must not hide notes that are still there.
    if let Ok(entries) = fs::read_dir(home.join(FOLDERS)) {
        let folders = entries.flatten().filter(|entry| entry.path().is_a_folder());
        spaces.adopt(folders.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect());
    }
    spaces
}

/// Reads the list, changes it and writes it. Two windows can be open, so it is never kept.
fn change<R>(f: impl FnOnce(&mut Spaces) -> R) -> Result<R, String> {
    let run = || -> io::Result<R> {
        let home = home()?;
        fs::create_dir_all(&home)?;
        let mut spaces = load();
        let before = spaces.clone();
        let result = f(&mut spaces);
        if spaces != before {
            store::write(&home.join(LIST), &spaces.to_json())?;
        }
        Ok(result)
    };
    run().map_err(|error| format!("The list of workspaces could not be saved: {error}"))
}

// ---- the start ----

/// What the window before this one hands over.
#[derive(Default)]
pub struct Handed {
    /// The password as it is stored, if that window was past the login page.
    unlocked: Option<String>,
    /// Left, top, width and height.
    place: Option<[i32; 4]>,
    large: bool,
}

/// Reads what the other window wrote. It comes through a pipe, which no other program can read.
pub fn receive() -> Handed {
    let json: Value = serde_json::from_str(&crate::win::handed()).unwrap_or_default();
    let numbers: Vec<i32> =
        json["place"].as_array().into_iter().flatten().filter_map(|n| n.as_i64().map(|n| n as i32)).collect();
    AWAITED.set(!crate::win::in_browser());
    LARGE.set(json["large"] == true);
    Handed {
        unlocked: json["unlocked"].as_str().map(String::from),
        place: numbers.try_into().ok(),
        large: json["large"] == true,
    }
}

impl Handed {
    /// Whether the password was already given, in the window before.
    pub fn is_unlocked(&self) -> bool {
        let known = home().ok().and_then(|home| login::stored(&home));
        known.is_some() && known == self.unlocked
    }

    /// Puts the window where the other one is.
    pub fn place(&self, app: &App) {
        if crate::win::in_browser() {
            return;
        }
        let window = app.window();
        if let Some([x, y, w, h]) = self.place {
            window.set_position(PhysicalPosition::new(x, y));
            window.set_size(PhysicalSize::new(w.max(1) as u32, h.max(1) as u32));
        }
        window.set_maximized(self.large);
    }
}

/// How many workspaces there are beside this one, the removed ones too.
#[cfg(target_family = "wasm")]
pub fn others() -> usize {
    let spaces = load();
    spaces.shown().chain(spaces.removed()).filter(|space| space.id != here()).count()
}

/// Opens the notes of the workspace `asked` for, or of the one that was open last.
pub fn open(asked: Option<&str>) -> store::Found {
    let failed = |message: String| store::Found { message: Some(format!("Not saving: {message}")), ..Default::default() };
    let spaces = load();
    let mut id = asked.unwrap_or(spaces.current()).to_string();
    let mut lost = None;
    // An empty folder in place of one that is gone would look as if the notes were deleted.
    let there = |id: &str| id == HOME || (spaces.get(id).is_some() && folder(id).is_some_and(|dir| dir.is_a_folder()));
    if !there(&id) {
        if asked.is_some() {
            return failed("the folder of this workspace is gone".into());
        }
        let name = spaces.get(&id).map_or("", |space| &space.name);
        lost = Some(format!("The folder of the workspace \"{name}\" is gone, so this is the first one"));
        id = HOME.into();
    }
    let Some(dir) = folder(&id) else { return failed(home().map_or_else(|error| error.to_string(), |_| "there is no such workspace".into())) };
    let _ = HERE.set(id);
    let mut found = store::open(dir);
    if found.message.is_none() {
        found.message = lost;
    }
    found
}

/// The notes of this window are open: the next start opens them again.
pub fn opened() {
    if with_folder() {
        let _ = change(|spaces| spaces.set_current(here()));
    }
    show();
}

/// Whether this session has its notes, and saves them.
fn with_folder() -> bool {
    workspace::folder().is_some()
}

/// Called before each frame. After the first one the other window can go.
pub fn drawn() {
    if AWAITED.replace(false) {
        Timer::single_shot(Duration::ZERO, || {
            with_app(|app| {
                // A window gets its size when it is first shown, and is not maximised after that.
                if LARGE.get() && !app.window().is_maximized() {
                    app.window().set_maximized(true);
                }
                app.window().with_winit_window(|window| window.focus_window());
            });
            Timer::single_shot(SETTLE, || tell(READY));
        });
    }
}

/// Tells the window before this one.
pub fn tell(text: &str) {
    let mut out = io::stdout();
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
}

// ---- going to another one ----

/// Saves, starts the program on the other workspace, and ends this one once that is on the screen.
fn go(id: &str) {
    if id == here() || OPENING.get() {
        return;
    }
    let spaces = load();
    let Some(space) = spaces.get(id).filter(|space| !space.removed) else { return };
    if !save_and_wait() {
        return say("Your notes could not be saved, so this workspace stays open");
    }
    workspace::settle();
    // Only a window that is past the password itself may open another one past it.
    let unlocked = home().ok().filter(|_| with_folder()).and_then(|home| login::stored(&home));
    let handed = with_app(|app| {
        let window = app.window();
        let (at, size) = (window.position(), window.size());
        let ui = app.global::<SpacesUi>();
        ui.set_opening_item(item(space));
        ui.set_opening(true);
        json!({
            "unlocked": unlocked,
            "large": window.is_maximized(),
            "place": if window.is_maximized() { None } else { Some([at.x, at.y, size.width as i32, size.height as i32]) },
        })
    });
    let Some(handed) = handed else { return };
    OPENING.set(true);
    let (id, name) = (id.to_string(), space.name.clone());
    if crate::win::in_browser() {
        return crate::win::open_space(&id, &handed.to_string());
    }
    thread::spawn(move || {
        let result = start(&id, &handed.to_string());
        let _ = slint::invoke_from_event_loop(move || arrived(&name, result));
    });
}

/// The same workspace in a new process, which waits until this one has ended.
pub fn again(exe: &Path) -> io::Result<Command> {
    let mut command = Command::new(exe);
    command.args(["--after", &crate::os::process_id().to_string()]);
    if let Some(id) = HERE.get() {
        command.args(["--space", id]);
    }
    if let Some(renderer) = RENDERER.get() {
        command.args(["--renderer", renderer]);
    }
    Ok(command)
}

/// Starts the other window and waits until it is there.
fn start(id: &str, handed: &str) -> Result<(), String> {
    let mut command = Command::new(std::env::current_exe().map_err(|error| error.to_string())?);
    command.args(["--space", id, "--handed", "yes"]);
    if let Some(renderer) = RENDERER.get() {
        command.args(["--renderer", renderer]);
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    crate::win::let_to_front(child.id());
    let answer = talk(&mut child, handed);
    if answer.is_err() {
        // It has shown nothing yet, or it hangs.
        let _ = child.kill();
        let _ = child.wait();
    }
    answer
}

fn talk(child: &mut Child, handed: &str) -> Result<(), String> {
    let mut input = child.stdin.take().ok_or("no way to talk to it")?;
    writeln!(input, "{handed}").map_err(|error| error.to_string())?;
    drop(input);
    let output = child.stdout.take().ok_or("no way to hear from it")?;
    let (tell, told) = channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(output).read_line(&mut line);
        let _ = tell.send(line);
    });
    match told.recv_timeout(PATIENCE) {
        Ok(line) if line.trim() == READY => Ok(()),
        Ok(line) if line.trim().is_empty() => Err("it ended without a word".into()),
        Ok(line) => Err(line.trim().to_string()),
        Err(_) => Err("it took too long".into()),
    }
}

fn arrived(name: &str, result: Result<(), String>) {
    OPENING.set(false);
    let stay = |message: &str| {
        with_app(|app| app.global::<SpacesUi>().set_opening(false));
        crate::focus_page();
        say(message);
    };
    match result {
        // Syncing can have brought something in the meantime.
        Ok(()) if save_and_wait() => drop(slint::quit_event_loop()),
        Ok(()) => stay("Something here could not be saved, so this window stays open too"),
        Err(error) => stay(&format!("\"{name}\" did not open: {error}")),
    }
}

// ---- what the user does ----

/// Makes a workspace and goes there.
fn create(name: &str) {
    let id = new_uid();
    let made = folder(&id)
        .ok_or_else(|| "Windows gave no folder for app data".to_string())
        .and_then(|dir| fs::create_dir_all(dir.join("pages")).map_err(|error| error.to_string()))
        // The folder is found by `load` already, under a name that was made up.
        .and_then(|()| change(|spaces| if !spaces.add(&id, name) { spaces.rename(&id, name) }));
    match made {
        Ok(()) => {
            show();
            go(&id);
        }
        Err(error) => say(&format!("The workspace could not be made: {error}")),
    }
}

pub fn rename(name: &str) {
    if let Err(error) = change(|spaces| spaces.rename(here(), name)) {
        say(&error);
    }
    show();
}

pub fn set_removed(id: &str, removed: bool) {
    if id == here() {
        return;
    }
    if let Err(error) = change(|spaces| spaces.set_removed(id, removed)) {
        say(&error);
    }
    show();
}

/// Asks before the folder of a workspace is deleted.
pub fn ask_delete(id: &str) {
    let spaces = load();
    let Some(space) = spaces.get(id).filter(|space| space.removed && id != here()) else { return };
    let text = format!(
        "{} and all pictures and files in it will be deleted from {}. This cannot be undone.",
        match pages(id) {
            Some(1) => "Its page".to_string(),
            Some(count) => format!("Its {count} pages"),
            None => "Everything in it".to_string(),
        },
        crate::os::here("this PC", "this browser"),
    );
    ASKED.set(Some(id.to_string()));
    with_app(|app| {
        app.set_confirm_title(format!("Delete \"{}\" for good?", space.name).into());
        app.set_confirm_text(text.into());
        app.invoke_ask_confirm();
    });
}

/// Another question is asked, or this one was answered with no.
pub fn forget_asked() {
    ASKED.set(None);
}

/// The answer was yes. Returns false if the question was about something else.
pub fn confirmed() -> bool {
    let Some(id) = ASKED.take() else { return false };
    thread::spawn(move || {
        let result = delete(&id);
        let _ = slint::invoke_from_event_loop(move || {
            if let Err(error) = result {
                say(&format!("Not deleted: {error}"));
            }
            show();
            workspace::settings::refresh();
        });
    });
    true
}

fn delete(id: &str) -> Result<(), String> {
    let spaces = load();
    let space = spaces.get(id).filter(|space| space.removed && id != HOME && id != here());
    let space = space.ok_or("it is not among the removed ones")?;
    let dir = folder(id).ok_or("its folder is unknown")?;
    if dir.is_a_folder() {
        if store::is_open(&dir) {
            return Err("it is open in another window".into());
        }
        fs::remove_dir_all(&dir).map_err(|error| format!("Windows did not let go of a file in it ({error})"))?;
    }
    drop_picture(&space.picture);
    change(|spaces| spaces.forget(id)).map(drop)
}

/// " Work" for the name of a file about this workspace. "" for the first one.
pub fn file_part() -> String {
    if here() == HOME {
        return String::new();
    }
    let name = load().get(here()).map_or(String::new(), |space| space.name.clone());
    let plain: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    format!(" {}", plain.trim()).trim_end().to_string()
}

// ---- pictures ----

fn picture_path(file: &str) -> Option<PathBuf> {
    media::kept_path(&home().ok()?.join(PICTURES), file)
}

fn picture(file: &str) -> Option<Image> {
    let (pixels, _) = media::read_picture(&picture_path(file)?)?;
    Some(to_image(&pixels))
}

fn drop_picture(file: &str) {
    if let Some(path) = picture_path(file) {
        let _ = fs::remove_file(path); // Our own small copy.
    }
}

/// Asks for a picture: for the user, or for the workspace of this window.
pub fn choose_picture(person: bool) {
    media::chosen(true, move |from| {
        let kept = keep_picture(&from);
        let _ = slint::invoke_from_event_loop(move || match kept {
            Ok(file) => set_picture(person, &file),
            Err(error) => say(&error),
        });
    });
}

/// Keeps the middle of a picture, as a small square. Returns the name of the file.
fn keep_picture(from: &Path) -> Result<String, String> {
    let png = media::square(from, PICTURE).ok_or("This is not a picture that Squiggle can read")?;
    let run = || -> io::Result<String> {
        let dir = home()?.join(PICTURES);
        fs::create_dir_all(&dir)?;
        let file = format!("{}.png", new_uid());
        fs::write(dir.join(&file), png)?;
        Ok(file)
    };
    run().map_err(|error| format!("The picture could not be kept: {error}"))
}

/// "": none.
pub fn set_picture(person: bool, file: &str) {
    let before = change(|spaces| {
        if person {
            std::mem::replace(&mut spaces.person, file.into())
        } else {
            spaces.set_picture(here(), file)
        }
    });
    match before {
        Ok(before) => drop_picture(&before),
        Err(error) => {
            drop_picture(file);
            say(&error);
        }
    }
    show();
    workspace::settings::refresh();
}

// ---- the screen ----

fn item(space: &Space) -> SpaceItem {
    let picture = picture(&space.picture);
    SpaceItem {
        id: space.id.as_str().into(),
        name: space.name.as_str().into(),
        letter: letter(&space.name).into(),
        pictured: picture.is_some(),
        picture: picture.unwrap_or_default(),
        current: space.id == here(),
    }
}

/// How many pages one has, without those in the Trash.
pub fn pages(id: &str) -> Option<usize> {
    let json = fs::read_to_string(folder(id)?.join("library.json")).ok()?;
    let library = Library::from_json(&json).ok()?;
    Some(library.pages().iter().filter(|page| !library.in_trash(page.id)).count())
}

/// Those in the menu, and those that were removed.
pub fn items() -> (Vec<SpaceItem>, Vec<SpaceItem>) {
    let spaces = load();
    (spaces.shown().map(item).collect(), spaces.removed().map(item).collect())
}

/// Brings the foot of the sidebar, its menu and the user's picture up to date.
pub fn show() {
    let spaces = load();
    let own = spaces.get(here()).map(item).unwrap_or_default();
    let list: Vec<SpaceItem> = spaces.shown().map(item).collect();
    let person = picture(&spaces.person);
    with_app(|app| {
        let ui = app.global::<SpacesUi>();
        ui.set_own(own);
        ui.set_items(list.as_slice().into());
        let account = app.global::<Account>();
        account.set_pictured(person.is_some());
        account.set_picture(person.unwrap_or_default());
    });
    welcome::show_account();
}

pub fn connect(app: &App) {
    let ui = app.global::<SpacesUi>();
    ui.on_open(|id| go(&id));
    ui.on_create(|name| create(&name));
    ui.on_letter_of(|name| letter(&name).into());
}

pub fn run(name: &str) -> bool {
    match name {
        "new-space" => {
            workspace::open_overlay("new-space");
            true
        }
        _ => false,
    }
}
