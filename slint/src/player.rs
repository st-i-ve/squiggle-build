//! Plays the sound files on a page, with what Windows has for it. One at a time.

use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::Media::Multimedia::mciSendStringW;
use windows::core::HSTRING;

use crate::ui::{App, Player};

const LOOK: Duration = Duration::from_millis(200);

struct Playing {
    block: i32,
    length: f64,
}

thread_local! {
    static PLAYING: RefCell<Option<Playing>> = const { RefCell::new(None) };
    static TIMER: Timer = Timer::default();
}

/// Windows answers in words. `None`: it could not do it.
fn tell(command: &str) -> Option<String> {
    let mut answer = [0u16; 128];
    // SAFETY: the text ends in a zero, and `answer` outlives the call.
    let error = unsafe { mciSendStringW(&HSTRING::from(command), Some(&mut answer), None) };
    let end = answer.iter().position(|c| *c == 0).unwrap_or(answer.len());
    (error == 0).then(|| String::from_utf16_lossy(&answer[..end]))
}

fn number(command: &str) -> f64 {
    tell(command).and_then(|text| text.trim().parse().ok()).unwrap_or(0.0)
}

pub fn connect(app: &App) {
    app.global::<Player>().on_seek(seek);
}

fn stop() {
    if PLAYING.take().is_some() {
        tell("close notes-sound");
    }
    TIMER.with(Timer::stop);
}

/// Starts or pauses the sound of a block. Returns false if Windows cannot play the file.
pub fn press(block: i32, file: &Path) -> bool {
    let here = PLAYING.with_borrow(|playing| playing.as_ref().is_some_and(|one| one.block == block));
    if here {
        let playing = tell("status notes-sound mode").is_some_and(|mode| mode == "playing");
        tell(if playing { "pause notes-sound" } else { "play notes-sound" });
        // From the end, it starts over.
        if !playing && number("status notes-sound position") >= number("status notes-sound length") {
            tell("play notes-sound from 0");
        }
    } else {
        stop();
        let name = file.to_string_lossy().replace('"', "");
        // The type is given, or Windows only knows a few endings.
        let open = format!("open \"{name}\" type mpegvideo alias notes-sound");
        if tell(&open).is_none() || tell("play notes-sound").is_none() {
            tell("close notes-sound");
            show();
            return false;
        }
        tell("set notes-sound time format milliseconds");
        PLAYING.set(Some(Playing { block, length: number("status notes-sound length") }));
        TIMER.with(|timer| timer.start(TimerMode::Repeated, LOOK, show));
    }
    show();
    true
}

/// To a part of the sound, from 0 to 1.
fn seek(part: f32) {
    let Some(length) = PLAYING.with_borrow(|playing| playing.as_ref().map(|one| one.length)) else { return };
    let was_playing = tell("status notes-sound mode").is_some_and(|mode| mode == "playing");
    tell(&format!("seek notes-sound to {:.0}", length * f64::from(part.clamp(0.0, 1.0))));
    if was_playing {
        tell("play notes-sound");
    }
    show();
}

fn clock(milliseconds: f64) -> String {
    let seconds = (milliseconds / 1000.0) as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn show() {
    let now = PLAYING.with_borrow(|playing| playing.as_ref().map(|one| (one.block, one.length)));
    let (block, length) = now.unwrap_or((-1, 0.0));
    let at = if block < 0 { 0.0 } else { number("status notes-sound position") };
    let playing = block >= 0 && tell("status notes-sound mode").is_some_and(|mode| mode == "playing");
    if !playing {
        TIMER.with(Timer::stop);
    } else {
        TIMER.with(|timer| {
            if !timer.running() {
                timer.start(TimerMode::Repeated, LOOK, show);
            }
        });
    }
    crate::with_app(|app| {
        let player = app.global::<Player>();
        player.set_block(block);
        player.set_playing(playing);
        player.set_part((at / length.max(1.0)) as f32);
        player.set_time(format!("{} / {}", clock(at), clock(length)).into());
    });
}
