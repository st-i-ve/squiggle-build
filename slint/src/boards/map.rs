//! The small map of the whole board in the corner.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use notes_model::canvas::{Canvas, Rect, pt};
use slint::{Timer, TimerMode};

use super::{image, look, picture, pictures, say, scene, whole, with_more};
use crate::canvas::with_board;
use crate::ui::BoardMore;

/// The size in ui/board-more.slint, and twice as many pixels.
const SIZE: (f32, f32) = (200.0, 140.0);
/// The map is drawn again when nothing has changed for this long.
const REST: Duration = Duration::from_millis(600);

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
    /// The board and version the map shows or is being drawn for.
    static REV: Cell<Option<u64>> = const { Cell::new(None) };
    /// The part of the board that the map shows.
    static AREA: Cell<Rect> = Cell::new(Rect::new(0.0, 0.0, 1.0, 1.0));
    static WAIT: RefCell<Timer> = RefCell::new(Timer::default());
}

pub fn connect(more: &BoardMore) {
    more.on_map_toggled(toggle);
    more.on_map_go(|x, y| {
        let area = AREA.get();
        with_board(|stage, _| {
            let half = pt(stage.board.size.0, stage.board.size.1) * (0.5 / stage.board.view.zoom);
            stage.board.view.at = pt(area.x + x * area.w, area.y + y * area.h) - half;
        });
    });
}

pub fn toggle() {
    if with_board(|_, _| ()).is_none() {
        return say("Open the whiteboard of this page first");
    }
    let open = !OPEN.get();
    OPEN.set(open);
    REV.set(None);
    with_more(|more| more.set_map_open(open));
    if open {
        redraw();
        with_board(|_, _| ()); // Places the box of the view.
    }
}

/// The whiteboard was drawn: the view or the items may have changed. Runs on every frame of a
/// pan, so it only moves the box; the map itself waits until things are quiet.
pub fn seen(more: &BoardMore, visible: Rect, rev: u64) {
    if !OPEN.get() {
        return;
    }
    let area = AREA.get();
    let part = |from: f32, size: f32, start: f32, whole: f32| {
        let low = ((from - start) / whole).clamp(0.0, 1.0);
        let high = ((from + size - start) / whole).clamp(0.0, 1.0);
        (low, high - low)
    };
    let (x, w) = part(visible.x, visible.w, area.x, area.w);
    let (y, h) = part(visible.y, visible.h, area.y, area.h);
    more.set_map_x(x);
    more.set_map_y(y);
    more.set_map_w(w);
    more.set_map_h(h);
    if REV.replace(Some(rev)) != Some(rev) {
        WAIT.with_borrow(|timer| timer.start(TimerMode::SingleShot, REST, redraw));
    }
}

/// The board as large as the map can show it, with some room around it.
fn area_of(canvas: &Canvas) -> Option<Rect> {
    let all = whole(canvas)?.grown(40.0);
    let scale = (all.w / SIZE.0).max(all.h / SIZE.1);
    let (w, h) = (SIZE.0 * scale, SIZE.1 * scale);
    let center = all.center();
    Some(Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h))
}

fn redraw() {
    let files = pictures();
    let made = look(|artist, canvas| {
        let area = area_of(canvas)?;
        Some((scene::scene(artist, canvas, files.as_deref(), &|_| false), area))
    });
    let Some((items, area)) = made.flatten() else {
        with_more(|more| more.set_map(slint::Image::default()));
        return;
    };
    crate::os::thread::spawn(move || {
        let buffer = picture(&items, area, 2.0 * SIZE.0, 2.0 * SIZE.1, None);
        let _ = slint::invoke_from_event_loop(move || {
            AREA.set(area);
            with_more(|more| more.set_map(image(buffer)));
            with_board(|_, _| ());
        });
    });
}
