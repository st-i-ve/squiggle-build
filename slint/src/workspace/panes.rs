//! Pages that are only looked at: the one beside the page that is edited, and the peek.
//!
//! There is only ever one editor that can change something. A click in the page beside swaps the
//! two, so a page is never edited in two places, and undo stays with its page. What is shown here
//! is a copy, made anew whenever the tab or its pages change.

use std::cell::RefCell;
use crate::os::Instant;

use notes_model::Doc;
use notes_model::boardpage::board_card;
use notes_model::tabs::{Tab, View};
use slint::{ComponentHandle, ModelRc};

use super::tabs;
use crate::editor::{Editor, Request};
use crate::shell::{Shell, name};
use crate::ui::{App, BlockView, Host, PaneView, PanesUi};
use crate::{act, focus_page, input, media, next_frame, with_app, with_shell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Side,
    Peek,
}

struct Reader {
    page: u32,
    editor: Editor,
}

thread_local! {
    static SIDE: RefCell<Option<Reader>> = const { RefCell::new(None) };
    static PEEK: RefCell<Option<Reader>> = const { RefCell::new(None) };
}

fn with<R>(pane: Pane, f: impl FnOnce(&mut Reader) -> R) -> Option<R> {
    let place = match pane {
        Pane::Side => &SIDE,
        Pane::Peek => &PEEK,
    };
    place.with(|reader| reader.try_borrow_mut().ok()?.as_mut().map(f))
}

// ---- for the editor ----

pub fn set_blocks(app: &App, pane: Pane, blocks: ModelRc<BlockView>) {
    match pane {
        Pane::Side => app.global::<PanesUi>().set_side_blocks(blocks),
        Pane::Peek => app.global::<PanesUi>().set_peek_blocks(blocks),
    }
}

pub fn size(app: &App, pane: Pane) -> (f32, f32) {
    let ui = app.global::<PanesUi>();
    match pane {
        Pane::Side => (ui.get_side_w(), ui.get_side_h()),
        Pane::Peek => (ui.get_peek_w(), ui.get_peek_h()),
    }
}

/// `place`: left and width of the column, height of the content, scroll position.
/// `cover`: see `Editor::pane_cover`.
pub fn place(
    app: &App,
    pane: Pane,
    place: (f32, f32, f32, f32),
    cover: (f32, i32, i32, slint::Image),
) {
    let (cover_h, cover_art, cover_place, cover_picture) = cover;
    let (column_x, column_w, content_h, scroll) = place;
    let view = PaneView {
        column_x,
        column_w,
        content_h,
        scroll,
        cover_h,
        cover_art,
        cover_place: cover_place as f32,
        cover_picture,
    };
    match pane {
        Pane::Side => app.global::<PanesUi>().set_side(view),
        Pane::Peek => app.global::<PanesUi>().set_peek(view),
    }
}

// ---- opening ----

pub fn connect(app: &App) {
    let ui = app.global::<PanesUi>();
    let pane = |peek: bool| if peek { Pane::Peek } else { Pane::Side };
    ui.on_resized(next_frame);
    ui.on_wheel(move |peek, delta| {
        with(pane(peek), |reader| reader.editor.wheel(delta));
        next_frame();
    });
    ui.on_scroll_to(move |peek, ratio| {
        with(pane(peek), |reader| {
            let most = reader.editor.max_scroll();
            reader.editor.jump_to(most * ratio.clamp(0.0, 1.0));
        });
    });
    ui.on_press(|x, y| {
        swap();
        input(|editor| {
            editor.press(x, y, false, false);
            editor.released();
        });
    });
    ui.on_close_side(|| tabs::go(|tabs| tabs.set_side(None)));
    ui.on_leave_peek(|how| {
        let page = with(Pane::Peek, |reader| reader.page);
        with_app(|app| app.global::<Host>().invoke_close_overlay());
        PEEK.set(None);
        let Some(page) = page else { return };
        if how == "open" {
            act(|shell| shell.open_page(page as i32));
            focus_page();
        } else {
            crate::extend::run(&how, page);
        }
    });
}

pub fn run(name: &str, page: u32) -> bool {
    match name {
        "open-side" => beside(page),
        "peek" => peek(page),
        "swap" => swap(),
        _ => return false,
    }
    true
}

/// Shows a page beside the open one. For the open page itself: closes the other side, or opens
/// it with the page that was open before.
fn beside(page: u32) {
    let tab = tabs::current();
    let View::Page(open) = tab.view else { return tabs::open_page(page) };
    if page == open && tab.side.is_some() {
        return tabs::go(|tabs| tabs.set_side(None));
    }
    let other = with_shell(|shell| {
        let recent = shell.library().by_recent();
        if page == open { recent.into_iter().find(|id| *id != open) } else { Some(page) }
    });
    match other.flatten() {
        Some(other) => tabs::go(|tabs| tabs.set_side(Some(other))),
        None => super::say("There is no other page yet"),
    }
}

/// The page beside becomes the one that is edited. Both stay where they are on the screen.
fn swap() {
    let Some(scroll) = with(Pane::Side, |reader| reader.editor.scroll_of(reader.page)) else {
        return;
    };
    tabs::go(|tabs| tabs.swap());
    input(|editor| editor.jump_to(scroll.unwrap_or(0.0)));
}

pub fn peek(page: u32) {
    let made = with_app(|app| {
        let reader = with_shell(|shell| read(app, shell, page, Pane::Peek)).flatten();
        let shown = reader.is_some();
        PEEK.set(reader);
        shown
    });
    if made == Some(true) {
        super::open_overlay("peek");
        next_frame();
    } else {
        super::say("This page cannot be read");
    }
}

/// Called whenever the tab in front, or the page in it, may have changed.
pub fn show_side(app: &App, shell: &mut Shell, tab: Tab) {
    let ui = app.global::<PanesUi>();
    let side = tab.side.filter(|_| matches!(tab.view, View::Page(_)));
    let reader = side.and_then(|page| {
        let mut reader = read(app, shell, page, Pane::Side)?;
        // The same page again stays where it was.
        let scroll = with(Pane::Side, |old| (old.page == page).then(|| old.editor.scroll_of(page)));
        if let Some(scroll) = scroll.flatten().flatten() {
            reader.editor.jump_to(scroll);
        }
        Some(reader)
    });
    ui.set_side_open(reader.is_some());
    ui.set_side_right(!tab.flipped);
    if reader.is_some() || SIDE.with_borrow(Option::is_some) {
        SIDE.set(reader);
        next_frame();
    }
}

/// Makes a copy of a page to look at. `None` if its file cannot be read.
fn read(app: &App, shell: &mut Shell, page: u32, pane: Pane) -> Option<Reader> {
    let title = shell.title(page).to_string();
    let doc = if shell.editor.has_page(page) {
        notes_model::from_json(&notes_model::to_json(shell.editor.page_doc(page))).ok()?
    } else {
        shell.read(page).ok()?.unwrap_or_else(|| Doc::new(title.clone(), Vec::new()))
    };
    // Only one whiteboard can be drawn on: here it is a picture of itself.
    let doc = if doc.is_board_page() {
        let uid = shell.library().get(page).map(|page| page.uid.clone()).unwrap_or_default();
        Doc::new(title.clone(), vec![board_card(&uid)])
    } else {
        doc
    };
    let ui = app.global::<PanesUi>();
    let (title, icon) = (name(&title).into(), shell.icon(page));
    match pane {
        Pane::Side => {
            ui.set_side_title(title);
            ui.set_side_icon(icon);
        }
        Pane::Peek => {
            ui.set_peek_title(title);
            ui.set_peek_icon(icon);
        }
    }
    let mut editor = Editor::draws_in(app, crate::win::reduced_motion(), Some(pane));
    editor.set_names(shell.editor.names().to_vec());
    editor.add_page(page, doc, true);
    editor.show_page(page);
    if let Some(scroll) = shell.editor.scroll_of(page) {
        editor.jump_to(scroll);
    }
    Some(Reader { page, editor })
}

pub fn restyle() {
    for pane in [Pane::Side, Pane::Peek] {
        with(pane, |reader| reader.editor.restyle());
    }
}

/// Like `Editor::before_frame`, for both.
pub fn before_frame(now: Instant) -> bool {
    // A peek that was closed with Escape or a click beside it.
    let peeking = with_app(|app| app.global::<Host>().get_overlay() == "peek") == Some(true);
    if !peeking && PEEK.with_borrow(Option::is_some) {
        PEEK.set(None);
    }
    let mut gliding = false;
    for pane in [Pane::Side, Pane::Peek] {
        let wants = with(pane, |reader| {
            gliding |= reader.editor.before_frame(now);
            reader.editor.take_requests()
        });
        for request in wants.unwrap_or_default() {
            if let Request::LoadPicture(file) = request {
                load_picture(pane, file);
            }
        }
    }
    gliding
}

fn load_picture(pane: Pane, file: String) {
    if file.starts_with(crate::editor::BOARD_PICTURE) {
        return crate::boards::picture_of_page(file, move |file, image| {
            with(pane, |reader| reader.editor.picture_ready(file, image));
        });
    }
    let folder = with_shell(|shell| shell.files()).flatten();
    crate::os::thread::spawn(move || {
        let path = folder.and_then(|folder| media::kept_path(&folder, &file));
        let read = path.and_then(|path| media::read_picture(&path));
        let _ = slint::invoke_from_event_loop(move || {
            let image = read.map(|(pixels, _)| crate::to_image(&pixels));
            with(pane, |reader| reader.editor.picture_ready(file, image));
        });
    });
}
