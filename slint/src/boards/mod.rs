//! What the whiteboard can do besides drawing on it: files, templates, presenting, a small map,
//! and frames shown inside pages.
//!
//! Drawings are made on the main thread, which has the fonts, and painted on others.

mod export;
mod map;
mod own;
mod scene;
mod show;

use std::cell::RefCell;
use std::path::PathBuf;

use notes_model::canvas::{Body, Canvas, Id, Rect, templates};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

use crate::canvas::draw::{Artist, Placed, Rgba, paint};
use crate::canvas::with_board;
use crate::ui::{App, BoardMore};
use crate::{media, with_app, with_shell};

pub use map::seen;

pub fn connect(app: &App) {
    let more = app.global::<BoardMore>();
    show::connect(&more);
    own::connect(&more);
    map::connect(&more);
}

pub fn run(name: &str) {
    match name {
        "board-present" => show::start(),
        "board-templates" => own::open(),
        "board-export" => export_board(),
        "board-map" => map::toggle(),
        _ => {}
    }
}

fn say(text: &str) {
    with_shell(|shell| shell.say(text, ""));
}

/// The folder with the pictures of this session.
fn pictures() -> Option<PathBuf> {
    with_shell(|shell| shell.files()).flatten()
}

thread_local! {
    /// One of our own, because the whiteboard's is only there while it is open.
    static ARTIST: RefCell<Option<Artist>> = const { RefCell::new(None) };
}

/// The artist, with the colours of now. Must not be called inside itself.
fn with_artist<R>(f: impl FnOnce(&mut Artist) -> R) -> Option<R> {
    let palette = with_app(crate::canvas::palette)?;
    ARTIST.with_borrow_mut(|artist| {
        let artist = artist.get_or_insert_with(|| Artist::new(palette.clone()));
        artist.palette = palette;
        Some(f(artist))
    })
}

/// Looks at the board of the open page, whether it is on the screen or not.
fn look<R>(f: impl FnOnce(&mut Artist, &Canvas) -> R) -> Option<R> {
    with_artist(|artist| {
        with_shell(|shell| shell.editor.board().map(|(_, canvas)| f(artist, canvas))).flatten()
    })
    .flatten()
}

/// What is selected on the whiteboard, if it is on the screen.
fn selected() -> Vec<Id> {
    with_board(|stage, _| stage.board.selected.clone()).unwrap_or_default()
}

/// What is drawn, where, and on which paper.
type Made = (Vec<Placed>, Rect, Rgba);
type Buffer = SharedPixelBuffer<Rgba8Pixel>;

/// Paints a part of a board to at most `w` by `h` pixels. For any thread.
fn picture(items: &[Placed], area: Rect, w: f32, h: f32, paper: Option<Rgba>) -> Buffer {
    let scale = (w / area.w.max(1.0)).min(h / area.h.max(1.0));
    let side = |units: f32| (units * scale).round().clamp(1.0, 8192.0) as u32;
    let (wide, high) = (side(area.w), side(area.h));
    let mut buffer = Buffer::new(wide, high);
    let bytes = buffer.make_mut_bytes();
    if let Some(color) = paper {
        bytes.chunks_exact_mut(4).for_each(|pixel| pixel.copy_from_slice(&color));
    }
    paint(items, area, scale, bytes, wide, high);
    buffer
}

fn image(buffer: Buffer) -> Image {
    Image::from_rgba8_premultiplied(buffer)
}

/// The box of everything that is drawn.
fn whole(canvas: &Canvas) -> Option<Rect> {
    canvas.items().filter(|item| !item.hidden()).map(|item| item.covers()).reduce(Rect::union)
}

/// The colour of the paper in a frame.
fn paper_of(canvas: &Canvas, frame: Id, artist: &Artist) -> Rgba {
    match canvas.get(frame).map(|item| &item.body) {
        Some(Body::Frame(frame)) if frame.fill.0 != 0 => artist.palette.soft(frame.fill),
        _ => artist.palette.paper,
    }
}

/// A whiteboard for the card on another page, in the shape of a screen. `name` is that of the
/// picture, see `Editor::board_picture`. `done` gets the picture, on the main thread.
pub fn picture_of_page(name: String, done: impl FnOnce(String, Option<Image>) + Send + 'static) {
    let files = pictures();
    let uid = name.trim_start_matches(crate::editor::BOARD_PICTURE).split(' ').next().unwrap_or("");
    let look = |f: &mut dyn FnMut(&mut Artist, &Canvas) -> Option<Made>| {
        with_artist(|artist| {
            with_shell(|shell| {
                let id = shell.library().by_uid(uid)?;
                if shell.editor.has_page(id) {
                    return f(artist, &shell.editor.page_doc(id).board);
                }
                f(artist, &shell.read(id).ok()??.board)
            })
            .flatten()
        })
        .flatten()
    };
    let made = look(&mut |artist, canvas| {
        let mut area = whole(canvas)?.grown(24.0);
        // A small drawing is not blown up, and everything keeps its shape.
        let (w, h) = (area.w.max(area.h * 16.0 / 9.0).max(800.0), area.h.max(area.w * 9.0 / 16.0).max(450.0));
        (area.x, area.y) = (area.x - (w - area.w) / 2.0, area.y - (h - area.h) / 2.0);
        (area.w, area.h) = (w, h);
        let items = scene::scene(artist, canvas, files.as_deref(), &|_| false);
        Some((items, area, artist.palette.paper))
    });
    crate::os::thread::spawn(move || {
        let painted = made.map(|(items, area, paper)| picture(&items, area, 1600.0, 900.0, Some(paper)));
        let _ = slint::invoke_from_event_loop(move || {
            done(name, painted.map(image));
        });
    });
}

/// Writes what is selected, or everything, into a PNG or SVG file that the user names.
fn export_board() {
    let files = pictures();
    let selected = selected();
    let made = look(|artist, canvas| {
        if let [one] = selected[..]
            && let Some(item) = canvas.get(one).cloned()
            && let Body::Frame(frame) = &item.body
        {
            // A frame is a page of its own: exactly its size, with all that lies in it.
            let paper = paper_of(canvas, one, artist);
            let items = scene::slide(artist, canvas, files.as_deref(), &item.rect);
            return Some((items, item.rect, paper, frame.title.clone()));
        }
        let part = (!selected.is_empty()).then(|| templates::take(canvas, &selected));
        let board = part.as_ref().unwrap_or(canvas);
        let area = whole(board)?.grown(24.0);
        let items = scene::scene(artist, board, files.as_deref(), &|_| false);
        Some((items, area, artist.palette.paper, "Whiteboard".to_string()))
    });
    let Some((items, area, paper, name)) = made.flatten() else {
        say("There is nothing on the whiteboard yet");
        return;
    };
    let owner = media::front_window();
    crate::os::thread::spawn(move || {
        let Some(path) = crate::dialogs::save_drawing(owner, &name) else { return };
        let svg = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("svg"));
        let bytes = if svg {
            Some(export::svg(&items, area, Some(paper)).into_bytes())
        } else {
            export::png(&items, area, 2.0, Some(paper))
        };
        let done = bytes.is_some_and(|bytes| crate::os::fs::write(&path, bytes).is_ok());
        let _ = slint::invoke_from_event_loop(move || {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if done { say(&format!("Saved {name}")) } else { say(&format!("Could not save {name}")) }
        });
    });
}

fn with_more(f: impl FnOnce(&BoardMore)) {
    with_app(|app| f(&app.global::<BoardMore>()));
}
