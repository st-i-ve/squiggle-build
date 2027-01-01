//! The wall of sticky notes: ui/stickies.slint shows it, notes-model/src/stickies.rs knows what a
//! note is. The notes are in `stickies.json`, not in pages.
//!
//! `STATE` is only borrowed for a moment, like that of list.rs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use notes_model::clip::blocks_to_json;
use notes_model::stickies::{Mark, Sticky, from_field, from_json, put_on_board, read_line, shown, to_field, to_json, wall};
use notes_model::tabs::View;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, VecModel};

use super::tabs;
use crate::shell::Shell;
use crate::ui::{App, Host, StickyItem, StickyLine, StickyUi};
use crate::{act, pagetools, with_app, with_shell};

const FILE: &str = "stickies.json";
/// Of a new note: yellow, like the real ones.
const FIRST_COLOR: u8 = 4;
const LEAST_WIDE: f32 = 220.0;
const GAP: f32 = 16.0;

#[derive(Default)]
struct State {
    /// With their number in this session.
    notes: Vec<(i32, Sticky)>,
    next: i32,
    read: bool,
    /// The file could not be read, so it must not be written over.
    locked: bool,
    query: String,
    /// How high each note is on the screen.
    heights: HashMap<i32, f32>,
    /// How wide the wall is.
    room: f32,
    /// A new layout is on its way.
    planned: bool,
    /// The note that is written in, or -1.
    editing: i32,
    /// The note that the one in hand changed places with last.
    passed: Option<i32>,
    deleted: Option<(usize, Sticky)>,
    /// The pages in the menu of whiteboards.
    boards: Vec<u32>,
    /// What the button in a message at the bottom would do.
    offer: Option<(String, Offer)>,
    color: Option<u8>,
}

#[derive(Clone, Copy)]
enum Offer {
    Undo,
    Open(u32),
}

impl State {
    fn at(&self, id: i32) -> Option<usize> {
        self.notes.iter().position(|(known, _)| *known == id)
    }

    fn get(&mut self, id: i32) -> Option<&mut Sticky> {
        self.notes.iter_mut().find(|(known, _)| *known == id).map(|(_, note)| note)
    }

    fn add(&mut self, at: usize, note: Sticky) -> i32 {
        self.next += 1;
        self.notes.insert(at.min(self.notes.len()), (self.next, note));
        self.next
    }

    /// The ids in the order of the wall.
    fn order(&self) -> Vec<i32> {
        let list: Vec<Sticky> = self.notes.iter().map(|(_, note)| note.clone()).collect();
        let mut order: Vec<i32> = shown(&list, &self.query).into_iter().map(|i| self.notes[i].0).collect();
        // What is being written stays, whether it fits the search or not.
        if self.editing >= 0 && !order.contains(&self.editing) {
            order.insert(0, self.editing);
        }
        order
    }

    fn columns(&self) -> (usize, f32) {
        let count = (((self.room + GAP) / (LEAST_WIDE + GAP)).floor() as usize).clamp(1, 6);
        (count, ((self.room - GAP * (count - 1) as f32) / count as f32).max(120.0))
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { editing: -1, ..Default::default() });
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(f)
}

// ---- on disk ----

pub fn load() {
    let Some(dir) = super::folder() else { return state(|s| s.read = true) };
    let list = match crate::os::fs::read(dir.join(FILE)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
        Ok(bytes) => {
            let text = String::from_utf8(bytes).unwrap_or_default();
            from_json(text.trim_start_matches('\u{feff}'))
        }
    };
    state(|s| {
        s.read = true;
        s.locked = list.is_none();
        for note in list.unwrap_or_default() {
            s.add(usize::MAX, note);
        }
    });
    if state(|s| s.locked) {
        super::say("stickies.json could not be read, so changes to sticky notes are not saved");
    }
}

fn save() {
    let json = state(|s| {
        // An empty note is one that nobody wrote yet.
        let list: Vec<Sticky> = s.notes.iter().map(|(_, note)| note.clone()).filter(|note| !note.is_blank()).collect();
        (s.read && !s.locked).then(|| to_json(&list))
    });
    if let Some(json) = json {
        super::keep(super::folder(), FILE, json);
    }
}

/// Adds the notes of a backup that are not here. Returns how many.
pub fn bring_back(json: &str) -> usize {
    let count = state(|s| {
        let before = s.notes.len();
        for note in from_json(json).unwrap_or_default() {
            if !s.notes.iter().any(|(_, known)| known.uid == note.uid) {
                s.add(usize::MAX, note);
            }
        }
        s.notes.len() - before
    });
    if count > 0 {
        save();
        refresh();
    }
    count
}

// ---- what is shown ----

/// For a tab that shows the wall. The caller has the shell.
pub fn show(app: &App, _shell: &mut Shell) {
    let host = app.global::<Host>();
    host.set_view_title("Sticky notes".into());
    host.set_view("stickies".into());
    let ui = app.global::<StickyUi>();
    ui.set_wish(ui.get_wish().wrapping_add(1));
    refresh();
}

fn item(note: &Sticky, id: i32, place: (f32, f32), wide: f32) -> StickyItem {
    let lines: Vec<StickyLine> = note.text.trim_end_matches('\n').split('\n').map(|line| {
        let (mark, text) = read_line(line);
        let tick = match mark {
            Mark::None => 0,
            Mark::Open => 1,
            Mark::Done => 2,
        };
        StickyLine { text: text.into(), tick }
    }).collect();
    StickyItem {
        id,
        text: to_field(&note.text).into(),
        lines: lines.as_slice().into(),
        color: note.color.into(),
        pinned: note.pinned,
        x: place.0,
        y: place.1,
        w: wide,
        placed: true,
        when: pagetools::ago(note.edited).into(),
    }
}

/// Once the caller is done with whatever it holds, and only once for many calls.
fn refresh() {
    if state(|s| std::mem::replace(&mut s.planned, true)) {
        return;
    }
    Timer::single_shot(Duration::ZERO, || {
        state(|s| s.planned = false);
        lay_out();
    });
}

/// Every note keeps its row in the model as long as it is there, so that it can glide to its place
/// and the field in it stays.
fn lay_out() {
    let (items, height, count, all, wide) = state(|s| {
        let order = s.order();
        let (columns, wide) = s.columns();
        let known: Vec<bool> = order.iter().map(|id| s.heights.contains_key(id)).collect();
        let heights: Vec<f32> = order.iter().map(|id| s.heights.get(id).copied().unwrap_or(110.0)).collect();
        let (places, height) = wall(&heights, columns, wide, GAP);
        let mut items = Vec::new();
        for ((id, place), known) in order.iter().zip(places).zip(known) {
            let note = s.notes.iter().find(|(there, _)| there == id).map(|(_, note)| note.clone());
            if let Some(note) = note {
                items.push(StickyItem { placed: known, ..item(&note, *id, place, wide) });
            }
        }
        (items, height, order.len(), s.notes.len(), wide)
    });
    with_app(|app| {
        let ui = app.global::<StickyUi>();
        ui.set_wide(wide);
        ui.set_high(height);
        ui.set_empty(all == 0);
        ui.set_count(match count {
            1 => "1 note".into(),
            count => slint::format!("{count} notes"),
        });
        ui.set_order(items.iter().map(|item| item.id).collect::<Vec<i32>>().as_slice().into());
        let model = ui.get_items();
        let Some(model) = model.as_any().downcast_ref::<VecModel<StickyItem>>() else {
            return ui.set_items(ModelRc::new(VecModel::from(items)));
        };
        for i in (0..model.row_count()).rev() {
            if model.row_data(i).is_some_and(|old| !items.iter().any(|item| item.id == old.id)) {
                model.remove(i);
            }
        }
        for mut item in items {
            let at = (0..model.row_count()).find(|i| model.row_data(*i).is_some_and(|old| old.id == item.id));
            let Some(at) = at else {
                model.push(item);
                continue;
            };
            let Some(old) = model.row_data(at) else { continue };
            if old.lines.iter().eq(item.lines.iter()) {
                item.lines = old.lines.clone();
            }
            if old != item {
                model.set_row_data(at, item);
            }
        }
    });
}

// ---- what the user does ----

pub fn run(name: &str) -> bool {
    match name {
        "stickies" => open(),
        "new-sticky" => {
            open();
            new_note();
        }
        _ => return false,
    }
    true
}

fn open() {
    tabs::go(|tabs| {
        tabs.go(View::Stickies);
        true
    });
}

fn new_note() {
    finish();
    let id = state(|s| {
        s.query.clear();
        let color = s.color.unwrap_or(FIRST_COLOR);
        let id = s.add(0, Sticky::new(color, pagetools::now()));
        s.editing = id;
        id
    });
    with_app(|app| app.global::<StickyUi>().set_query("".into()));
    lay_out();
    with_app(|app| app.global::<StickyUi>().set_editing(id));
}

/// The note that is written in is done. One without a word goes away.
fn finish() {
    let id = state(|s| std::mem::replace(&mut s.editing, -1));
    with_app(|app| app.global::<StickyUi>().set_editing(-1));
    if id < 0 {
        return;
    }
    state(|s| {
        if let Some(at) = s.at(id) {
            if s.notes[at].1.is_blank() {
                s.notes.remove(at);
                s.heights.remove(&id);
            } else {
                s.notes[at].1.tidy();
            }
        }
    });
    save();
    refresh();
}

fn change(id: i32, f: impl FnOnce(&mut Sticky)) {
    let known = state(|s| s.get(id).map(f).is_some());
    if known {
        save();
        refresh();
    }
}

fn say(text: &str, button: &str, offer: Offer) {
    state(|s| s.offer = Some((text.into(), offer)));
    with_shell(|shell| shell.say(text, button));
}

/// The button of the message at the bottom. Returns false if the message was not ours.
pub fn toast_clicked() -> bool {
    let text = with_app(|app| app.get_toast_text().to_string()).unwrap_or_default();
    let offer = state(|s| s.offer.take().filter(|(known, _)| *known == text));
    match offer {
        Some((_, Offer::Undo)) => {
            state(|s| {
                if let Some((at, note)) = s.deleted.take() {
                    s.add(at, note);
                }
            });
            save();
            refresh();
        }
        Some((_, Offer::Open(page))) => {
            act(|shell| shell.open_page(page as i32));
        }
        None => return false,
    }
    true
}

fn delete(id: i32) {
    if state(|s| s.editing) == id {
        finish();
    }
    let gone = state(|s| {
        let at = s.at(id)?;
        s.deleted = Some((at, s.notes.remove(at).1));
        s.heights.remove(&id);
        Some(())
    });
    if gone.is_some() {
        save();
        refresh();
        say("Threw away a sticky note", "Undo", Offer::Undo);
    }
}

fn act_on(name: &str, id: i32, value: i32) {
    match name {
        "new" => new_note(),
        "done" => finish(),
        "edit" => {
            if state(|s| s.editing) != id {
                finish();
                state(|s| s.editing = id);
                with_app(|app| app.global::<StickyUi>().set_editing(id));
            }
        }
        "color" => {
            let color = value.clamp(0, 8) as u8;
            state(|s| s.color = Some(color));
            change(id, |note| note.color = color);
        }
        "pin" => change(id, |note| note.pinned = !note.pinned),
        "tick" => change(id, |note| note.tick(value.max(0) as usize)),
        "list" => {
            change(id, Sticky::toggle_list);
            // The field in the note has a text of its own.
            let text = state(|s| s.get(id).map(|note| note.text.clone())).unwrap_or_default();
            with_app(|app| {
                let ui = app.global::<StickyUi>();
                ui.set_new_text(to_field(&text).into());
                ui.set_text_wish(ui.get_text_wish().wrapping_add(1));
            });
        }
        "copy" => {
            let Some(note) = state(|s| s.get(id).cloned()) else { return };
            // A page takes its boxes over as to-dos.
            let done = crate::clipboard::write(&note.text, "", &blocks_to_json(&note.to_blocks()));
            super::say(if done { "Copied the note" } else { "The clipboard is busy. Try again." });
        }
        "delete" => delete(id),
        "boards" => list_boards(),
        "board" => to_board(id, value),
        "to-open-board" => put_here(id),
        _ => {}
    }
}

/// The note in hand is at `x`, `y` on the wall: it changes places with the one below it.
fn drag(id: i32, x: f32, y: f32) {
    let moved = state(|s| {
        let order = s.order();
        let (columns, wide) = s.columns();
        let heights: Vec<f32> = order.iter().map(|id| s.heights.get(id).copied().unwrap_or(110.0)).collect();
        let (places, _) = wall(&heights, columns, wide, GAP);
        let inside = |i: &usize| {
            let ((left, top), height) = (places[*i], heights[*i]);
            x >= left && x <= left + wide && y >= top && y <= top + height
        };
        let over = (0..order.len()).find(inside).map(|i| order[i]).filter(|over| *over != id);
        let Some(over) = over else {
            s.passed = None;
            return false;
        };
        let (Some(from), Some(to)) = (s.at(id), s.at(over)) else { return false };
        // Notes of different heights could change places back and forth under a still pointer.
        if s.passed == Some(over) || s.notes[from].1.pinned != s.notes[to].1.pinned {
            return false;
        }
        s.passed = Some(over);
        let note = s.notes.remove(from);
        s.notes.insert(to, note);
        true
    });
    if moved {
        refresh();
    }
}

// ---- whiteboards ----

fn list_boards() {
    let found = with_shell(|shell| {
        let recent = shell.library().by_recent();
        let boards = recent.into_iter().filter(|id| shell.is_board(*id));
        boards.take(12).map(|id| (id, crate::shell::name(shell.title(id)).to_string())).collect::<Vec<_>>()
    });
    let (ids, names): (Vec<u32>, Vec<String>) = found.unwrap_or_default().into_iter().unzip();
    state(|s| s.boards = ids);
    let names: Vec<SharedString> = names.into_iter().map(Into::into).collect();
    with_app(|app| app.global::<StickyUi>().set_boards(names.as_slice().into()));
}

/// `index`: a line of the menu. -1: a new whiteboard.
fn to_board(id: i32, index: i32) {
    let Some(note) = state(|s| s.get(id).cloned()).filter(|note| !note.is_blank()) else {
        return super::say("There is nothing on this note yet");
    };
    let known = usize::try_from(index).ok().and_then(|i| state(|s| s.boards.get(i).copied()));
    let done = act(|shell| {
        let page = known.unwrap_or_else(|| shell.add_board(None));
        shell.load(page);
        put_on_board(shell.editor.board_of(page)?, &note, None);
        shell.editor.mark_edited(page);
        shell.refresh();
        Some((page, crate::shell::name(shell.title(page)).to_string()))
    });
    match done.flatten() {
        Some((page, title)) => say(&format!("Put a copy on \"{title}\""), "Open", Offer::Open(page)),
        None => super::say("This whiteboard cannot be changed"),
    }
}

/// From the whiteboard that is open: a copy lands in the middle of what shows.
fn put_here(id: i32) {
    let Some(note) = state(|s| s.get(id).cloned()) else { return };
    with_app(|app| app.global::<Host>().invoke_close_overlay());
    crate::canvas::with_board(|stage, canvas| {
        let (w, h) = stage.board.size;
        let at = stage.board.view.to_board(notes_model::canvas::pt(w / 2.0, h / 2.0));
        let id = put_on_board(canvas, &note, Some((at.x, at.y)));
        stage.board.selected = vec![id];
    });
}

/// The notes to pick from, over an open whiteboard.
pub fn pick_for_board() {
    state(|s| s.query.clear());
    with_app(|app| app.global::<StickyUi>().set_query("".into()));
    lay_out();
    super::open_overlay("stickies");
}

pub fn connect(app: &App) {
    let ui = app.global::<StickyUi>();
    ui.set_items(ModelRc::new(VecModel::<StickyItem>::default()));
    ui.on_act(|name, id, value| act_on(&name, id, value));
    ui.on_typed(|id, text| {
        change(id, |note| {
            note.text = from_field(&text);
            note.edited = pagetools::now();
        });
    });
    // Enter in a list. The caret goes where `caret` says, -1: nothing special happens.
    ui.on_enter(|text, at| {
        let at = (at.max(0) as usize).min(text.len());
        let new = text.is_char_boundary(at).then(|| format!("{}\n{}", &text[..at], &text[at..]));
        let new = new.and_then(|text| Sticky::after_enter(&text, at + 1));
        let caret = new.as_ref().map_or(-1, |(_, caret)| *caret as i32);
        with_app(|app| app.global::<StickyUi>().set_caret(caret));
        new.map(|(text, _)| to_field(&text)).unwrap_or_default().into()
    });
    ui.on_sized(|id, height| {
        let new = state(|s| s.heights.insert(id, height)).is_none_or(|old| (old - height).abs() > 0.4);
        if new {
            refresh();
        }
    });
    ui.on_room(|wide| {
        if state(|s| (std::mem::replace(&mut s.room, wide) - wide).abs() > 0.4) {
            refresh();
        }
    });
    ui.on_search(|text| {
        state(|s| s.query = text.to_string());
        refresh();
    });
    ui.on_drag(drag);
    ui.on_drop(|| {
        state(|s| s.passed = None);
        save();
    });
}
