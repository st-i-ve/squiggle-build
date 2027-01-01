//! The login page: what is asked, the check away from the screen's thread, and the way in.
//! login.rs has the password itself, ui/login.slint the drawing.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use crate::os::thread;
use std::time::Duration;

use notes_model::tiles;
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use crate::login::{self, Start};
use crate::{account_folder, focus_page, open_notes, ui, with_app};

/// Opening the notes keeps the screen's thread busy, and so does their first picture. The logo
/// starts to fly after that, or the first part of its way would be skipped.
const FIRST_PICTURE: Duration = Duration::from_millis(40);
/// How long the notes wait for the first picture of the opening screen.
const NO_PICTURE: Duration = Duration::from_millis(400);
const LOOK_AGAIN: Duration = Duration::from_millis(250);

thread_local! {
    /// Runs only while the page is open.
    static SEEN: Timer = Timer::default();
    /// What comes after the opening screen, until it does.
    static WAITS: RefCell<Option<Start>> = const { RefCell::new(None) };
    /// Counts the times the page was opened, so that an old answer can't open a new page.
    static ROUND: Cell<u32> = const { Cell::new(0) };
}

/// The opening screen comes first, and the notes open once it is on the screen: that keeps this
/// thread busy, and the window would stay empty for as long.
pub fn begin(app: &ui::App, start: Start) {
    app.global::<ui::SplashUi>().set_open(true);
    WAITS.set(Some(start));
    // Should no picture be asked for, like in a window that starts minimised.
    Timer::single_shot(NO_PICTURE, go_on);
}

/// Called before each picture. The rest comes after the first one.
pub fn drawn() {
    if WAITS.with_borrow(Option::is_some) {
        let _ = slint::invoke_from_event_loop(go_on);
    }
}

fn go_on() {
    let Some(start) = WAITS.take() else { return };
    #[cfg(target_family = "wasm")]
    if matches!(start, Start::New) {
        // With a server behind the page, the notes come from there.
        wasm_bindgen_futures::spawn_local(async {
            go_on_with(if notes_sync::client::has_login().await { Start::Server } else { Start::New });
        });
        return;
    }
    go_on_with(start);
}

fn go_on_with(start: Start) {
    with_app(|app| {
        ask(app, start);
        app.global::<ui::SplashUi>().set_ready(true);
    });
}

/// Shows the login page, or goes straight to the notes if the user wants no account.
pub fn ask(app: &ui::App, start: Start) {
    let mut problem = "";
    app.set_login_server(matches!(start, Start::Server));
    app.set_login_new_server(false);
    app.set_login_fresh(!crate::win::in_browser() && crate::is_fresh());
    match start {
        Start::Skipped | Start::In { .. } => {
            open_notes();
            show_account();
            app.invoke_focus_page();
            return;
        }
        Start::New | Start::Server => app.set_login_unlock(false),
        Start::Locked { name } => {
            app.set_login_unlock(true);
            app.set_login_name(name.into());
        }
        Start::Damaged => {
            app.set_login_unlock(true);
            app.set_login_name("".into());
            problem = "Locked: account.json is damaged (see README.md)";
        }
    }
    ROUND.set(ROUND.get() + 1);
    app.global::<ui::Login>().set_phase(0);
    app.set_login_open(true);
    app.invoke_focus_login();
    if !problem.is_empty() {
        app.invoke_login_fail("password".into(), problem.into(), false);
    }
    app.global::<ui::Login>().set_unseen(false);
    SEEN.with(|timer| timer.start(TimerMode::Repeated, LOOK_AGAIN, look));
}

/// Tells the foot of the sidebar who is logged in.
pub fn show_account() {
    let start = account_folder().map(|dir| login::start(&dir));
    let name = match start {
        Some(Start::Locked { name } | Start::In { name }) => Some(name),
        _ => None,
    };
    with_app(|app| {
        let account = app.global::<ui::Account>();
        let name = name.unwrap_or_default();
        let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        account.set_known(!name.is_empty());
        account.set_letter(letter.into());
        account.set_name(name.into());
    });
}

/// What only moves to be looked at stands still while nobody can.
fn look() {
    with_app(|app| {
        let window = app.window();
        let unseen = !window.is_visible() || window.is_minimized();
        app.global::<ui::Login>().set_unseen(unseen);
    });
}

fn fail(message: &str, shakes: bool) {
    fail_at("password", message, shakes);
}

/// `field`: "address", "code", "name" or "password".
fn fail_at(field: &str, message: &str, shakes: bool) {
    with_app(|app| {
        app.global::<ui::Login>().set_phase(0);
        app.invoke_login_fail(field.into(), message.into(), shakes);
    });
}

pub fn connect(app: &ui::App) {
    app.global::<ui::Login>().on_draw(|width, height, x, y, size| {
        let drawn = with_app(|app| app.global::<ui::Theme>().get_doodles()).unwrap_or(true);
        let draw = if drawn { tiles::drawings } else { tiles::art };
        let art = draw(width, height, x, y, size);
        let mut paths = art.drawn.into_iter();
        let shades: Vec<ui::Shade> = art
            .shades
            .into_iter()
            .map(|(light, path)| ui::Shade { light, path: path.into() })
            .collect();
        let places: Vec<ui::Place> =
            art.spots.into_iter().map(|(x, y)| ui::Place { x, y, path: paths.next().unwrap_or_default().into() }).collect();
        with_app(|app| {
            let login = app.global::<ui::Login>();
            login.set_shades(ModelRc::from(Rc::new(VecModel::from(shades))));
            login.set_places(ModelRc::from(Rc::new(VecModel::from(places))));
        });
    });
    app.on_login_submit(|name, password| {
        let Some(dir) = account_folder() else { return };
        let unlock = with_app(|app| {
            app.global::<ui::Login>().set_phase(1);
            app.get_login_unlock()
        })
        .unwrap_or(true);
        let round = ROUND.get();
        #[cfg(not(target_family = "wasm"))]
        if with_app(|app| app.get_login_server()) == Some(true) {
            let Some(folder) = crate::storage() else { return };
            let text = |f: fn(&ui::App) -> slint::SharedString| with_app(|app| f(app)).unwrap_or_default().to_string();
            let typed = crate::sync::Typed {
                address: text(ui::App::get_login_address),
                code: text(ui::App::get_login_code),
                email: name.to_string(),
                password: password.to_string(),
            };
            thread::spawn(move || {
                let result = crate::sync::log_in(&folder, &typed);
                let result = result.and_then(|(name, email)| {
                    let made = login::create(&dir, &name, &typed.password).and_then(|()| login::set_email(&dir, &email));
                    made.map_err(|why| crate::sync::Stop { field: "password", why, denied: false })
                });
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(|app| app.global::<ui::Login>().set_progress("".into()));
                    match result {
                        _ if ROUND.get() != round => {}
                        Ok(()) => {
                            crate::read_again();
                            let_in(2);
                        }
                        Err(stop) => {
                            if stop.field == "code" {
                                with_app(|app| app.set_login_new_server(true));
                            }
                            fail_at(stop.field, &stop.why, stop.denied);
                        }
                    }
                });
            });
            return;
        }
        #[cfg(target_family = "wasm")]
        if with_app(|app| app.get_login_server()) == Some(true) {
            wasm_bindgen_futures::spawn_local(async move {
                let result = crate::sync::log_in(&name, &password).await;
                with_app(|app| app.global::<ui::Login>().set_progress("".into()));
                match result {
                    _ if ROUND.get() != round => {}
                    Ok(name) => match login::enter(&dir, &name) {
                        Ok(()) => {
                            crate::read_again();
                            let_in(2);
                        }
                        Err(error) => fail(&error, false),
                    },
                    Err((error, wrong)) => fail(&error, wrong),
                }
            });
            return;
        }
        let (name, password) = (name.to_string(), password.to_string());
        // The check is slow on purpose. Here it would stop the picture.
        thread::spawn(move || {
            let result = if unlock {
                login::check(&dir, &password)
            } else {
                login::create(&dir, &name, &password).map(|()| true)
            };
            let _ = slint::invoke_from_event_loop(move || {
                if ROUND.get() != round {
                    return;
                }
                match result {
                    Ok(true) => let_in(2),
                    Ok(false) => fail("Wrong password", true),
                    Err(error) => fail(&error, false),
                }
            });
        });
    });
    app.on_login_other(|server| {
        with_app(|app| {
            app.set_login_server(server);
            app.set_login_new_server(false);
        });
    });
    app.on_login_skip(|| {
        let Some(dir) = account_folder() else { return };
        // With an account there is nothing to skip; then this fails and the page stays.
        match login::skip(&dir) {
            Ok(()) => let_in(3),
            Err(error) => fail(&error, false),
        }
    });
    app.on_login_let_in(|| {
        SEEN.with(Timer::stop);
        with_app(|app| app.set_login_open(false));
        focus_page();
    });
}

/// The notes are there, behind the page, before the logo leaves for its place among them.
/// `phase`: see `Login` in login.slint.
fn let_in(phase: i32) {
    with_app(|app| app.global::<ui::Login>().set_phase(phase));
    open_notes();
    show_account();
    Timer::single_shot(FIRST_PICTURE, || {
        with_app(|app| app.invoke_login_leave());
    });
}
