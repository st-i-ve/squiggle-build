//! Presenting the frames of a whiteboard, one after the other, on the whole screen.

use std::cell::RefCell;
use std::collections::HashMap;

use notes_model::canvas::{Body, Id, Rect, links};
use slint::{ComponentHandle, Image};

use super::{image, look, paper_of, picture, pictures, say, scene, selected, with_more};
use crate::ui::{BoardMore, Host};
use crate::with_app;

struct Show {
    slides: Vec<(Id, String, Rect)>,
    at: usize,
    /// In pixels of the screen.
    size: (f32, f32),
    /// Slides painted for this size, and `None` for those on their way.
    ready: HashMap<usize, Option<Image>>,
    /// The window filled the screen before.
    was_full: bool,
    /// Tells a late picture from one for this show and size.
    turn: u32,
}

thread_local! {
    static SHOW: RefCell<Option<Show>> = const { RefCell::new(None) };
}

pub fn connect(more: &BoardMore) {
    more.on_show_size(|w, h| {
        let scale = with_app(|app| app.window().scale_factor()).unwrap_or(1.0);
        SHOW.with_borrow_mut(|show| {
            let Some(show) = show else { return };
            let size = ((w * scale).round(), (h * scale).round());
            if size != show.size && size.0 >= 1.0 && size.1 >= 1.0 {
                show.size = size;
                show.ready.clear();
                show.turn += 1;
            }
        });
        bring();
    });
    more.on_step(|by| {
        SHOW.with_borrow_mut(|show| {
            let Some(show) = show else { return };
            let last = show.slides.len().saturating_sub(1) as i32;
            show.at = (show.at as i32).saturating_add(by).clamp(0, last) as usize;
        });
        bring();
    });
    more.on_end_show(|| {
        let Some(show) = SHOW.take() else { return };
        with_app(|app| app.window().set_fullscreen(show.was_full));
        with_more(|more| more.set_slide(Image::default()));
    });
}

/// Begins with the selected frame, or with the first one.
pub fn start() {
    let selected = selected();
    let slides = look(|_, canvas| {
        let slides: Vec<_> = links::slides(canvas)
            .into_iter()
            .filter_map(|id| {
                let item = canvas.get(id)?;
                let Body::Frame(frame) = &item.body else { return None };
                Some((id, frame.title.clone(), item.rect))
            })
            .collect();
        let chosen = |(id, ..): &(Id, String, Rect)| selected.contains(id);
        let at = slides.iter().position(chosen).unwrap_or(0);
        (slides, at)
    });
    let Some((slides, at)) = slides.filter(|(slides, _)| !slides.is_empty()) else {
        say("Put a frame on the whiteboard first: press F and draw one");
        return;
    };
    let was_full = with_app(|app| app.window().is_fullscreen()).unwrap_or(false);
    let show = Show { slides, at, size: (0.0, 0.0), ready: HashMap::new(), was_full, turn: 0 };
    SHOW.set(Some(show));
    with_app(|app| {
        app.window().set_fullscreen(true);
        app.global::<Host>().set_overlay("board-present".into());
    });
}

/// Shows the current slide, and gets it and the next one painted.
fn bring() {
    let now = SHOW.with_borrow(|show| {
        let show = show.as_ref()?;
        let (_, title, _) = show.slides.get(show.at)?;
        let ready = show.ready.get(&show.at).cloned().flatten();
        Some((show.at, show.slides.len(), title.clone(), ready))
    });
    let Some((at, count, title, ready)) = now else { return };
    with_more(|more| {
        more.set_slide_index(at as i32);
        more.set_slide_count(count as i32);
        more.set_slide_title(title.into());
        if let Some(ready) = ready {
            more.set_slide(ready);
        }
    });
    for slide in [at, at + 1] {
        prepare(slide);
    }
}

fn prepare(slide: usize) {
    let todo = SHOW.with_borrow_mut(|show| {
        let show = show.as_mut()?;
        let (id, _, area) = show.slides.get(slide)?.clone();
        if show.size.0 < 1.0 || show.ready.contains_key(&slide) {
            return None;
        }
        show.ready.insert(slide, None);
        // Only the last few are kept: each one is as large as the screen.
        let at = show.at;
        show.ready.retain(|other, _| other.abs_diff(at) <= 2 || *other == slide);
        Some((id, area, show.size, show.turn))
    });
    let Some((id, area, size, turn)) = todo else { return };
    let files = pictures();
    let made = look(|artist, canvas| {
        let paper = paper_of(canvas, id, artist);
        (scene::slide(artist, canvas, files.as_deref(), &area), paper)
    });
    let Some((items, paper)) = made else { return };
    crate::os::thread::spawn(move || {
        let buffer = picture(&items, area, size.0, size.1, Some(paper));
        let _ = slint::invoke_from_event_loop(move || {
            let shown = SHOW.with_borrow_mut(|show| {
                let show = show.as_mut().filter(|show| show.turn == turn)?;
                let picture = image(buffer);
                show.ready.insert(slide, Some(picture.clone()));
                (show.at == slide).then_some(picture)
            });
            if let Some(picture) = shown {
                with_more(|more| more.set_slide(picture));
            }
        });
    });
}
