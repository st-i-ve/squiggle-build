//! Squiggle: notes in blocks, in pure Rust and Slint. The program and its folder keep their first
//! name, notes-speedtest-slint, so that the notes stay where they are.
//!
//! `notes-speedtest-slint [--bench <out.json>] [--renderer NAME] [--space <id>]`
//!
//! NAME: skia-opengl (the default), skia (Direct3D 12), skia-software, femtovg or software.

#![cfg_attr(windows, windows_subsystem = "windows")]
// The report in bench.rs is one large json! call.
#![recursion_limit = "256"]

#[macro_use]
mod aside;
mod bench;
mod boards;
mod canvas;
#[cfg_attr(target_family = "wasm", path = "web/clipboard.rs")]
mod clipboard;
mod cover;
mod database;
mod database_chart;
mod database_files;
mod editor;
mod emoji;
mod entry;
mod extend;
mod frame;
mod icon;
#[cfg_attr(target_family = "wasm", path = "web/dialogs.rs")]
mod dialogs;
mod export;
mod import;
mod layout;
mod login;
mod media;
mod paper;
mod menu;
mod page_icon;
mod pagetools;
#[cfg_attr(target_family = "wasm", path = "web/player.rs")]
mod player;
#[cfg_attr(target_family = "wasm", path = "web/printing.rs")]
mod printing;
mod shell;
mod spaces;
#[cfg_attr(target_family = "wasm", path = "web/spelling.rs")]
mod spelling;
mod store;
mod sync;
mod table;
mod unsplash;
#[cfg_attr(target_family = "wasm", path = "web/update.rs")]
mod update;
mod welcome;
#[cfg_attr(target_family = "wasm", path = "web/win.rs")]
mod win;
mod workspace;

pub use notes_model::os;

mod ui {
    slint::include_modules!();
}

use crate::os::OnDisk;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

use os::Instant;

use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use notes_model::clip::blocks_from_json;
use notes_model::library::PageText;
use notes_model::{Block, Doc, Kind};
use serde_json::json;
use slint::{
    CloseRequestResponse, ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
};

#[cfg(target_family = "wasm")]
#[path = "web/io.rs"]
mod io;

use clipboard::Clip;
use editor::{Editor, Request};
use login::Start;
use media::Pixels;
use shell::Shell;
use store::Found;

const PAGE: &str = include_str!("../../shared/doc.json");
const BLINK: Duration = Duration::from_millis(530);
const SAVE_AFTER: Duration = Duration::from_millis(800);
/// Longer than the sidebar takes to slide (`Theme.panel-in`).
const AFTER_SLIDE: Duration = Duration::from_millis(250);
/// How long a copy button shows its tick.
const COPIED: Duration = Duration::from_millis(1500);
const WARM_UP: Duration = Duration::from_secs(1);
const EDITED: &str = "Edited";
const NOT_SAVED: &str = "Could not save";

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    /// What was read from disk, until the password has been given.
    static WAITING: RefCell<Option<(Found, Doc)>> = const { RefCell::new(None) };
    static APP: RefCell<Option<slint::Weak<ui::App>>> = const { RefCell::new(None) };
    static CARET_TIMER: Timer = Timer::default();
    static SAVE_TIMER: Timer = Timer::default();
    /// The renderer waits for the screen itself, so frames can be asked for back to back.
    static WAITS_FOR_SCREEN: Cell<bool> = const { Cell::new(true) };
    /// Saving failed when the window was closed. The next try closes it all the same.
    static CLOSE_ANYWAY: Cell<bool> = const { Cell::new(false) };
}

struct Args {
    bench: Option<PathBuf>,
    renderer: String,
    /// The workspace to open. `None`: the one that was open last.
    space: Option<String>,
    /// Another window started this one and waits for it: see spaces.rs.
    handed: bool,
    /// Import this file without a window: see import.rs.
    import: Option<PathBuf>,
    into: Option<PathBuf>,
    replaces: Option<String>,
    /// The version before this one, which ends now: see update.rs.
    after: Option<u32>,
    /// Change to a newer version at once.
    update: bool,
}

fn main() {
    win::begin();
    let args = match parse_args() {
        Ok(args) => args,
        Err(_) => std::process::exit(2),
    };
    if let Some(file) = args.import.clone() {
        // Deeply nested pages are read with nested calls.
        let (into, replaces) = (args.into, args.replaces);
        let job = move || import::without_window(&file, into, replaces.as_deref());
        let (tell, told) = channel();
        let job = move || drop(tell.send(job()));
        let _ = os::thread::Builder::new().stack_size(32 << 20).spawn(job);
        let result = told.recv().unwrap_or_else(|_| Err("the import stopped".into()));
        spaces::tell(&match &result {
            Ok(text) => format!("imported\n{text}"),
            Err(text) => format!("failed: {text}"),
        });
        std::process::exit(i32::from(result.is_err()));
    }
    if let Some(id) = args.after {
        win::wait_for_end(id);
    }
    if let Some(out) = &args.bench {
        bench::arm(out.clone(), args.renderer.clone());
    }
    let result = run(&args);
    if win::in_browser() {
        // It goes on by itself from here.
        return;
    }
    if let Err(error) = result {
        bench::fail(&format!("the window could not start: {error}"));
        if args.bench.is_none() && !args.handed && ["skia", "skia-opengl"].contains(&args.renderer.as_str()) {
            restart_on_cpu();
        }
        std::process::exit(1);
    }
    if args.bench.is_some() && !bench::finished() {
        bench::fail("the window was closed before the test ended");
        std::process::exit(1);
    }
    // Skips tearing down thread locals that Slint may already have dropped.
    std::process::exit(0);
}

/// For PCs where OpenGL or Direct3D 12 does not start.
fn restart_on_cpu() {
    // Lets go of the notes, so that the new process can open them.
    SHELL.set(None);
    WAITING.set(None);
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(["--renderer", "skia-software"]).spawn();
    }
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args { bench: None, renderer: "skia-opengl".into(), space: None, handed: false, import: None, into: None, replaces: None, after: None, update: false };
    if win::in_browser() {
        args.renderer = "femtovg".into();
        args.bench = win::asked_for("bench").then(|| "report".into());
        args.space = win::asked_space();
        args.handed = args.space.is_some();
    }
    let mut rest = std::env::args_os().skip(1);
    while let Some(arg) = rest.next() {
        let value = rest.next().ok_or("missing value")?;
        match arg.to_str() {
            Some("--bench") => args.bench = Some(value.into()),
            Some("--renderer") => {
                let name = value.to_string_lossy().into_owned();
                let known = ["skia", "skia-opengl", "skia-software", "femtovg", "software"];
                if !known.contains(&name.as_str()) {
                    return Err(format!("unknown renderer {name}"));
                }
                args.renderer = name;
            }
            Some("--space") => args.space = Some(value.to_string_lossy().into_owned()),
            Some("--handed") => args.handed = true,
            Some("--import") => args.import = Some(value.into()),
            Some("--into") => args.into = Some(value.into()),
            Some("--after") => args.after = value.to_str().and_then(|id| id.parse().ok()),
            Some("--update") => args.update = true,
            Some("--replaces") => args.replaces = Some(value.to_string_lossy().into_owned()),
            _ => return Err("unknown argument".into()),
        }
    }
    Ok(args)
}

fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let renderer = match args.renderer.as_str() {
        "skia" => "skia-wgpu", // See Cargo.toml.
        other => other,
    };
    let handed = args.handed.then(spaces::receive);
    spaces::set_renderer(&args.renderer);
    workspace::settings::start(args.bench.is_some());
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer.into())
        .with_winit_window_attributes_hook(|attributes| {
            win::dress(attributes.with_theme(workspace::settings::title_bar()))
        })
        .select()?;
    WAITS_FOR_SCREEN.set(!args.renderer.ends_with("software"));

    let app = ui::App::new()?;
    APP.set(Some(app.as_weak()));
    win::fit(&app);

    // The bench always gets the test page and never touches the saved files.
    let found = if args.bench.is_some() { Found::default() } else { spaces::open(args.space.as_deref()) };
    if handed.is_some() && found.store.is_none() {
        // The other window stays, and says why.
        spaces::tell(found.message.as_deref().unwrap_or("its notes could not be read"));
        return Ok(());
    }
    if let Some(store) = &found.store {
        page_icon::set_files(store.files());
    }
    let start = match (&found.store, spaces::home()) {
        (Some(_), Ok(_)) if handed.as_ref().is_some_and(spaces::Handed::is_unlocked) => Start::Skipped,
        (Some(_), Ok(home)) => login::start(&home),
        _ => Start::Skipped,
    };
    WAITING.set(Some((found, notes_model::from_json(PAGE)?)));

    connect(&app);
    if args.bench.is_none() {
        update::start(&app, args.after.is_some(), args.update);
    }
    CARET_TIMER.with(|timer| {
        timer.start(TimerMode::Repeated, BLINK, || {
            with_app(|app| app.set_caret_on(!app.get_caret_on()));
        });
    });
    app.set_caret_on(true);
    app.global::<ui::Motion>().set_still(win::reduced_motion());
    if let Some(handed) = &handed {
        handed.place(&app);
    }
    // Between two workspaces there is no opening screen.
    if bench::active() || handed.is_some() {
        welcome::ask(&app, start);
    } else {
        welcome::begin(&app, start);
    }
    app.run()?;
    Ok(())
}

// ---- login ----

/// The notes came while the login page was open.
fn read_again() {
    let Some((old, embedded)) = WAITING.take() else { return };
    // It holds the folder.
    drop(old);
    WAITING.set(Some((spaces::open(None), embedded)));
}

/// Nothing is in the folder yet, and nothing is open.
fn is_fresh() -> bool {
    WAITING.with_borrow(|waiting| {
        waiting.as_ref().is_some_and(|(found, _)| {
            found.store.is_some() && found.library.pages().is_empty() && found.old_page.is_none()
        })
    })
}

/// Puts the notes on the screen. Nothing of them is there before. Does nothing the second time.
fn open_notes() {
    let Some((found, embedded)) = WAITING.take() else { return };
    let message = found.message.clone().unwrap_or_default();
    with_app(|app| {
        SHELL.set(Some(Shell::new(app, found, embedded, win::reduced_motion())));
    });
    act(|_| ()); // Plans the first save of new pages.
    if !bench::active() {
        extend::opened();
        spaces::opened();
    }
    Timer::single_shot(WARM_UP, read_for_search);
    with_app(|app| app.set_status(message.into()));
    update::opened();
}

/// The storage folder, before and after the notes are open.
fn storage() -> Option<PathBuf> {
    let waiting = WAITING.with_borrow(|waiting| {
        let (found, _) = waiting.as_ref()?;
        found.store.as_ref().map(|store| store.dir().to_path_buf())
    });
    waiting.or_else(|| with_shell(|s| s.folder()).flatten())
}

/// Where the account is: in one place for all workspaces. `None` if this session saves nothing.
fn account_folder() -> Option<PathBuf> {
    storage().and_then(|_| spaces::home().ok())
}

fn lock_app() {
    let Some(dir) = account_folder() else {
        return say("This session saves nothing, so it cannot be locked");
    };
    save_and_wait();
    #[cfg(target_family = "wasm")]
    if let Start::In { .. } = login::start(&dir) {
        return sync::log_out();
    }
    // Without an account yet, the page offers to make one.
    let start = match login::start(&dir) {
        Start::Skipped => Start::New,
        start => start,
    };
    with_app(|app| welcome::ask(app, start));
}

// ---- input ----

fn connect(app: &ui::App) {
    connect_page(app);
    connect_blocks(app);
    connect_shell(app);
    welcome::connect(app);
    let host = app.global::<ui::Host>();
    host.on_command(run_command);
    host.on_focus_page(focus_page);
    host.on_key(|text, control, shift, alt| shortcut(&text, control, shift, alt));
    extend::connect(app);
    frame::connect(app);
    app.window().on_close_requested(|| {
        if save_and_wait() || CLOSE_ANYWAY.replace(true) {
            CloseRequestResponse::HideWindow
        } else {
            CloseRequestResponse::KeepWindowShown
        }
    });
    app.window().on_winit_window_event(|_, event| {
        if matches!(event, winit::event::WindowEvent::Resized(_)) {
            with_app(frame::resized);
        }
        if matches!(event, winit::event::WindowEvent::RedrawRequested) {
            with_app(workspace::settings::keep_scale);
            before_frame();
            welcome::drawn();
            spaces::drawn();
        }
        if matches!(event, winit::event::WindowEvent::ThemeChanged(_)) {
            workspace::settings::windows_changed();
        }
        if let winit::event::WindowEvent::DroppedFile(path) = event {
            import::dropped(path);
        }
        EventResult::Propagate
    });
}

fn connect_page(app: &ui::App) {
    app.on_key(|text, control, shift, alt| {
        input(|e| e.key(&text, control, shift, alt)).unwrap_or(false)
    });
    app.on_typed(|text| {
        input(|e| e.typed(&text));
    });
    app.on_press(|x, y, shift, control| {
        input(|e| e.press(x, y, shift, control));
    });
    app.on_press_right(|x, y| {
        input(|e| e.press_right(x, y));
    });
    app.on_released(|| {
        with_editor(Editor::released);
    });
    app.on_pointer_at(|x, y| {
        with_editor(|e| e.pointer_at(x, y));
    });
    app.on_drag(|x, y| {
        input(|e| e.drag(x, y));
    });
    app.on_double_press(|x, y| {
        input(|e| e.double_press(x, y));
    });
    app.on_wheel(|delta| {
        with_editor(|e| e.wheel(delta));
    });
    app.on_wheel_sideways(|x, y, delta| {
        with_editor(|e| e.wheel_sideways(x, y, delta)).unwrap_or(false)
    });
    app.on_scroll_to(|ratio| {
        with_editor(|e| e.jump_to(e.max_scroll() * ratio.clamp(0.0, 1.0)));
    });
}

/// Menus, the buttons beside a block, and blocks that take the mouse and keys themselves.
fn connect_blocks(app: &ui::App) {
    app.on_menu_pick(|row| {
        input(|e| e.menu_pick(row as usize));
    });
    app.on_menu_hover(|row| {
        with_editor(|e| e.menu_hover(row as usize));
    });
    app.on_menu_wheel(|delta| {
        with_editor(|e| e.menu_wheel(delta));
    });
    app.on_handle_add(|| {
        input(Editor::handle_add);
    });
    app.on_handle_menu(|| {
        input(Editor::handle_menu);
    });
    app.on_block_drag(|x, y| {
        with_editor(|e| e.block_drag(x, y));
    });
    app.on_block_drop(|| {
        input(Editor::block_drop);
    });
    app.on_gutter_moved(|row, index, by| {
        input(|e| e.gutter_moved(row, index, by));
    });
    app.on_block_act(|id, name, x, y| {
        input(|e| e.block_act(id, &name, x, y));
    });
    app.on_block_action(|id, name, a, b, text| {
        input(|e| e.block_action(id, &name, a, b, &text));
    });
    app.on_block_ask(|id, name, a, b, text| {
        with_editor(|e| e.block_ask(id, &name, a, b, &text)).unwrap_or(0)
    });
    app.on_block_leave(|id, direction| {
        input(|e| e.block_leave(id, direction));
    });
    app.on_tool(|name, value| {
        input(|e| e.tool(&name, value));
    });
    app.on_ask_done(|text| {
        input(|e| e.ask_done(&text));
    });
    app.on_ask_cancelled(|| {
        input(Editor::ask_cancelled);
    });
    app.on_toast_clicked(|| {
        if workspace::stickies::toast_clicked() {
            return;
        }
        act(Shell::untrash);
        focus_page();
    });
}

fn connect_shell(app: &ui::App) {
    app.on_shortcut(|text, control, shift, alt| shortcut(&text, control, shift, alt));

    app.on_title_edited(|text| {
        act(|s| s.set_title(-1, &text));
    });
    app.on_title_done(|| {
        input(Editor::caret_to_start);
        focus_page();
    });
    app.on_toggle_sidebar(toggle_sidebar);
    app.on_new_page(new_page);
    app.on_open_page(|id| {
        act(|s| s.open_page(id));
        focus_page();
    });
    app.on_toggle_page(|id| {
        act(|s| s.toggle_page(id));
    });
    app.on_toggle_section(|kind| {
        act(|s| s.toggle_section(kind));
    });
    app.on_start_rename(|id| {
        if id < 0 {
            with_app(|app| app.invoke_focus_title());
        } else {
            act(|s| s.start_rename(id));
        }
    });
    // Also comes when the field loses the focus, so the focus stays where the user put it.
    app.on_renamed(|id, text| {
        act(|s| s.renamed(id, &text));
    });
    app.on_rename_done(|| {
        act(Shell::end_rename);
        focus_page();
    });
    app.on_trash_page(|id| {
        act(|s| s.trash_page(id));
        focus_page();
    });
    app.on_restore_page(|id| {
        act(|s| s.restore_page(id));
    });
    app.on_is_favourite(|id| with_shell(|s| s.is_favourite(id)).unwrap_or(false));
    app.on_toggle_favourite(|id| {
        act(|s| s.toggle_favourite(id));
    });
    app.on_row_drag(|id, x, y| {
        with_shell(|s| s.row_drag(id, x, y));
    });
    app.on_row_drop(|id| {
        act(|s| s.row_drop(id));
    });
    app.on_ask_delete(|id| {
        spaces::forget_asked();
        with_shell(|s| s.ask_delete(id));
    });
    app.on_confirmed(|| {
        #[cfg(target_family = "wasm")]
        if with_app(|app| app.get_confirm_action() == sync::LOG_OUT) == Some(true) {
            return sync::leave_browser();
        }
        if spaces::confirmed() {
            return;
        }
        act(Shell::delete_asked);
        focus_page();
    });
    app.on_icon_of(|id| with_shell(|s| s.icon_of(id)).unwrap_or(0));
    app.on_icon_picked(|id, icon| {
        act(|s| s.pick_icon(id, icon));
    });
    app.on_icon_own(|id| {
        // The page that is open now, not the one that is open when a picture was chosen.
        let Some(id) = with_shell(|s| s.real_id(id)) else { return };
        page_icon::choose(move |icon| {
            act(|s| s.pick_icon(id as i32, icon));
        });
    });

    app.on_search_changed(|text| {
        with_shell(|s| s.search(&text));
    });
    app.on_search_move(|step| {
        with_shell(|s| s.move_hit(step));
    });
    app.on_search_pick(|index| {
        let command = act(|s| s.pick_hit(index)).flatten();
        focus_page();
        if let Some(name) = command {
            run_command(name.into(), -1);
        }
    });
}

/// Runs a command of extend.rs. Page -1 is the open one.
fn run_command(name: slint::SharedString, page: i32) {
    if let Some(page) = with_shell(|s| s.real(page)) {
        extend::run(&name, page);
    }
}

/// Keys that work wherever the focus is.
fn shortcut(text: &str, control: bool, shift: bool, alt: bool) -> bool {
    if let Some(name) = extend::find_keys(text, control, shift, alt) {
        run_command(name.into(), -1);
        return true;
    }
    if !control || alt {
        return false;
    }
    match text.to_ascii_lowercase().as_str() {
        "n" => new_page(-1),
        "k" | "p" => {
            // Calls back into the shell, so nothing may hold on to it here.
            with_app(|app| app.invoke_show_search());
        }
        // Windows can report Ctrl+\ as this control character.
        "\\" | "\u{1c}" => toggle_sidebar(),
        "s" if !shift => {
            save_now();
        }
        _ => return false,
    }
    true
}

fn focus_page() {
    with_app(|app| app.invoke_focus_page());
}

fn new_page(parent: i32) {
    act(|s| s.new_page(parent));
    with_app(|app| app.invoke_focus_title());
}

fn toggle_sidebar() {
    act(Shell::toggle_sidebar);
    // The page learns its final width from one more frame after the last one that moved.
    Timer::single_shot(AFTER_SLIDE, next_frame);
}

/// Runs `f` on the shell. `None` if it is not there or already busy.
fn with_shell<R>(f: impl FnOnce(&mut Shell) -> R) -> Option<R> {
    SHELL.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

fn with_editor<R>(f: impl FnOnce(&mut Editor) -> R) -> Option<R> {
    with_shell(|s| f(&mut s.editor))
}

fn with_app<R>(f: impl FnOnce(&ui::App) -> R) -> Option<R> {
    let app = APP.with(|cell| cell.borrow().as_ref()?.upgrade())?;
    Some(f(&app))
}

/// Like `with_shell`, for things the user did: also resets the caret and plans a save.
fn act<R>(f: impl FnOnce(&mut Shell) -> R) -> Option<R> {
    let (result, changes, saves) = with_shell(|s| (f(s), s.take_changes(), s.saves()))?;
    with_app(|app| {
        app.set_caret_on(true);
        if changes.edited && saves {
            app.set_status(EDITED.into());
        }
    });
    CARET_TIMER.with(Timer::restart);
    if changes.save {
        with_app(|app| with_shell(|s| extend::changed(app, s)));
    }
    if changes.save && saves {
        SAVE_TIMER.with(|timer| {
            timer.start(TimerMode::SingleShot, SAVE_AFTER, || {
                save_now();
            });
        });
    }
    requests();
    Some(result)
}

/// Like `act`, for typing and the mouse on the page.
fn input<R>(f: impl FnOnce(&mut Editor) -> R) -> Option<R> {
    act(|s| f(&mut s.editor))
}

/// Another thread writes the files; the header says how it went. The bench saves nothing.
fn save_now() {
    let done = |result: Result<(), String>| {
        let _ = slint::invoke_from_event_loop(move || {
            saved(result);
        });
    };
    with_shell(|s| s.save(Box::new(done)));
}

/// Returns false if something could not be written.
fn save_and_wait() -> bool {
    let (tell, told) = channel();
    let done = move |result: Result<(), String>| {
        let _ = tell.send(result);
    };
    if !with_shell(|s| s.save(Box::new(done))).unwrap_or(false) {
        return true; // There is nothing to save to.
    }
    saved(told.recv().unwrap_or_else(|_| Err("the saving thread stopped".into())))
}

fn saved(result: Result<(), String>) -> bool {
    let newer = with_shell(|s| s.has_unsaved()).unwrap_or(false);
    with_app(|app| match &result {
        // Any other message stays until the next edit.
        Ok(()) if app.get_status() == EDITED && !newer => app.set_status("Saved".into()),
        Ok(()) if app.get_status().starts_with(NOT_SAVED) => app.set_status("Saved".into()),
        Ok(()) => {}
        Err(error) => app.set_status(format!("{NOT_SAVED}: {error}").into()),
    });
    if result.is_ok() && !newer {
        extend::saved();
    }
    result.is_ok()
}

/// Reads the pages in the background, so that the first search does not have to.
fn read_for_search() {
    let Some((folder, pages)) = with_shell(|s| s.unread()).flatten() else { return };
    crate::os::thread::spawn(move || {
        let read = |(id, uid): (u32, String)| {
            let json = store::read_page(&folder, &uid).ok()??;
            Some((id, PageText::new(notes_model::from_json(&json).ok()?.plain_text())))
        };
        let texts: Vec<(u32, PageText)> = pages.into_iter().filter_map(read).collect();
        let _ = slint::invoke_from_event_loop(move || {
            with_shell(|s| s.have_read(texts));
        });
    });
}

// ---- what the editor asks for ----

/// Runs what the editor cannot do itself. Nothing may hold on to the shell here.
fn requests() {
    database_files::run();
    for request in with_editor(Editor::take_requests).unwrap_or_default() {
        match request {
            Request::FocusPage => focus_page(),
            Request::FocusAsk => {
                with_app(|app| app.invoke_focus_ask());
            }
            Request::OpenPage(id) => {
                act(|s| s.open_page(id as i32));
                focus_page();
            }
            Request::OpenTab(id) => workspace::tabs::open_page(id),
            Request::PeekPage(id) => workspace::panes::peek(id),
            Request::OpenAddress(url) => {
                crate::os::thread::spawn(move || media::open_address(&url));
            }
            Request::Play { block, file } => {
                let path = files().and_then(|folder| media::kept_path(&folder, &file));
                match path.filter(|path| path.is_a_file()) {
                    Some(path) if player::press(block as i32, &path) => {}
                    // Windows has no codec for it, but another program may.
                    Some(path) => drop(crate::os::thread::spawn(move || media::open_file(&path))),
                    None => say("The copy of this file is gone"),
                }
            }
            Request::OpenFile(file) => {
                let path = files().and_then(|folder| media::kept_path(&folder, &file));
                match path.filter(|path| path.is_a_file()) {
                    Some(path) => {
                        crate::os::thread::spawn(move || media::open_file(&path));
                    }
                    None => say("The copy of this file is gone"),
                }
            }
            Request::Say(text) => say(text),
            Request::NewBoard { typed } => {
                act(|s| s.board_here(typed));
            }
            Request::ForgetCopied => Timer::single_shot(COPIED, || {
                with_editor(Editor::forget_copied);
            }),
            Request::PageTool(name, text) => pagetools::act(name, 0, 0, &text),
            Request::LoadPicture(file) => load_picture(file),
            Request::OpenPdf { block, file } => {
                let path = files().and_then(|folder| media::kept_path(&folder, &file));
                with_editor(|e| e.open_pdf(block, path));
            }
            Request::ChooseFile { image } => choose_file(image),
            Request::MentionNew { title, typed } => {
                act(|s| s.mention_new(&title, typed));
            }
            Request::Paste { plain } => paste(plain),
        }
    }
}

fn files() -> Option<PathBuf> {
    with_shell(|s| s.files()).flatten()
}

fn say(text: &str) {
    with_shell(|s| s.say(text, ""));
}

fn load_picture(file: String) {
    if file.starts_with(editor::BOARD_PICTURE) {
        return boards::picture_of_page(file, |file, image| {
            with_editor(|e| e.picture_ready(file, image));
        });
    }
    let path = files().and_then(|folder| media::kept_path(&folder, &file));
    crate::os::thread::spawn(move || {
        let read = path.and_then(|path| media::read_picture(&path));
        let _ = slint::invoke_from_event_loop(move || {
            let image = read.map(|(pixels, _)| to_image(&pixels));
            with_editor(|e| e.picture_ready(file, image));
        });
    });
}

fn to_image(pixels: &Pixels) -> Image {
    let bytes = pixels.bytes.as_slice();
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(bytes, pixels.w, pixels.h))
}

/// Asks for a file, copies it into the notes' folder and puts a block for it into the page.
fn choose_file(picture: bool) {
    media::chosen(picture, |from| {
        let _ = slint::invoke_from_event_loop(|| add_files(|| Some(vec![Source::File(from)])));
    });
}

/// Where a picture or file comes from.
enum Source {
    File(PathBuf),
    /// The bytes of a picture from the clipboard.
    Picture(Vec<u8>),
}

/// Copies files into the notes' folder and puts blocks for them into the page. `find` runs on
/// a thread of its own.
fn add_files(find: impl FnOnce() -> Option<Vec<Source>> + Send + 'static) {
    let Some(folder) = files() else {
        return say("This session saves nothing, so it cannot keep files");
    };
    crate::os::thread::spawn(move || {
        let Some(sources) = find() else { return };
        let kept: Vec<_> = sources.iter().map(|source| keep_source(source, &folder)).collect();
        let _ = slint::invoke_from_event_loop(move || {
            let mut blocks = Vec::new();
            for kept in kept {
                match kept {
                    Ok((kept, Some((pixels, (w, h))))) => {
                        let data = json!({ "file": kept.file, "name": kept.name, "w": w, "h": h });
                        blocks.push(Block::with_data(Kind::Image, data));
                        with_editor(|e| e.picture_ready(kept.file, Some(to_image(&pixels))));
                    }
                    Ok((kept, None)) => {
                        let data =
                            json!({ "file": kept.file, "name": kept.name, "size": kept.size });
                        blocks.push(Block::with_data(Kind::File, data));
                    }
                    Err(error) => say(&format!("The file could not be copied: {error}")),
                }
            }
            input(|e| e.paste(blocks));
            focus_page();
        });
    });
}

type Shown = (media::Kept, Option<(Pixels, (u32, u32))>);

fn keep_source(source: &Source, folder: &Path) -> std::io::Result<Shown> {
    let kept = match source {
        Source::File(path) => media::keep(path, folder)?,
        Source::Picture(bytes) => {
            let png = media::to_png(bytes)
                .ok_or_else(|| std::io::Error::other("it is not a picture I can read"))?;
            media::keep_from("Picture.png", &mut png.as_slice(), folder)?
        }
    };
    let path = folder.join(&kept.file);
    // A file that only claims to be a picture becomes a file block.
    let read = if media::is_picture(&path) { media::read_picture(&path) } else { None };
    Ok((kept, read))
}

fn paste(plain: bool) {
    match clipboard::read(plain) {
        // Copied from a whiteboard: a page takes what is written on it.
        Some(Clip::Blocks(json)) if json.starts_with("{\"whiteboard\"") => paste(true),
        Some(Clip::Blocks(json)) => {
            input(|e| e.paste(blocks_from_json(&json)));
        }
        Some(Clip::Files(paths)) => add_files(move || {
            let files = paths.into_iter().filter(|path| path.is_a_file());
            Some(files.map(Source::File).collect())
        }),
        Some(Clip::Picture(bytes)) => add_files(move || Some(vec![Source::Picture(bytes)])),
        Some(Clip::Html(html, text)) => import::paste_html(&html, &text),
        Some(Clip::Text(text)) if plain => {
            input(|e| e.typed(&text));
        }
        Some(Clip::Text(text)) => import::paste_text(&text),
        None => {}
    }
}

// ---- frames ----

/// Runs when Windows asks for a frame, right before Slint draws and presents it.
fn before_frame() {
    let start = Instant::now();
    bench::before_frame(start);
    let gliding = with_editor(|e| e.before_frame(start)).unwrap_or(false);
    requests(); // Pictures that came near the screen.
    let gliding = workspace::panes::before_frame(start) || gliding;
    let more = gliding || bench::scrolling();
    if more || bench::active() {
        // Queued behind this frame, so it runs as soon as the frame has been handed over.
        let _ = slint::invoke_from_event_loop(move || {
            bench::after_frame(start, Instant::now());
            if more {
                next_frame();
            }
        });
    }
}

pub fn next_frame() {
    with_app(|app| {
        if WAITS_FOR_SCREEN.get() {
            // Straight to Windows. Slint's own request adds a 16 ms timer that drifts against
            // the screen and drops frames.
            app.window().with_winit_window(|window| window.request_redraw());
        } else {
            app.window().request_redraw();
        }
    });
}
