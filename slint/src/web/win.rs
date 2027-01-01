//! What the browser can tell us: the same questions as in win.rs.

use std::path::Path;

use slint::winit_030::winit::window::WindowAttributes;
use slint::{ComponentHandle, PhysicalSize};
use wasm_bindgen::prelude::*;

use crate::os::disk;
use crate::ui::{App, Theme};

/// Errors of the program go to the browser's console, and to the page for the test.
pub fn begin() {
    std::panic::set_hook(Box::new(|info| {
        console_error_panic_hook::hook(info);
        mark("data-failed", &info.to_string());
    }));
}

/// Writes something on the page that a test can read.
fn mark(name: &str, text: &str) {
    let root = web_sys::window().and_then(|window| window.document()).and_then(|page| page.document_element());
    if let Some(root) = root {
        let _ = root.set_attribute(name, text);
    }
}

pub const fn in_browser() -> bool {
    true
}

/// Shows the report of the bench.
pub fn report(text: &str) {
    mark("data-report", text);
}

/// Whether the address of the page has this word behind its question mark.
pub fn asked_for(word: &str) -> bool {
    let search = web_sys::window().and_then(|window| window.location().search().ok()).unwrap_or_default();
    search.trim_start_matches('?').split('&').any(|part| part == word)
}

pub fn dress(window: WindowAttributes) -> WindowAttributes {
    window
}

/// The app fills the tab, whatever size that has. What was typed is saved when the tab is left.
pub fn fit(app: &App) {
    app.global::<Theme>().set_in_browser(true);
    let weak = app.as_weak();
    let fill = move || {
        let size = web_sys::window().and_then(|window| {
            let side = |side: Result<JsValue, JsValue>| side.ok()?.as_f64();
            Some((side(window.inner_width())?, side(window.inner_height())?, window.device_pixel_ratio()))
        });
        if let (Some(app), Some((w, h, dots))) = (weak.upgrade(), size) {
            let dots = |side: f64| (side * dots).round().max(1.0) as u32;
            app.window().set_size(PhysicalSize::new(dots(w), dots(h)));
        }
    };
    fill();
    crate::io::listen();
    listen("resize", fill);
    listen("pagehide", || drop(crate::save_and_wait()));
    disk::on_trouble(|why| crate::say(&format!("This browser could not keep your last changes yet: {why}")));
}

fn listen(name: &str, work: impl FnMut() + 'static) {
    let work = Closure::<dyn FnMut()>::new(work);
    if let Some(window) = web_sys::window() {
        let _ = window.add_event_listener_with_callback(name, work.as_ref().unchecked_ref());
    }
    work.forget(); // As long as the page.
}

/// Belongs to this tab only, and is gone with it.
fn notes() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok().flatten()
}

fn take_note(name: &str) -> Option<String> {
    let notes = notes()?;
    let text = notes.get_item(name).ok().flatten();
    let _ = notes.remove_item(name);
    text
}

/// The server that the page came from.
pub fn own_server() -> String {
    web_sys::window().and_then(|window| window.location().origin().ok()).unwrap_or_default()
}

/// Such as "Chrome on Windows".
pub fn browser_name() -> String {
    let navigator = js_sys::Reflect::get(&js_sys::global(), &JsValue::from("navigator"));
    let about = navigator.and_then(|it| js_sys::Reflect::get(&it, &JsValue::from("userAgent")));
    let about = about.ok().and_then(|it| it.as_string()).unwrap_or_default();
    let find = |all: &[(&str, &'static str)]| all.iter().find(|(part, _)| about.contains(part)).map(|(_, name)| *name);
    // Each says the names of the ones after it, too.
    let browser = find(&[("Edg", "Edge"), ("OPR/", "Opera"), ("Firefox/", "Firefox"), ("Chrome/", "Chrome"), ("Safari/", "Safari")]);
    let system = find(&[("Windows", "Windows"), ("Android", "Android"), ("iPhone", "iPhone"), ("iPad", "iPad"), ("Mac OS", "Mac"), ("Linux", "Linux")]);
    match (browser.unwrap_or("Browser"), system) {
        (browser, Some(system)) => format!("{browser} on {system}"),
        (browser, None) => browser.to_string(),
    }
}

/// What the page before this one wrote.
pub fn handed() -> String {
    take_note("handed").unwrap_or_default()
}

/// The workspace that the page was loaded again for.
pub fn asked_space() -> Option<String> {
    take_note("space")
}

/// Loads the page again with another workspace, once everything is kept.
pub fn open_space(id: &str, handed: &str) {
    if let Some(notes) = notes() {
        let _ = notes.set_item("space", id).and_then(|()| notes.set_item("handed", handed));
    }
    load_again();
}

pub fn load_again() {
    disk::when_kept(|| {
        if let Some(window) = web_sys::window() {
            let _ = window.location().reload();
        }
    });
}

pub fn let_to_front(_: u32) {}

/// How many minutes the clock here is ahead of UTC now.
pub fn minutes_ahead() -> i64 {
    -js_sys::Date::new_0().get_timezone_offset() as i64
}

/// Milliseconds since the page was asked for.
pub fn process_age_ms() -> Option<f64> {
    Some(web_sys::window()?.performance()?.now())
}

/// The memory of the program. What the browser needs itself is not in it.
pub fn tree_memory_mb() -> Option<(f64, usize)> {
    Some((core::arch::wasm32::memory_size(0) as f64 / 16.0, 1))
}

pub fn wait_for_end(_: u32) {}

pub fn set_installed_version(_: &Path, _: &str) {}

fn prefers(what: &str) -> bool {
    web_sys::window()
        .and_then(|window| window.match_media(&format!("({what})")).ok().flatten())
        .is_some_and(|answer| answer.matches())
}

pub fn reduced_motion() -> bool {
    prefers("prefers-reduced-motion: reduce")
}

pub fn dark_mode() -> bool {
    prefers("prefers-color-scheme: dark")
}

pub fn module_loaded(_: &str) -> bool {
    false
}
