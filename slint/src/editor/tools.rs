//! What the editor does for pagetools.rs: comments and footnotes in the text, places found by a
//! search, the cover, and going to a heading.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use notes_model::find::Found;
use notes_model::{Block, Change, Doc, NOTE, Pos, Sel, comments_of, note_of};
use parley::Affinity;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::{Editor, Page, PageName, Picture, Request};
use crate::layout::{Annotations, Laid};
use crate::cover;
use crate::ui::{App, Deco, PageTools, ToolNote};

/// How far the cover moves the title down. The cover itself reaches a bit behind the icon.
const COVER: f32 = 148.0;
/// Between the text and the footnotes below it.
const NOTES_GAP: f32 = 24.0;

#[derive(Default)]
pub struct Extras {
    /// The page, its version and the width that all of this was worked out for.
    seen: (u32, u64, u32),
    marks: Annotations,
    /// The page on the screen and its cover, to see when the user changes that.
    cover: (u32, String),
    notes: Vec<ToolNote>,
    notes_h: f32,
    /// The footnote whose box is open.
    note: Option<String>,
    found: Vec<Found>,
    found_at: usize,
    /// The page and version that `found` is about.
    found_for: (u32, u64),
    /// The coloured boxes over text have to be made again.
    pub(super) redraw: bool,
    /// The room between the title and the text, for the fields of a page from a database.
    entry_h: f32,
    /// The blocks of the headings in the outline, and the one that was clicked, with the scroll
    /// position it led to.
    heads: Vec<usize>,
    clicked: Option<(usize, f32)>,
    /// By block: a text that was checked, and its misspelled words.
    wrong: RefCell<HashMap<u32, (String, Rc<Vec<Range<usize>>>)>>,
    /// What a breadcrumb says.
    pub(super) crumbs: String,
}

impl Extras {
    pub(super) fn marks(&self) -> &Annotations {
        &self.marks
    }
}

impl Editor {
    pub(super) fn entry_h(&self) -> f32 {
        if self.pane.is_some() { 0.0 } else { self.extras.entry_h }
    }

    pub fn set_entry_h(&mut self, h: f32) {
        if self.extras.entry_h != h {
            self.extras.entry_h = h;
            if !self.tops.is_empty() {
                self.refresh();
            }
        }
    }

    pub(super) fn cover_h(&self) -> f32 {
        if self.doc().meta().get("cover").and_then(cover::read).is_some() { COVER } else { 0.0 }
    }

    pub(super) fn notes_h(&self) -> f32 {
        self.extras.notes_h
    }

    /// Brings numbers and colours in line with the page. Quick if nothing changed.
    pub(super) fn annotate(&mut self) {
        let width = self.column_w();
        let doc = &self.pages[&self.current].doc;
        let seen = (self.current, doc.version(), width.to_bits());
        if self.extras.seen == seen {
            return;
        }
        self.extras.seen = seen;
        let has = |key: &str| doc.meta().get(key).is_some();
        let notes = if has("footnotes") { doc.notes() } else { Vec::new() };
        let marks = &mut self.extras.marks;
        marks.open = if has("comments") { doc.open_comments().into_iter().collect() } else { HashSet::new() };
        marks.numbers = HashMap::new();
        let mut y = 12.0;
        let mut rows = Vec::new();
        for (i, note) in notes.into_iter().enumerate() {
            marks.numbers.insert(notes_model::note(&note.id), i + 1);
            let text = if note.text.is_empty() { " " } else { note.text.as_str() };
            let h = self.engine.text_height(text, 13.0, false, width - 36.0) + 8.0;
            rows.push(ToolNote {
                number: i as i32 + 1,
                id: note.id.as_str().into(),
                text: note.text.as_str().into(),
                y,
                h,
            });
            y += h;
        }
        self.extras.notes_h = if rows.is_empty() { 0.0 } else { NOTES_GAP + y };
        if self.extras.notes != rows {
            if let Some(ui) = self.ui.upgrade() {
                ui.global::<PageTools>().set_notes(rows.as_slice().into());
            }
            self.extras.notes = rows;
        }
    }

    /// Tells layouts of the same text apart that look different: 0 for ordinary text.
    pub(super) fn look_of(&self, block: &Block) -> usize {
        if !block.text.is_annotated() {
            return 0;
        }
        let marks = &self.extras.marks;
        let mut hasher = DefaultHasher::new();
        for (_, style) in block.text.runs() {
            (marks.numbers.get(&(style & NOTE)), marks.shade(style)).hash(&mut hasher);
        }
        hasher.finish() as usize | 1 << (usize::BITS - 1)
    }

    /// The cover for a page that is only looked at: how far it moves the title down, its art, its
    /// place and its picture.
    pub(super) fn pane_cover(&mut self) -> (f32, i32, i32, slint::Image) {
        let none = slint::Image::default;
        let field = self.doc().meta().get("cover").cloned().unwrap_or_default();
        let Some(cover) = cover::read(&field) else { return (0.0, 0, 50, none()) };
        let picture = match self.pictures.get(cover.file) {
            Some(Picture::Ready(image)) => image.clone(),
            None if !cover.file.is_empty() => {
                self.pictures.insert(cover.file.into(), Picture::Loading);
                self.requests.push(Request::LoadPicture(cover.file.into()));
                none()
            }
            _ => none(),
        };
        (self.cover_h(), cover.art, cover.place, picture)
    }

    /// Part of `refresh`.
    pub(super) fn show_extras(&mut self, ui: &App, scroll: f32) {
        let tools = ui.global::<PageTools>();
        let field = self.doc().meta().get("cover").cloned().unwrap_or_default();
        let now = cover::read(&field).map_or(String::new(), |c| format!("{} {}", c.art, c.file));
        if self.extras.cover != (self.current, now.clone()) {
            // Another page shows its own cover at once.
            let same = self.extras.cover.0 == self.current;
            tools.set_cover_moves(same);
            if same && !now.is_empty() {
                let had = !self.extras.cover.1.is_empty();
                tools.set_cover_old_art(if had { tools.get_cover_art() } else { -1 });
                tools.set_cover_old_picture(tools.get_cover_picture());
                tools.set_cover_old_place(tools.get_cover_place());
                tools.set_cover_turn(tools.get_cover_turn() + 1);
            }
            self.extras.cover = (self.current, now);
        }
        tools.set_cover_h(self.cover_h());
        if let Some(cover) = cover::read(&field) {
            tools.set_cover_art(cover.art);
            tools.set_cover_place(cover.place);
            tools.set_cover_by(cover.by.into());
            if !cover.file.is_empty() {
                match self.pictures.get(cover.file) {
                    Some(Picture::Ready(image)) => tools.set_cover_picture(image.clone()),
                    Some(_) => tools.set_cover_picture(slint::Image::default()),
                    None => {
                        self.pictures.insert(cover.file.into(), Picture::Loading);
                        self.requests.push(Request::LoadPicture(cover.file.into()));
                    }
                }
            }
        }
        tools.set_notes_y(self.snap(self.tops.last().copied().unwrap_or(0.0) + NOTES_GAP));
        tools.set_outline_at(self.heading_at(scroll).map_or(-1, |i| i as i32));

        let open = self.extras.note.clone().and_then(|id| {
            let number = self.extras.notes.iter().position(|note| note.id == id.as_str())?;
            let place = self.doc().notes().get(number)?.place;
            (!self.hidden[place.block]).then_some((number, place))
        });
        if let Some((number, place)) = open {
            let caret = self.laid(place.block).caret_box(place.off, Affinity::Downstream);
            let x = self.column_x() + self.left(place.block) + caret.x - 20.0;
            tools.set_note_x(self.snap(x));
            tools.set_note_y(self.snap(self.tops[place.block] + caret.y + caret.h + 4.0 - scroll));
            let note = &self.extras.notes[number];
            tools.set_note_number(note.number);
            tools.set_note_id(note.id.clone());
            tools.set_note_link(notes_model::address(&note.text).is_some_and(|_| note.text.contains("://")));
            tools.set_note_text(note.text.clone());
        } else {
            self.extras.note = None;
        }
        tools.set_note_open(open.is_some());
    }

    pub fn set_crumbs(&mut self, crumbs: String) {
        self.extras.crumbs = crumbs;
    }

    // ---- outline ----

    pub fn set_heads(&mut self, heads: Vec<usize>) {
        self.extras.heads = heads;
        if let Some(ui) = self.ui.upgrade()
            && !self.tops.is_empty()
        {
            let at = self.heading_at(self.pages[&self.current].scroll);
            ui.global::<PageTools>().set_outline_at(at.map_or(-1, |i| i as i32));
        }
    }

    /// The heading that what is at the top of the screen belongs to.
    fn heading_at(&self, scroll: f32) -> Option<usize> {
        if let Some((clicked, at)) = self.extras.clicked
            && (at - scroll).abs() < 1.0
            && clicked < self.extras.heads.len()
        {
            return Some(clicked);
        }
        let above = |block: &usize| self.tops.get(*block).is_some_and(|top| *top <= scroll + 60.0);
        self.extras.heads.partition_point(above).checked_sub(1)
    }

    pub fn show_heading(&mut self, index: usize) {
        let Some(block) = self.extras.heads.get(index).copied() else { return };
        if block < self.doc().blocks().len() {
            let from = self.pages[&self.current].scroll;
            self.show_place(block, 0, true);
            let to = self.pages[&self.current].scroll;
            self.extras.clicked = Some((index, self.snap(to)));
            if !self.still && (to - from).abs() > 1.0 {
                // The page glides there as with the wheel. Of a long way only the last part shows.
                let most = self.view_h * 1.5;
                self.page().scroll = to + (from - to).clamp(-most, most);
                self.target = to;
            }
            self.refresh();
            if let Some(ui) = self.ui.upgrade() {
                ui.window().request_redraw();
            }
        }
    }

    /// Puts the caret there and brings it on the screen. Toggles around it open.
    pub fn show_place(&mut self, block: usize, off: usize, at_top: bool) {
        if block >= self.doc().blocks().len() {
            return;
        }
        while let Some(toggle) = self.doc().hider(block) {
            let change = self.page().doc.set_closed(toggle, false);
            self.replace_rows(change);
        }
        self.close_all();
        self.goal_x = None;
        if self.doc().blocks()[block].kind.has_text() {
            self.page().doc.set_sel(Sel::caret(Pos::new(block, off)));
        } else {
            self.picked = Some(block..block + 1);
        }
        if self.view_w <= 0.0 {
            return;
        }
        // Laying out what is around a far place can still move it.
        for _ in 0..5 {
            let caret = self.laid(block).caret_box(off, Affinity::Downstream);
            self.measure_tops();
            let top = self.tops[block] + caret.y;
            let scroll = self.pages[&self.current].scroll;
            let seen = top > scroll + 60.0 && top + caret.h + 40.0 < scroll + self.view_h;
            let to = if at_top {
                top - 24.0
            } else if seen {
                scroll
            } else {
                top - self.view_h / 3.0
            };
            let to = to.clamp(0.0, self.max_scroll());
            self.jump_to(to);
            if (self.pages[&self.current].scroll - to).abs() < 0.5 && (to - scroll).abs() < 0.5 {
                break;
            }
        }
    }

    // ---- find ----

    /// Marks these places in the page and shows the one at `at`.
    pub fn set_found(&mut self, found: Vec<Found>, at: usize, show: bool) {
        let place = found.get(at).cloned();
        self.extras.found = found;
        self.extras.found_at = at;
        if let Some(found) = place.filter(|_| show) {
            self.show_place(found.block, found.range.map_or(0, |range| range.start), false);
        }
        // Opening a toggle is a new version of the page with the same text.
        self.extras.found_for = (self.current, self.doc().version());
        self.extras.redraw = true;
        self.refresh();
    }

    /// The boxes behind the text of a block: what is selected, and what was found.
    pub(super) fn with_found(&self, block: usize, laid: &Laid, marks: ModelRc<Deco>) -> ModelRc<Deco> {
        let extras = &self.extras;
        if extras.found.is_empty() || extras.found_for != (self.current, self.doc().version()) {
            return marks;
        }
        let from = extras.found.partition_point(|found| found.block < block);
        let mut all: Vec<Deco> = marks.iter().collect();
        let here = extras.found.iter().enumerate().skip(from).take_while(|(_, f)| f.block == block);
        for (i, found) in here {
            if let Some(range) = &found.range {
                laid.found(range.clone(), i == extras.found_at, &mut all);
            }
        }
        ModelRc::new(VecModel::from(all))
    }

    // ---- spelling ----

    /// Whether the words of this block are for a dictionary.
    pub(super) fn spells(&self, block: usize) -> bool {
        let kind = self.doc().blocks()[block].kind;
        kind.has_text() && !kind.is_source() && crate::spelling::is_on()
    }

    /// Lines under the misspelled words. Not under the one that is being typed.
    pub(super) fn with_wrong(&self, block: usize, laid: &Laid, marks: ModelRc<Deco>) -> ModelRc<Deco> {
        if !self.spells(block) {
            return marks;
        }
        let one = &self.doc().blocks()[block];
        let text = one.text.as_str();
        let wrong = match crate::spelling::wrong(text) {
            Some(wrong) => {
                self.extras.wrong.borrow_mut().insert(one.id, (text.to_string(), wrong.clone()));
                wrong
            }
            // Until the answer is here, the lines stay under the words that did not change.
            None => match self.extras.wrong.borrow().get(&one.id) {
                Some((old, wrong)) => Rc::new(moved_along(old, text, wrong)),
                None => return marks,
            },
        };
        let sel = self.doc().sel();
        let caret = Some(sel.focus.off).filter(|_| sel.focus.block == block);
        let shown = wrong.iter().filter(|range| {
            caret != Some(range.end) && one.text.style_at(range.end) & notes_model::CODE == 0
        });
        let mut all: Vec<Deco> = marks.iter().collect();
        let before = all.len();
        shown.for_each(|range| laid.wrong(range.clone(), &mut all));
        if all.len() == before { marks } else { ModelRc::new(VecModel::from(all)) }
    }

    /// Texts were checked.
    pub fn spelled(&mut self) {
        self.extras.redraw = true;
        self.refresh();
    }

    // ---- page data ----

    /// Changes the open page. The screen stays where it is. Returns whether anything changed.
    pub fn edit_page(&mut self, f: impl FnOnce(&mut Doc) -> Option<Change>) -> bool {
        if self.page().held() {
            return false;
        }
        let Some(change) = f(&mut self.page().doc) else { return false };
        self.changed_in_place(change);
        true
    }

    /// The same for fields of any page that is loaded.
    pub fn edit_fields(&mut self, id: u32, f: impl FnOnce(&mut Doc) -> Option<Change>) -> bool {
        if id == self.current {
            return self.edit_page(f);
        }
        let Some(page) = self.pages.get_mut(&id).filter(|page| !page.held()) else { return false };
        let changed = f(&mut page.doc).is_some();
        if changed {
            self.mark_edited(id);
        }
        changed
    }

    /// Locks the open page, or opens the lock. Not a step to undo. `None`: it cannot be read.
    pub fn switch_lock(&mut self) -> Option<bool> {
        let id = self.current;
        let page = self.pages.get_mut(&id).filter(|page| !page.locked)?;
        let on = !page.held();
        let mut meta = (**page.doc.meta()).clone();
        if let Some(fields) = meta.as_object_mut() {
            if on {
                fields.insert("lock".into(), true.into());
            } else {
                fields.remove("lock");
            }
        }
        page.doc.set_meta(meta);
        self.close_all();
        self.mark_edited(id);
        self.refresh();
        Some(on)
    }

    pub fn is_locked(&self) -> bool {
        self.pages.get(&self.current).is_none_or(Page::held)
    }

    pub fn page_look(&self) -> super::PageLook {
        self.pages.get(&self.current).map(Page::look).unwrap_or_default()
    }

    pub fn open_id(&self) -> u32 {
        self.current
    }

    /// Every page that is not in the Trash.
    pub fn names(&self) -> &[PageName] {
        &self.names
    }

    /// Notes the time in pages that the user changed since the last call. Not in those that came
    /// from another device: they bring their own.
    pub fn stamp_times(&mut self, now: u64) {
        for page in self.pages.values_mut().filter(|page| page.touched) {
            page.touched = false;
            page.doc.set_time("edited", now);
        }
    }

    // ---- comments and footnotes ----

    /// Marks one comment more strongly than the others.
    pub fn set_active_comment(&mut self, id: Option<&str>) {
        if self.extras.marks.active.as_deref() != id {
            self.extras.marks.active = id.map(str::to_string);
            self.refresh();
        }
    }

    pub fn open_note(&mut self, id: Option<&str>) {
        self.extras.note = id.map(str::to_string);
        let notes = if id.is_some() { self.doc().notes() } else { Vec::new() };
        match notes.iter().find(|note| Some(note.id.as_str()) == id) {
            Some(note) => self.show_place(note.place.block, note.place.off, false),
            None => self.refresh(),
        }
    }

    pub fn note(&self) -> Option<&str> {
        self.extras.note.as_deref()
    }

    /// A click on text, `x` from the left edge of the column. Returns true if it was on the
    /// number of a footnote.
    pub(super) fn press_mark(&mut self, pos: Pos, x: f32) -> bool {
        let block = &self.doc().blocks()[pos.block];
        if !block.text.is_annotated() {
            return false;
        }
        let runs = block.text.runs();
        let x = x - self.left(pos.block);
        let laid = self.laid(pos.block);
        let over = |range: &Range<usize>| {
            let left = laid.caret_box(range.start, Affinity::Downstream).x;
            let right = laid.caret_box(range.end, Affinity::Upstream).x;
            (left..=right).contains(&x)
        };
        for (range, style) in &runs {
            let near = (range.start..=range.end).contains(&pos.off);
            if near && let Some(id) = note_of(*style)
                && over(range)
            {
                self.requests.push(Request::PageTool("note-open", id.to_string()));
                return true;
            }
        }
        let on = runs.iter().find(|(range, _)| range.contains(&pos.off));
        let ids = on.map_or(Vec::new(), |(_, style)| comments_of(*style));
        let open = ids.into_iter().find(|id| self.extras.marks.open.contains(id));
        match open {
            Some(id) => self.requests.push(Request::PageTool("comment-focus", id)),
            None if self.extras.marks.active.is_some() => {
                self.requests.push(Request::PageTool("comment-focus", String::new()));
            }
            None => {}
        }
        false
    }

    /// The width of the page area, to see whether a panel fits beside the text.
    pub fn has_room(&self, more: f32) -> bool {
        self.view_w - more >= self.column_w() + 64.0
    }
}

/// Where these parts of `old` are in `new`, without those that were changed.
fn moved_along(old: &str, new: &str, parts: &[Range<usize>]) -> Vec<Range<usize>> {
    let same = |a: &mut dyn Iterator<Item = u8>, b: &mut dyn Iterator<Item = u8>| a.zip(b).take_while(|(a, b)| a == b).count();
    let front = same(&mut old.bytes(), &mut new.bytes());
    let back = same(&mut old.bytes().rev(), &mut new.bytes().rev()).min(old.len().min(new.len()) - front);
    parts
        .iter()
        .filter_map(|part| {
            if part.end < front {
                return Some(part.clone());
            }
            let from_end = old.len() - part.start;
            (from_end < back).then(|| new.len() - from_end..new.len() - (old.len() - part.end))
        })
        .collect()
}
