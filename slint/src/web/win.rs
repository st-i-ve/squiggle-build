//! What the browser can tell us: the same questions as in win.rs.

use std::path::Path;

use slint::winit_030::winit::window::WindowAttributes;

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
