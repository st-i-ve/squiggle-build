//! Connects the block model to the screen: input in, visible blocks out.
//!
//! Only blocks in or near the visible area are laid out and handed to Slint. For all others
//! we keep one number, their height, which is a guess until they first come near the screen.

pub mod rich;
mod tools;

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use notes_model::boardpage::board_card;
use notes_model::clip::blocks_to_json;
use notes_model::columns::Column;
use notes_model::database::{add_days, new_data as new_database, plain_text as database_text};
use notes_model::highlight::Language;
use notes_model::synced::Shared;
use notes_model::table::{Step, new_data as new_table, plain_text as table_text};
use notes_model::{
    BOLD, Block, CODE, Change, Doc, INK, ITALIC, Kind, LINK, MARK, Pos, STRIKE, Sel, Typed, UNDERLINE,
    address, ink, ink_of, link, link_of, mark, mark_of,
};
use parley::Affinity;
use notes_model::canvas::Canvas;
use serde_json::{Value, json};
use slint::platform::Key;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use crate::clipboard;
use crate::database;
use crate::layout::{self, CHECKBOX, Engine, Laid, NEST};
use crate::menu::{self, Act, Entry};
use crate::table;
use crate::ui::{App, BlockView, DatabaseView, Extra, Gutter, Ink, ListItem, Motion, TableView, ToolState};
use crate::workspace::panes::{self, Pane};

/// Blocks this far outside the visible area are kept ready.
const OVERSCAN: f32 = 240.0;
/// Letters that can fade in at the same time.
const INKS: usize = 8;
/// Space above the first block, for the page's icon and title, and below the last one.
const PAGE_TOP: f32 = 136.0;
const PAGE_BOTTOM: f32 = 160.0;
/// How quickly the page catches up with the wheel: 63 % of the way in this many seconds.
const GLIDE: f32 = 0.045;
/// Rows of the "/" menu, which have two lines, and of every other menu.
const TALL_ROW: f32 = 44.0;
const LOW_ROW: f32 = 30.0;
const MOST_TALL: usize = 7;
const MOST_LOW: usize = 10;
/// As wide as the toolbar in ui/menus.slint.
const TOOLS_W: f32 = 276.0;
/// Before the names of pictures that show a whiteboard. No file is called that.
pub const BOARD_PICTURE: &str = "whiteboard:";
/// The space the buttons beside a block take.
const HANDLE_W: f32 = 50.0;

/// The space between two columns. The buttons beside a block stand in it.
const COLUMN_GAP: f32 = 48.0;
/// This close to the right edge, a dragged block starts a new column.
const BESIDE: f32 = 24.0;

/// Names for the icons of a callout, in the order of `Icons.callout` in ui/icons.slint.
const CALLOUTS: [&str; 4] = ["info", "lightbulb", "warning", "check"];

/// Where a picture stands in the column. The first one is the usual place.
const ALIGNS: [&str; 3] = ["left", "center", "right"];

#[derive(Clone, Copy)]
struct Row {
    /// Height without the gap below.
    height: f32,
    /// False while the height is only a guess.
    exact: bool,
}

struct Page {
    doc: Doc,
    rows: Vec<Row>,
    scroll: f32,
    /// Changed since it was last saved.
    dirty: bool,
    /// Only shows why the page's file could not be read. Must never be edited or saved.
    locked: bool,
    /// Changed by the user since its time was last noted: see `stamp_times`.
    touched: bool,
}

impl Page {
    /// Nothing in it may change now: it could not be read, or the user locked it.
    fn held(&self) -> bool {
        self.locked || self.doc.meta().get("lock").is_some_and(|lock| lock == true)
    }

    fn look(&self) -> PageLook {
        let meta = self.doc.meta();
        let is_on = |key: &str| meta.get(key).is_some_and(|value| value == true);
        PageLook {
            font: meta.get("font").and_then(Value::as_str).unwrap_or("").to_string(),
            small: is_on("small"),
            full: is_on("full"),
        }
    }
}

/// How a page wants to look, whatever the settings say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageLook {
    /// "", "serif" or "mono".
    pub font: String,
    pub small: bool,
    pub full: bool,
}

/// One reusable place on the screen. Its block keeps it for as long as it stays visible.
struct Slot {
    id: u32,
    rev: u32,
    view: BlockView,
    /// The marks have more than what is selected, so they are made anew each time.
    more_marks: bool,
}

enum MenuKind {
    /// Better words for a wrong one.
    Spelling { block: usize, range: Range<usize> },
    /// Opened by typing "/", or "@" for a mention: the filter is the text behind it.
    Slash { block: usize, start: usize, mention: bool },
    /// Words that go on like the one being typed in code, which starts there.
    Word { block: usize, start: usize },
    /// The menu of these blocks.
    Block(Range<usize>),
    /// The language of this block.
    Language(usize),
    Page,
}

impl Menu {
    /// Its filter is in the text, and typing goes on there.
    fn follows_text(&self) -> bool {
        matches!(self.kind, MenuKind::Slash { .. } | MenuKind::Word { .. })
    }
}

struct Menu {
    kind: MenuKind,
    all: Vec<Entry>,
    /// Those that match the filter.
    found: Vec<Entry>,
    filter: String,
    index: usize,
    /// The first one on the screen.
    first: usize,
    /// Where it belongs, in page coordinates: left, top and bottom of what opened it.
    place: (f32, f32, f32),
}

struct Drag {
    range: Range<usize>,
    /// Where the pointer took hold, from the block's top left corner.
    hold: (f32, f32),
    target: Option<Target>,
}

/// Where a dragged block would go.
#[derive(Clone, Copy)]
enum Target {
    /// Before the block at `to`, so deep, into the column of the block at `over`.
    Line { to: usize, depth: u8, over: usize },
    /// Into a new column on the right of this block.
    Beside(usize),
}

enum Picture {
    Loading,
    Ready(Image),
    Missing,
}

enum AskFor {
    Link,
    /// LaTeX for the equation at this place, or for a new one.
    Math(Option<(usize, usize)>),
    Bookmark,
    /// The line below this picture.
    Caption(u32),
}

/// What only the program around the editor can do.
pub enum Request {
    ChooseFile { image: bool },
    LoadPicture(String),
    OpenPage(u32),
    OpenTab(u32),
    PeekPage(u32),
    OpenAddress(String),
    OpenFile(String),
    /// Starts or pauses a sound.
    Play { block: u32, file: String },
    /// Makes a page and calls `mention` for it.
    MentionNew { title: String, typed: Range<usize> },
    /// Reads the clipboard: see `paste` in main.rs. `plain`: only its text.
    Paste { plain: bool },
    /// The keyboard focus belongs in the question for an address.
    FocusAsk,
    FocusPage,
    /// For pagetools.rs: what to do, and with which comment or footnote.
    PageTool(&'static str, String),
    /// The viewer in this block needs its file: see `Editor::open_pdf`.
    OpenPdf { block: u32, file: String },
    /// Makes a whiteboard and calls `put_board_card` for it.
    NewBoard { typed: Range<usize> },
    /// A line at the bottom of the window.
    Say(&'static str),
    /// The tick on a copy button goes away after a while.
    ForgetCopied,
}

/// What links to a page have to know about it.
#[derive(Clone, PartialEq)]
pub struct PageName {
    pub id: u32,
    pub uid: String,
    /// See `PageInfo::old`.
    pub old: Option<u32>,
    pub title: String,
    pub icon: i32,
    /// It is a whiteboard.
    pub board: bool,
}

pub struct Editor {
    /// `None`: the real one, which can edit.
    pane: Option<Pane>,
    ui: slint::Weak<App>,
    engine: Engine,
    /// The pages opened so far, by id. `current` is always one of them once a page is shown.
    pages: HashMap<u32, Page>,
    current: u32,

    /// What the synced blocks of each page looked like when they were last alike everywhere.
    seen: HashMap<u32, HashMap<String, String>>,
    /// By revision, list number and the bits of the width.
    laid: HashMap<(u32, usize, u32), Rc<Laid>>,
    /// The top of every block, plus one more entry for the end of the last one.
    tops: Vec<f32>,
    /// The rows of blocks side by side, and for every block its left edge and width without
    /// nesting. The second list is empty if there are no columns.
    columns: Vec<Vec<Column>>,
    spots: Vec<(f32, f32)>,
    slots: Vec<Slot>,
    views: Rc<VecModel<BlockView>>,
    drawn_sel: Sel,

    affinity: Affinity,
    /// Column to aim for while moving up and down.
    goal_x: Option<f32>,
    menu: Option<Menu>,
    /// Blocks that are selected as a whole.
    picked: Option<Range<usize>>,
    /// The block with the buttons beside it.
    handle: Option<u32>,
    drag: Option<Drag>,
    ask: Option<AskFor>,
    copied: Option<u32>,
    pictures: HashMap<String, Picture>,
    rich: rich::Rich,
    /// Every page that a link can go to.
    names: Vec<PageName>,
    requests: Vec<Request>,
    /// The last view of every table on this page, by block id.
    tables: HashMap<u32, TableView>,
    databases: HashMap<u32, DatabaseView>,
    /// A block whose cell has the keyboard: it stays on the screen even when scrolled away.
    pinned: Option<u32>,
    /// The caret goes into this block, from above (1) or from below (-1).
    entered: Option<(u32, i32)>,

    /// Blocks inside a closed toggle.
    hidden: Vec<bool>,
    /// The next refresh shows a change made with the mouse, so blocks move to their places.
    glide: bool,
    /// The to-do whose box was just clicked. Longer than its animation starts, so that another
    /// refresh before the next frame does not stop that.
    ticked: Option<(u32, Instant)>,
    /// The next refresh shows something that was typed: lines below slide, quickly.
    typing: bool,
    /// Letters that were just typed, on their way in. See `ink`.
    inks: Rc<VecModel<Ink>>,
    ink_at: usize,
    /// Frames until they start to clear.
    ink_wait: u8,
    /// Frames until what is fresh on the screen starts to fade in.
    fading: u8,

    /// The page width that was chosen in the settings.
    widest: f32,
    look: PageLook,
    view_w: f32,
    view_h: f32,
    scale: f32,
    /// Where the wheel wants the page to be. `Page::scroll` follows it.
    target: f32,
    last_step: Option<Instant>,
    /// The mouse went down on text, so moving it selects.
    dragging: bool,
    still: bool,
    /// Something was edited since `take_edited` last asked.
    edited: bool,
    /// Comments, footnotes, found places: see editor/tools.rs.
    extras: tools::Extras,
}

impl Editor {
    /// Has no page yet: `add_page` and `show_page` have to follow before the first frame.
    pub fn new(ui: &App, still: bool) -> Self {
        Self::draws_in(ui, still, None)
    }

    /// `pane`: only shows a page, for a place beside or above the real editor.
    pub fn draws_in(ui: &App, still: bool, pane: Option<Pane>) -> Self {
        let views: Rc<VecModel<BlockView>> = Rc::new(VecModel::default());
        match pane {
            None => ui.set_blocks(ModelRc::from(views.clone())),
            Some(pane) => panes::set_blocks(ui, pane, ModelRc::from(views.clone())),
        }
        let inks = Rc::new(VecModel::from(vec![Ink::default(); INKS]));
        if pane.is_none() {
            ui.set_inks(ModelRc::from(inks.clone()));
        }
        Editor {
            pane,
            ui: ui.as_weak(),
            engine: Engine::new(),
            pages: HashMap::new(),
            current: 0,
            seen: HashMap::new(),
            laid: HashMap::new(),
            tops: Vec::new(),
            columns: Vec::new(),
            spots: Vec::new(),
            slots: Vec::new(),
            views,
            drawn_sel: Sel::default(),
            affinity: Affinity::Downstream,
            goal_x: None,
            menu: None,
            picked: None,
            handle: None,
            drag: None,
            ask: None,
            copied: None,
            pictures: HashMap::new(),
            rich: rich::Rich::default(),
            names: Vec::new(),
            requests: Vec::new(),
            tables: HashMap::new(),
            databases: HashMap::new(),
            pinned: None,
            entered: None,
            hidden: Vec::new(),
            glide: false,
            ticked: None,
            typing: false,
            inks,
            ink_at: 0,
            ink_wait: 0,
            fading: 0,
            widest: crate::workspace::settings::page_width(),
            look: PageLook::default(),
            view_w: 0.0,
            view_h: 0.0,
            scale: 1.0,
            target: 0.0,
            last_step: None,
            dragging: false,
            still,
            edited: false,
            extras: tools::Extras::default(),
        }
    }

    pub fn doc(&self) -> &Doc {
        &self.pages[&self.current].doc
    }

    fn page(&mut self) -> &mut Page {
        self.pages.get_mut(&self.current).expect("a page is open")
    }

    pub fn has_page(&self, id: u32) -> bool {
        self.pages.contains_key(&id)
    }

    /// How far a page is scrolled. `None` if it is not loaded.
    pub fn scroll_of(&self, id: u32) -> Option<f32> {
        self.pages.get(&id).map(|page| page.scroll)
    }

    /// The whiteboard of the open page. `None` if the page cannot be edited.
    pub fn board(&mut self) -> Option<(u32, &mut Canvas)> {
        let id = self.current;
        Some((id, self.board_of(id)?))
    }

    pub fn board_of(&mut self, id: u32) -> Option<&mut Canvas> {
        self.pages.get_mut(&id).filter(|page| !page.held()).map(|page| &mut page.doc.board)
    }

    /// Only for pages that were added.
    pub fn page_doc(&self, id: u32) -> &Doc {
        &self.pages[&id].doc
    }

    pub fn add_page(&mut self, id: u32, doc: Doc, locked: bool) {
        let page = Page { doc, rows: Vec::new(), scroll: 0.0, dirty: false, locked, touched: false };
        self.pages.insert(id, page);
        self.see_synced(id);
    }

    fn see_synced(&mut self, id: u32) {
        let doc = &self.pages[&id].doc;
        let looks = doc.synced().into_iter().map(|(at, key)| (key, doc.shared(at).look)).collect();
        self.seen.insert(id, looks);
    }

    /// The synced blocks of the page that were changed since the last call.
    pub fn changed_synced(&mut self, id: u32) -> Vec<(String, Shared)> {
        let Some(page) = self.pages.get(&id) else { return Vec::new() };
        let mut out: Vec<(String, Shared)> = Vec::new();
        for (at, key) in page.doc.synced() {
            if out.iter().any(|(known, _)| *known == key) {
                continue;
            }
            let shared = page.doc.shared(at);
            let old = match self.seen.get(&id).and_then(|looks| looks.get(&key)) {
                Some(look) => Some(look),
                // It has just been pasted here, and may have been changed since.
                None => self.seen.values().find_map(|looks| looks.get(&key)),
            };
            if old.is_some_and(|look| *look != shared.look) {
                out.push((key, shared));
            }
        }
        self.see_synced(id);
        out
    }

    /// Hands a synced block to every other page that is loaded.
    pub fn spread_synced(&mut self, from: u32, key: &str, shared: &Shared) {
        let ids: Vec<u32> = self.pages.keys().copied().filter(|id| *id != from).collect();
        for id in ids {
            let Some(page) = self.pages.get_mut(&id).filter(|page| !page.held()) else { continue };
            let mut any = false;
            for i in 0..page.doc.synced().len() {
                // Its place may have moved with the one before.
                let Some((at, _)) = page.doc.synced().get(i).filter(|(_, own)| own == key).cloned() else { continue };
                any |= page.doc.take_shared(at, shared, false).is_some();
            }
            if any {
                page.rows.clear();
                self.mark_edited(id);
                self.seen.entry(id).or_default().insert(key.into(), shared.look.clone());
                if id == self.current {
                    self.forget_layout();
                    self.refresh();
                }
            }
        }
    }

    /// Gives the database with this uid the rows of a linked one. `None`: it is on no page that is
    /// open here.
    pub fn write_database(
        &mut self,
        uid: &str,
        new: &notes_model::database::Database,
        before: &notes_model::database::Database,
        step: Step,
    ) -> Option<bool> {
        let place = |page: &Page| page.doc.blocks().iter().position(|block| &*block.uid == uid);
        let (id, at) = self.pages.iter().find_map(|(id, page)| Some((*id, place(page)?)))?;
        let page = self.pages.get_mut(&id)?;
        if page.held() {
            return Some(false);
        }
        let Some(data) = new.into_source(before, &page.doc.blocks()[at].data) else { return Some(true) };
        let change = page.doc.set_data(at, data, matches!(step, Step::Typing));
        self.mark_edited(id);
        if id == self.current {
            self.changed_in_place(change);
        } else {
            self.refresh();
        }
        Some(true)
    }

    /// Something happens in a database that may be on another page: see `database::handle`. `None`:
    /// it is on no page that is open here.
    pub fn act_on_database(&mut self, uid: &str, name: &str, a: i32, b: i32, text: &str) -> Option<bool> {
        let place = |page: &Page| page.doc.blocks().iter().position(|block| &*block.uid == uid);
        let (id, at) = self.pages.iter().find_map(|(id, page)| Some((*id, place(page)?)))?;
        let page = self.pages.get_mut(&id)?;
        if page.held() {
            return Some(false);
        }
        let block = &page.doc.blocks()[at];
        let change = database::handle(block.id as i32, &block.uid, &block.data, name, a, b, text);
        let Some(change) = change else { return Some(true) };
        let change = page.doc.set_data(at, change.data, matches!(change.step, Step::Typing));
        self.mark_edited(id);
        if id == self.current {
            self.changed_in_place(change);
        }
        Some(true)
    }

    /// The page is saved again although nobody changed it.
    pub fn write_again(&mut self, id: u32) {
        if let Some(page) = self.pages.get_mut(&id).filter(|page| !page.locked) {
            page.dirty = true;
        }
    }

    pub fn mark_edited(&mut self, id: u32) {
        if let Some(page) = self.pages.get_mut(&id)
            && !page.locked
        {
            page.dirty = true;
            page.touched = true;
            self.edited = true;
        }
    }

    pub fn mark_saved(&mut self, id: u32) {
        if let Some(page) = self.pages.get_mut(&id) {
            page.dirty = false;
        }
    }

    pub fn dirty_pages(&self) -> Vec<u32> {
        self.pages.iter().filter(|(_, page)| page.dirty).map(|(id, _)| *id).collect()
    }

    pub fn take_edited(&mut self) -> bool {
        std::mem::take(&mut self.edited)
    }

    pub fn set_title(&mut self, id: u32, title: &str) {
        if let Some(page) = self.pages.get_mut(&id) {
            page.doc.title = title.into();
        }
        self.mark_edited(id);
    }

    pub fn show_page(&mut self, id: u32) {
        self.current = id;
        self.close_all();
        self.tables.clear();
        self.databases.clear();
        self.rich.leave_page();
        self.pinned = None;
        self.entered = None;
        self.handle = None;
        self.drag = None;
        self.goal_x = None;
        self.dragging = false;
        self.affinity = Affinity::Downstream;
        self.target = self.pages[&id].scroll;
        self.make_due_rows();
        // Every page counts its blocks from 1.
        self.slots.iter_mut().for_each(|slot| slot.id = 0);
        self.forget_layout();
        self.refresh();
        if self.pane.is_none() {
            self.fade_in();
        }
    }

    /// The rows of templates that repeat, in the databases of the open page.
    fn make_due_rows(&mut self) {
        use notes_model::database::{Database, change, today};
        if self.pane.is_some() || self.page().held() {
            return;
        }
        let page = self.page();
        let mut any = false;
        for at in 0..page.doc.blocks().len() {
            let block = &page.doc.blocks()[at];
            // Most have no templates, and need not be read for this.
            if block.kind != Kind::Database || block.data.get("templates").is_none() {
                continue;
            }
            let db = Database::read_as(&block.uid, &block.data);
            if let Some((new, _)) = change(&db, "template-due", 0, today(), "") {
                let data = new.to_value();
                page.doc.set_data(at, data, false);
                any = true;
            }
        }
        if any {
            self.mark_edited(self.current);
        }
    }

    /// After a change of the theme, the font, the text size or the page width.
    pub fn restyle(&mut self) {
        self.widest = crate::workspace::settings::page_width();
        self.follow_theme();
        self.forget_layout();
        if !self.pages.is_empty() {
            self.refresh();
        }
    }

    fn by_mouse(&self) -> bool {
        self.pane.is_none()
            && self.ui.upgrade().is_some_and(|ui| ui.global::<Motion>().get_pointer())
    }

    /// Hides the page for one frame, so that it can fade in.
    fn fade_in(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_page_fresh(true);
            self.fading = 2;
            ui.window().request_redraw();
        }
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    pub fn set_names(&mut self, names: Vec<PageName>) {
        if self.names != names {
            self.names = names;
            let pages = self.names.iter().map(|page| (json!(page.uid), page.title.to_string()));
            notes_model::database::set_pages(pages.collect());
            self.refresh();
        }
    }

    /// Menus, questions and the selection of whole blocks.
    fn close_all(&mut self) {
        self.menu = None;
        self.picked = None;
        self.ask = None;
    }

    /// For a page that was deleted for good. Another one has to be shown before, if it is open.
    pub fn forget_page(&mut self, id: u32) {
        self.pages.remove(&id);
        self.seen.remove(&id);
    }

    /// Takes over a version of a page from another device: see `Doc::replace_with`. Returns false
    /// if the page is not loaded or could not be read.
    pub fn put_page(&mut self, id: u32, doc: Doc) -> bool {
        let Some(page) = self.pages.get_mut(&id).filter(|page| !page.locked) else { return false };
        page.dirty = true;
        if page.doc.replace_with(doc) {
            page.rows.clear();
            if id == self.current {
                self.close_all();
                (self.drag, self.handle, self.goal_x) = (None, None, None);
                self.forget_layout();
                self.refresh();
            }
            self.see_synced(id);
        }
        true
    }

    /// `None` for a page that could not be read.
    pub fn page_files(&self, id: u32) -> Option<Vec<String>> {
        let page = self.pages.get(&id).filter(|page| !page.locked)?;
        Some(page.doc.files())
    }

    /// From the title down into the text.
    pub fn caret_to_start(&mut self) {
        let first = self.doc().blocks().iter().position(|block| block.kind.has_text());
        self.place_caret(first.unwrap_or(0), 0);
    }

    // ---- frames ----

    /// Runs right before Slint draws. Returns true while the page is still gliding.
    pub fn before_frame(&mut self, now: Instant) -> bool {
        let Some(ui) = self.ui.upgrade() else { return false };
        let (w, h) = match self.pane {
            None => (ui.get_page_w(), ui.get_page_h()),
            Some(pane) => panes::size(&ui, pane),
        };
        let scale = ui.window().scale_factor();
        let resized = w != self.view_w || h != self.view_h || scale != self.scale;
        if resized {
            let old = (self.column_w(), self.scale);
            (self.view_w, self.view_h, self.scale) = (w, h, scale);
            // While the sidebar slides the page changes its width with every frame, but as long
            // as there is room the column of text keeps its own.
            if old != (self.column_w(), scale) {
                self.forget_layout();
            }
        }
        let gliding = self.step(now);
        if self.fading > 0 {
            self.fading -= 1;
        }
        let inked = self.show_inks();
        let show_fresh = self.fading == 0 && self.slots.iter().any(|slot| slot.view.fresh);
        if self.fading == 0 && self.pane.is_none() && ui.get_page_fresh() {
            ui.set_page_fresh(false);
        }
        if resized || gliding || show_fresh {
            self.refresh();
        }
        gliding || inked || self.fading > 0
    }

    // ---- typing ----

    /// A letter fades in: a piece of the page's colour lies over it and clears. The letter itself
    /// is there from the first frame, so nothing has to wait for this.
    fn ink(&mut self, before: (Pos, f32, f32)) {
        let (from, x, y) = before;
        let focus = self.doc().sel().focus;
        let kind = self.doc().blocks()[focus.block].kind;
        // Code and callouts have another colour behind them.
        if self.pane.is_some() || focus.block != from.block || matches!(kind, Kind::Code | Kind::Callout) {
            return;
        }
        let caret = self.laid(focus.block).caret_box(focus.off, self.affinity);
        let (to_x, to_y) = (self.left(focus.block) + caret.x, self.tops[focus.block] + caret.y);
        if to_y != y || to_x <= x || to_x - x > 60.0 {
            return;
        }
        let ink = Ink { x, y: to_y, w: to_x - x, h: caret.h, on: true };
        self.inks.set_row_data(self.ink_at, ink);
        self.ink_at = (self.ink_at + 1) % INKS;
        self.ink_wait = 2;
    }

    /// Lets the letters of the last frame clear. Returns whether one more frame is needed.
    fn show_inks(&mut self) -> bool {
        if self.ink_wait == 0 {
            return false;
        }
        self.ink_wait -= 1;
        if self.ink_wait == 0 {
            for (i, ink) in self.inks.iter().enumerate().filter(|(_, ink)| ink.on) {
                self.inks.set_row_data(i, Ink { on: false, ..ink });
            }
        }
        self.ink_wait > 0
    }

    fn caret_place(&mut self) -> (Pos, f32, f32) {
        let focus = self.doc().sel().focus;
        let caret = self.laid(focus.block).caret_box(focus.off, self.affinity);
        (focus, self.left(focus.block) + caret.x, self.tops[focus.block] + caret.y)
    }

    /// Moves the page towards where the wheel wants it.
    fn step(&mut self, now: Instant) -> bool {
        let rest = self.target - self.page().scroll;
        if rest == 0.0 {
            self.last_step = None;
            return false;
        }
        let dt = self.last_step.map_or(0.016, |last| (now - last).as_secs_f32().min(0.1));
        self.last_step = Some(now);
        let step = rest * (1.0 - (-dt / GLIDE).exp());
        if self.still || rest.abs() < 0.5 {
            self.page().scroll = self.target;
        } else {
            self.page().scroll += step;
        }
        true
    }

    // ---- layout ----

    fn column_w(&self) -> f32 {
        let most = if self.look.full { f32::INFINITY } else { self.widest };
        // Room beside the text for the handle of a block, less of it in a narrow pane.
        let side = (self.view_w * 0.1).clamp(32.0, HANDLE_W + 2.0);
        most.min(self.view_w - 2.0 * side).max(200.0)
    }

    fn column_x(&self) -> f32 {
        self.snap(((self.view_w - self.column_w()) / 2.0).max(0.0))
    }

    fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    /// Drops every layout. Heights we knew are now guesses, but better ones than fresh guesses.
    fn forget_layout(&mut self) {
        let width = self.column_w();
        self.place_columns();
        self.laid.clear();
        // The slots keep their blocks, so that a cell being edited stays open.
        self.slots.iter_mut().for_each(|slot| slot.rev = 0);
        if self.view_w <= 0.0 {
            return; // Guesses need a width; the first frame brings it.
        }
        let page = self.page();
        if page.rows.len() == page.doc.blocks().len() {
            page.rows.iter_mut().for_each(|row| row.exact = false);
            return;
        }
        page.rows = page
            .doc
            .blocks()
            .iter()
            .map(|block| Row { height: layout::estimate(block, width), exact: false })
            .collect();
    }

    fn place_columns(&mut self) {
        let width = self.column_w();
        self.columns = self.doc().column_rows();
        self.spots.clear();
        if self.columns.is_empty() {
            return;
        }
        self.spots.resize(self.doc().blocks().len(), (0.0, width));
        for row in &self.columns {
            let room = width - COLUMN_GAP * (row.len() - 1) as f32;
            let mut x = 0.0;
            for column in row {
                let w = (room * column.share).max(80.0);
                let left = self.snap(x);
                self.spots[column.blocks.clone()].fill((left, w));
                x += w + COLUMN_GAP;
            }
        }
    }

    /// The left edge of a block's column, and its width.
    fn spot(&self, block: usize) -> (f32, f32) {
        self.spots.get(block).copied().unwrap_or((0.0, self.column_w()))
    }

    /// The row of columns that a block is in.
    fn row_of(&self, block: usize) -> Option<&Vec<Column>> {
        let at = self.columns.partition_point(|row| row[row.len() - 1].blocks.end <= block);
        self.columns.get(at).filter(|row| row[0].blocks.start <= block)
    }

    fn laid(&mut self, index: usize) -> Rc<Laid> {
        self.annotate();
        let (width, scale) = (self.spot(index).1, self.scale);
        let look = self.look_of(&self.doc().blocks()[index]);
        let form = self.form(index);
        let page = self.pages.get_mut(&self.current).expect("a page is open");
        let block = &page.doc.blocks()[index];
        let number = if block.kind == Kind::Numbered { page.doc.number(index) } else { 0 };
        let number = number + (form.key << 20);
        let engine = &mut self.engine;
        let laid = self
            .laid
            .entry((block.rev, number ^ look, width.to_bits()))
            .or_insert_with(|| {
                let width = (width - f32::from(block.depth) * NEST).max(80.0);
                let marks = self.extras.marks();
                let number = number & 0xf_ffff; // Without what `form` added for the key.
                let mut laid = engine.lay_out(block, number, width, scale, marks, &form);
                let mut measure =
                    |s: &str, size, bold, width| engine.text_height(s, size, bold, width);
                if block.kind == Kind::Table {
                    let old = self.tables.get(&block.id);
                    let (view, h) = table::lay_out(&block.data, width, old, &mut measure);
                    self.tables.insert(block.id, view);
                    laid.height = h;
                } else if block.kind == Kind::Database {
                    let old = self.databases.get(&block.id);
                    let (view, h) = database::lay_out(&block.uid, &block.data, width, old, &mut measure);
                    self.databases.insert(block.id, view);
                    laid.height = h;
                }
                Rc::new(laid)
            })
            .clone();
        page.rows[index] = Row { height: laid.height, exact: true };
        laid
    }

    fn measure_tops(&mut self) {
        let mut top = self.snap(PAGE_TOP + self.cover_h() + self.entry_h());
        self.tops.clear();
        let page = &self.pages[&self.current];
        let blocks = page.doc.blocks();
        self.hidden = page.doc.hidden();
        let mut rows = self.columns.iter().peekable();
        let mut i = 0;
        while i < blocks.len() {
            let row = rows.next_if(|row| row[0].blocks.start == i);
            let single = [Column { blocks: i..i + 1, share: 1.0 }];
            let columns = row.map_or(&single[..], |row| &row[..]);
            let end = columns[columns.len() - 1].blocks.end;
            let next = (end..blocks.len()).find(|i| !self.hidden[*i]);
            let mut lowest = top;
            for column in columns {
                let mut y = top;
                for i in column.blocks.clone() {
                    self.tops.push(y);
                    if self.hidden[i] {
                        continue;
                    }
                    let below = (i + 1..column.blocks.end).find(|i| !self.hidden[*i]).or(next);
                    let gap = layout::gap(blocks[i].kind, below.map(|i| blocks[i].kind));
                    y += ((page.rows[i].height + gap) * self.scale).round() / self.scale;
                }
                lowest = lowest.max(y);
            }
            top = lowest;
            i = end;
        }
        self.tops.push(top);
    }

    /// The left edge of a block in the page's column.
    fn left(&self, block: usize) -> f32 {
        self.spot(block).0 + f32::from(self.doc().blocks()[block].depth) * NEST
    }

    /// How wide a block can be.
    fn width(&self, block: usize) -> f32 {
        let (x, w) = self.spot(block);
        (x + w - self.left(block)).max(80.0)
    }

    fn bottom(&self, block: usize) -> f32 {
        self.tops[block] + self.pages[&self.current].rows[block].height
    }

    fn content_h(&self) -> f32 {
        self.tops.last().copied().unwrap_or(0.0) + self.notes_h() + PAGE_BOTTOM
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content_h() - self.view_h).max(0.0)
    }

    /// The last block whose top is at or above `y`, in the column at `x`.
    fn block_at(&self, x: f32, y: f32) -> usize {
        let mut block = self.line_at(y);
        if let Some(row) = self.row_of(block) {
            let over = |column: &&Column| self.spot(column.blocks.start).0 - COLUMN_GAP <= x;
            let column = row.iter().rev().find(over).unwrap_or(&row[0]).blocks.clone();
            let tops = &self.tops[column.clone()];
            block = column.start + tops.partition_point(|top| *top <= y).saturating_sub(1);
        }
        // Hidden blocks have the same top as the next one, but may be the last ones.
        self.doc().hider(block).unwrap_or(block)
    }

    /// The last block whose top, or that of its row of columns, is at or above `y`. For columns
    /// this is the first block of the row.
    fn line_at(&self, y: f32) -> usize {
        // Tops only go up from row to row, so this looks for the row first.
        let (mut low, mut high) = (0, self.tops.len() - 1);
        while high - low > 1 {
            let middle = (low + high) / 2;
            let start = self.row_of(middle).map_or(middle, |row| row[0].blocks.start);
            if self.tops[start] <= y {
                low = middle;
            } else {
                high = middle;
            }
        }
        self.row_of(low).map_or(low, |row| row[0].blocks.start)
    }

    /// The blocks in a part of the page, with all columns of a row.
    fn blocks_in(&self, top: f32, bottom: f32) -> Range<usize> {
        let whole = |i: usize| self.doc().hider(i).unwrap_or(i);
        let last = self.line_at(bottom);
        let end = self.row_of(last).map_or(last + 1, |row| row[row.len() - 1].blocks.end);
        whole(self.line_at(top))..end
    }

    /// Lays out what is near the screen. Guessed heights above the screen turn exact here;
    /// the scroll position moves along, so what the reader sees stays where it is.
    fn settle(&mut self) -> Range<usize> {
        let mut range = 0..0;
        for _ in 0..8 {
            self.measure_tops();
            let scroll = self.page().scroll.clamp(0.0, self.max_scroll());
            self.page().scroll = scroll;
            self.target = self.target.clamp(0.0, self.max_scroll());
            range = self.blocks_in(scroll - OVERSCAN, scroll + self.view_h + OVERSCAN);

            let anchor = self.line_at(scroll);
            let old_top = self.tops[anchor];
            let mut changed = false;
            for i in range.clone().filter(|i| !self.hidden[*i]).collect::<Vec<_>>() {
                let old = self.pages[&self.current].rows[i];
                let new = self.laid(i).height;
                if !old.exact || old.height != new {
                    changed = true;
                }
            }
            if !changed {
                break;
            }
            self.measure_tops();
            let moved = self.tops[anchor] - old_top;
            self.page().scroll += moved;
            self.target += moved;
        }
        range
    }

    /// Font, text size and width of the open page. Quick if they stay.
    fn follow_look(&mut self, ui: &App) {
        let look = self.pages[&self.current].look();
        if self.look == look {
            return;
        }
        self.look = look;
        if self.pane.is_none() {
            crate::workspace::settings::follow_page(ui, &self.look);
        }
        self.forget_layout();
    }

    /// Brings the screen in line with the page.
    pub fn refresh(&mut self) {
        if self.view_w <= 0.0 {
            return; // The window has no size yet; the first frame does this.
        }
        let Some(ui) = self.ui.upgrade() else { return };
        self.follow_look(&ui);
        let range = self.settle();
        self.show_blocks(range);

        let scroll = self.snap(self.pages[&self.current].scroll);
        if let Some(pane) = self.pane {
            let place = (self.column_x(), self.column_w(), self.content_h(), scroll);
            let cover = self.pane_cover();
            return panes::place(&ui, pane, place, cover);
        }
        ui.set_column_x(self.column_x());
        ui.set_column_w(self.column_w());
        ui.set_content_h(self.content_h());
        ui.set_scroll(scroll);
        self.show_gutters(&ui);
        self.show_caret(&ui, scroll);
        self.show_menu(&ui, scroll);
        self.show_handle(&ui);
        self.show_tools(&ui, scroll);
        self.show_ask(&ui);
        self.show_extras(&ui, scroll);

        // Layouts of blocks that left the screen are cheap to redo, so do not hoard them.
        if self.laid.len() > 256 {
            let page = &self.pages[&self.current];
            let near = self.blocks_in(scroll - OVERSCAN, scroll + self.view_h + OVERSCAN);
            let keep: Vec<u32> = page.doc.blocks()[near].iter().map(|b| b.rev).collect();
            self.laid.retain(|(rev, ..), _| keep.contains(rev));
        }
    }

    /// The edges between columns, which can be dragged.
    fn show_gutters(&self, ui: &App) {
        let mut gutters: Vec<Gutter> = Vec::new();
        for row in self.columns.iter().filter(|_| !self.pages[&self.current].held()) {
            let start = row[0].blocks.start;
            let y = self.tops[start];
            let bottom = |column: &Column| {
                let shown = column.blocks.clone().rev().find(|i| !self.hidden[*i]);
                shown.map_or(y, |i| self.bottom(i))
            };
            let h = row.iter().map(bottom).fold(y, f32::max) - y;
            for (i, column) in row.iter().enumerate().skip(1) {
                let x = self.spot(column.blocks.start).0 - 8.0;
                gutters.push(Gutter { row: start as i32, index: i as i32, x, y, h });
            }
        }
        let old = ui.get_gutters();
        if !old.iter().eq(gutters.iter().cloned()) {
            ui.set_gutters(gutters.as_slice().into());
        }
    }

    /// The edge on the left of column `index` was dragged by `by`.
    pub fn gutter_moved(&mut self, row: i32, index: i32, by: f32) {
        let columns = self.columns.iter().find(|r| r[0].blocks.start as i32 == row);
        let (Some(columns), Ok(index)) = (columns, usize::try_from(index)) else { return };
        if index == 0 || index >= columns.len() {
            return;
        }
        let mut shares: Vec<f32> = columns.iter().map(|column| column.share).collect();
        let room = self.column_w() - COLUMN_GAP * (shares.len() - 1) as f32;
        let both = shares[index - 1] + shares[index];
        let least = (80.0 / room).min(both / 2.0);
        shares[index - 1] = (shares[index - 1] + by / room).clamp(least, both - least);
        shares[index] = both - shares[index - 1];
        if let Some(change) = self.page().doc.set_shares(row as usize, &shares) {
            self.changed_in_place(change);
        }
    }

    fn show_blocks(&mut self, range: Range<usize>) {
        let sel = self.doc().sel();
        let same_sel = sel == self.drawn_sel && !std::mem::take(&mut self.extras.redraw);
        self.drawn_sel = sel;

        let glide = std::mem::take(&mut self.glide);
        let typing = std::mem::take(&mut self.typing);
        let pinned = self.pinned.and_then(|id| self.index_of(id as i32));
        let pinned = pinned.filter(|i| !range.contains(i));
        let shown: Vec<(usize, u32)> = range
            .chain(pinned)
            .filter(|i| !self.hidden[*i])
            .map(|i| (i, self.doc().blocks()[i].id))
            .collect();
        let mut free: Vec<usize> = (0..self.slots.len())
            .filter(|s| !shown.iter().any(|(_, id)| *id == self.slots[*s].id))
            .collect();

        for (i, id) in shown {
            let laid = self.laid(i);
            let rev = self.doc().blocks()[i].rev;
            let found = self.slots.iter().position(|slot| slot.id == id);
            let marks = match found {
                Some(s) if same_sel && self.slots[s].rev == rev && !self.slots[s].more_marks && laid.window.is_none() => {
                    self.slots[s].view.marks.clone()
                }
                _ => match self.doc().sel_in_block(i) {
                    Some(part) if self.doc().blocks()[i].kind.has_text() => {
                        laid.marks(part, i < sel.end().block)
                    }
                    _ => ModelRc::default(),
                },
            };
            let plain = slint::Model::row_count(&marks);
            let marks = self.with_found(i, &laid, marks);
            let marks = self.with_wrong(i, &laid, marks);
            let more_marks = slint::Model::row_count(&marks) != plain;
            let in_selection = !self.doc().blocks()[i].kind.has_text()
                && self.doc().sel_in_block(i).is_some();
            let x = self.left(i);
            let mut view = BlockView {
                id: id as i32,
                shown: true,
                x,
                y: self.tops[i],
                w: self.width(i),
                h: laid.height,
                frags: laid.frags.clone(),
                decos: laid.decos.clone(),
                marks,
                label: laid.label.clone(),
                picked: in_selection
                    || self.picked.as_ref().is_some_and(|picked| picked.contains(&i)),
                glide: (glide || typing) && found.is_some(),
                fresh: match found {
                    Some(s) => self.slots[s].view.fresh && self.fading > 0,
                    None => glide,
                },
                ..Default::default()
            };
            self.dress(i, &mut view);
            self.dress_rich(i, &laid, &mut view);
            if view.fresh && self.fading == 0 {
                self.fading = 2;
            }
            // A table remembers which cell is open, so its place never goes to another block.
            let place = found.or_else(|| {
                let i = free.iter().rposition(|s| !has_cells(self.slots[*s].view.extra))?;
                Some(free.remove(i))
            });
            match place {
                Some(s) => {
                    if self.slots[s].view != view {
                        self.views.set_row_data(s, view.clone());
                    }
                    self.slots[s] = Slot { id, rev, view, more_marks };
                }
                None => {
                    self.views.push(view.clone());
                    self.slots.push(Slot { id, rev, view, more_marks });
                }
            }
        }
        for s in free {
            let slot = &mut self.slots[s];
            slot.id = 0;
            if slot.view.shown {
                slot.view.shown = false;
                if has_cells(slot.view.extra) {
                    slot.view.extra = Extra::None;
                }
                self.views.set_row_data(s, slot.view.clone());
            }
        }
    }

    /// The parts of a block that are not text.
    fn dress(&mut self, index: usize, view: &mut BlockView) {
        let kind = self.doc().blocks()[index].kind;
        if matches!(kind, Kind::P | Kind::Bullet | Kind::Numbered | Kind::Quote)
            || (kind.is_heading() && !self.doc().blocks()[index].folds())
        {
            return;
        }
        let block = self.doc().blocks()[index].clone();
        match block.kind {
            Kind::Todo => {
                view.extra = Extra::Todo;
                view.on = block.done;
                view.ticked = self.ticked.is_some_and(|(id, at)| id == block.id && at.elapsed().as_millis() < 400);
            }
            _ if block.folds() => {
                view.extra = Extra::Toggle;
                view.icon = if block.is_button() { 1 } else if block.sync_key().is_some() { 2 } else { 0 };
                view.on = block.closed;
                view.lead = layout::line_height(block.kind);
            }
            Kind::Callout => {
                view.extra = Extra::Callout;
                view.icon = callout_icon(&block) as i32;
            }
            Kind::Code => {
                view.extra = Extra::Code;
                view.title = Language::from_name(block.data_str("lang")).label().into();
                view.on = self.copied == Some(block.id);
            }
            Kind::Image => {
                view.extra = Extra::Picture;
                view.title = block.data_str("name").into();
                let (column, width) = (view.w, layout::image_size(&block, view.w).0);
                view.w = width;
                view.icon = ALIGNS.iter().position(|name| *name == block.data_str("align")).unwrap_or(0) as i32;
                view.x += (column - width) * view.icon as f32 / 2.0;
                view.caption = block.data_str("caption").into();
                [view.crop_x, view.crop_y, view.crop_w, view.crop_h] = block.crop().unwrap_or([0.0, 0.0, 1.0, 1.0]);
                let board = block.is_board();
                let file = if board { self.board_picture(&block) } else { block.data_str("file").to_string() };
                view.board = board;
                if board {
                    view.title = self.linked_page(&block).map_or("", |page| page.title.as_str()).into();
                }
                match self.pictures.get(&file) {
                    Some(Picture::Ready(image)) => view.picture = image.clone(),
                    Some(Picture::Loading) => {}
                    Some(Picture::Missing) if board => {
                        view.note = if view.title.is_empty() {
                            "This whiteboard is gone or in the Trash".into()
                        } else {
                            "Nothing on it yet. Click to draw.".into()
                        };
                    }
                    Some(Picture::Missing) => {
                        view.note = format!("Cannot show {}", block.data_str("name")).into();
                    }
                    None => {
                        self.pictures.insert(file.clone(), Picture::Loading);
                        self.requests.push(Request::LoadPicture(file));
                    }
                }
            }
            Kind::File => {
                view.extra = Extra::File;
                view.title = block.data_str("name").into();
                let size = block.data.get("size").and_then(Value::as_u64).unwrap_or(0);
                view.note = file_size(size).into();
            }
            Kind::Bookmark => {
                view.extra = Extra::Bookmark;
                view.title = block.data_str("title").into();
                view.note = block.data_str("url").into();
            }
            Kind::Page => {
                view.extra = Extra::PageLink;
                let (title, icon) = self.linked_page(&block).map_or(
                    ("This page is gone or in the Trash", 0),
                    |page| (page.title.as_str(), page.icon),
                );
                view.title = title.into();
                view.icon = icon;
            }
            Kind::Table => {
                view.extra = Extra::Table;
                if let Some(table) = self.tables.get(&block.id) {
                    view.table = table.clone();
                }
                view.enter = self.entering(block.id);
            }
            Kind::Database => {
                view.extra = Extra::Database;
                if let Some(database) = self.databases.get(&block.id) {
                    view.database = database.clone();
                }
                view.enter = self.entering(block.id);
            }
            Kind::Unknown => {
                view.extra = Extra::Unknown;
                view.title = "This block was made by another version of the app".into();
            }
            _ => {}
        }
    }

    fn show_caret(&mut self, ui: &App, scroll: f32) {
        let focus = self.doc().sel().focus;
        let caret = self.laid(focus.block).caret_box(focus.off, self.affinity);
        let y = self.tops[focus.block] + caret.y;
        let left = self.left(focus.block);
        // It glides to where the next letter goes, but does not fly across the page.
        let far = (self.snap(y) - ui.get_caret_y()).abs() > 90.0;
        ui.set_caret_glides(!far && !ui.get_page_fresh());
        ui.set_caret_x(self.snap(left + caret.x));
        ui.set_caret_y(self.snap(y));
        // No caret while whole blocks are selected, or in text that a toggle hides.
        let gone = self.picked.is_some()
            || self.hidden[focus.block]
            || !self.laid(focus.block).sees(caret.x);
        ui.set_caret_h(if gone { 0.0 } else { caret.h });
        // The hidden input must stay inside the page area, or it would lose the keyboard.
        let max_x = (self.view_w - 40.0).max(0.0);
        let max_y = (self.view_h - 30.0).max(0.0);
        ui.set_input_x(self.snap((self.column_x() + left + caret.x).clamp(0.0, max_x)));
        ui.set_input_y(self.snap((y - scroll).clamp(0.0, max_y)));
    }

    // ---- scrolling ----

    /// Mouse wheel and touchpad: the page glides after `target`.
    pub fn wheel(&mut self, delta: f32) {
        self.rich.page_moved();
        self.target = (self.target - delta).clamp(0.0, self.max_scroll());
        self.menu = None;
        self.handle = None;
        if self.still {
            self.jump_to(self.target);
        } else if let Some(ui) = self.ui.upgrade() {
            if self.pane.is_none() {
                self.show_menu(&ui, self.pages[&self.current].scroll);
                self.show_handle(&ui);
            }
            ui.window().request_redraw();
        }
    }

    pub fn jump_to(&mut self, scroll: f32) {
        self.page().scroll = scroll;
        self.target = scroll;
        self.refresh();
    }

    /// Keeps the caret on screen. The keyboard never waits for an animation.
    fn follow_caret(&mut self) {
        if self.view_w <= 0.0 {
            return;
        }
        // Again if laying out the blocks around a far target has moved it.
        for _ in 0..3 {
            let focus = self.doc().sel().focus;
            self.follow_sideways();
            let caret = self.laid(focus.block).caret_box(focus.off, self.affinity);
            self.measure_tops();
            let top = self.tops[focus.block] + caret.y;
            let bottom = top + caret.h;
            let scroll = self.page().scroll;
            let margin = 24.0;
            if top - margin < scroll {
                // The first line brings the page's title back with it.
                let first = focus.block == 0 && caret.y < 1.0;
                self.page().scroll = if first { 0.0 } else { (top - margin).max(0.0) };
                self.target = self.page().scroll;
            } else if bottom + margin > scroll + self.view_h {
                self.page().scroll = bottom + margin - self.view_h;
                self.target = self.page().scroll;
            }
            let aim = self.page().scroll;
            self.refresh();
            if self.page().scroll == aim && self.tops[focus.block] + caret.y == top {
                break;
            }
        }
    }

    // ---- edits ----

    /// Keeps the height list in step with the blocks.
    fn replace_rows(&mut self, change: Change) {
        self.swap_rows(change);
        // The same block may stand in this page twice. Each round brings one of them along.
        let mut at = change.at;
        for _ in 0..50 {
            let Some(echo) = self.page().doc.echo_synced(at) else { break };
            self.swap_rows(echo);
            if echo.at <= at {
                at = (at + echo.inserted).saturating_sub(echo.removed);
            }
        }
        self.place_columns();
        self.mark_edited(self.current);
    }

    fn swap_rows(&mut self, change: Change) {
        let width = self.column_w();
        let page = self.page();
        let old = change.at..change.at + change.removed;
        if change.removed == change.inserted {
            // The old height is a better guess than a fresh one.
            page.rows[old].iter_mut().for_each(|row| row.exact = false);
        } else {
            let new: Vec<Row> = page.doc.blocks()[change.at..change.at + change.inserted]
                .iter()
                .map(|block| Row { height: layout::estimate(block, width), exact: false })
                .collect();
            page.rows.splice(old, new);
        }
    }

    /// Every edit that moves the caret ends here.
    fn changed(&mut self, change: Change) {
        self.replace_rows(change);
        self.picked = None;
        self.typing = self.pane.is_none();
        self.moved();
    }

    /// For edits that are not about the caret: the page stays where it is.
    fn changed_in_place(&mut self, change: Change) {
        self.replace_rows(change);
        self.picked = None;
        self.glide = self.by_mouse();
        self.typing = self.pane.is_none();
        self.refresh();
    }

    /// Every caret move ends here.
    fn moved(&mut self) {
        self.goal_x = None;
        self.affinity = Affinity::Downstream;
        self.update_slash();
        self.follow_caret();
    }

    fn select(&mut self, focus: Pos, extend: bool) {
        let anchor = if extend { self.doc().sel().anchor } else { focus };
        self.page().doc.set_sel(Sel { anchor, focus });
        self.moved();
    }

    pub fn place_caret(&mut self, block: usize, off: usize) {
        self.select(Pos::new(block, off), false);
    }

    /// Text from the keyboard, an input method or the clipboard.
    pub fn typed(&mut self, text: &str) {
        if self.page().held() {
            return;
        }
        if let Some(menu) = &mut self.menu
            && !menu.follows_text()
        {
            menu.filter.push_str(text.trim_end_matches(['\r', '\n']));
            self.refilter();
            return self.refresh();
        }
        if self.picked.is_some() {
            return;
        }
        if let Some(change) = self.page().doc.link_selection(text) {
            return self.changed_in_place(change);
        }
        let single = text.chars().count() == 1 && self.doc().sel().is_caret();
        let before = single.then(|| self.caret_place());
        let change = match self.page().doc.type_in_code(text) {
            Some(Typed::Moved) => return self.moved(),
            Some(Typed::Change(change)) => change,
            None => self.page().doc.insert_text(text),
        };
        self.changed(change);
        if let Some(before) = before {
            self.ink(before);
        }
        if single && let Some((start, words)) = self.doc().code_words() {
            let block = self.doc().sel().focus.block;
            self.open_menu(MenuKind::Word { block, start }, menu::words(words), (0.0, 0.0, 0.0));
            return;
        }
        if text == "/" || text == "@" {
            self.open_slash(text == "@");
        } else if single && self.emoji_typed(text) {
            // The menu is open, or the name has become the emoji.
        } else if text.chars().count() == 1
            && let Some(change) = self.page().doc.markdown()
        {
            self.changed(change);
        }
    }

    fn erase(&mut self, forward: bool, word: bool) {
        let sel = self.doc().sel();
        if !sel.is_caret() {
            let change = self.page().doc.delete_selection();
            return self.changed(change);
        }
        if !forward && !word && let Some(change) = self.page().doc.erase_in_code() {
            return self.changed(change);
        }
        let Pos { block, off } = sel.focus;
        let laid = self.laid(block);
        let to = match (forward, word) {
            (true, true) => laid.next_word(off),
            (true, false) => laid.next(off),
            (false, true) => laid.prev_word(off),
            (false, false) => laid.prev(off),
        };
        let change = match to {
            Some(to) => {
                Some(self.page().doc.delete_in_block(block, off.min(to)..off.max(to)))
            }
            None if forward => self.page().doc.delete_at_end(),
            None => self.page().doc.backspace_at_start(),
        };
        if let Some(change) = change {
            return self.changed(change);
        }
        self.moved();
        // A block without text is in the way: select it first, delete it with the next key.
        if to.is_none() && self.doc().sel() == sel {
            let near = if forward {
                self.doc().next_visible(block)
            } else {
                self.doc().prev_visible(block)
            };
            if let Some(near) = near.filter(|i| !self.doc().blocks()[*i].kind.has_text()) {
                self.pick(near..near + 1);
            }
        }
    }

    fn style(&mut self, flag: notes_model::Style) {
        if let Some(change) = self.page().doc.toggle_style(flag) {
            // The selection stays put, so the page must not jump to its end.
            self.changed_in_place(change);
        }
    }

    // ---- whole blocks ----

    fn pick(&mut self, range: Range<usize>) {
        self.picked = Some(range);
        self.refresh();
    }

    fn index_of(&self, id: i32) -> Option<usize> {
        self.doc().blocks().iter().position(|block| block.id as i32 == id)
    }

    fn picked_text(&self, range: Range<usize>) -> String {
        let blocks = self.doc().blocks()[range].iter();
        let lines = blocks.map(|block| match block.kind {
            Kind::Bookmark => block.data_str("url").to_string(),
            Kind::Image | Kind::File => block.data_str("name").to_string(),
            Kind::Divider => "---".to_string(),
            Kind::Table => table_text(&block.data),
            Kind::Database => database_text(&block.data),
            _ => block.text.plain(0..block.text.len()),
        });
        lines.collect::<Vec<_>>().join("\n")
    }

    fn copy(&self, text: &str, blocks: &[Block]) {
        let html = notes_model::export::blocks_to_html(blocks.to_vec());
        if !clipboard::write(text, &html, &blocks_to_json(blocks))
            && let Some(ui) = self.ui.upgrade()
        {
            ui.invoke_copy_text(text.into());
        }
    }

    /// Puts copied blocks where the caret is, or below the selected blocks.
    pub fn paste(&mut self, blocks: Vec<Block>) {
        if self.page().held() {
            return;
        }
        self.menu = None;
        let change = match self.picked.clone() {
            Some(range) => self.page().doc.insert_blocks(range.end, blocks),
            None => self.page().doc.paste(blocks),
        };
        if let Some(change) = change {
            self.changed(change);
        }
    }

    fn delete_picked(&mut self, range: Range<usize>) {
        let change = self.page().doc.delete_blocks(range);
        self.finish_block(change);
    }

    /// Ends an edit of whole blocks: with the mouse the page stays, else it follows the caret.
    fn finish_block(&mut self, change: Change) {
        if self.by_mouse() { self.changed_in_place(change) } else { self.changed(change) }
    }

    /// Alt+Up and Alt+Down.
    fn move_picked(&mut self, down: bool) {
        let focus = self.doc().sel();
        let range = match &self.picked {
            Some(range) => range.clone(),
            None => focus.start().block..self.doc().subtree_end(focus.end().block),
        };
        let depth = self.doc().blocks()[range.start].depth;
        let to = if down {
            (range.end < self.doc().blocks().len()).then(|| self.doc().subtree_end(range.end))
        } else {
            // Over the sibling above, with everything nested in it.
            let above = (0..range.start).rev();
            above.into_iter().find(|i| self.doc().blocks()[*i].depth <= depth)
        };
        let Some(to) = to else { return };
        let depth = self.doc().drop_depth(&range, to, depth);
        if let Some(change) = self.page().doc.move_blocks(range, to, depth) {
            self.changed(change);
        }
    }

    /// Keys while whole blocks are selected. Returns false for keys that mean nothing here.
    fn picked_key(&mut self, key: char, control: bool) -> bool {
        let Some(range) = self.picked.clone() else { return false };
        if self.pdf_key(range.start, key) {
            return true;
        }
        let is = |k: Key| key == char::from(k);
        if is(Key::Backspace) || is(Key::Delete) {
            self.delete_picked(range);
        } else if control && matches!(key.to_ascii_lowercase(), 'c' | 'x') {
            self.copy(&self.picked_text(range.clone()), &self.doc().copy_blocks(range.clone()));
            if key.eq_ignore_ascii_case(&'x') {
                self.delete_picked(range);
            }
        } else if control && key.eq_ignore_ascii_case(&'d') {
            let change = self.page().doc.duplicate_blocks(range);
            self.changed(change);
        } else if is(Key::Return) {
            let change = self.page().doc.paragraph_after(range.end - 1);
            self.changed(change);
        } else if is(Key::UpArrow) || is(Key::DownArrow) || is(Key::LeftArrow) || is(Key::RightArrow)
        {
            let down = is(Key::DownArrow) || is(Key::RightArrow);
            let next = if down {
                self.doc().next_text_block(range.end - 1)
            } else {
                self.doc().prev_text_block(range.start)
            };
            self.picked = None;
            match next {
                Some(i) => {
                    let off = if down { 0 } else { self.doc().blocks()[i].text.len() };
                    self.place_caret(i, off);
                }
                None => self.refresh(),
            }
        } else if is(Key::Escape) {
            self.picked = None;
            self.refresh();
        } else {
            // Undo and the like still work; anything that is typed does nothing.
            return !control;
        }
        true
    }

    // ---- keys ----

    /// Returns true if the key was used. Everything else is left to the hidden text input,
    /// which turns it into text (see `typed`) or a paste.
    pub fn key(&mut self, text: &str, control: bool, shift: bool, alt: bool) -> bool {
        let Some(key) = text.chars().next() else { return false };
        let is = |k: Key| key == char::from(k);
        // AltGr arrives as Ctrl+Alt and types characters.
        let control = control && !alt;

        if self.page().held() {
            return true;
        }
        self.handle = None;
        if self.menu.is_some() {
            if self.menu_key(key) {
                return true;
            }
            if !control && !self.menu.as_ref().is_some_and(Menu::follows_text) {
                return false; // Goes to `typed`, which narrows the menu.
            }
        }
        if self.picked.is_some() && self.picked_key(key, control) {
            return true;
        }
        if alt && !control && (is(Key::UpArrow) || is(Key::DownArrow)) {
            self.move_picked(is(Key::DownArrow));
            return true;
        }
        if control {
            match key.to_ascii_lowercase() {
                'b' => self.style(BOLD),
                'i' => self.style(ITALIC),
                'e' if shift => self.math_here(),
                'e' => self.style(CODE),
                'u' => self.style(UNDERLINE),
                's' if shift => self.style(STRIKE),
                'd' => {
                    let sel = self.doc().sel();
                    let range = sel.start().block..self.doc().subtree_end(sel.end().block);
                    let change = self.page().doc.duplicate_blocks(range);
                    self.changed(change);
                }
                'z' if shift => self.step_history(false),
                'z' => self.step_history(true),
                'y' => self.step_history(false),
                'a' => {
                    self.page().doc.select_all();
                    self.goal_x = None;
                    self.refresh(); // Without scrolling to the end.
                }
                'c' | 'x' => {
                    let blocks = self.doc().copy_selection();
                    if !blocks.is_empty() {
                        self.copy(&self.doc().selected_text(), &blocks);
                        if key.eq_ignore_ascii_case(&'x') {
                            self.erase(false, false);
                        }
                    }
                }
                'v' => self.requests.push(Request::Paste { plain: shift }),
                _ if is(Key::Return) => {
                    let change = self.page().doc.new_paragraph_below();
                    self.changed(change);
                }
                _ => return self.navigate(key, true, shift) || !key.is_control(),
            }
            return true;
        }
        if is(Key::Menu) || (is(Key::F10) && shift) {
            // The block menu without the mouse.
            self.handle = Some(self.doc().blocks()[self.doc().sel().focus.block].id);
            self.handle_menu();
        } else if is(Key::Return) {
            let doc = &mut self.page().doc;
            let change = if shift {
                doc.insert_line_break()
            } else {
                let change = doc.fence_on_enter().or_else(|| doc.enter_in_code());
                change.unwrap_or_else(|| doc.split())
            };
            self.changed(change);
        } else if is(Key::Backspace) || is(Key::Delete) {
            self.erase(is(Key::Delete), false);
        } else if is(Key::Tab) || is(Key::Backtab) {
            let back = shift || is(Key::Backtab);
            if !back && self.doc().blocks()[self.doc().sel().focus.block].kind.is_source() {
                self.typed("    ");
                return true;
            }
            let doc = &mut self.page().doc;
            let change = if back { doc.outdent() } else { doc.indent() };
            if let Some(change) = change {
                self.replace_rows(change);
                self.follow_caret();
            }
        } else if is(Key::Escape) {
            // Selects the whole block, from where it can be moved, copied or deleted.
            let block = self.doc().sel().focus.block;
            self.pick(block..self.doc().subtree_end(block));
        } else {
            return self.navigate(key, false, shift);
        }
        true
    }

    fn step_history(&mut self, undo: bool) {
        let doc = &mut self.page().doc;
        let change = if undo { doc.undo() } else { doc.redo() };
        let Some(change) = change else { return };
        let one = change.removed == 1 && change.inserted == 1;
        if change.removed == 0 && change.inserted == 0 {
            // Tags, properties or comments: nothing in the text.
            self.changed_in_place(change);
        } else if one && self.doc().blocks()[change.at].kind.has_cells() {
            // The caret was in a cell, not in the text: the page stays where it is.
            self.changed_in_place(change);
        } else {
            self.changed(change);
        }
    }

    fn navigate(&mut self, key: char, control: bool, extend: bool) -> bool {
        let is = |k: Key| key == char::from(k);
        let sel = self.doc().sel();
        if is(Key::LeftArrow) || is(Key::RightArrow) {
            let right = is(Key::RightArrow);
            if !sel.is_caret() && !extend && !control {
                self.select(if right { sel.end() } else { sel.start() }, false);
            } else {
                self.sideways(right, control, extend);
            }
        } else if is(Key::UpArrow) || is(Key::DownArrow) {
            self.up_down(is(Key::DownArrow), extend);
        } else if is(Key::PageUp) || is(Key::PageDown) {
            let step = (self.view_h - 60.0).max(60.0);
            self.page_step(if is(Key::PageDown) { step } else { -step }, extend);
        } else if is(Key::Home) || is(Key::End) {
            let end = is(Key::End);
            if control {
                let count = self.doc().blocks().len();
                let block = if end {
                    self.doc().prev_text_block(count).unwrap_or(0)
                } else {
                    (0..count).find(|i| self.doc().blocks()[*i].kind.has_text()).unwrap_or(0)
                };
                let off = if end { self.doc().blocks()[block].text.len() } else { 0 };
                self.select(Pos::new(block, off), extend);
            } else {
                let Pos { block, off } = sel.focus;
                let (off, affinity) = self.laid(block).line_edge(off, self.affinity, end);
                self.select(Pos::new(block, off), extend);
                self.set_affinity(affinity);
            }
        } else if (is(Key::Backspace) || is(Key::Delete)) && control {
            self.erase(is(Key::Delete), true);
        } else {
            return false;
        }
        true
    }

    /// At a soft line break one offset has two places: line end and next line start.
    fn set_affinity(&mut self, affinity: Affinity) {
        if affinity != self.affinity {
            self.affinity = affinity;
            self.follow_caret();
        }
    }

    fn sideways(&mut self, right: bool, word: bool, extend: bool) {
        let Pos { block, off } = self.doc().sel().focus;
        let laid = self.laid(block);
        let inside = match (right, word) {
            (true, true) => laid.next_word(off),
            (true, false) => laid.next(off),
            (false, true) => laid.prev_word(off),
            (false, false) => laid.prev(off),
        };
        let to = match inside {
            Some(off) => Some(Pos::new(block, off)),
            None if right => self.doc().next_text_block(block).map(|b| Pos::new(b, 0)),
            None => self
                .doc()
                .prev_text_block(block)
                .map(|b| Pos::new(b, self.doc().blocks()[b].text.len())),
        };
        if let Some(to) = to {
            self.select(to, extend);
        }
    }

    fn up_down(&mut self, down: bool, extend: bool) {
        let Pos { block, off } = self.doc().sel().focus;
        let laid = self.laid(block);
        let left = self.left(block);
        let x = self.goal_x.unwrap_or_else(|| left + laid.caret_box(off, self.affinity).x);
        let (block, (off, affinity)) = match laid.line_step(off, self.affinity, x - left, down) {
            Some(to) => (block, to),
            None => {
                let next = if down {
                    self.doc().next_text_block(block)
                } else {
                    self.doc().prev_text_block(block)
                };
                if !extend && let Some(table) = self.table_before(block, next, down) {
                    return self.enter_block(table, if down { 1 } else { -1 });
                }
                match next {
                    Some(next) => {
                        let x = x - self.left(next);
                        (next, self.laid(next).enter(x, down))
                    }
                    // First or last line of the page: go to its start or end.
                    None if down => (block, (self.doc().blocks()[block].text.len(), self.affinity)),
                    None => (block, (0, Affinity::Downstream)),
                }
            }
        };
        self.select(Pos::new(block, off), extend);
        self.set_affinity(affinity);
        self.goal_x = Some(x);
    }

    fn page_step(&mut self, step: f32, extend: bool) {
        let Pos { block, off } = self.doc().sel().focus;
        let caret = self.laid(block).caret_box(off, self.affinity);
        let x = self.goal_x.unwrap_or(self.left(block) + caret.x);
        self.settle();
        let y = self.tops[block] + caret.y + caret.h / 2.0;
        self.jump_to(self.pages[&self.current].scroll + step);
        let (to, affinity) = self.hit(x, y + step);
        self.select(to, extend);
        self.set_affinity(affinity);
        self.goal_x = Some(x);
    }

    // ---- mouse ----

    /// The text position nearest to a point, in column and content coordinates.
    fn hit(&mut self, x: f32, y: f32) -> (Pos, Affinity) {
        let mut block = self.block_at(x, y);
        if !self.doc().blocks()[block].kind.has_text() {
            block = self
                .doc()
                .next_text_block(block)
                .or_else(|| self.doc().prev_text_block(block))
                .unwrap_or(block);
        }
        let laid = self.laid(block);
        let (off, affinity) = laid.hit(x - self.left(block), y - self.tops[block]);
        (Pos::new(block, off), affinity)
    }

    fn to_content(&self, x: f32, y: f32) -> (f32, f32) {
        (x - self.column_x(), y + self.pages[&self.current].scroll)
    }

    /// What a click does where the pointer is, if it is not about text.
    fn target(&self, x: f32, y: f32) -> Option<(usize, Kind)> {
        let i = self.block_at(x, y);
        let block = &self.doc().blocks()[i];
        let (x, inside) = (x - self.left(i), y - self.tops[i]);
        let height = self.pages[&self.current].rows[i].height;
        let on = match block.kind {
            Kind::Todo => {
                (-4.0..CHECKBOX + 4.0).contains(&x) && (0.0..CHECKBOX + 8.0).contains(&inside)
            }
            kind if !kind.has_text() => {
                (0.0..self.width(i)).contains(&x) && (0.0..height).contains(&inside)
            }
            _ => false,
        };
        on.then_some((i, block.kind))
    }

    pub fn press(&mut self, x: f32, y: f32, shift: bool, control: bool) {
        self.close_all();
        self.dragging = false;
        self.pinned = None;
        self.entered = None;
        let (x, y) = self.to_content(x, y);
        if let Some((block, kind)) = self.target(x, y) {
            if self.page().held() {
                return;
            }
            // Links to pages: Ctrl opens a tab, Shift only a look.
            if kind == Kind::Page && (shift || control) {
                let id = self.linked_page(&self.doc().blocks()[block]).map(|page| page.id);
                let ask: fn(u32) -> Request =
                    if control { Request::OpenTab } else { Request::PeekPage };
                self.requests.extend(id.map(ask));
                return self.refresh();
            }
            if kind == Kind::Contents {
                let line = ((y - self.tops[block]) / layout::CONTENTS_LINE) as usize;
                if let Some(to) = self.doc().outline().get(line).map(|heading| heading.block) {
                    self.requests.push(Request::FocusPage);
                    self.show_place(to, 0, true);
                }
                return self.refresh();
            }
            return self.press_block(block, kind);
        }
        // Below everything: a new paragraph to write in.
        let last = self.doc().blocks().len() - 1;
        if y > self.tops[last + 1] && !self.page().held() {
            let block = &self.doc().blocks()[last];
            if block.kind != Kind::P || !block.text.is_empty() || block.depth > 0 || block.col.is_some()
            {
                let doc = &mut self.page().doc;
                let change = match doc.col_of(last) {
                    Some(_) => doc.paragraph_at_end(),
                    None => doc.paragraph_after(last),
                };
                return self.changed(change);
            }
        }
        let (pos, affinity) = self.hit(x, y);
        if control {
            let text = &self.doc().blocks()[pos.block].text;
            if let Some(url) = link_of(text.style_at((pos.off + 1).min(text.len()))) {
                let to = url.strip_prefix("page:");
                let page = self.names.iter().find(|page| Some(page.uid.as_str()) == to);
                let page = page.map(|page| Request::OpenPage(page.id));
                self.requests.push(page.unwrap_or(Request::OpenAddress(url.to_string())));
                return self.refresh();
            }
        }
        if !shift && self.press_mark(pos, x) {
            return self.refresh();
        }
        if !shift && self.press_math(pos.block, x, y) {
            return;
        }
        self.dragging = true;
        self.select(pos, shift);
        self.set_affinity(affinity);
    }

    /// The right button: better words for a wrong one, or else the menu of the block.
    pub fn press_right(&mut self, x: f32, y: f32) {
        self.close_all();
        if self.page().held() || self.tops.is_empty() {
            return;
        }
        let (left, top) = (x, y);
        let (x, y) = self.to_content(x, y);
        let (pos, _) = self.hit(x, y);
        let block = &self.doc().blocks()[pos.block];
        if block.kind.has_text() && self.target(x, y).is_none() {
            let text = block.text.as_str().to_string();
            let wrong = if self.spells(pos.block) { crate::spelling::wrong(&text) } else { None };
            let range = wrong.and_then(|all| all.iter().find(|range| range.start <= pos.off && pos.off <= range.end).cloned());
            if let Some(range) = range {
                let better = crate::spelling::suggest(&text[range.clone()]);
                self.select(Pos { block: pos.block, off: range.end }, false);
                let rows = menu::spelling(better);
                return self.open_menu(MenuKind::Spelling { block: pos.block, range }, rows, (left, top - 10.0, top + 12.0));
            }
        }
        self.handle = Some(self.doc().blocks()[pos.block].id);
        self.handle_menu();
        if let Some(menu) = &mut self.menu {
            menu.place = (left, top - 10.0, top + 4.0);
        }
        self.refresh();
    }

    fn press_block(&mut self, index: usize, kind: Kind) {
        let block = self.doc().blocks()[index].clone();
        match kind {
            Kind::Todo => {
                // A click on a checkbox must not pull the page to the caret.
                self.ticked = Some((block.id, Instant::now()));
                let change = self.page().doc.toggle_done(index);
                return self.changed_in_place(change);
            }
            Kind::Image if block.is_board() => match self.linked_page(&block).map(|page| page.id) {
                Some(id) => self.requests.push(Request::OpenPage(id)),
                None => self.pick(index..index + 1),
            },
            Kind::Page => {
                if let Some(id) = self.linked_page(&block).map(|page| page.id) {
                    self.requests.push(Request::OpenPage(id));
                }
            }
            Kind::Bookmark => {
                self.requests.push(Request::OpenAddress(block.data_str("url").into()));
            }
            Kind::File => self.requests.push(Request::OpenFile(block.data_str("file").into())),
            _ => self.pick(index..index + 1),
        }
        self.refresh();
    }

    /// The page a link block points to. Links were numbers up to version 0.3.
    fn linked_page(&self, block: &Block) -> Option<&PageName> {
        let link = block.data.get("page")?;
        match link.as_str() {
            Some(uid) => self.names.iter().find(|page| page.uid == uid),
            None => {
                let old = u32::try_from(link.as_u64()?).ok()?;
                self.names.iter().find(|page| page.old == Some(old))
            }
        }
    }

    /// The mouse button came up: now the toolbar may appear.
    pub fn released(&mut self) {
        if std::mem::take(&mut self.dragging) {
            self.refresh();
        }
    }

    /// The mouse moved without a button.
    pub fn pointer_at(&mut self, x: f32, y: f32) {
        let Some(ui) = self.ui.upgrade() else { return };
        if self.view_w <= 0.0 || self.tops.is_empty() {
            return;
        }
        let (x, y) = self.to_content(x, y);
        ui.set_pointing(self.target(x, y).is_some_and(|(_, kind)| kind != Kind::Image));
        let i = self.block_at(x, y);
        let inside = y >= self.tops[i] && y <= self.tops[self.tops.len() - 1];
        let id = (inside && !self.pages[&self.current].held())
            .then(|| self.doc().blocks()[i].id);
        if self.handle != id && self.menu.is_none() {
            self.handle = id;
            self.show_handle(&ui);
        }
    }

    // ---- the buttons beside a block ----

    fn handle_index(&self) -> Option<usize> {
        self.index_of(self.handle? as i32)
    }

    fn show_handle(&self, ui: &App) {
        let index = self.handle_index().filter(|i| self.tops.len() > i + 1 && !self.hidden[*i]);
        ui.set_handle_shown(index.is_some());
        let Some(i) = index else { return };
        ui.set_handle_block(self.doc().blocks()[i].id as i32);
        ui.set_handle_x(self.snap((self.column_x() + self.left(i) - HANDLE_W).max(0.0)));
        ui.set_handle_y(self.snap(self.tops[i] + layout::first_line(self.doc().blocks()[i].kind)));
    }

    /// "+": an empty block below, with the "/" menu open.
    pub fn handle_add(&mut self) {
        let Some(i) = self.handle_index() else { return };
        self.close_all();
        let block = &self.doc().blocks()[i];
        if block.kind == Kind::P && block.text.is_empty() {
            self.place_caret(i, 0);
        } else {
            let change = self.page().doc.paragraph_after(i);
            self.changed(change);
        }
        self.typed("/");
    }

    pub fn handle_menu(&mut self) {
        let Some(i) = self.handle_index() else { return };
        self.close_all();
        let range = i..self.doc().subtree_end(i);
        self.picked = Some(range.clone());
        let top = self.tops[i] - self.pages[&self.current].scroll;
        let left = self.column_x() + self.left(i) - HANDLE_W + 24.0;
        let text = self.doc().blocks()[i].kind.has_text();
        let mut rows = menu::block(text);
        rows.splice(0..0, self.rich_rows(i));
        self.open_menu(MenuKind::Block(range), rows, (left, top, top + 24.0));
    }

    /// The pointer moves with a block in hand. Page coordinates.
    pub fn block_drag(&mut self, x: f32, y: f32) {
        let Some(ui) = self.ui.upgrade() else { return };
        if self.drag.is_none() {
            let Some(i) = self.handle_index() else { return };
            self.close_all();
            self.refresh();
            let Some(slot) = self.slots.iter().find(|slot| Some(slot.id) == self.handle) else {
                return;
            };
            let mut ghost = slot.view.clone();
            (ghost.x, ghost.y, ghost.glide) = (0.0, 0.0, false);
            ui.set_ghost(ghost);
            let (cx, cy) = self.to_content(x, y);
            let hold = (cx - self.left(i), cy - self.tops[i]);
            let range = i..self.doc().subtree_end(i);
            self.drag = Some(Drag { range, hold, target: None });
            ui.set_dragging(true);
        }
        // Near the edges the page scrolls along.
        let past = (y - 24.0).min(0.0) + (y - self.view_h + 24.0).max(0.0);
        if past != 0.0 {
            let to = self.pages[&self.current].scroll + past.clamp(-24.0, 24.0) * 0.5;
            self.jump_to(to);
        }
        let (cx, cy) = self.to_content(x, y);
        let over = self.block_at(cx, cy);
        let height = self.pages[&self.current].rows[over].height;
        let after = cy > self.tops[over] + height / 2.0;
        let to = if after {
            self.doc().next_visible(over).unwrap_or(self.doc().blocks().len())
        } else {
            over
        };
        let left = self.column_x();
        let (col_x, col_w) = self.spot(over);
        let line = if after { self.bottom(over) + 5.0 } else { self.tops[over] - 7.0 };
        let (top, bottom) = (self.tops[over], self.bottom(over));
        let starts = self.row_of(over).is_some_and(|r| r.iter().any(|c| c.blocks.start == over));
        let line = if starts && !after { line.max(top - 3.0) } else { line };
        let Some(drag) = &mut self.drag else { return };
        ui.set_ghost_x(x - drag.hold.0);
        ui.set_ghost_y(y - drag.hold.1);
        let range = drag.range.clone();
        let target = if cx > col_x + col_w - BESIDE && !range.contains(&over) {
            Some(Target::Beside(over))
        } else if to > range.start && to < range.end {
            None
        } else {
            let doc = &self.pages[&self.current].doc;
            let wanted = ((cx - col_x - drag.hold.0) / NEST).round().clamp(0.0, 8.0) as u8;
            // Above the first block of a column is another column.
            let depth = if starts && !after { 0 } else { doc.drop_depth(&range, to, wanted) };
            Some(Target::Line { to, depth, over })
        };
        drag.target = target;
        ui.set_drop_shown(target.is_some());
        match target {
            Some(Target::Line { depth, .. }) => {
                let x = f32::from(depth) * NEST;
                ui.set_drop_x(self.snap(left + col_x + x));
                ui.set_drop_w((col_w - x).max(40.0));
                ui.set_drop_y(self.snap(line));
                ui.set_drop_h(2.0);
            }
            Some(Target::Beside(_)) => {
                ui.set_drop_x(self.snap(left + col_x + col_w + 4.0));
                ui.set_drop_w(2.0);
                ui.set_drop_y(self.snap(top));
                ui.set_drop_h((bottom - top).max(20.0));
            }
            None => {}
        }
    }

    pub fn block_drop(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        if let Some(ui) = self.ui.upgrade() {
            ui.set_dragging(false);
            ui.set_drop_shown(false);
        }
        self.handle = None;
        let doc = &mut self.page().doc;
        let change = match drag.target {
            Some(Target::Line { to, depth, over }) => {
                let col = doc.col_of(over).cloned();
                doc.move_blocks_to(drag.range, to, depth, col)
            }
            Some(Target::Beside(block)) => doc.move_beside(drag.range, block),
            None => None,
        };
        match change {
            Some(change) => self.changed_in_place(change),
            None => self.refresh(),
        }
    }

    /// A click on a part of a block: see `BlockFront` in ui/blocks.slint.
    pub fn block_act(&mut self, id: i32, name: &str, x: f32, y: f32) {
        let Some(i) = self.index_of(id) else { return };
        self.close_all();
        if name == "play" {
            let block = &self.doc().blocks()[i];
            let play = Request::Play { block: block.id, file: block.data_str("file").into() };
            return self.requests.push(play);
        }
        if self.page().held() {
            return;
        }
        let block = self.doc().blocks()[i].clone();
        match name {
            "press" => match self.page().doc.press(i) {
                Some(change) => self.changed(change),
                // Nothing to add yet: show where it goes.
                None => {
                    let change = self.page().doc.set_closed(i, false);
                    self.changed_in_place(change);
                }
            },
            "fold" => {
                let change = self.page().doc.set_closed(i, !block.closed);
                self.changed_in_place(change);
            }
            "icon" => {
                let next = CALLOUTS[(callout_icon(&block) + 1) % CALLOUTS.len()];
                let change = self.page().doc.set_data_key(i, "icon", json!(next));
                self.changed_in_place(change);
            }
            "copy" => {
                if let Some(ui) = self.ui.upgrade() {
                    ui.invoke_copy_text(block.text.as_str().into());
                }
                self.copied = Some(block.id);
                self.requests.push(Request::ForgetCopied);
                self.refresh();
            }
            "caption" => {
                self.open_ask(AskFor::Caption(block.id));
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_ask_label("A line below the picture".into());
                    ui.set_ask_text(block.data_str("caption").into());
                    let y = self.tops[i] + self.pages[&self.current].rows[i].height + 8.0;
                    let y = y - self.pages[&self.current].scroll;
                    ui.set_ask_x(self.snap((self.column_x() + self.left(i)).max(4.0)));
                    ui.set_ask_y(self.snap(y.clamp(8.0, (self.view_h - 72.0).max(8.0))));
                }
            }
            "language" => {
                let scroll = self.pages[&self.current].scroll;
                let place = (self.column_x() + x, y - 32.0 - scroll, y - scroll);
                self.open_menu(MenuKind::Language(i), menu::languages(), place);
                self.requests.push(Request::FocusPage);
            }
            _ => self.rich_act(i, name),
        }
    }

    // ---- tables and databases ----

    fn entering(&self, id: u32) -> i32 {
        self.entered.filter(|entered| entered.0 == id).map_or(0, |entered| entered.1)
    }

    /// The first block with cells between `from` and `to`, seen from `from`.
    fn table_before(&self, from: usize, to: Option<usize>, down: bool) -> Option<usize> {
        let mut at = from;
        loop {
            at = if down { self.doc().next_visible(at)? } else { self.doc().prev_visible(at)? };
            if Some(at) == to {
                return None;
            }
            if self.doc().blocks()[at].kind.has_cells() {
                return Some(at);
            }
        }
    }

    fn enter_block(&mut self, index: usize, from: i32) {
        let id = self.doc().blocks()[index].id;
        self.pinned = Some(id);
        self.entered = Some((id, from));
        self.refresh();
        // On the screen, so that the cell exists to take the focus.
        let (top, end) = (self.tops[index], self.bottom(index) + 12.0);
        let scroll = self.pages[&self.current].scroll;
        if top < scroll || end > scroll + self.view_h {
            self.jump_to(if from < 0 { end - self.view_h } else { top - 40.0 }.max(0.0));
        }
    }

    /// The caret left the cells: -1 up, 1 down, 0 selects the whole block.
    pub fn block_leave(&mut self, id: i32, direction: i32) {
        self.pinned = None;
        self.entered = None;
        self.requests.push(Request::FocusPage);
        let Some(i) = self.index_of(id) else { return };
        match direction {
            0 => self.pick(i..i + 1),
            1 => match self.doc().next_text_block(i) {
                Some(next) => self.place_caret(next, 0),
                None => {
                    let change = self.page().doc.paragraph_after(i);
                    self.changed(change);
                }
            },
            _ => {
                if let Some(above) = self.doc().prev_text_block(i) {
                    let end = self.doc().blocks()[above].text.len();
                    self.place_caret(above, end);
                }
            }
        }
    }

    pub fn block_action(&mut self, id: i32, name: &str, a: i32, b: i32, text: &str) {
        let Some(i) = self.index_of(id) else { return };
        // Looking for something changes nothing, so a locked page allows it.
        if name == "search" {
            database::search(&self.doc().blocks()[i].uid.clone(), text);
            return self.refresh();
        }
        if self.page().held() {
            return;
        }
        if self.doc().blocks()[i].kind == Kind::Image {
            return self.picture_action(i, name, a, text);
        }
        self.pinned = Some(id as u32);
        self.entered = None;
        let block = &self.doc().blocks()[i];
        let change = match block.kind {
            Kind::Table => table::handle(&block.data, name, a, b, text),
            Kind::Database => database::handle(id, &block.uid, &block.data, name, a, b, text),
            _ => None,
        };
        let Some(change) = change else { return };
        let doc = &mut self.page().doc;
        let change = match change.step {
            Step::Whole => doc.set_data(i, change.data, false),
            Step::Typing => doc.set_data(i, change.data, true),
            Step::Quiet => doc.set_data_quiet(i, change.data),
        };
        self.changed_in_place(change);
    }

    /// A question from a block's own mouse and key handlers.
    fn picture_action(&mut self, i: usize, name: &str, value: i32, text: &str) {
        // A part of the column, in percent.
        let (name, value) = match name {
            "scale" => ("width", (self.width(i) * value as f32 / 100.0).round() as i32),
            _ => (name, value),
        };
        let doc = &mut self.page().doc;
        let change = match name {
            "align" => {
                let name = ALIGNS[(value.max(0) as usize).min(ALIGNS.len() - 1)];
                doc.set_data_key(i, "align", json!(name))
            }
            // The part of what shows now, in thousandths: left, top, width and height.
            "crop" | "uncrop" => {
                let block = &doc.blocks()[i];
                let [x, y, w, h] = block.crop().unwrap_or([0.0, 0.0, 1.0, 1.0]);
                let mut part = text.split(' ').map(|n| n.parse::<f32>().unwrap_or(0.0) / 1000.0);
                let mut next = || part.next().unwrap_or(0.0).clamp(0.0, 1.0);
                let (left, top, wide, high) = (next(), next(), next(), next());
                let whole = name == "uncrop";
                if !whole && (wide < 0.02 || high < 0.02) {
                    return;
                }
                let shown = block.data.get("width").and_then(Value::as_f64);
                let shown = shown.map(|shown| shown * f64::from(if whole { 1.0 / w } else { wide }));
                let mut data = (*block.data).clone();
                let Some(map) = data.as_object_mut() else { return };
                // What stays keeps its size on the page.
                if let Some(shown) = shown {
                    map.insert("width".into(), json!(shown.round().max(40.0)));
                }
                if whole {
                    map.remove("crop");
                } else {
                    let round = |n: f32| (f64::from(n) * 1e5).round() / 1e5;
                    map.insert("crop".into(), json!([round(x + left * w), round(y + top * h), round(wide * w), round(high * h)]));
                }
                doc.set_data(i, data, false)
            }
            "width" => {
                let mut data = (*doc.blocks()[i].data).clone();
                if let Some(map) = data.as_object_mut() {
                    map.insert("width".into(), json!(value.max(40)));
                }
                doc.set_data(i, data, true)
            }
            _ => return,
        };
        self.changed_in_place(change);
        self.pick(i..i + 1);
    }

    pub fn block_ask(&mut self, id: i32, name: &str, a: f32, b: f32, text: &str) -> i32 {
        if let Some(answer) = self.rich_ask(id, name, a, b, text) {
            return answer;
        }
        self.pinned = Some(id as u32);
        if name == "reveal" {
            self.reveal_part(id, a, b);
            return 0;
        }
        if let Some(view) = self.tables.get(&(id as u32)) {
            table::ask(view, name, a, b, text)
        } else if let Some(view) = self.databases.get(&(id as u32)) {
            database::ask(view, name, a, b, text)
        } else {
            0
        }
    }

    /// Scrolls until a part of a block can be seen, for cells reached with the keyboard.
    fn reveal_part(&mut self, id: i32, y: f32, h: f32) {
        let Some(i) = self.index_of(id) else { return };
        let top = self.tops[i] + y;
        let scroll = self.pages[&self.current].scroll;
        if top < scroll + 8.0 {
            self.jump_to((top - 8.0).max(0.0));
        } else if top + h > scroll + self.view_h - 8.0 {
            self.jump_to(top + h + 8.0 - self.view_h);
        }
    }

    pub fn forget_copied(&mut self) {
        self.copied = None;
        self.refresh();
    }

    // ---- the bar above a selection ----

    fn show_tools(&mut self, ui: &App, scroll: f32) {
        let sel = self.doc().sel();
        let styled = (sel.start().block..=sel.end().block).any(|i| {
            let kind = self.doc().blocks()[i].kind;
            kind.has_text() && !kind.is_source()
        });
        let open = !sel.is_caret()
            && styled
            && !self.dragging
            && self.menu.is_none()
            && self.picked.is_none()
            && self.ask.is_none()
            && !self.pages[&self.current].held();
        ui.set_tools_open(open);
        if !open {
            return;
        }
        let start = sel.start();
        let caret = self.laid(start.block).caret_box(start.off, Affinity::Downstream);
        let top = self.tops[start.block] + caret.y - scroll;
        // Below the pointer's own line if there is no room above; at the top if the start of a
        // long selection is out of sight.
        let below = top < 44.0 && top > -caret.h;
        let y = if below { top + caret.h + 8.0 } else { (top - 42.0).max(8.0) };
        let x = self.column_x() + self.left(start.block) + caret.x - 12.0;
        ui.set_tools_x(self.snap(x.min(self.view_w - TOOLS_W - 12.0).max(4.0)));
        ui.set_tools_y(self.snap(y.min(self.view_h - 44.0)));
        ui.set_tools_below(y < self.view_h - 160.0);
        let style = self.doc().selected_style();
        ui.set_tools(ToolState {
            bold: style & BOLD != 0,
            italic: style & ITALIC != 0,
            underline: style & UNDERLINE != 0,
            strike: style & STRIKE != 0,
            code: style & CODE != 0,
            linked: style & LINK != 0,
            ink: ink_of(style) as i32,
            mark: mark_of(style) as i32,
        });
    }

    pub fn tool(&mut self, name: &str, value: i32) {
        let color = value.clamp(0, 8) as u32;
        let change = match name {
            "bold" => return self.style(BOLD),
            "italic" => return self.style(ITALIC),
            "underline" => return self.style(UNDERLINE),
            "strike" => return self.style(STRIKE),
            "code" => return self.style(CODE),
            "ink" => self.page().doc.style_selection(INK, ink(color)),
            "mark" => self.page().doc.style_selection(MARK, mark(color)),
            "link" if self.doc().selected_style() & LINK != 0 => {
                self.page().doc.style_selection(LINK, 0)
            }
            "link" => return self.open_ask(AskFor::Link),
            "comment" => {
                self.requests.push(Request::PageTool("comment-start", String::new()));
                None
            }
            "math" => return self.math_here(),
            _ => None,
        };
        if let Some(change) = change {
            self.changed_in_place(change);
        }
    }

    // ---- the question for an address ----

    fn open_ask(&mut self, what: AskFor) {
        self.menu = None;
        self.ask = Some(what);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_ask_label("Paste or type an address".into());
            ui.set_ask_text("".into());
            ui.set_ask_problem("".into());
            let start = self.doc().sel().start();
            let caret = self.laid(start.block).caret_box(start.off, Affinity::Downstream);
            let scroll = self.pages[&self.current].scroll;
            let y = self.tops[start.block] + caret.y + caret.h + 8.0 - scroll;
            let x = self.column_x() + self.left(start.block) + caret.x;
            ui.set_ask_x(self.snap(x.min(self.view_w - 352.0).max(4.0)));
            ui.set_ask_y(self.snap(y.clamp(8.0, (self.view_h - 72.0).max(8.0))));
        }
        self.requests.push(Request::FocusAsk);
        self.refresh();
    }

    fn show_ask(&self, ui: &App) {
        ui.set_ask_open(self.ask.is_some());
    }

    pub fn ask_done(&mut self, text: &str) {
        if let Some(AskFor::Math(place)) = self.ask {
            return self.math_done(place, text);
        }
        let Some(what) = &self.ask else { return };
        if let AskFor::Caption(id) = *what {
            self.ask = None;
            if let Some(i) = self.index_of(id as i32) {
                let change = self.page().doc.set_data_key(i, "caption", json!(text.trim()));
                self.changed_in_place(change);
            }
            self.requests.push(Request::FocusPage);
            return;
        }
        let Some(url) = address(text) else {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_ask_problem("Only web and mail addresses work here".into());
            }
            return;
        };
        match what {
            AskFor::Link => {
                self.ask = None;
                if let Some(change) = self.page().doc.style_selection(LINK, link(&url)) {
                    self.changed_in_place(change);
                }
            }
            AskFor::Caption(_) => {}
            AskFor::Bookmark => {
                self.ask = None;
                let host = url.split("://").last().unwrap_or(&url);
                let host = host.split('/').next().unwrap_or(host);
                let title = host.trim_start_matches("www.").to_string();
                let data = json!({ "url": url, "title": title });
                self.insert_block(Block::with_data(Kind::Bookmark, data));
            }
            AskFor::Math(_) => {}
        }
        self.requests.push(Request::FocusPage);
    }

    pub fn ask_cancelled(&mut self) {
        self.ask = None;
        self.requests.push(Request::FocusPage);
        self.refresh();
    }

    // ---- pictures and files ----

    /// Puts a block without text where the caret is.
    pub fn insert_block(&mut self, block: Block) {
        let caret = self.doc().sel().focus;
        if self.page().held() || !self.doc().blocks()[caret.block].kind.has_text() {
            return;
        }
        self.page().doc.set_sel(Sel::caret(caret));
        let change = self.page().doc.apply_slash_block(caret.off..caret.off, block);
        self.changed(change);
    }

    /// What the whiteboard that this block shows looks like now is kept under this name.
    fn board_picture(&self, block: &Block) -> String {
        let look = if crate::layout::is_dark() { "dark" } else { "light" };
        let page = self.linked_page(block);
        let uid = page.map_or("gone", |page| page.uid.as_str());
        // What is not loaded is as it is on the disk.
        let rev = page.and_then(|page| self.pages.get(&page.id)).map_or(0, |page| page.doc.board.rev() + 1);
        format!("{BOARD_PICTURE}{uid} {rev} {look}")
    }

    /// A card for a whiteboard at the end of the open page.
    pub fn add_board_card(&mut self, uid: &str) {
        let change = self.page().doc.add_board_card(uid);
        self.changed(change);
    }

    /// A card for a whiteboard in place of what was typed.
    pub fn put_board_card(&mut self, typed: Range<usize>, uid: &str) {
        let block = &self.doc().blocks()[self.doc().sel().focus.block];
        let there = block.text.as_str().get(typed.clone()).is_some();
        if self.page().held() || !there {
            return;
        }
        let change = self.page().doc.apply_slash_block(typed, board_card(uid));
        self.changed(change);
    }

    /// A picture was read, or could not be.
    pub fn picture_ready(&mut self, file: String, image: Option<Image>) {
        // Of a whiteboard only the last one counts.
        if let Some((board, _)) = file.split_once(' ').filter(|_| file.starts_with(BOARD_PICTURE)) {
            self.pictures.retain(|old, _| old.split_once(' ').is_none_or(|(known, _)| known != board));
        }
        let picture = image.map_or(Picture::Missing, Picture::Ready);
        self.pictures.insert(file, picture);
        self.refresh();
    }

    /// Files that were not there are now: they came from another device.
    pub fn files_arrived(&mut self, files: &[String]) {
        self.pictures.retain(|file, _| !files.contains(file));
        self.refresh();
    }

    pub fn drag(&mut self, x: f32, y: f32) {
        if !self.dragging {
            return;
        }
        // Past the top or bottom edge the page scrolls along with each mouse move.
        let past = if y < 0.0 { y } else { (y - self.view_h).max(0.0) };
        if past != 0.0 {
            self.jump_to(self.pages[&self.current].scroll + past * 0.5);
        }
        let (x, y) = self.to_content(x, y.clamp(0.0, self.view_h));
        let (pos, affinity) = self.hit(x, y);
        if pos != self.doc().sel().focus {
            let anchor = self.doc().sel().anchor;
            self.page().doc.set_sel(Sel { anchor, focus: pos });
            self.affinity = affinity;
            self.goal_x = None;
            self.follow_sideways();
            self.refresh();
        }
    }

    pub fn double_press(&mut self, x: f32, y: f32) {
        self.dragging = false;
        let (x, y) = self.to_content(x, y);
        let (pos, _) = self.hit(x, y);
        if self.target(x, y).is_some() {
            return;
        }
        let x = x - self.left(pos.block);
        let word = self.laid(pos.block).word_at(x, y - self.tops[pos.block]);
        self.page().doc.set_sel(Sel {
            anchor: Pos::new(pos.block, word.start),
            focus: Pos::new(pos.block, word.end),
        });
        self.affinity = Affinity::Upstream;
        self.refresh();
    }

    // ---- menus ----

    fn open_menu(&mut self, kind: MenuKind, all: Vec<Entry>, place: (f32, f32, f32)) {
        let found = all.clone();
        self.menu =
            Some(Menu { kind, all, found, filter: String::new(), index: 0, first: 0, place });
        self.refresh();
    }

    fn open_slash(&mut self, mention: bool) {
        let Pos { block, off } = self.doc().sel().focus;
        let b = &self.doc().blocks()[block];
        let before = b.text.as_str()[..off - 1].chars().next_back();
        if !b.kind.is_source() && before.is_none_or(char::is_whitespace) {
            let kind = MenuKind::Slash { block, start: off - 1, mention };
            let rows = if mention {
                menu::mentions(&self.names, database::today())
            } else {
                menu::slash()
            };
            self.open_menu(kind, rows, (0.0, 0.0, 0.0));
        }
    }

    /// ":" and two letters open the list of emoji; ":fire:" needs no list.
    fn emoji_typed(&mut self, text: &str) -> bool {
        let Pos { block, off } = self.doc().sel().focus;
        let b = &self.doc().blocks()[block];
        let Some(typed) = b.text.as_str().get(..off).filter(|_| !b.kind.is_source()) else { return false };
        let whole = if text == ":" { &typed[..off - 1] } else { typed };
        let Some(start) = whole.rfind(':') else { return false };
        let name = &whole[start + 1..];
        let alone = whole[..start].chars().next_back().is_none_or(char::is_whitespace);
        if !alone || name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase()) {
            return false;
        }
        if text == ":" {
            let Some(emoji) = crate::emoji::named(name) else { return false };
            let change = self.page().doc.replace_text(start..off, emoji, 0);
            self.menu = None;
            self.changed(change);
            return true;
        }
        if name.len() != 2 || self.menu.is_some() {
            return false;
        }
        let kind = MenuKind::Slash { block, start, mention: false };
        self.open_menu(kind, menu::emoji(), (0.0, 0.0, 0.0));
        self.update_slash();
        self.refresh();
        self.menu.is_some()
    }

    /// Narrows the menu to the text after the "/", or closes it when it no longer fits.
    fn update_slash(&mut self) {
        let Some(Menu { kind: MenuKind::Slash { block, start, .. }, .. }) = &self.menu else {
            self.menu = None;
            return;
        };
        let (block, start) = (*block, *start);
        let sel = self.doc().sel();
        let here = sel.is_caret() && sel.focus.block == block && sel.focus.off > start;
        let typed = here
            .then(|| self.doc().blocks()[block].text.as_str().get(start..sel.focus.off))
            .flatten();
        let Some(filter) = typed.and_then(|t| t.strip_prefix(['/', '@', ':'])).map(str::to_string) else {
            self.menu = None;
            return;
        };
        if let Some(menu) = &mut self.menu {
            menu.filter = filter;
        }
        self.refilter();
        if self.menu.as_ref().is_some_and(|menu| menu.found.is_empty()) {
            self.menu = None;
        }
    }

    fn refilter(&mut self) {
        let Some(menu) = &mut self.menu else { return };
        let mut found = menu::filter(&menu.all, &menu.filter);
        let mention = matches!(menu.kind, MenuKind::Slash { mention: true, .. });
        // With a space and no page like it, this is just writing.
        let title = menu.filter.trim();
        if mention && !title.is_empty() && !(found.is_empty() && menu.filter.contains(' ')) {
            found.push(menu::new_page(title));
        }
        let same = !mention && found.iter().map(|e| e.act).eq(menu.found.iter().map(|e| e.act));
        if !same {
            (menu.index, menu.first) = (0, 0);
            menu.found = found;
        }
    }

    fn menu_rows(&self) -> (f32, usize) {
        match &self.menu {
            Some(Menu { kind: MenuKind::Slash { .. }, .. }) => (TALL_ROW, MOST_TALL),
            _ => (LOW_ROW, MOST_LOW),
        }
    }

    fn menu_key(&mut self, key: char) -> bool {
        let most = self.menu_rows().1;
        let Some(menu) = &mut self.menu else { return false };
        let is = |k: Key| key == char::from(k);
        let count = menu.found.len();
        let slash = menu.follows_text();
        // Enter ends the line, unless a word was chosen with the arrows. Tab always takes it.
        if is(Key::Return) && menu.index == 0 && matches!(menu.kind, MenuKind::Word { .. }) {
            self.menu = None;
            return false;
        }
        if (is(Key::DownArrow) || is(Key::UpArrow)) && count > 0 {
            let step = if is(Key::DownArrow) { 1 } else { count - 1 };
            menu.index = (menu.index + step) % count;
            menu.first = menu.first.clamp((menu.index + 1).saturating_sub(most), menu.index);
        } else if is(Key::Escape) {
            self.close_all();
        } else if is(Key::Return) || is(Key::Tab) {
            let index = menu.index;
            self.pick_entry(index);
            return true;
        } else if is(Key::Backspace) && !slash {
            if menu.filter.pop().is_none() {
                self.close_all();
            }
            self.refilter();
        } else {
            return false;
        }
        self.refresh();
        true
    }

    /// `row` counts from the first row on the screen.
    pub fn menu_hover(&mut self, row: usize) {
        if let Some(menu) = &mut self.menu
            && menu.first + row < menu.found.len()
            && menu.first + row != menu.index
        {
            menu.index = menu.first + row;
            self.refresh();
        }
    }

    pub fn menu_wheel(&mut self, delta: f32) {
        let most = self.menu_rows().1;
        if let Some(menu) = &mut self.menu {
            let last = menu.found.len().saturating_sub(most);
            menu.first =
                if delta < 0.0 { (menu.first + 1).min(last) } else { menu.first.saturating_sub(1) };
            menu.index = menu.index.clamp(menu.first, menu.first + most - 1);
            self.refresh();
        }
    }

    pub fn menu_pick(&mut self, row: usize) {
        if let Some(menu) = &self.menu {
            self.pick_entry(menu.first + row);
        }
    }

    fn pick_entry(&mut self, index: usize) {
        let Some(menu) = self.menu.take() else { return };
        self.picked = None;
        let Some(entry) = menu.found.get(index) else { return self.refresh() };
        match (menu.kind, entry.act) {
            (MenuKind::Slash { start, .. }, Act::Mention(id)) => {
                self.mention(start..self.doc().sel().focus.off, id);
            }
            (MenuKind::Spelling { block, range }, Act::Word) => {
                self.page().doc.set_sel(Sel::caret(Pos { block, off: range.end }));
                let style = self.doc().blocks()[block].text.style_at(range.end);
                let change = self.page().doc.replace_text(range, &entry.title, style);
                self.changed(change);
            }
            (MenuKind::Spelling { block, range }, Act::Learn) => {
                if let Some(word) = self.doc().blocks()[block].text.as_str().get(range) {
                    crate::spelling::learn(word);
                }
                self.extras.redraw = true;
                self.refresh();
            }
            (MenuKind::Word { start, .. }, Act::Word) => {
                let typed = start..self.doc().sel().focus.off;
                let change = self.page().doc.replace_text(typed, &entry.title, 0);
                self.changed(change);
            }
            (MenuKind::Slash { start, .. }, Act::Emoji(emoji)) => {
                let typed = start..self.doc().sel().focus.off;
                let change = self.page().doc.replace_text(typed, emoji, 0);
                self.changed(change);
            }
            (MenuKind::Slash { start, .. }, Act::Date(days)) => {
                let date = menu::date_text(add_days(database::today(), days));
                let typed = start..self.doc().sel().focus.off;
                let change = self.page().doc.replace_text(typed, &date, 0);
                self.changed(change);
            }
            (MenuKind::Slash { start, .. }, Act::NewPage) => {
                let typed = start..self.doc().sel().focus.off;
                let title = menu.filter.trim().to_string();
                self.requests.push(Request::MentionNew { title, typed });
                self.refresh();
            }
            (MenuKind::Slash { start, block, .. }, Act::Columns(count)) => {
                let typed = start..self.doc().sel().focus.off;
                let change = self.page().doc.delete_in_block(block, typed);
                self.changed(change);
                if let Some(change) = self.page().doc.make_columns(count) {
                    self.changed(change);
                }
            }
            (MenuKind::Slash { start, .. }, Act::View(kind)) => {
                let typed = start..self.doc().sel().focus.off;
                let data = notes_model::database::new_view(kind);
                self.insert_cells(typed, Block::with_data(Kind::Database, data));
            }
            (MenuKind::Slash { start, .. }, Act::Tasks) => {
                let typed = start..self.doc().sel().focus.off;
                let data = notes_model::database::stages::new_tasks();
                self.insert_cells(typed, Block::with_data(Kind::Database, data));
            }
            (MenuKind::Slash { start, .. }, Act::Kind(kind)) => {
                let end = self.doc().sel().focus.off;
                self.slash_to(start..end, kind);
            }
            (MenuKind::Slash { start, .. }, Act::Footnote) => {
                let caret = self.doc().sel().focus;
                let change = self.page().doc.delete_in_block(caret.block, start..caret.off);
                self.changed(change);
                self.requests.push(Request::PageTool("note-add", String::new()));
            }
            (MenuKind::Slash { start, .. }, Act::Rich(name)) => {
                let end = self.doc().sel().focus.off;
                self.rich_slash(start..end, name);
            }
            (MenuKind::Block(range), Act::Rich("sync")) => {
                match self.page().doc.make_synced(range) {
                    Some(change) => {
                        self.changed_in_place(change);
                        self.requests.push(Request::Say("Copy this block and paste it into any page. They stay the same."));
                    }
                    None => self.refresh(),
                }
            }
            (MenuKind::Block(range), Act::Rich(name)) => self.rich_act(range.start, name),
            (MenuKind::Block(range), Act::Kind(kind)) => {
                let end = self.doc().blocks()[range.start].text.len();
                self.page().doc.set_sel(Sel::caret(Pos::new(range.start, end)));
                let change = self.page().doc.set_kind(kind);
                self.finish_block(change);
            }
            (MenuKind::Block(range), Act::Duplicate) => {
                let change = self.page().doc.duplicate_blocks(range);
                self.finish_block(change);
            }
            (MenuKind::Block(range), Act::Delete) => self.delete_picked(range),
            (MenuKind::Block(range), Act::Copy) => {
                self.copy(&self.picked_text(range.clone()), &self.doc().copy_blocks(range));
                self.refresh();
            }
            (MenuKind::Language(block), Act::Language(language)) => {
                let name = json!(language.name());
                let change = self.page().doc.set_data_key(block, "lang", name);
                self.changed_in_place(change);
            }
            (MenuKind::Page, Act::Page(id)) => {
                let uid = self.names.iter().find(|page| page.id == id).map(|page| &page.uid);
                if let Some(uid) = uid {
                    self.insert_block(Block::with_data(Kind::Page, json!({ "page": uid })));
                }
            }
            _ => self.refresh(),
        }
    }

    /// Puts a link to a page in place of what was typed.
    pub fn mention(&mut self, typed: Range<usize>, id: u32) {
        let Some(page) = self.names.iter().find(|page| page.id == id) else { return };
        let (title, to) = (page.title.clone(), link(&format!("page:{}", page.uid)));
        let block = &self.doc().blocks()[self.doc().sel().focus.block];
        let there = block.text.as_str().get(typed.clone()).is_some();
        if self.page().held() || !there {
            return;
        }
        let change = self.page().doc.replace_text(typed, &title, to);
        self.changed(change);
    }

    /// Puts a table or database in place of what was typed, and the keyboard into it.
    fn insert_cells(&mut self, typed: Range<usize>, block: Block) {
        let change = self.page().doc.apply_slash_block(typed, block);
        self.changed(change);
        // The caret is in the paragraph below the new block.
        if let Some(i) = self.doc().sel().focus.block.checked_sub(1) {
            self.enter_block(i, 1);
        }
    }

    /// Picks a kind in the "/" menu. Some need an answer first.
    fn slash_to(&mut self, typed: Range<usize>, kind: Kind) {
        if kind.has_cells() {
            let data = if kind == Kind::Table { new_table() } else { new_database() };
            return self.insert_cells(typed, Block::with_data(kind, data));
        }
        let asks =
            matches!(kind, Kind::Image | Kind::File | Kind::Bookmark | Kind::Page);
        if !asks {
            let change = self.page().doc.apply_slash(typed, kind);
            return self.changed(change);
        }
        let block = self.doc().sel().focus.block;
        let change = self.page().doc.delete_in_block(block, typed);
        self.changed(change);
        match kind {
            Kind::Image => self.requests.push(Request::ChooseFile { image: true }),
            Kind::File => self.requests.push(Request::ChooseFile { image: false }),
            Kind::Bookmark => self.open_ask(AskFor::Bookmark),
            _ => {
                let pages = menu::pages(&self.names);
                let caret = self.doc().sel().focus;
                let at = self.laid(caret.block).caret_box(caret.off, Affinity::Downstream);
                let top = self.tops[caret.block] + at.y - self.pages[&self.current].scroll;
                let left = self.column_x() + self.left(caret.block) + at.x;
                self.open_menu(MenuKind::Page, pages, (left, top, top + at.h));
            }
        }
    }

    fn show_menu(&mut self, ui: &App, scroll: f32) {
        ui.set_menu_open(self.menu.is_some());
        // The list keeps its last content while it fades out.
        let (row_h, most) = self.menu_rows();
        if let Some(Menu {
            kind: MenuKind::Slash { block, start, .. } | MenuKind::Word { block, start },
            ..
        }) = &self.menu
        {
            let (block, start) = (*block, *start);
            let caret = self.laid(block).caret_box(start, Affinity::Downstream);
            let top = self.tops[block] + caret.y - scroll;
            let left = self.column_x() + self.left(block) + caret.x;
            if let Some(menu) = &mut self.menu {
                menu.place = (left, top, top + caret.h);
            }
        }
        let Some(menu) = &self.menu else { return };
        let slash = menu.follows_text();
        let shown = menu.first..(menu.first + most).min(menu.found.len());
        let items: Vec<ListItem> = menu.found[shown]
            .iter()
            .map(|entry| ListItem {
                title: SharedString::from(entry.title.as_str()),
                hint: entry.hint.into(),
                icon: entry.icon,
                page: matches!(entry.act, Act::Page(_) | Act::Mention(_)),
                danger: entry.act == Act::Delete,
            })
            .collect();
        let height = items.len().max(1) as f32 * row_h + if slash { 8.0 } else { 40.0 };
        let old = ui.get_menu_items();
        if !slint::Model::iter(&old).eq(items.iter().cloned()) {
            ui.set_menu_items(items.as_slice().into());
        }
        ui.set_menu_index(menu.index as i32 - menu.first as i32);
        ui.set_menu_first(menu.first as i32);
        ui.set_menu_total(menu.found.len() as i32);
        ui.set_menu_item_h(row_h);
        ui.set_menu_shows_filter(!slash);
        ui.set_menu_filter(menu.filter.as_str().into());
        let (left, top, bottom) = menu.place;
        let above = bottom + 6.0 + height > self.view_h && top - 6.0 - height >= 0.0;
        let y = if above { top - 6.0 - height } else { bottom + 6.0 };
        let y = y.min(self.view_h - height - 4.0).max(4.0);
        let width = if slash { 300.0 } else { 220.0 };
        ui.set_menu_x(self.snap(left.min(self.view_w - width - 8.0).max(4.0)));
        ui.set_menu_y(self.snap(y));
        ui.set_menu_from_y(if above { height } else { 0.0 });
    }
}

fn has_cells(extra: Extra) -> bool {
    matches!(extra, Extra::Table | Extra::Database)
}

fn callout_icon(block: &Block) -> usize {
    CALLOUTS.iter().position(|name| *name == block.data_str("icon")).unwrap_or(0)
}

fn file_size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{} KB", bytes / 1_000),
        _ => format!("{:.1} MB", bytes as f64 / 1_000_000.0),
    }
}
