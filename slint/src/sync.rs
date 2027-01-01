//! Syncing with the user's own server. Off until somebody enters an address and a token.
//!
//! One thread does all of it: see `notes_sync::engine`. It reads the saved files, so typing never
//! waits for it. What is in memory, the page list and the open pages, changes on the thread of
//! the window: see `take`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_family = "wasm")]
use std::sync::mpsc::TryRecvError;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::os::Instant;

use notes_sync::client::{Client, Fail};
#[cfg(not(target_family = "wasm"))]
use notes_sync::client::Door;
use notes_sync::engine::{Engine, Incoming, Outcome, Report};
use notes_sync::folder::{Folder, Live, OpenPages, meta_value, page_file, page_value};
#[cfg(not(target_family = "wasm"))]
use notes_sync::handshake::{Inside, May, clean_email};
use notes_sync::merge::{is_gone, rebase};
use notes_sync::proto::Hello;
use notes_sync::{Key, Kind, files};
use serde_json::{Map, Value, json};
use slint::{ComponentHandle, ModelRc};

#[cfg(not(target_family = "wasm"))]
use crate::login;
use crate::pagetools;
use crate::shell::Shell;
use crate::ui::{App, Host, PastVersion, SyncState, SyncUi};

/// Inside the notes folder: what the engine remembers, and the address and token.
const OWN: &str = "sync";
const PAUSE: u64 = 5;
/// Fewer things than this are over before anybody could read how many they are.
const WORTH_COUNTING: usize = 40;
const COUNT_EVERY: Duration = Duration::from_millis(200);
/// The sign in the header turns at least this long, or it would only flicker.
const TURNS: Duration = Duration::from_millis(900);

/// Only one thread syncs, also while an old one is still ending.
#[cfg(not(target_family = "wasm"))]
static TURN: Mutex<()> = Mutex::new(());

thread_local! {
    static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
}

struct Worker {
    /// True: the user asked. False: something was saved.
    wake: Sender<bool>,
    stop: Arc<AtomicBool>,
}

#[derive(Clone)]
struct Server {
    address: String,
    token: String,
}

fn server_file(folder: &Path) -> PathBuf {
    folder.join(OWN).join("server.json")
}

fn read_server(folder: &Path) -> Option<Server> {
    let json: Value = serde_json::from_slice(&crate::os::fs::read(server_file(folder)).ok()?).ok()?;
    let text = |key: &str| json[key].as_str().map(String::from);
    Some(Server { address: text("address")?, token: text("token")? })
}

/// Whether the notes in this folder are synced.
pub fn is_joined(folder: &Path) -> bool {
    read_server(folder).is_some()
}

fn folder() -> Option<PathBuf> {
    crate::with_shell(|shell| shell.folder()).flatten()
}

/// Runs on the thread of the window.
fn on_window(f: impl FnOnce(&SyncUi) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        crate::with_app(|app| f(&app.global::<SyncUi>()));
    });
}

// ---- hooks ----

pub fn connect(app: &App) {
    let sync = app.global::<SyncUi>();
    sync.on_join(|address, email, password, code| {
        #[cfg(not(target_family = "wasm"))]
        if !email.trim().is_empty() {
            let (address, email) = (address.to_string(), email.to_string());
            return join_with(Typed { address, code: code.into(), email, password: password.into() });
        }
        let _ = (email, code);
        join(address.into(), password.into());
    });
    sync.on_leave(leave);
    sync.on_now(|| wake(true));
    sync.on_show_version(|version| look_at(version, false));
    sync.on_restore_version(|version| look_at(version, true));
    sync.on_load_history(load_history);
}

pub fn opened() {
    if let Some(server) = folder().and_then(|folder| read_server(&folder)) {
        start(server);
    }
}

pub fn saved() {
    wake(false);
}

pub fn run(name: &str, page: u32) {
    if name == "sync-now" {
        return wake(true);
    }
    if name == "history" {
        crate::act(|shell| shell.open_page(page as i32));
    }
    let known = folder().and_then(|folder| read_server(&folder));
    crate::with_app(|app| {
        let (host, sync) = (app.global::<Host>(), app.global::<SyncUi>());
        if name == "history" && known.is_some() {
            if host.get_panel() != "history" {
                host.invoke_toggle_panel("history".into());
            }
            return;
        }
        sync.set_problem("".into());
        sync.set_new_server(false);
        sync.set_address(known.map_or_else(crate::win::own_server, |server| server.address).into());
        host.set_overlay("sync".into());
    });
}

fn wake(asked: bool) {
    WORKER.with_borrow(|worker| {
        if let Some(worker) = worker {
            let _ = worker.wake.send(asked);
        }
    });
}

// ---- on and off ----

/// Tries the address and the token, and only then keeps them.
fn join(address: String, token: String) {
    let Some(folder) = folder() else { return };
    // An empty field means the token that is known.
    let token = match read_server(&folder) {
        Some(known) if token.trim().is_empty() => known.token,
        _ => token.trim().to_string(),
    };
    asking();
    aside!({
        let result = answer!(try_out(&folder, &address, &token));
        let _ = slint::invoke_from_event_loop(move || joined(result, false));
    });
}

#[cfg(not(target_family = "wasm"))]
fn join_with(typed: Typed) {
    let Some(folder) = folder() else { return };
    let home = crate::account_folder();
    asking();
    aside!({
        let result = join_account(&folder, home.as_deref(), &typed);
        let _ = slint::invoke_from_event_loop(move || {
            let wants_code = result.as_ref().is_err_and(|stop| stop.field == "code");
            joined(result.map_err(|stop| stop.why), wants_code);
        });
    });
}

fn asking() {
    crate::with_app(|app| {
        let sync = app.global::<SyncUi>();
        sync.set_problem("".into());
        sync.set_busy(true);
    });
}

fn joined(result: Result<Server, String>, wants_code: bool) {
    let server = result.as_ref().ok().cloned();
    crate::with_app(|app| {
        let sync = app.global::<SyncUi>();
        sync.set_busy(false);
        sync.set_new_server(wants_code);
        if let Err(why) = result {
            sync.set_problem(why.into());
        }
    });
    if let Some(server) = server {
        start(server);
    }
}

#[cfg(not(target_family = "wasm"))]
fn try_out(folder: &Path, address: &str, token: &str) -> Result<Server, String> {
    let hello = Client::new(address, token)?.hello();
    keep_server(folder, address, token, hello)
}

#[cfg(target_family = "wasm")]
async fn try_out(folder: &Path, address: &str, token: &str) -> Result<Server, String> {
    let hello = Client::new(address, token)?.hello().await;
    keep_server(folder, address, token, hello)
}

fn keep_server(folder: &Path, address: &str, token: &str, hello: Result<Hello, Fail>) -> Result<Server, String> {
    let hello = hello.map_err(|fail| fail.to_string())?;
    if hello.read_only {
        return Err("This token may only read. The app needs one that may write, too".into());
    }
    let json = json!({ "address": address.trim(), "token": token });
    files::write(&server_file(folder), &json.to_string())
        .map_err(|error| format!("The address could not be saved: {error}"))?;
    Ok(Server { address: address.trim().into(), token: token.into() })
}

fn leave() {
    stop();
    if let Some(folder) = folder() {
        // What the engine remembers stays: whoever joins again goes on from there.
        let _ = crate::os::fs::remove_file(server_file(&folder));
    }
    crate::with_app(|app| {
        let sync = app.global::<SyncUi>();
        sync.set_on(false);
        sync.set_moving(false);
        sync.set_state(SyncState::Off);
        sync.set_line("".into());
        sync.set_address("".into());
    });
}

fn stop() {
    if let Some(worker) = WORKER.take() {
        worker.stop.store(true, Ordering::SeqCst);
    }
}

fn start(server: Server) {
    stop();
    let from_shell = crate::with_shell(|shell| (shell.folder(), shell.open_pages()));
    let Some((Some(folder), Some(open))) = from_shell else { return };
    let (wake, woken) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    crate::with_app(|app| {
        let sync = app.global::<SyncUi>();
        sync.set_on(true);
        sync.set_moving(false);
        sync.set_address(server.address.as_str().into());
        sync.set_state(SyncState::Waiting);
        sync.set_line("Connecting".into());
    });
    let worker = Worker { wake, stop: stop.clone() };
    #[cfg(target_family = "wasm")]
    {
        WORKER.set(Some(worker));
        wasm_bindgen_futures::spawn_local(async move { work(&server, &folder, open, &stop, &woken).await });
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let started = crate::os::thread::Builder::new()
            .name("sync".into())
            .spawn(move || work(&server, &folder, open, &stop, &woken));
        if started.is_ok() {
            WORKER.set(Some(worker));
        }
    }
}

// ---- a browser that logs in ----

/// On the button of the question before it.
#[cfg(target_family = "wasm")]
pub const LOG_OUT: &str = "Log out";
/// How long logging out waits until everything is on the server.
#[cfg(target_family = "wasm")]
const LAST_ROUND: Duration = Duration::from_secs(20);

#[cfg(target_family = "wasm")]
thread_local! {
    /// When the last round began after which nothing was left to send.
    static IN_STEP: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The notes of the server, into a folder that has none yet and that nobody has open.
struct Bring {
    list: PathBuf,
    library: notes_model::library::Library,
    counted: Instant,
}

impl Live for Bring {
    fn put(&mut self, token: &str, batch: &[Incoming]) -> Outcome {
        for Incoming { key, now, .. } in batch {
            if key.kind != Kind::Meta || is_gone(now) {
                continue;
            }
            let text = |name: &str| now[name].as_str().map(String::from);
            let place = now["place"].as_i64().unwrap_or(0);
            let title = text("title").unwrap_or_default();
            self.library.put(&key.id, title, text("icon"), text("parent"), now["trashed"] == true, place);
        }
        self.library.have_put();
        self.library.sync = token.into();
        match files::write(&self.list, &self.library.to_json()) {
            Ok(()) => Outcome::Saved,
            Err(_) => Outcome::NotNow,
        }
    }

    fn arrived(&mut self, _: &[String]) {}

    fn progress(&mut self, done: usize, of: usize) {
        if of == 0 || self.counted.elapsed() < COUNT_EVERY {
            return;
        }
        self.counted = Instant::now();
        // Every page is two things: its text and its place in the list.
        say_progress(&format!("Bringing your notes: {} of {}", grouped(done / 2), grouped(of / 2)));
    }
}

fn say_progress(text: &str) {
    let text = text.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        crate::with_app(|app| app.global::<crate::ui::Login>().set_progress(text.into()));
    });
}

/// Asks the server for a token of this browser's own and brings the notes. Pictures and files come
/// later, while the notes are open. Returns the name, or what is wrong and whether it is the
/// password.
#[cfg(target_family = "wasm")]
pub async fn log_in(email: &str, password: &str) -> Result<String, (String, bool)> {
    use notes_sync::client::Here;
    use notes_sync::handshake;
    let folder = crate::storage().ok_or(("This browser keeps nothing, so it cannot have your notes".to_string(), false))?;
    let other = |why: String| (why, false);
    let email = handshake::clean_email(email).map_err(other)?;
    // From a time when the page was closed halfway.
    if let Some(old) = read_server(&folder).and_then(|old| Client::new(&old.address, &old.token).ok()) {
        let _ = old.log_out().await;
    }
    let inside = handshake::log_in(&Here, &email, password, Some(&crate::win::browser_name())).await;
    let inside = inside.map_err(|fail| (fail.to_string(), matches!(fail, Fail::Denied(_))))?;
    say_progress("Bringing your notes");
    let server = try_out(&folder, &crate::win::own_server(), &inside.token).await.map_err(other)?;
    let mut client = Client::new(&server.address, &server.token).map_err(other)?;
    if let Err(why) = bring(&folder, &mut client).await {
        let _ = client.log_out().await;
        let _ = crate::os::fs::remove_file(server_file(&folder));
        return Err(other(format!("Your notes did not come: {why}")));
    }
    // What the PC put in for its other devices: see `luggage`.
    let luggage: Value = serde_json::from_slice(&inside.luggage).unwrap_or_default();
    Ok(luggage["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(&email).to_string())
}

#[cfg(target_family = "wasm")]
async fn bring(folder: &Path, client: &mut Client) -> Result<(), String> {
    let list = folder.join("library.json");
    let known = crate::os::fs::read_to_string(&list).ok();
    let library = known.and_then(|json| notes_model::library::Library::from_json(&json).ok()).unwrap_or_default();
    let live = Bring { list, library, counted: Instant::now() };
    let mut host = Folder::new(folder, OpenPages::default(), live);
    let mut engine = Engine::open(&folder.join(OWN), "app");
    engine.without_files = true;
    for _ in 0..5 {
        match engine.slow_round(&mut host, client).await {
            Ok(report) if report.waiting == 0 => return Ok(()),
            // What does not fit here does not fit later either, and is said there.
            Ok(report) if !report.problems.is_empty() => return Ok(()),
            Ok(_) | Err(Fail::OtherServer) => {}
            Err(fail) => return Err(fail.to_string()),
        }
    }
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
fn bring(folder: &Path, client: &mut Client) -> Result<(), String> {
    let list = folder.join("library.json");
    let known = crate::os::fs::read_to_string(&list).ok();
    let library = known.and_then(|json| notes_model::library::Library::from_json(&json).ok()).unwrap_or_default();
    let live = Bring { list, library, counted: Instant::now() };
    let mut host = Folder::new(folder, OpenPages::default(), live);
    let mut engine = Engine::open(&folder.join(OWN), "app");
    engine.without_files = true;
    for _ in 0..5 {
        match engine.round(&mut host, client) {
            Ok(report) if report.waiting == 0 => return Ok(()),
            // What does not fit here does not fit later either, and is said there.
            Ok(report) if !report.problems.is_empty() => return Ok(()),
            Ok(_) | Err(Fail::OtherServer) => {}
            Err(fail) => return Err(fail.to_string()),
        }
    }
    Ok(())
}

/// What a new device finds when it opens the account. Only the password opens it.
#[cfg(not(target_family = "wasm"))]
fn luggage(name: &str) -> Vec<u8> {
    json!({ "name": name }).to_string().into_bytes()
}

#[cfg(not(target_family = "wasm"))]
fn device_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into())
}

/// What is typed on the login page of a new PC.
#[cfg(not(target_family = "wasm"))]
pub struct Typed {
    pub address: String,
    pub code: String,
    pub email: String,
    pub password: String,
}

/// Why it did not work, and which field it is about.
#[cfg(not(target_family = "wasm"))]
pub struct Stop {
    pub field: &'static str,
    pub why: String,
    /// The server says that the email or the password is wrong.
    pub denied: bool,
}

/// Asks the server for a token of this device. On a server without an account, the code that it
/// shows makes one with `name`. Returns the email as it is kept, too.
#[cfg(not(target_family = "wasm"))]
fn enter(typed: &Typed, name: Option<&str>) -> Result<(Inside, String), Stop> {
    let stop = |field: &'static str| move |why: String| Stop { field, why, denied: false };
    let email = clean_email(&typed.email).map_err(stop("name"))?;
    let door = Door::new(&typed.address).map_err(stop("address"))?;
    let known = door.has_account().map_err(|fail| stop("address")(fail.to_string()))?;
    if !known {
        if typed.code.trim().is_empty() {
            return Err(stop("code")("This server is new. Type the code it shows".into()));
        }
        if typed.password.chars().count() < SHORTEST {
            return Err(stop("password")(format!("Use at least {SHORTEST} characters")));
        }
        let name = name.unwrap_or(before_at(&email));
        let made = door.set_account(May::Code(typed.code.trim()), &email, &typed.password, &luggage(name));
        made.map_err(|fail| stop("code")(fail.to_string()))?;
    }
    let inside = door.log_in(&email, &typed.password, Some(&device_name())).map_err(|fail| {
        let field = if matches!(fail, Fail::Offline(_)) { "address" } else { "password" };
        Stop { field, why: fail.to_string(), denied: matches!(fail, Fail::Denied(_)) }
    })?;
    Ok((inside, email))
}

#[cfg(not(target_family = "wasm"))]
fn before_at(email: &str) -> &str {
    email.split('@').next().unwrap_or(email)
}

/// Logs a new PC in and brings the notes into its empty folder. Returns the name and the email.
/// Takes a while.
#[cfg(not(target_family = "wasm"))]
pub fn log_in(folder: &Path, typed: &Typed) -> Result<(String, String), Stop> {
    let stop = |why: String| Stop { field: "address", why, denied: false };
    let (inside, email) = enter(typed, None)?;
    say_progress("Bringing your notes");
    let server = try_out(folder, &typed.address, &inside.token).map_err(stop)?;
    let mut client = Client::new(&server.address, &server.token).map_err(stop)?;
    if let Err(why) = bring(folder, &mut client) {
        // The next try gets a token of its own, and goes on with what is here already.
        let _ = client.log_out();
        let _ = std::fs::remove_file(server_file(folder));
        return Err(stop(format!("Your notes did not come: {why}")));
    }
    let luggage: Value = serde_json::from_slice(&inside.luggage).unwrap_or_default();
    let name = luggage["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(before_at(&email));
    Ok((name.to_string(), email))
}

/// The Sync dialog with an email and a password. If they are also the password of this PC, the two
/// are one account from now on.
#[cfg(not(target_family = "wasm"))]
fn join_account(folder: &Path, home: Option<&Path>, typed: &Typed) -> Result<Server, Stop> {
    let name = home.and_then(|home| match login::start(home) {
        login::Start::Locked { name } => Some(name),
        _ => None,
    });
    let (inside, email) = enter(typed, name.as_deref())?;
    let server = try_out(folder, &typed.address, &inside.token).map_err(|why| Stop { field: "address", why, denied: false })?;
    if let Some(home) = home
        && name.is_some()
        && login::check(home, &typed.password).unwrap_or(false)
    {
        let _ = login::set_email(home, &email);
    }
    Ok(server)
}

/// Shorter passwords are not for a server.
#[cfg(not(target_family = "wasm"))]
const SHORTEST: usize = 8;

/// Makes the account of this PC the one of its server. The password is the one of this PC, which
/// the caller has checked.
#[cfg(not(target_family = "wasm"))]
pub fn share_account(folder: &Path, name: &str, email: &str, password: &str) -> Result<String, String> {
    let email = clean_email(email)?;
    if password.chars().count() < SHORTEST {
        return Err(format!("Your password needs at least {SHORTEST} characters for this. Change it first"));
    }
    let server = read_server(folder).ok_or("Connect to your server first, under Sync")?;
    let door = Door::new(&server.address)?;
    if door.has_account().map_err(|fail| fail.to_string())? {
        // Made by another device of the same person. Then it has to be the same password.
        return match door.log_in(&email, password, None) {
            Ok(_) => Ok(email),
            Err(Fail::Denied(_)) => Err("Your server has an account with another email or password".into()),
            Err(fail) => Err(fail.to_string()),
        };
    }
    door.set_account(May::Device(&server.token), &email, password, &luggage(name)).map_err(|fail| fail.to_string())?;
    Ok(email)
}

/// The new password, for the account on the server. Neither of the two is sent.
#[cfg(not(target_family = "wasm"))]
pub fn change_password(folder: &Path, email: &str, old: &str, new: &str) -> Result<(), String> {
    if new.chars().count() < SHORTEST {
        return Err(format!("Use at least {SHORTEST} characters"));
    }
    let server = read_server(folder).ok_or("The password has to change on your server too, and it is not connected")?;
    let door = Door::new(&server.address)?;
    let failed = |fail: Fail| match fail {
        Fail::Denied(_) => "Your server has another password for this account. Nothing was changed".to_string(),
        Fail::Offline(_) => "Nothing was changed: the password has to change on your server too, and it does not answer".to_string(),
        fail => format!("Nothing was changed, because it has to change on your server too. {fail}"),
    };
    let inside = door.log_in(email, old, None).map_err(failed)?;
    door.set_account(May::Changes(&inside.token), email, new, &inside.luggage).map_err(failed)
}

/// Sends what is left and asks if that does not work, because nothing stays in this browser.
#[cfg(target_family = "wasm")]
pub fn log_out() {
    let asked = Instant::now();
    wake(true);
    crate::say("Logging out");
    wasm_bindgen_futures::spawn_local(async move {
        let sent = loop {
            if IN_STEP.get().is_some_and(|began| began >= asked) {
                break true;
            }
            let on = crate::with_app(|app| app.global::<SyncUi>().get_on()).unwrap_or(false);
            if !on || asked.elapsed() > LAST_ROUND {
                break false;
            }
            pause(Duration::from_millis(100)).await;
        };
        let alone = crate::spaces::others() == 0;
        if sent && alone {
            return leave_browser();
        }
        let why = if sent {
            "The other workspaces are only in this browser. They will be deleted."
        } else {
            "Not everything is on your server yet. What is only in this browser will be lost."
        };
        crate::with_app(|app| {
            app.set_confirm_title("Log out anyway?".into());
            app.set_confirm_text(why.into());
            app.set_confirm_action(LOG_OUT.into());
            app.invoke_ask_confirm();
        });
    });
}

/// Ends the token, deletes everything here and starts over.
#[cfg(target_family = "wasm")]
pub fn leave_browser() {
    let server = folder().and_then(|folder| read_server(&folder));
    stop();
    wasm_bindgen_futures::spawn_local(async move {
        if let Some(client) = server.and_then(|server| Client::new(&server.address, &server.token).ok()) {
            let _ = client.log_out().await;
        }
        crate::io::forget();
    });
}

// ---- the thread ----

#[cfg(not(target_family = "wasm"))]
fn work(
    server: &Server,
    folder: &Path,
    open: OpenPages,
    stop: &Arc<AtomicBool>,
    woken: &Receiver<bool>,
) {
    macro_rules! round {
        ($engine:expr, $host:expr, $client:expr) => { $engine.round($host, $client) };
    }
    macro_rules! rest {
        ($time:expr) => { crate::os::thread::sleep($time) };
    }
    macro_rules! next {
        ($woken:expr, $until:expr) => { $woken.recv_timeout($until.saturating_duration_since(Instant::now())) };
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut client = match Client::new(&server.address, &server.token) {
        Ok(client) => client,
        Err(why) => return on_window(move |sync| show(sync, SyncState::Problem, &why)),
    };
    let mut engine = Engine::open(&folder.join(OWN), "app");
    let moving = Rc::new(Cell::new(None));
    let app = Window { folder: folder.into(), stop: stop.clone(), counted: Instant::now(), moving: moving.clone() };
    let mut host = Folder::new(folder, open, app);
    let mut failed = 0;
    let mut said = None;
    while !stop.load(Ordering::SeqCst) {
        let round_began = Instant::now();
        let result = round!(engine, &mut host, &mut client);
        if let Some(since) = moving.take() {
            rest!(TURNS.saturating_sub(since.elapsed()));
            if stop.load(Ordering::SeqCst) {
                return;
            }
            on_window(|sync| sync.set_moving(false));
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let offline = matches!(result, Err(Fail::Offline(_)));
        failed = if offline { failed + 1 } else { 0 };
        let pause = match &result {
            Ok(report) if report.waiting > 0 => 2,
            Ok(_) => PAUSE,
            Err(Fail::Offline(_)) => (PAUSE << failed.min(4)).min(60),
            Err(Fail::OtherServer) => 1,
            Err(_) => 30,
        };
        let now = describe(&result);
        // A count may have taken its place.
        if said.as_ref() != Some(&now) || round_began.elapsed() > COUNT_EVERY {
            said = Some(now.clone());
            let stop = stop.clone();
            on_window(move |sync| {
                if !stop.load(Ordering::SeqCst) {
                    show(sync, now.0, &now.1);
                }
            });
        }

        let until = Instant::now() + Duration::from_secs(pause);
        loop {
            match next!(woken, until) {
                // Nobody waits for it, and more will be typed in a moment.
                Ok(false) if result.is_err() => {}
                Ok(asked) => {
                    // Whoever asks sees that it happens, also when nothing is new.
                    if asked {
                        turn(&moving, stop);
                    }
                    rest!(Duration::from_millis(if asked { 0 } else { 800 }));
                    while woken.try_recv().is_ok() {}
                    break;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[cfg(target_family = "wasm")]
async fn work(
    server: &Server,
    folder: &Path,
    open: OpenPages,
    stop: &Arc<AtomicBool>,
    woken: &Receiver<bool>,
) {
    macro_rules! round {
        ($engine:expr, $host:expr, $client:expr) => { $engine.slow_round($host, $client).await };
    }
    macro_rules! rest {
        ($time:expr) => { pause($time).await };
    }
    macro_rules! next {
        ($woken:expr, $until:expr) => { woken_by($woken, $until).await };
    }
    // The one before this may still wait for an answer.
    while BUSY.replace(true) {
        pause(Duration::from_millis(100)).await;
        if stop.load(Ordering::SeqCst) {
            return;
        }
    }
    let _busy = Busy;
    let mut client = match Client::new(&server.address, &server.token) {
        Ok(client) => client,
        Err(why) => return on_window(move |sync| show(sync, SyncState::Problem, &why)),
    };
    let mut engine = Engine::open(&folder.join(OWN), "app");
    let moving = Rc::new(Cell::new(None));
    let app = Window { folder: folder.into(), stop: stop.clone(), counted: Instant::now(), moving: moving.clone() };
    let mut host = Folder::new(folder, open, app);
    let mut failed = 0;
    let mut said = None;
    while !stop.load(Ordering::SeqCst) {
        let round_began = Instant::now();
        let result = round!(engine, &mut host, &mut client);
        if matches!(&result, Ok(report) if report.waiting == 0) {
            IN_STEP.set(Some(round_began));
        }
        if let Some(since) = moving.take() {
            rest!(TURNS.saturating_sub(since.elapsed()));
            if stop.load(Ordering::SeqCst) {
                return;
            }
            on_window(|sync| sync.set_moving(false));
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let offline = matches!(result, Err(Fail::Offline(_)));
        failed = if offline { failed + 1 } else { 0 };
        let pause = match &result {
            Ok(report) if report.waiting > 0 => 2,
            Ok(_) => PAUSE,
            Err(Fail::Offline(_)) => (PAUSE << failed.min(4)).min(60),
            Err(Fail::OtherServer) => 1,
            Err(_) => 30,
        };
        let now = describe(&result);
        // A count may have taken its place.
        if said.as_ref() != Some(&now) || round_began.elapsed() > COUNT_EVERY {
            said = Some(now.clone());
            let stop = stop.clone();
            on_window(move |sync| {
                if !stop.load(Ordering::SeqCst) {
                    show(sync, now.0, &now.1);
                }
            });
        }

        let until = Instant::now() + Duration::from_secs(pause);
        loop {
            match next!(woken, until) {
                // Nobody waits for it, and more will be typed in a moment.
                Ok(false) if result.is_err() => {}
                Ok(asked) => {
                    // Whoever asks sees that it happens, also when nothing is new.
                    if asked {
                        turn(&moving, stop);
                    }
                    rest!(Duration::from_millis(if asked { 0 } else { 800 }));
                    while woken.try_recv().is_ok() {}
                    break;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[cfg(target_family = "wasm")]
thread_local! {
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

#[cfg(target_family = "wasm")]
struct Busy;

#[cfg(target_family = "wasm")]
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.set(false);
    }
}

#[cfg(target_family = "wasm")]
async fn pause(time: Duration) {
    gloo_timers::future::TimeoutFuture::new(time.as_millis() as u32).await;
}

#[cfg(target_family = "wasm")]
async fn woken_by(woken: &Receiver<bool>, until: Instant) -> Result<bool, RecvTimeoutError> {
    loop {
        match woken.try_recv() {
            Ok(asked) => return Ok(asked),
            Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
            Err(TryRecvError::Empty) if Instant::now() >= until => return Err(RecvTimeoutError::Timeout),
            Err(TryRecvError::Empty) => pause(Duration::from_millis(200)).await,
        }
    }
}

/// The sign turns from now on.
fn turn(moving: &Cell<Option<Instant>>, stop: &Arc<AtomicBool>) {
    if moving.get().is_none() {
        moving.set(Some(Instant::now()));
        let stop = stop.clone();
        on_window(move |sync| sync.set_moving(!stop.load(Ordering::SeqCst)));
    }
}

/// 2670 as "2,670".
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn show(sync: &SyncUi, state: SyncState, line: &str) {
    sync.set_count("".into());
    sync.set_state(state);
    sync.set_line(line.into());
}

fn describe(result: &Result<Report, Fail>) -> (SyncState, String) {
    match result {
        Ok(report) => match report.problems.as_slice() {
            [] if report.waiting == 0 => (SyncState::Synced, "Synced".into()),
            [] => (SyncState::Waiting, "Syncing".into()),
            [one] => (SyncState::Problem, one.clone()),
            [one, more @ ..] => (SyncState::Problem, format!("{one}. And {} more", more.len())),
        },
        Err(Fail::Offline(_)) => {
            (SyncState::Offline, "Offline. Your changes are kept here and sent later".into())
        }
        Err(Fail::OtherServer) => (SyncState::Waiting, "Syncing".into()),
        Err(fail) => (SyncState::Problem, fail.to_string()),
    }
}

/// The running app, seen from the thread.
struct Window {
    folder: PathBuf,
    stop: Arc<AtomicBool>,
    /// When the count was shown last.
    counted: Instant,
    /// Since when the sign in the header turns in this round.
    moving: Rc<Cell<Option<Instant>>>,
}

impl Live for Window {
    fn put(&mut self, token: &str, batch: &[Incoming]) -> Outcome {
        if self.stop.load(Ordering::SeqCst) {
            return Outcome::NotNow;
        }
        let (tell, told) = channel();
        let (token, batch) = (token.to_string(), batch.to_vec());
        #[cfg(target_family = "wasm")]
        {
            // Nothing else runs here now, and saving is done at once.
            take(&token, &batch, tell);
            return told.try_recv().unwrap_or(Outcome::Unsaved);
        }
        #[cfg(not(target_family = "wasm"))]
        if slint::invoke_from_event_loop(move || take(&token, &batch, tell)).is_err() {
            return Outcome::NotNow;
        }
        // No answer in time: the token in the file will say whether it was saved.
        #[cfg(not(target_family = "wasm"))]
        told.recv_timeout(Duration::from_secs(30)).unwrap_or(Outcome::Unsaved)
    }

    fn written(&mut self, page: &str) {
        let (folder, page) = (self.folder.clone(), page.to_string());
        let _ = slint::invoke_from_event_loop(move || {
            pagetools::pages_written(folder, vec![page]);
        });
    }

    fn progress(&mut self, done: usize, of: usize) {
        turn(&self.moving, &self.stop);
        if of < WORTH_COUNTING || done >= of || self.counted.elapsed() < COUNT_EVERY {
            return;
        }
        self.counted = Instant::now();
        let stop = self.stop.clone();
        on_window(move |sync| {
            if !stop.load(Ordering::SeqCst) {
                let count = format!("{} of {}", grouped(done), grouped(of));
                show(sync, SyncState::Waiting, &format!("Syncing {count}"));
                sync.set_count(count.into());
            }
        });
    }

    fn arrived(&mut self, names: &[String]) {
        let names = names.to_vec();
        let _ = slint::invoke_from_event_loop(move || {
            crate::with_editor(|editor| editor.files_arrived(&names));
            if crate::page_icon::files_arrived(&names) {
                crate::with_shell(crate::shell::Shell::show_sidebar);
            }
        });
    }
}

/// On the thread of the window: takes over what came, together with what was typed since, and
/// saves it.
fn take(token: &str, batch: &[Incoming], tell: Sender<Outcome>) {
    let taken = crate::with_shell(|shell| {
        let pages = batch.first().is_some_and(|incoming| incoming.key.kind == Kind::Page);
        let taken = if pages { take_page(shell, token, batch) } else { take_list(shell, token, batch) };
        taken?;
        let tell = tell.clone();
        let done = move |result: Result<(), String>| {
            let _ = tell.send(if result.is_ok() { Outcome::Saved } else { Outcome::Unsaved });
            let _ = slint::invoke_from_event_loop(move || {
                crate::saved(result);
            });
        };
        shell.save(Box::new(done)).then_some(())
    });
    if taken.flatten().is_none() {
        let _ = tell.send(Outcome::NotNow);
    }
}

fn read_page(json: &str) -> Option<(Value, String)> {
    Some(page_value(serde_json::from_str::<Map<String, Value>>(json).ok()?))
}

/// `None`: not now.
fn take_page(shell: &mut Shell, token: &str, batch: &[Incoming]) -> Option<()> {
    let [Incoming { key, was, now }] = batch else { return None };
    let (mine, _) = read_page(&shell.page_json(&key.id)?)?;
    let Some(new) = rebase(Kind::Page, was.as_ref(), &mine, now) else {
        // The file is of an older version, whose blocks have no ids, and was only looked at since.
        // Once it is saved as it is here, the next round finds the same in both.
        let done = |result: Result<(), String>| {
            let _ = slint::invoke_from_event_loop(move || {
                crate::saved(result);
            });
        };
        shell.write_again(&key.id, Box::new(done));
        return None;
    };
    put_page(shell, &key.id, &new, token)
}

fn put_page(shell: &mut Shell, uid: &str, value: &Value, token: &str) -> Option<()> {
    let id = shell.library().by_uid(uid)?;
    let title = Value::from(shell.title(id));
    let doc = notes_model::from_json(&page_file(value, title, token).to_string()).ok()?;
    shell.put_page(uid, doc).then_some(())
}

fn take_list(shell: &mut Shell, token: &str, batch: &[Incoming]) -> Option<()> {
    let mut gone = Vec::new();
    let mut new = Vec::new();
    for Incoming { key, was, now } in batch {
        let library = shell.library();
        if is_gone(now) {
            gone.push(key.id.clone());
            continue;
        }
        let mine = library.by_uid(&key.id).and_then(|id| library.get(id)).map(|page| {
            let parent = page.parent.and_then(|id| library.get(id)).map(|page| page.uid.as_str());
            let parent = parent.or(page.awaits.as_deref());
            meta_value(&page.title, page.icon.as_deref(), parent, page.trashed, page.place)
        });
        let value = match mine {
            Some(mine) => rebase(Kind::Meta, was.as_ref(), &mine, now)?,
            None => now.clone(),
        };
        new.push((key.id.clone(), value));
    }
    if !gone.is_empty() && shell.has_unsaved() {
        // Something typed there a moment ago would be lost. Once it is saved, it is seen.
        return None;
    }
    for (uid, value) in &new {
        let title = value["title"].as_str().unwrap_or_default();
        if shell.page_json(uid).is_some()
            && let Some(id) = shell.library().by_uid(uid)
        {
            shell.set_title(id as i32, title);
        }
        let text = |key: &str| value[key].as_str().map(String::from);
        let place = value["place"].as_i64().unwrap_or(0);
        let trashed = value["trashed"] == true;
        shell.library().put(uid, title.into(), text("icon"), text("parent"), trashed, place);
    }
    shell.library().have_put();
    shell.remove_gone(&gone);
    shell.library().sync = token.into();
    shell.refresh();
    Some(())
}

// ---- earlier versions ----

/// The open page, and a connection of its own, so that nothing waits for the other thread.
fn page_and_server() -> Option<(String, Server)> {
    let server = read_server(&folder()?)?;
    let uid = crate::with_shell(|shell| {
        let id = shell.library().current;
        shell.library().get(id).map(|page| page.uid.clone())
    });
    Some((uid.flatten()?, server))
}

fn load_history() {
    let Some((uid, server)) = page_and_server() else { return };
    let offset = pagetools::clock_offset() / 1000;
    crate::with_app(|app| {
        let sync = app.global::<SyncUi>();
        sync.set_versions(ModelRc::default());
        sync.set_shown(-1);
        sync.set_preview("".into());
        sync.set_history_note("Asking the server".into());
    });
    aside!({
        let all = match Client::new(&server.address, &server.token) {
            Ok(client) => answer!(client.history(&Key::page(&uid))).map_err(|fail| fail.to_string()),
            Err(why) => Err(why),
        };
        on_window(move |sync| {
            let all = match all {
                Ok(all) => all,
                Err(why) => return sync.set_history_note(why.into()),
            };
            sync.set_history_note(if all.is_empty() { "This page was not synced yet" } else { "" }.into());
            let rows: Vec<PastVersion> = all
                .iter()
                .map(|past| PastVersion {
                    version: past.version as i32,
                    when: notes_sync::when(past.by.at + offset).into(),
                    who: match past.by.via.as_str() {
                        "app" => past.by.device.as_str().into(),
                        via => format!("{}, with \"{via}\"", past.by.device).into(),
                    },
                })
                .collect();
            sync.set_versions(ModelRc::from(rows.as_slice()));
        });
    });
}

/// Shows a version in the panel, or puts it into the page. That is an edit like any other, so
/// what was there before is a version, too.
fn look_at(version: i32, restore: bool) {
    let Some((uid, server)) = page_and_server() else { return };
    aside!({
        let key = Key::page(&uid);
        let item = match Client::new(&server.address, &server.token) {
            Ok(client) => answer!(client.past(&key, version as u64)).map_err(|fail| fail.to_string()),
            Err(why) => Err(why),
        };
        let item = item.and_then(|item| item.ok_or("This version is not there any more".into()));
        let _ = slint::invoke_from_event_loop(move || {
            let note = match item {
                Err(why) => why,
                Ok(item) if restore => {
                    let done = crate::act(|shell| {
                        let (_, token) = read_page(&shell.page_json(&uid)?)?;
                        put_page(shell, &uid, &item.value, &token)
                    });
                    let done = done.flatten().is_some();
                    let said = ["The page is not open, so nothing was changed", "This version is back in the page"];
                    said[usize::from(done)].to_string()
                }
                Ok(item) => {
                    let file = page_file(&item.value, "".into(), "").to_string();
                    let text = notes_model::from_json(&file).map(|doc| doc.plain_text());
                    crate::with_app(|app| {
                        let sync = app.global::<SyncUi>();
                        sync.set_shown(version);
                        sync.set_preview(text.unwrap_or_default().trim().into());
                    });
                    String::new()
                }
            };
            crate::with_app(|app| app.global::<SyncUi>().set_history_note(note.into()));
        });
    });
}
