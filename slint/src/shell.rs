//! Everything around the open page: the list of pages, the Trash, search and saving.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use notes_model::boardpage::board_uid;
use notes_model::library::{Library, NewPage, new_uid, PageText, Place, files_to_delete, search};
use notes_model::database::{Database, compute};
use notes_model::table::Step;
use notes_model::{Block, Doc, Kind, Text};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::editor::{Editor, PageName};
use crate::store::{Changes as Files, Done, Found, OpenPages, Store};
use crate::extend;
use crate::workspace::settings;
use crate::page_icon;
use crate::pagetools;
use crate::ui::{App, Crumb, Host, Motion, RowKind, SearchHit, SideRow, Whiteboard};

/// As high as the rows in ui/sidebar.slint, gap included.
const PAGE_ROW: f32 = 38.0;
const OTHER_ROW: f32 = 32.0;
const PAGE_HIGH: f32 = 36.0;
/// Where the first level of pages starts, and how far each further one moves in.
const ROW_LEFT: f32 = 16.0;
const ROW_NEST: f32 = 16.0;
const MOST_HITS: usize = 9;
/// Of a new whiteboard, by its name in assets/page-icons.txt.
const BOARD_ICON: &str = "shapes";

/// What `Shell::take_changes` found.
pub struct Changes {
    pub edited: bool,
    pub save: bool,
}

/// A line of the switcher.
enum Hit {
    Page(u32),
    Command(&'static str),
}

pub struct Shell {
    ui: slint::Weak<App>,
    pub editor: Editor,
    library: Library,
    /// `None` in the bench, and when the files could not be opened.
    store: Option<Store>,
    rows: Rc<VecModel<SideRow>>,
    renaming: Option<u32>,
    library_dirty: bool,
    /// Something was changed that has no save planned yet.
    plan: bool,
    /// Text of the pages, read once per search.
    texts: HashMap<u32, PageText>,
    hits: Vec<Hit>,
    hit: usize,
    /// The page that the last message offers to bring back.
    trashed: Option<u32>,
    /// The pages that the open question is about.
    asked: Vec<u32>,
    /// Goes to the disk with the next save.
    deleting: Files,
    /// Where the page in hand would go.
    place: Option<Place>,
}

impl Shell {
    /// `embedded` is the test page. It is shown on the first run and in the bench.
    pub fn new(ui: &App, found: Found, embedded: Doc, still: bool) -> Self {
        let rows: Rc<VecModel<SideRow>> = Rc::new(VecModel::default());
        ui.set_side_rows(ModelRc::from(rows.clone()));
        ui.global::<Motion>().set_still(still);
        let mut shell = Shell {
            ui: ui.as_weak(),
            editor: Editor::new(ui, still),
            library: found.library,
            store: found.store,
            rows,
            renaming: None,
            library_dirty: false,
            plan: false,
            texts: HashMap::new(),
            hits: Vec::new(),
            hit: 0,
            trashed: None,
            asked: Vec::new(),
            deleting: Files::default(),
            place: None,
        };
        // Another workspace starts with one empty page: see the end of this.
        // Nor are they for somebody whose server is empty.
        let joined = shell.folder().is_some_and(|folder| crate::sync::is_joined(&folder));
        if shell.library.pages().is_empty() && !joined && crate::spaces::here() == notes_model::spaces::HOME {
            shell.first_pages(found.old_page.unwrap_or(embedded));
        }
        let last = shell.library.current;
        if shell.library.get(last).is_some() && !shell.library.in_trash(last) {
            shell.show(last);
        } else if let Some(row) = shell.library.rows().first() {
            shell.show(row.id);
        } else {
            shell.new_page(-1);
        }
        shell
    }

    fn first_pages(&mut self, first: Doc) {
        let id = self.library.add(&first.title, None);
        self.library.current = id;
        self.add_open(id, first);
        self.editor.mark_edited(id);
        let inbox = self.dummy("Inbox", None, "inbox");
        self.dummy("Weekly plan", Some(inbox), "calendar");
        self.dummy("Reading list", Some(inbox), "book-open");
        self.dummy("Ideas", None, "lightbulb");
        self.dummy("Archive", None, "archive");
        self.changed();
    }

    fn dummy(&mut self, title: &str, parent: Option<u32>, icon: &str) -> u32 {
        let id = self.library.add(title, parent);
        if let Some(page) = self.library.get_mut(id) {
            page.icon = Some(icon.into());
        }
        let text = Text::new("A page to try things in.", 0);
        self.add_open(id, Doc::new(title.into(), vec![Block::new(Kind::P, text)]));
        self.editor.mark_edited(id);
        id
    }

    /// Hands a new page to the editor.
    fn add_open(&mut self, id: u32, mut doc: Doc) {
        doc.set_time("created", pagetools::now());
        if let (Some(store), Some(page)) = (&self.store, self.library.get(id)) {
            store.set_open(&page.uid, true);
        }
        self.editor.add_page(id, doc, false);
    }

    // ---- for syncing and importing ----

    /// After a change to it: `refresh`.
    #[allow(dead_code)] // For the branches of version 0.5.
    pub fn library(&mut self) -> &mut Library {
        &mut self.library
    }

    /// Shows what changed in the list and plans to save it.
    #[allow(dead_code)]
    pub fn refresh(&mut self) {
        self.changed();
        self.sync();
    }

    /// A page as the editor has it. `None` if it is not loaded: then its file is up to date.
    #[allow(dead_code)]
    pub fn page_json(&self, uid: &str) -> Option<String> {
        let id = self.library.by_uid(uid).filter(|id| self.editor.has_page(*id))?;
        Some(notes_model::to_json(self.editor.page_doc(id)))
    }

    /// Saves a page that is open as it is now, also if nobody changed it.
    pub fn write_again(&mut self, uid: &str, done: Done) {
        if let Some(id) = self.library.by_uid(uid) {
            self.editor.write_again(id);
            self.save(done);
        }
    }

    /// Takes over a version of a page that the editor has loaded. The caret stays where it is.
    /// Returns false if the page is not loaded; then its file has to be written instead.
    #[allow(dead_code)]
    pub fn put_page(&mut self, uid: &str, doc: Doc) -> bool {
        let Some(id) = self.library.by_uid(uid).filter(|id| self.editor.has_page(*id)) else { return false };
        // An earlier version can still have its whiteboard behind it.
        let mut doc = doc;
        let moved = self.move_board(id, &mut doc);
        let put = self.editor.put_page(id, doc);
        if let Some(board) = moved {
            self.editor.mark_edited(id);
            self.editor.mark_edited(board);
            self.changed();
        }
        self.plan |= put;
        put
    }

    /// The uids of the pages that the editor has loaded: see `Store::set_open`.
    #[allow(dead_code)]
    pub fn open_pages(&self) -> Option<OpenPages> {
        self.store.as_ref().map(Store::open_pages)
    }

    /// Adds pages whose files were already written: see `store::write_page`.
    #[allow(dead_code)]
    pub fn add_pages(&mut self, pages: Vec<NewPage>) {
        self.library.add_all(pages);
        self.refresh();
    }

    // ---- saving ----

    /// The page list has to be saved.
    fn changed(&mut self) {
        self.library_dirty = true;
        self.plan = true;
    }

    pub fn folder(&self) -> Option<PathBuf> {
        self.store.as_ref().map(|store| store.dir().to_path_buf())
    }

    /// Where pictures and files are kept. `None` if this session saves nothing.
    pub fn files(&self) -> Option<PathBuf> {
        self.store.as_ref().map(Store::files)
    }

    pub fn saves(&self) -> bool {
        self.store.is_some()
    }

    pub fn take_changes(&mut self) -> Changes {
        let edited = self.editor.take_edited();
        Changes { edited, save: std::mem::take(&mut self.plan) || edited }
    }

    /// Hands whatever changed to the saving thread, which calls `done`. Returns false if there
    /// is nowhere to save to.
    pub fn save(&mut self, done: Done) -> bool {
        if self.store.is_none() {
            return false;
        }
        self.share_synced();
        let Some(store) = &self.store else { return false };
        let mut changes = std::mem::take(&mut self.deleting);
        self.editor.stamp_times(pagetools::now());
        for id in self.editor.dirty_pages() {
            if let Some(page) = self.library.get(id) {
                let json = notes_model::to_json(self.editor.page_doc(id));
                changes.pages.push((page.uid.clone(), json));
            }
            self.editor.mark_saved(id);
        }
        if std::mem::take(&mut self.library_dirty) {
            self.library.settle();
            changes.list = Some(self.library.to_json());
        }
        pagetools::saving(&changes);
        store.save(changes, done);
        true
    }

    /// Brings synced blocks on other pages up to date with the ones that were just edited.
    fn share_synced(&mut self) {
        // More than one round, as a synced block may hold another one.
        for _ in 0..4 {
            let mut done = true;
            for id in self.editor.dirty_pages() {
                for (key, shared) in self.editor.changed_synced(id) {
                    done = false;
                    for uid in pagetools::with_index(|index| index.with_synced(&key)) {
                        if let Some(page) = self.library.by_uid(&uid) {
                            self.load(page);
                        }
                    }
                    self.editor.spread_synced(id, &key, &shared);
                }
            }
            if done {
                break;
            }
        }
    }

    pub fn has_unsaved(&self) -> bool {
        self.library_dirty || !self.editor.dirty_pages().is_empty()
    }

    // ---- pages ----

    /// The interface says -1 for the open page.
    pub fn real(&self, id: i32) -> u32 {
        u32::try_from(id).unwrap_or(self.library.current)
    }

    pub fn title(&self, id: u32) -> &str {
        self.library.get(id).map_or("", |page| page.title.as_str())
    }

    /// The page as it is on disk.
    pub fn read(&self, id: u32) -> Result<Option<Doc>, String> {
        match (&self.store, self.library.get(id)) {
            (Some(store), Some(page)) => store.page(&page.uid),
            _ => Ok(None),
        }
    }

    pub fn load(&mut self, id: u32) {
        if self.editor.has_page(id) {
            return;
        }
        let title = self.title(id).to_string();
        // From here on only the editor may change this page.
        if let (Some(store), Some(page)) = (&self.store, self.library.get(id)) {
            store.set_open(&page.uid, true);
        }
        let mut moved = None;
        let (doc, locked) = match self.read(id) {
            Ok(Some(mut doc)) => {
                doc.title = title;
                moved = self.move_board(id, &mut doc);
                (doc, false)
            }
            Ok(None) => (Doc::new(title, Vec::new()), false),
            Err(error) => {
                let uid = self.library.get(id).map_or("", |page| page.uid.as_str());
                let why = format!(
                    "This page's file, pages\\{uid}.json, could not be read, so it was left as it \
                     is and the page cannot be edited. {error}"
                );
                (Doc::new(title, vec![Block::new(Kind::P, Text::new(&why, 0))]), true)
            }
        };
        self.editor.add_page(id, doc, locked);
        if let Some(board) = moved {
            self.editor.mark_edited(id);
            self.editor.mark_edited(board);
            self.changed();
            self.say("The whiteboard behind this page has a page of its own now, linked at the end", "");
        }
    }

    /// Up to version 0.9 every page had a whiteboard behind it. If there is something on this one,
    /// it goes to a page inside this one. Returns that page.
    fn move_board(&mut self, id: u32, doc: &mut Doc) -> Option<u32> {
        let from = self.library.get(id)?.uid.clone();
        let mut to = board_uid(&from);
        if self.library.by_uid(&to).is_some() || self.library.was_deleted(&to) {
            to = new_uid();
        }
        let board = doc.split_board(&to)?;
        if let Some(store) = &self.store {
            store.keep_before(&from, "before-1.0");
        }
        let (title, icon) = (board.title.clone(), Some(BOARD_ICON.to_string()));
        self.library.add_all(vec![NewPage { uid: to.clone(), parent: Some(from), title, icon }]);
        let id = self.library.by_uid(&to)?;
        self.add_open(id, board);
        Some(id)
    }

    /// Whether a page is a whiteboard.
    pub fn is_board(&self, id: u32) -> bool {
        if self.editor.has_page(id) {
            return self.editor.page_doc(id).is_board_page();
        }
        let uid = self.library.get(id).map_or("", |page| &page.uid);
        pagetools::with_index(|index| index.get(uid).is_some_and(|entry| entry.board))
    }

    /// Makes a page that is a whiteboard, without opening it.
    pub fn add_board(&mut self, parent: Option<u32>) -> u32 {
        let known = |title: &str| self.library.pages().iter().any(|page| page.title == title);
        let mut titles = std::iter::once("Whiteboard".to_string()).chain((2..).map(|n| format!("Whiteboard {n}")));
        let title = titles.find(|title| !known(title)).unwrap_or_default();
        self.add_page(parent, Some(BOARD_ICON), Doc::new_board(title))
    }

    /// Makes a whiteboard and opens it: at the top level, or inside a page, which shows it at its
    /// end. A whiteboard has no pages inside, so then it goes beside it.
    pub fn new_board(&mut self, page: Option<u32>) {
        let inside = page.filter(|id| !self.library.in_trash(*id));
        let inside = if inside.is_some_and(|id| self.is_board(id)) {
            inside.and_then(|id| self.library.parent(id))
        } else {
            inside
        };
        if let Some(page) = inside {
            self.show(page);
            if self.editor.is_locked() {
                return self.say("This page is locked, so it cannot get a whiteboard", "");
            }
        }
        let id = self.add_board(inside);
        if inside.is_some() {
            let uid = self.library.get(id).map_or("", |page| &page.uid).to_string();
            self.editor.add_board_card(&uid);
        }
        self.library.reveal(id);
        self.library.pages_open = true;
        self.show(id);
    }

    /// Where the button on the open whiteboard goes: to the page it is in, or else to the one that
    /// was open before.
    fn behind_board(&self) -> Option<u32> {
        let current = self.library.current;
        let above = self.library.parent(current).filter(|id| !self.library.in_trash(*id));
        let before = || self.library.recents(2).into_iter().map(|page| page.id).find(|id| *id != current);
        above.or_else(before)
    }

    /// False: there is no page to go to.
    pub fn leave_board(&mut self) -> bool {
        let Some(id) = self.behind_board() else { return false };
        self.open_page(id as i32);
        true
    }

    /// A whiteboard inside the open page, and a card for it in place of what was typed.
    pub fn board_here(&mut self, typed: Range<usize>) {
        let id = self.add_board(Some(self.library.current));
        self.refresh();
        let uid = self.library.get(id).map_or("", |page| &page.uid).to_string();
        self.editor.put_board_card(typed, &uid);
    }

    pub fn show(&mut self, id: u32) {
        self.load(id);
        if self.library.current != id {
            self.library.current = id;
            self.library.opened(id);
            self.changed();
        }
        self.editor.show_page(id);
        self.editor.set_entry_h(crate::entry::height(self.library.get(id).map_or("", |page| &page.uid)));
        self.sync();
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<Host>().set_view("".into());
            extend::page_shown(&ui, self, id);
        }
    }

    pub fn open_page(&mut self, id: i32) {
        let id = self.real(id);
        let view = self.ui.upgrade().is_some_and(|ui| !["", "whiteboard"].contains(&ui.global::<Host>().get_view().as_str()));
        if (id != self.library.current || view) && self.library.get(id).is_some() {
            self.library.reveal(id);
            self.show(id);
        }
    }

    /// -1: at the top level. -2: inside the open page.
    pub fn new_page(&mut self, parent: i32) {
        let parent = match parent {
            -1 => None,
            -2 => Some(self.library.current),
            id => u32::try_from(id).ok(),
        };
        let parent = parent.filter(|id| !self.library.in_trash(*id));
        let id = self.library.add("", parent);
        self.library.reveal(id);
        self.library.pages_open = true;
        self.changed();
        self.add_open(id, Doc::new(String::new(), Vec::new()));
        self.editor.mark_edited(id);
        self.show(id);
    }

    /// Adds a page without opening it. See also `new_page`.
    pub fn add_page(&mut self, parent: Option<u32>, icon: Option<&str>, doc: Doc) -> u32 {
        let id = self.library.add(&doc.title, parent);
        if let Some(page) = self.library.get_mut(id) {
            page.icon = icon.map(str::to_string);
        }
        self.changed();
        self.add_open(id, doc);
        self.editor.mark_edited(id);
        id
    }

    /// A new page at the top level with the content of another one.
    pub fn new_from(&mut self, template: u32) {
        self.load(template);
        let doc = self.editor.page_doc(template).from_template();
        let icon = self.library.get(template).and_then(|page| page.icon.clone());
        let id = self.library.add(&doc.title, None);
        if let Some(page) = self.library.get_mut(id) {
            page.icon = icon;
        }
        self.library.pages_open = true;
        self.changed();
        self.add_open(id, doc);
        self.editor.mark_edited(id);
        self.show(id);
    }

    /// A copy of a page beside it, without its comments and the pages inside it.
    pub fn duplicate_page(&mut self, page: u32) {
        self.load(page);
        let mut doc = self.editor.page_doc(page).from_template();
        doc.title = format!("{} (copy)", name(&doc.title));
        let icon = self.library.get(page).and_then(|page| page.icon.clone());
        let id = self.library.add(&doc.title, self.library.parent(page));
        if let Some(copy) = self.library.get_mut(id) {
            copy.icon = icon;
        }
        self.library.reveal(id);
        self.changed();
        self.add_open(id, doc);
        self.editor.mark_edited(id);
        self.show(id);
    }

    /// Changes a database on whichever page it is, for a linked view of it.
    pub fn write_database(&mut self, uid: &str, new: &Database, before: &Database, step: Step) -> bool {
        if let Some(done) = self.editor.write_database(uid, new, before, step) {
            return done;
        }
        let page = compute::page_of(uid).and_then(|page| self.library.by_uid(&page));
        let Some(page) = page else { return false };
        self.load(page);
        self.editor.write_database(uid, new, before, step).unwrap_or(false)
    }

    /// The same for any change to a database, wherever it is.
    pub fn act_on_database(&mut self, uid: &str, name: &str, a: i32, b: i32, text: &str) -> bool {
        if let Some(done) = self.editor.act_on_database(uid, name, a, b, text) {
            return done;
        }
        let page = compute::page_of(uid).and_then(|page| self.library.by_uid(&page));
        let Some(page) = page else { return false };
        self.load(page);
        self.editor.act_on_database(uid, name, a, b, text).unwrap_or(false)
    }

    /// Puts the open page into another one, or at the top.
    pub fn move_current(&mut self, parent: Option<u32>) {
        let page = self.library.current;
        if self.library.move_page(page, parent, None) {
            self.library.reveal(page);
            self.changed();
            let place = parent.and_then(|id| self.library.get(id)).map(|page| name(&page.title).to_string());
            self.say(&format!("Moved to {}", place.as_deref().unwrap_or("the top of the sidebar")), "");
        }
    }

    /// Makes the page of a database row, inside the open page, and opens it.
    pub fn page_for_row(&mut self, block: i32, row: i32, title: &str) {
        if self.editor.is_locked() {
            return self.say("This page is locked, so its entries cannot get pages", "");
        }
        let id = self.library.add(title, Some(self.library.current));
        if let Some(page) = self.library.get_mut(id) {
            page.entry = true;
        }
        let uid = self.library.get(id).map(|page| page.uid.clone());
        self.editor.block_action(block, "row-page", row, 0, &serde_json::json!(uid).to_string());
        self.library.reveal(id);
        self.changed();
        self.add_open(id, Doc::new(title.to_string(), Vec::new()));
        self.editor.mark_edited(id);
        self.show(id);
    }

    /// A page inside the open one, and a link to it in place of what was typed.
    pub fn mention_new(&mut self, title: &str, typed: Range<usize>) {
        let id = self.library.add(title, Some(self.library.current));
        self.add_open(id, Doc::new(title.into(), Vec::new()));
        self.editor.mark_edited(id);
        self.refresh();
        self.editor.mention(typed, id);
    }

    pub fn trash_page(&mut self, id: i32) {
        let id = self.real(id);
        if self.library.in_trash(id) {
            return;
        }
        let title = name(self.title(id)).to_string();
        let next = self.library.trash_page(id);
        self.trashed = Some(id);
        self.say(&format!("Moved \"{}\" to the Trash", short(&title)), "Undo");
        self.changed();
        match next {
            Some(next) if next == self.library.current => self.sync(),
            Some(next) => self.show(next),
            None => self.new_page(-1),
        }
    }

    /// "Undo" in the message about a page that went to the Trash.
    pub fn untrash(&mut self) {
        if let Some(id) = self.trashed.take() {
            self.restore_page(id as i32);
            self.open_page(id as i32);
        }
    }

    /// A short message at the bottom of the window.
    pub fn say(&self, text: &str, button: &str) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_toast_text(text.into());
            ui.set_toast_button(button.into());
            ui.invoke_show_toast();
        }
    }

    pub fn restore_page(&mut self, id: i32) {
        let id = self.real(id);
        self.library.restore(id);
        self.library.pages_open = true;
        self.changed();
        self.sync();
    }

    pub fn toggle_page(&mut self, id: i32) {
        let id = self.real(id);
        self.library.toggle(id);
        self.changed();
        self.sync();
    }

    /// Closes every branch of the page tree.
    pub fn close_tree(&mut self) {
        self.library.close_all();
        self.changed();
        self.sync();
    }

    pub fn toggle_section(&mut self, kind: RowKind) {
        let open = match kind {
            RowKind::TrashTitle => &mut self.library.trash_open,
            RowKind::FavouritesTitle => &mut self.library.favourites_open,
            RowKind::RecentsTitle => &mut self.library.recents_open,
            _ => &mut self.library.pages_open,
        };
        *open = !*open;
        self.changed();
        self.sync();
    }

    pub fn toggle_sidebar(&mut self) {
        self.library.sidebar = !self.library.sidebar;
        self.changed();
        self.sync();
    }

    /// For the picker: -1 is the open page.
    pub fn icon_of(&self, id: i32) -> i32 {
        self.icon(self.real(id))
    }

    pub fn real_id(&self, id: i32) -> u32 {
        self.real(id)
    }

    pub fn pick_icon(&mut self, id: i32, icon: i32) {
        let id = self.real(id);
        if let Some(page) = self.library.get_mut(id) {
            page.icon = page_icon::text(icon);
        }
        self.changed();
        self.sync();
    }

    pub fn set_title(&mut self, id: i32, title: &str) {
        let id = self.real(id);
        if self.title(id) == title {
            return;
        }
        if let Some(page) = self.library.get_mut(id) {
            page.title = title.into();
        }
        // The page file carries the title too, so that it makes sense on its own.
        self.load(id);
        self.editor.set_title(id, title);
        // The page of a database entry has the name of the entry.
        if let Some((db, row)) = self.library.get(id).and_then(|page| compute::entry_of(&page.uid)) {
            self.act_on_database(db.identity(), "text", row, db.properties[0].id, title);
        }
        self.changed();
        self.sync();
    }

    pub fn start_rename(&mut self, id: i32) {
        let id = self.real(id);
        self.renaming = Some(id);
        // The field is in the page tree, also when the menu was opened from a favourite.
        self.library.reveal(id);
        self.library.pages_open = true;
        self.sync();
    }

    pub fn renamed(&mut self, id: i32, title: &str) {
        // Another page's field may have opened in the meantime.
        if self.renaming == Some(self.real(id)) {
            self.renaming = None;
        }
        let title = title.trim();
        // A page without a title offers its stand-in name in the field.
        if title != name(self.title(self.real(id))) {
            self.set_title(id, title);
        }
        self.sync();
    }

    /// Enter and Escape in the name field end up here, after `renamed` if it was Enter.
    pub fn end_rename(&mut self) {
        self.renaming = None;
        self.sync();
    }

    // ---- favourites, order and deleting for good ----

    pub fn is_favourite(&self, id: i32) -> bool {
        self.library.is_favourite(self.real(id))
    }

    pub fn toggle_favourite(&mut self, id: i32) {
        self.library.toggle_favourite(self.real(id));
        self.changed();
        self.sync();
    }

    /// The pointer is at `x`, `y` in the sidebar's list with a page in hand.
    pub fn row_drag(&mut self, id: i32, x: f32, y: f32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let tops: Vec<f32> =
            self.rows.iter().filter(|row| row.kind == RowKind::Page).map(|row| row.y).collect();
        let row = tops.iter().rposition(|top| *top <= y).unwrap_or(0);
        let Some(top) = tops.get(row).copied() else { return };
        let below = row + 1 == tops.len() && y > top + PAGE_HIGH;
        let depth = if below { 0.0 } else { ((x - ROW_LEFT) / ROW_NEST).max(0.0) };
        let part = ((y - top) / PAGE_HIGH).clamp(0.0, 1.0);
        let place = self.library.place_at(self.real(id), row, part, depth as usize);
        self.place = place;
        ui.set_side_drop_shown(place.is_some());
        if let Some(place) = place {
            ui.set_side_drop_inside(place.inside);
            // The line lies in the gap above or below the row.
            let line = if part < 0.25 { top - 2.0 } else { top + PAGE_HIGH };
            ui.set_side_drop_y(if place.inside { top } else { line });
            ui.set_side_drop_x(ROW_LEFT + place.depth as f32 * ROW_NEST);
        }
    }

    pub fn row_drop(&mut self, id: i32) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_side_drop_shown(false);
        }
        if let Some(place) = self.place.take()
            && self.library.move_page(self.real(id), place.parent, place.before)
        {
            self.changed();
        }
        self.sync();
    }

    /// Asks before a page in the Trash is deleted for good. -1: the whole Trash.
    pub fn ask_delete(&mut self, id: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (ids, title) = match u32::try_from(id) {
            Ok(id) => {
                let title = format!("Delete \"{}\" for good?", short(name(self.title(id))));
                (self.library.with_nested(id), title)
            }
            Err(_) => (self.library.all_trashed(), "Empty the Trash?".to_string()),
        };
        let count = match ids.len() {
            0 => return,
            1 => "This page".to_string(),
            count => format!("{count} pages, nested ones included,"),
        };
        self.asked = ids;
        ui.set_confirm_title(title.into());
        ui.set_confirm_text(
            format!("{count} and the files only used there will be deleted. This cannot be undone.")
                .into(),
        );
        ui.invoke_ask_confirm();
    }

    /// The answer to `ask_delete` was yes.
    pub fn delete_asked(&mut self) {
        let ids = std::mem::take(&mut self.asked);
        // What could have been brought back a moment ago is about to be gone.
        self.trashed = None;
        let gone: Vec<_> = ids.iter().map(|id| self.files_of(*id)).collect();
        let any = gone.iter().flatten().any(|files| !files.is_empty());
        let mut kept = Vec::new();
        // Reads every page, so only if there is a file that may have to go.
        if any && gone.iter().all(Option::is_some) {
            for page in self.library.pages().iter().filter(|page| !ids.contains(&page.id)) {
                kept.push(self.files_of(page.id));
            }
        }
        let files = files_to_delete(&gone, &kept);
        let pages = self.library.forget(&ids);
        if self.store.is_some() {
            self.deleting.files.extend(files);
            self.deleting.gone.extend(pages);
        }
        self.changed();
        if ids.contains(&self.library.current) {
            match self.library.by_recent().first().copied() {
                Some(next) => self.show(next),
                None => self.new_page(-1),
            }
        }
        for page in &self.deleting.gone {
            if let Some(store) = &self.store {
                store.set_open(&page.uid, false);
            }
        }
        for id in ids {
            self.editor.forget_page(id);
            self.texts.remove(&id);
        }
        self.sync();
    }

    /// Pages that another device deleted for good, in the Trash here or not.
    pub fn remove_gone(&mut self, uids: &[String]) {
        let ids: Vec<u32> = uids.iter().filter_map(|uid| self.library.by_uid(uid)).collect();
        if ids.is_empty() {
            return;
        }
        for id in &ids {
            if let Some(page) = self.library.get_mut(*id) {
                page.trashed = true;
            }
        }
        // The user may be looking at the question about other pages.
        let mut asked = std::mem::replace(&mut self.asked, ids);
        self.delete_asked();
        asked.retain(|id| self.library.get(*id).is_some());
        self.asked = asked;
    }

    /// The pictures and files a page uses. `None` if the page cannot be read.
    fn files_of(&self, id: u32) -> Option<Vec<String>> {
        let files = if self.editor.has_page(id) {
            self.editor.page_files(id)
        } else {
            self.read(id).ok().flatten().map(|doc| doc.files())
        };
        let icon = self.library.get(id).and_then(|page| page_icon::file(page.icon.as_deref()?));
        files.map(|mut files| {
            files.extend(icon.map(str::to_string));
            files
        })
    }

    // ---- search ----

    /// The storage folder and the pages whose text is not known yet, to read them on another
    /// thread before the first search needs them.
    pub fn unread(&self) -> Option<(PathBuf, Vec<(u32, String)>)> {
        let dir = self.folder()?;
        let pages = self.library.pages().iter();
        let unread = pages
            .filter(|page| !self.editor.has_page(page.id) && !self.texts.contains_key(&page.id))
            .map(|page| (page.id, page.uid.clone()))
            .collect();
        Some((dir, unread))
    }

    pub fn have_read(&mut self, texts: Vec<(u32, PageText)>) {
        for (id, text) in texts {
            if self.library.get(id).is_some() && !self.editor.has_page(id) {
                self.texts.insert(id, text);
            }
        }
    }

    /// Fills the switcher. Without a query it lists the pages that were opened last.
    pub fn search(&mut self, query: &str) {
        let blank = query.trim().is_empty();
        if blank {
            // Searching starts here. Pages that are open for editing may have changed.
            self.texts.retain(|id, _| !self.editor.has_page(*id));
        }
        let pages = self.library.by_recent();
        for id in pages.iter().filter(|_| !blank) {
            if self.texts.contains_key(id) {
                continue;
            }
            let text = if self.editor.has_page(*id) {
                self.editor.page_doc(*id).plain_text()
            } else {
                let doc = self.read(*id).ok().flatten();
                doc.map(|doc| doc.plain_text()).unwrap_or_default()
            };
            self.texts.insert(*id, PageText::new(text));
        }
        let mut found = search(
            query,
            pages.iter().map(|id| (*id, self.title(*id), self.texts.get(id))),
        );
        found.truncate(MOST_HITS);
        let mut shown: Vec<SearchHit> = found
            .iter()
            .map(|hit| SearchHit {
                title: name(self.title(hit.id)).into(),
                line: hit.line.as_str().into(),
                icon: self.icon(hit.id),
                command: false,
            })
            .collect();
        self.hits = found.iter().map(|hit| Hit::Page(hit.id)).collect();
        let words = query.trim().to_lowercase();
        let commands = extend::COMMANDS.iter().filter(|c| c.label.to_lowercase().contains(&words));
        // They give way to pages, but the first one always has its place.
        for (i, command) in commands.filter(|_| !blank).enumerate() {
            if i == 0 {
                self.hits.truncate(MOST_HITS - 1);
                shown.truncate(MOST_HITS - 1);
            } else if self.hits.len() == MOST_HITS {
                break;
            }
            self.hits.push(Hit::Command(command.name));
            shown.push(SearchHit {
                title: command.label.into(),
                line: command.keys.into(),
                icon: command.icon,
                command: true,
            });
        }
        self.hit = 0;
        if let Some(ui) = self.ui.upgrade() {
            ui.set_hits(shown.as_slice().into());
            ui.set_hit_index(0);
        }
    }

    pub fn move_hit(&mut self, step: i32) {
        let count = self.hits.len() as i32;
        if count > 0 {
            self.hit = (self.hit as i32 + step).rem_euclid(count) as usize;
            if let Some(ui) = self.ui.upgrade() {
                ui.set_hit_index(self.hit as i32);
            }
        }
    }

    /// -1: the marked one. Returns the name of a command to run.
    pub fn pick_hit(&mut self, index: i32) -> Option<&'static str> {
        let index = usize::try_from(index).unwrap_or(self.hit);
        match *self.hits.get(index)? {
            Hit::Page(id) => {
                self.open_page(id as i32);
                None
            }
            Hit::Command(name) => Some(name),
        }
    }

    // ---- screen ----

    pub fn icon(&self, id: u32) -> i32 {
        self.library.get(id).and_then(|page| page.icon.as_deref()).map_or(0, page_icon::number)
    }

    /// The way to the open page, for the header: every step can be clicked.
    fn crumbs(&self) -> Vec<Crumb> {
        let current = self.library.current;
        let above = self.library.ancestors(current);
        let step = |id: i32, title: &str| Crumb { id, title: title.into() };
        let mut way = Vec::new();
        way.push(if self.library.in_trash(current) { step(-2, "Trash") } else { step(-1, "All pages") });
        // The nearest of those that there is no room for.
        if let Some(id) = above.get(2) {
            way.push(step(*id as i32, "…"));
        }
        way.extend(above.iter().take(2).rev().map(|id| step(*id as i32, name(self.title(*id)))));
        way
    }

    /// The same as text, such as "Inbox / ".
    fn path(&self) -> String {
        let way = self.crumbs();
        let way = way.iter().filter(|step| step.id != -1);
        way.map(|step| short(&step.title) + " / ").collect()
    }

    /// The databases of all pages are known, or one of them changed.
    pub fn find_entries(&mut self) {
        if self.library.set_entries(&compute::entry_pages()) {
            self.sync();
        }
    }

    /// The settings changed what the sidebar shows.
    pub fn show_sidebar(&mut self) {
        self.sync();
    }

    fn tree_settings(&mut self) {
        let (entries, one) = settings::get(|s| (s.on("tree-entries", false), s.on("tree-one-branch", true)));
        self.library.entries_shown = entries;
        self.library.one_branch = one;
    }

    /// Brings the sidebar and the header in line with the page list.
    fn sync(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.tree_settings();
        let pages = self.library.pages().iter().filter(|page| !self.library.in_trash(page.id));
        let names = pages
            .map(|page| PageName {
                id: page.id,
                uid: page.uid.clone(),
                old: page.old,
                title: name(&page.title).into(),
                icon: self.icon(page.id),
                board: self.is_board(page.id),
            })
            .collect();
        self.editor.set_names(names);
        let current = self.library.current;
        let title = self.title(current);
        // Left alone while it is being typed: the field already has this text.
        if ui.get_page_title() != title {
            ui.set_page_title(title.into());
        }
        let path = self.path();
        self.editor.set_crumbs(format!("{path}{}", name(self.title(current))));
        let crumbs = self.crumbs();
        let same = ui.get_crumbs();
        // Left alone if nothing changed, so that the one under the mouse stays lit.
        if same.row_count() != crumbs.len() || !same.iter().zip(&crumbs).all(|(a, b)| a == *b) {
            ui.set_crumbs(crumbs.as_slice().into());
        }
        if self.is_board(current) {
            let back = self.behind_board().map_or(String::new(), |id| name(self.title(id)).to_string());
            ui.global::<Whiteboard>().set_back_to(back.into());
        }
        ui.set_page_id(current as i32);
        ui.set_page_icon(self.icon(current));
        ui.set_sidebar_shown(self.library.sidebar);

        let mut new: Vec<SideRow> = Vec::new();
        let mut y = 0.0;
        let mut add = |mut row: SideRow| {
            row.y = y;
            let line = matches!(row.kind, RowKind::Page | RowKind::Trashed | RowKind::Favourite | RowKind::Recent);
            y += if line { PAGE_ROW } else { OTHER_ROW };
            new.push(row);
        };
        let line = |kind: RowKind, title: &str, open: bool| SideRow {
            kind,
            id: -1,
            title: title.into(),
            open,
            ..Default::default()
        };
        let page = |kind: RowKind, id: u32| SideRow {
            kind,
            id: id as i32,
            title: name(self.title(id)).into(),
            icon: self.icon(id),
            active: id == current,
            ..Default::default()
        };

        let library = &self.library;
        let most = settings::get(|s| if s.on("recents", true) { settings::recents(s) } else { 0 });
        let recents = library.recents(most);
        if !recents.is_empty() {
            add(line(RowKind::RecentsTitle, "Recents", library.recents_open));
            if library.recents_open {
                for info in &recents {
                    add(page(RowKind::Recent, info.id));
                }
                add(line(RowKind::ViewAll, "View all", false));
            }
        }
        let favourites = library.favourites();
        if !favourites.is_empty() {
            add(line(RowKind::FavouritesTitle, "Favourites", library.favourites_open));
            for info in favourites.iter().filter(|_| library.favourites_open) {
                add(page(RowKind::Favourite, info.id));
            }
        }
        add(SideRow {
            // For its button that closes them.
            has_children: library.pages_open && library.any_open(),
            ..line(RowKind::PagesTitle, "Pages", library.pages_open)
        });
        if library.pages_open {
            let tree = library.rows();
            let lit = library.stand_in(current);
            for row in &tree {
                add(SideRow {
                    depth: row.depth as i32,
                    has_children: row.has_children,
                    last: row.last,
                    through: (row.through & 0xff_ffff) as i32,
                    open: library.get(row.id).is_some_and(|page| page.open),
                    renaming: self.renaming == Some(row.id),
                    active: row.id == lit,
                    ..page(RowKind::Page, row.id)
                });
            }
            if tree.is_empty() {
                add(line(RowKind::Hint, "No pages", false));
            }
        }
        let trash = library.trash();
        add(SideRow {
            has_children: !trash.is_empty(),
            ..line(RowKind::TrashTitle, "Trash", library.trash_open)
        });
        if library.trash_open {
            for info in trash.iter().rev() {
                add(page(RowKind::Trashed, info.id));
            }
            if trash.is_empty() {
                add(line(RowKind::Hint, "Trash is empty", false));
            }
        }
        ui.set_side_height(y + 8.0);
        let place = |kind: RowKind| new.iter().find(|row| row.kind == kind && row.active).map_or(-1.0, |row| row.y);
        ui.set_side_star(place(RowKind::Favourite));
        ui.set_side_recent(place(RowKind::Recent));
        ui.set_side_at(place(RowKind::Page));

        // Rows that stay keep their place in the model, so that they can move on the screen and
        // the one under the pointer keeps its hover.
        let old: Vec<SideRow> = self.rows.iter().collect();
        let same = |a: &SideRow, b: &SideRow| a.kind == b.kind && a.id == b.id;
        let head = old.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
        let most = old.len().min(new.len()) - head;
        let ends = old.iter().rev().zip(new.iter().rev()).take(most);
        let tail = ends.take_while(|(a, b)| same(a, b)).count();
        for i in (head..old.len() - tail).rev() {
            self.rows.remove(i);
        }
        for i in head..new.len() - tail {
            self.rows.insert(i, new[i].clone());
        }
        for (i, row) in new.into_iter().enumerate() {
            match self.rows.row_data(i) {
                Some(old) if old == row => {}
                Some(_) => self.rows.set_row_data(i, row),
                None => self.rows.push(row),
            }
        }
    }
}

/// No more than fits in a line with other words.
fn short(title: &str) -> String {
    let mut out: String = title.chars().take(24).collect();
    if title.chars().count() > 24 {
        out.push('…');
    }
    out
}

/// How a page is called when it has no title.
pub fn name(title: &str) -> &str {
    if title.is_empty() { "Untitled" } else { title }
}
