//! `--bench`: drives the real window through the real input path and writes the times down.
//!
//! A frame counts as shown once Slint has drawn it and handed it to Windows. What comes after
//! that (GPU work still in flight, the desktop compositor, the screen) is not in the numbers.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::os::Instant;

use notes_model::Kind;
use serde_json::{Value, json};
use slint::platform::{Key, WindowEvent};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, SharedString, Timer};

use crate::{next_frame, win, with_app, with_editor};

#[cfg(not(target_family = "wasm"))]
const TIMEOUT: Duration = Duration::from_secs(90);
const KEYS: usize = 200;
const ENTERS: usize = 30;
const SCROLL_SECONDS: f32 = 4.0;
const PHRASE: &str = "the quick brown fox jumps over the lazy dog ";

/// Set once at the start; also tells every thread where to write.
static OUT: OnceLock<PathBuf> = OnceLock::new();
/// Only one report is ever written.
static WRITTEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq)]
enum Step {
    FirstFrame,
    Ready,
    Settle,
    Type,
    Enter,
    Scroll(Instant),
    Done,
}

struct Bench {
    step: Step,
    renderer: String,
    /// When the key we are waiting to see was sent.
    sent: Option<Instant>,
    first_paint: Option<f64>,
    page_ready: Option<f64>,
    memory: Option<(f64, usize)>,
    keys: Vec<f64>,
    enters: Vec<f64>,
    scroll_ends: Vec<Instant>,
    scroll_work: Vec<f64>,
    /// The block under test and what it looked like before.
    block: usize,
    before: usize,
    remarks: Vec<String>,
}

thread_local! {
    static BENCH: RefCell<Option<Bench>> = const { RefCell::new(None) };
}

fn state<R>(f: impl FnOnce(&mut Bench) -> R) -> Option<R> {
    BENCH.with(|cell| cell.borrow_mut().as_mut().map(f))
}

fn step() -> Step {
    state(|b| b.step).unwrap_or(Step::Done)
}

pub fn active() -> bool {
    OUT.get().is_some()
}

pub fn finished() -> bool {
    WRITTEN.load(Ordering::SeqCst)
}

pub fn scrolling() -> bool {
    matches!(step(), Step::Scroll(_))
}

/// Called first thing in `main`, so that every failure from here on leaves a file.
pub fn arm(out: PathBuf, renderer: String) {
    let _ = OUT.set(out);
    #[cfg(not(target_family = "wasm"))]
    crate::os::thread::spawn(|| {
        crate::os::thread::sleep(TIMEOUT);
        fail("timed out after 90 s; was the window minimised, covered or on a locked screen?");
        std::process::exit(1);
    });
    #[cfg(not(target_family = "wasm"))]
    std::panic::set_hook(Box::new(|info| {
        fail(&format!("crashed: {info}"));
        std::process::exit(1);
    }));
    BENCH.set(Some(Bench {
        step: Step::FirstFrame,
        renderer,
        sent: None,
        first_paint: None,
        page_ready: None,
        memory: None,
        keys: Vec::new(),
        enters: Vec::new(),
        scroll_ends: Vec::new(),
        scroll_work: Vec::new(),
        block: 0,
        before: 0,
        remarks: Vec::new(),
    }));
}

/// Writes an error report. Does nothing outside the bench or after the real report.
pub fn fail(message: &str) {
    let names = [
        "first_paint", "page_ready", "key_p50", "key_p95", "key_max", "enter_p95", "scroll_p95",
        "scroll_over_16ms", "memory_mb",
    ];
    let mut report = json!({ "app": "slint", "version": env!("CARGO_PKG_VERSION") });
    for name in names {
        report[name] = Value::Null;
    }
    report["error"] = message.into();
    report["notes"] = "The test did not finish, so nothing is reported.".into();
    write(&report);
}

fn write(report: &Value) {
    let Some(out) = OUT.get() else { return };
    if !WRITTEN.swap(true, Ordering::SeqCst) {
        let text = serde_json::to_string_pretty(report).unwrap_or_default();
        if win::in_browser() {
            win::report(&text);
        } else if crate::os::fs::write(out, text).is_err() {
            std::process::exit(1);
        }
    }
}

fn after(ms: u64, f: impl FnOnce() + 'static) {
    Timer::single_shot(Duration::from_millis(ms), f);
}

fn ms(from: Instant, to: Instant) -> f64 {
    (to - from).as_secs_f64() * 1000.0
}

// ---- frames ----

pub fn before_frame(now: Instant) {
    if let Step::Scroll(from) = step() {
        let part = ((now - from).as_secs_f32() / SCROLL_SECONDS).min(1.0);
        with_editor(|e| e.jump_to(e.max_scroll() * part));
    }
}

/// `start` is when Windows asked for the frame, `end` is when it had been handed over.
pub fn after_frame(start: Instant, end: Instant) {
    match step() {
        Step::FirstFrame => {
            let age = win::process_age_ms();
            state(|b| {
                b.first_paint = age;
                b.step = Step::Ready;
            });
            check_ready();
            // On a build machine the window may never become the active one.
            after(1500, || {
                if step() == Step::Ready {
                    state(|b| {
                        b.remarks.push(
                            "Windows did not activate the window within 1.5 s, so the test told \
                             Slint it was active; page_ready includes that wait"
                                .into(),
                        )
                    });
                    dispatch(WindowEvent::WindowActiveChanged(true));
                    with_app(|app| app.invoke_focus_page());
                    next_frame();
                }
            });
        }
        Step::Ready => check_ready(),
        Step::Type | Step::Enter => {
            let Some(sent) = state(|b| b.sent.take_if(|sent| start >= *sent)).flatten() else {
                return;
            };
            let took = ms(sent, end);
            if step() == Step::Type {
                let done = state(|b| {
                    b.keys.push(took);
                    b.keys.len()
                });
                let done = done.unwrap_or(0);
                if done < KEYS {
                    // Uneven gaps, so that keys do not lock on to the screen's rhythm.
                    after(30 + (done as u64 * 7) % 21, send_key);
                } else {
                    after(100, check_typing);
                }
            } else {
                let done = state(|b| {
                    b.enters.push(took);
                    b.enters.len()
                });
                if done.unwrap_or(0) < ENTERS {
                    after(30, prepare_enter);
                } else {
                    after(100, check_enters);
                }
            }
        }
        Step::Scroll(from) => {
            state(|b| {
                b.scroll_ends.push(end);
                b.scroll_work.push(ms(start, end));
            });
            if (start - from).as_secs_f32() >= SCROLL_SECONDS {
                finish();
            }
        }
        Step::Settle | Step::Done => {}
    }
}

/// Ready means: the page is on screen and typing would land in it.
fn check_ready() {
    if with_app(|app| app.get_input_focused()) != Some(true) {
        return;
    }
    let age = win::process_age_ms();
    state(|b| {
        b.page_ready = age;
        b.step = Step::Settle;
    });
    after(1000, || {
        let memory = win::tree_memory_mb();
        state(|b| b.memory = memory);
        start_typing();
    });
}

// ---- typing ----

fn dispatch(event: WindowEvent) {
    // No state may be borrowed here: this calls straight back into the editor.
    with_app(|app| app.window().dispatch_event(event));
}

fn press(text: SharedString) {
    dispatch(WindowEvent::KeyPressed { text: text.clone() });
    dispatch(WindowEvent::KeyReleased { text });
}

fn start_typing() {
    // The longest paragraph near the middle of the page, with the caret in its middle.
    let found = with_editor(|e| {
        let blocks = e.doc().blocks();
        let middle = blocks.len() / 2;
        let near = middle.saturating_sub(50)..(middle + 50).min(blocks.len());
        let block = near
            .filter(|i| blocks[*i].kind == Kind::P)
            .max_by_key(|i| blocks[*i].text.len())?;
        let text = blocks[block].text.as_str();
        let off = text.char_indices().map(|(i, _)| i).find(|i| *i >= text.len() / 2)?;
        let before = text.len();
        e.place_caret(block, off);
        Some((block, before))
    });
    let Some((block, before)) = found.flatten() else {
        fail("no paragraph near the middle of the page");
        return quit();
    };
    state(|b| {
        b.block = block;
        b.before = before;
        b.step = Step::Type;
    });
    after(500, send_key);
}

fn send_key() {
    let done = state(|b| {
        b.sent = Some(Instant::now());
        b.keys.len()
    });
    let at = done.unwrap_or(0) % PHRASE.len();
    press(PHRASE[at..at + 1].into());
}

fn check_typing() {
    let (block, before) = state(|b| (b.block, b.before)).unwrap_or_default();
    let now = with_editor(|e| e.doc().blocks()[block].text.len()).unwrap_or(0);
    if now != before + KEYS {
        fail(&format!("typed {KEYS} characters but the block grew by {}", now as i64 - before as i64));
        return quit();
    }
    let blocks = with_editor(|e| e.doc().blocks().len()).unwrap_or(0);
    state(|b| {
        b.before = blocks;
        b.step = Step::Enter;
    });
    prepare_enter();
}

// ---- Enter ----

/// Puts the caret five characters into the block, so that every Enter is a real split.
fn prepare_enter() {
    let block = state(|b| b.block).unwrap_or(0);
    with_editor(|e| {
        let text = e.doc().blocks()[block].text.as_str();
        let off = text.char_indices().nth(5).map_or(text.len(), |(i, _)| i);
        e.place_caret(block, off);
    });
    after(50, || {
        state(|b| {
            b.sent = Some(Instant::now());
            b.block += 1;
        });
        press(Key::Return.into());
    });
}

fn check_enters() {
    let before = state(|b| b.before).unwrap_or(0);
    let now = with_editor(|e| e.doc().blocks().len()).unwrap_or(0);
    if now != before + ENTERS {
        fail(&format!("pressed Enter {ENTERS} times but got {} new blocks", now as i64 - before as i64));
        return quit();
    }
    with_editor(|e| e.jump_to(0.0));
    after(500, || {
        state(|b| b.step = Step::Scroll(Instant::now()));
        next_frame();
    });
}

// ---- the report ----

fn quit() {
    state(|b| b.step = Step::Done);
    let _ = slint::quit_event_loop();
}

/// Nearest-rank percentile.
fn percentile(values: &[f64], p: f64) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    sorted.get(rank.saturating_sub(1)).copied()
}

fn round(value: Option<f64>) -> Value {
    value.map_or(Value::Null, |v| json!((v * 100.0).round() / 100.0))
}

fn finish() {
    let window = with_app(|app| {
        let size = app.window().size();
        let refresh = app
            .window()
            .with_winit_window(|w| w.current_monitor()?.refresh_rate_millihertz())
            .flatten()
            .map_or("unknown refresh rate".into(), |hz| format!("{:.2} Hz", hz as f64 / 1000.0));
        let scale = app.window().scale_factor();
        format!("{}x{} physical pixels at scale {scale}, {refresh}", size.width, size.height)
    })
    .unwrap_or_default();

    let report = state(|b| {
        let gaps: Vec<f64> = b.scroll_ends.windows(2).map(|w| ms(w[0], w[1])).collect();
        let over = |limit: f64| gaps.iter().filter(|gap| **gap > limit).count();
        let graphics = match b.renderer.as_str() {
            "skia" if win::module_loaded("d3d10warp.dll") => {
                "Direct3D's software device (WARP) is loaded: probably no real GPU was used"
            }
            "skia" if win::module_loaded("d3d12.dll") => "Direct3D 12 is loaded",
            "skia" => "Direct3D 12 is NOT loaded, which should not happen",
            "femtovg" if win::in_browser() => "WebGL",
            "skia-opengl" | "femtovg" => "OpenGL",
            _ => "drawn on the CPU",
        };
        let processes = b.memory.map_or(0, |m| m.1);
        let mut notes = vec![
            format!("Renderer asked for: {}; {graphics}. Window: {window}.", b.renderer),
            "Every frame time ends when Slint's draw call, present included, has returned. GPU \
             work still queued, the desktop compositor and the screen come on top and are not \
             measured, so the eye sees everything somewhat later."
                .into(),
            "first_paint: from process creation as Windows reports it to the end of the first \
             frame drawn after the window was shown. Slint draws one frame before that, while \
             the window is still hidden; it is not counted."
                .into(),
            "page_ready: the same clock, once the hidden text input also has the keyboard focus. \
             The page is loaded before the window opens, so this is often the same frame as \
             first_paint."
                .into(),
            "key_*: 200 characters into one paragraph in the middle of the page, 30 to 50 ms \
             apart, from handing the key to Slint to the end of the first frame started after \
             it. The key is injected into Slint, so the keyboard, the Windows message queue and \
             winit are not included."
                .into(),
            "Since version 0.3 the text is drawn in Inter and JetBrains Mono, loaded from the \
             .exe, and there is a sidebar, so 0.1 and 0.3 do not draw the same screen."
                .into(),
            "enter_p95: 30 splits, each 5 characters into a block, measured the same way.".into(),
            format!(
                "scroll_p95: time between the ends of neighbouring frames, {} frames in {} s. \
                 scroll_over_16ms counts gaps above 16.67 ms; on a 60 Hz screen normal timer \
                 jitter puts about half of perfectly good frames there, so read \
                 scroll_over_20ms for frames that were really late. scroll_work_p95 is our own \
                 time per frame and can include waiting for the screen. The position is set \
                 directly, not through the mouse wheel.",
                b.scroll_ends.len(),
                SCROLL_SECONDS
            ),
            format!(
                "memory_mb: private commit (not working set) 1 s after page_ready, {processes} \
                 process(es). Memory the graphics driver keeps elsewhere is not included."
            ),
        ];
        notes.extend(b.remarks.iter().map(|remark| format!("{remark}.")));
        json!({
            "app": "slint",
            "version": env!("CARGO_PKG_VERSION"),
            "first_paint": round(b.first_paint),
            "page_ready": round(b.page_ready),
            "key_p50": round(percentile(&b.keys, 50.0)),
            "key_p95": round(percentile(&b.keys, 95.0)),
            "key_max": round(percentile(&b.keys, 100.0)),
            "enter_p95": round(percentile(&b.enters, 95.0)),
            "scroll_p95": round(percentile(&gaps, 95.0)),
            "scroll_over_16ms": over(1000.0 / 60.0),
            "memory_mb": round(b.memory.map(|m| m.0)),
            "scroll_over_20ms": over(20.0),
            "scroll_frames": b.scroll_ends.len(),
            "scroll_work_p95": round(percentile(&b.scroll_work, 95.0)),
            "memory_end_mb": round(win::tree_memory_mb().map(|m| m.0)),
            "notes": notes.join(" "),
        })
    });
    if let Some(report) = report {
        write(&report);
    }
    quit();
}
