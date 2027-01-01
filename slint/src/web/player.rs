//! Plays the sound files on a page. One at a time.

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use js_sys::Uint8Array;
use slint::{ComponentHandle, Timer, TimerMode};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::io;
use crate::ui::{App, Player};

const LOOK: Duration = Duration::from_millis(200);

thread_local! {
    /// The block whose sound it is, or -1.
    static BLOCK: Cell<i32> = const { Cell::new(-1) };
    static TIMER: Timer = Timer::default();
}

pub fn connect(app: &App) {
    app.global::<Player>().on_seek(|part| {
        io::sound_seek(part.clamp(0.0, 1.0));
        show();
    });
}

/// Starts or pauses the sound of a block.
pub fn press(block: i32, file: &Path) -> bool {
    if BLOCK.get() == block {
        io::sound_press();
    } else {
        let Ok(bytes) = crate::os::fs::read(file) else { return false };
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let begun = io::sound_open(&name, Uint8Array::from(bytes.as_slice()));
        BLOCK.set(block);
        spawn_local(async move {
            let works = JsFuture::from(begun).await.is_ok_and(|problem| problem.is_undefined());
            if !works && BLOCK.get() == block {
                io::sound_stop();
                BLOCK.set(-1);
                crate::say("This browser cannot play this file");
            }
            show();
        });
    }
    TIMER.with(|timer| timer.start(TimerMode::Repeated, LOOK, show));
    show();
    true
}

fn clock(milliseconds: f64) -> String {
    let seconds = (milliseconds / 1000.0) as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn show() {
    let now = io::sound_now();
    let [at, length, playing] = now.as_slice() else { return };
    if *playing == 0.0 {
        TIMER.with(Timer::stop);
    }
    crate::with_app(|app| {
        let player = app.global::<Player>();
        player.set_block(BLOCK.get());
        player.set_playing(*playing != 0.0);
        player.set_part((at / length.max(1.0)) as f32);
        player.set_time(format!("{} / {}", clock(*at), clock(*length)).into());
    });
}
