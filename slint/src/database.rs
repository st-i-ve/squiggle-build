//! Places the database block on the screen. What it does to the data is in
//! `notes_model::database`.
//!
//! Only what is near the screen is drawn. `rows` and `cards` are lists of everything, but they
//! make an entry only when it is asked for; `near` has the few that are drawn. Slint says which
//! part it sees with `ask("near")`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use notes_model::database::{
    self, Branch, Cover, Database, Kind, Op, Property, Row, RuleGroup, Total, ViewKind, add_days,
    compute, days_between, days_in_month, weekday,
};
use notes_model::database::stages::{LEVELS, Line};
use notes_model::table::{Change, Step, is_grid};
use serde_json::Value;
use slint::{Image, Model, ModelRc, ModelTracker, SharedString, VecModel};

use crate::table::{Measure, last, sync};
use crate::ui::{
    DatabaseView, DbCard, DbCell, DbChoice, DbDay, DbEntry, DbGroup, DbHead, DbLine, DbOption, DbProp, DbRow,
    DbStage, DbRule, DbRun, DbSetting, DbSort, DbTag, DbArrow, DbTick, DbTile, DbView, DbWhen,
};

// The same values as in ui/database.slint.
const TOP: f32 = 80.0;
const ROW: f32 = 34.0;
/// The same where long text goes on over three lines.
const TALL_LINE: f32 = 72.0;
const GROUP_W: f32 = 260.0;
const GROUP_GAP: f32 = 12.0;
const GROUP_HEAD: f32 = 40.0;
const CARD_PAD: f32 = 10.0;
const CARD_GAP: f32 = 8.0;
const LINE: f32 = 26.0;
const TEXT: f32 = 14.0;
/// The calendar with its two header lines.
const CALENDAR_H: f32 = 60.0 + 6.0 * 104.0;
/// Between the tiles of a gallery.
const TILE_GAP: f32 = 14.0;
/// The least width of a small, medium and large one. They grow to fill the line.
/// The widest a card of a feed gets.
const FEED_W: f32 = 720.0;
/// The lines with months and days above a timeline, and how wide a day is at each scale.
const DAYS_H: f32 = 44.0;
const DAY_W: [f32; 3] = [38.0, 12.0, 3.6];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];
const TILES: [f32; 3] = [150.0, 210.0, 320.0];
const TILE_TITLE: f32 = 42.0;
const TILE_LINE: f32 = 25.0;
const TILE_END: f32 = 6.0;
/// The scroll bar.
const BELOW: f32 = 14.0;

/// How far beyond the screen rows are drawn, and how close to that edge the screen may come
/// before the next ones are.
const AROUND: f32 = 700.0;
const CLOSE: f32 = 250.0;
/// Pictures kept in memory, at most about a megabyte each.
const MOST_PICTURES: usize = 120;
/// More tasks without a date than this are only counted.
const MOST_LOOSE: usize = 200;

// ---- reading, once for each version of the data ----

/// A database that was just written, with the address of its rows to know it again by.
struct Written {
    rows: *const Value,
    db: Rc<Database>,
}

/// What the user asked for that needs files, dialogs or other pages. See database_files.rs.
pub enum Wish {
    /// What a card can show of this page: see `Face`.
    ReadPage(String),
    LoadPicture(String),
    AddPicture { uid: String, row: i32, property: i32 },
    OpenPicture(String),
    OpenAddress(String),
    /// The id of a page as it is in the file.
    OpenPage(Value),
    /// The row has no page yet.
    MakePage { block: i32, row: i32, title: String },
    AddFile { uid: String, row: i32, property: i32 },
    /// A linked database was changed: its rows belong to the block with this uid.
    WriteSource { uid: String, new: Rc<Database>, before: Rc<Database>, step: Step },
    /// The page that has this database, for a row over there without a page of its own.
    OpenDatabase(String),
    /// The row of this page was deleted.
    TrashPage(String),
    /// The row of this page has another name.
    NamePage { uid: String, title: String },
    SaveCsv { name: String, text: String },
    ReadCsv { block: i32 },
}

/// What a card shows of its row's page.
#[derive(Clone, Default, PartialEq)]
pub struct Face {
    /// The cover or the first picture: a file in the notes' folder.
    pub file: String,
    /// A colour or gradient in place of a picture: a number of `crate::cover`.
    pub color: i32,
    /// The part of the cover that shows, from 0 to 100.
    pub place: i32,
    /// The first lines, for pages without a picture.
    pub text: String,
    pub icon: i32,
}

thread_local! {
    /// By the uid of the page, and whether to look again. `None`: it is being read for the first time.
    static FACES: RefCell<HashMap<String, (Option<Face>, bool)>> = RefCell::new(HashMap::new());
    static READ: RefCell<Vec<(Rc<Value>, u32, Rc<Database>)>> = const { RefCell::new(Vec::new()) };
    static WRITTEN: RefCell<Option<Written>> = const { RefCell::new(None) };
    /// The row the user made last.
    static MADE: Cell<i32> = const { Cell::new(0) };
    /// What is searched for in a database, by the uid of its block. Not in the file.
    static SEARCHES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    static WISHES: RefCell<Vec<Wish>> = const { RefCell::new(Vec::new()) };
    static PICTURES: RefCell<HashMap<String, Option<Image>>> = RefCell::new(HashMap::new());
    static ON_SCREEN: RefCell<Vec<Weak<Shared>>> = const { RefCell::new(Vec::new()) };
}

/// Only rows with this text are shown from now on. The caller lays the page out again.
pub fn search(uid: &str, text: &str) {
    SEARCHES.with_borrow_mut(|all| {
        if text.is_empty() {
            all.remove(uid);
        } else {
            all.insert(uid.to_string(), text.to_string());
        }
    });
    compute::new_epoch();
}

/// Fills the list that page pickers show.
pub fn show_found(found: Vec<(i32, String)>) {
    let found = found.into_iter().map(|(id, name)| DbOption { id, name: name.into(), tint: 0 }).collect();
    FOUND.with(|known| sync(Some(known), found));
}

pub fn take_wishes() -> Vec<Wish> {
    WISHES.take()
}

fn wish(wish: Wish) {
    WISHES.with_borrow_mut(|wishes| wishes.push(wish));
}

/// A picture for a cell arrived, or `None` if it cannot be shown.
pub fn picture_ready(file: String, picture: Option<Image>) {
    PICTURES.with_borrow_mut(|pictures| {
        // What is on the screen keeps its picture. The rest is read again when it is needed.
        if pictures.len() >= MOST_PICTURES {
            pictures.retain(|_, picture| picture.is_none());
        }
        pictures.insert(file, picture)
    });
    show_again();
}

pub fn face_ready(page: String, face: Face) {
    FACES.with_borrow_mut(|faces| faces.insert(page, (Some(face), false)));
    show_again();
}

/// Another page is open now, so any page may have been changed since it was read.
pub fn forget_faces() {
    FACES.with_borrow_mut(|faces| faces.values_mut().for_each(|face| face.1 = face.0.is_some()));
    show_again();
}

fn face(page: &Value) -> Option<Face> {
    let page = page.as_str()?;
    FACES.with_borrow_mut(|faces| {
        let known = faces.entry(page.to_string()).or_insert((None, true));
        if std::mem::take(&mut known.1) {
            wish(Wish::ReadPage(page.to_string()));
        }
        known.0.clone()
    })
}

fn show_again() {
    let live: Vec<Rc<Shared>> =
        ON_SCREEN.with_borrow(|all| all.iter().filter_map(Weak::upgrade).collect());
    live.iter().for_each(|shared| shared.show_near());
}

fn picture(file: &str) -> Option<Image> {
    PICTURES.with_borrow_mut(|pictures| {
        if let Some(known) = pictures.get(file) {
            return known.clone();
        }
        pictures.insert(file.to_string(), None);
        wish(Wish::LoadPicture(file.to_string()));
        None
    })
}

fn rows_address(data: &Value) -> *const Value {
    data.get("rows").and_then(Value::as_array).map_or(std::ptr::null(), |rows| rows.as_ptr())
}

fn read(uid: &str, data: &Rc<Value>) -> Rc<Database> {
    let epoch = compute::epoch();
    let known = READ.with_borrow(|all| {
        let known = all.iter().find(|(known, ..)| Rc::ptr_eq(known, data));
        known.filter(|(_, then, db)| *then == epoch || !db.looks_elsewhere()).map(|one| one.2.clone())
    });
    if let Some(db) = known {
        return db;
    }
    // The rows of data that was just written are still at the same address; they were only
    // moved into the page. The count and the last id make sure.
    let written = WRITTEN.take().filter(|written| {
        !data["rows"].as_array().is_none_or(Vec::is_empty)
            && written.rows == rows_address(data)
            && data["rows"].as_array().map(Vec::len) == Some(written.db.rows.len())
            && written.db.is_as_new_as(data)
            && written.db.identity() == uid
    });
    let db = written.map_or_else(|| Rc::new(Database::read_as(uid, data)), |written| written.db);
    compute::shelve(uid, &db);
    READ.with_borrow_mut(|all| {
        all.retain(|(known, ..)| !Rc::ptr_eq(known, data));
        if all.len() >= 6 {
            all.remove(0);
        }
        all.push((data.clone(), compute::epoch(), db.clone()));
    });
    db
}

/// See `notes_model::database::apply`. `block` is the block's id.
pub fn handle(
    block: i32,
    uid: &str,
    data: &Rc<Value>,
    name: &str,
    a: i32,
    b: i32,
    text: &str,
) -> Option<Change> {
    let db = read(uid, data);
    if let Some(wanted) = wish_for(&db, block, name, a, b, text) {
        wish(wanted);
        return None;
    }
    // The screen knows icons by their place, the file by their name.
    let icon = if name == "view-icon" { crate::page_icon::text(a) } else { None };
    let text = icon.as_deref().unwrap_or(text);
    let picked = if name == "source-set" { compute::all_shelved().into_iter().nth(a.max(0) as usize) } else { None };
    let text = picked.as_ref().map_or(text, |(uid, _)| uid.as_str());
    let (new, step) = database::change(&db, name, a, b, text)?;
    let new = Rc::new(new);
    compute::shelve(uid, &new);
    if name == "row-delete"
        && let Some(page) = db.row_at(a).and_then(|at| db.rows[at].page()?.as_str())
    {
        wish(Wish::TrashPage(page.to_string()));
    }
    if name == "text"
        && db.properties.first().is_some_and(|title| title.id == b)
        && let Some(row) = new.row_at(a).map(|at| &new.rows[at])
        && let Some(page) = row.page().and_then(Value::as_str)
    {
        wish(Wish::NamePage { uid: page.to_string(), title: row.text(&new.properties[0]) });
    }
    if matches!(name, "row-add" | "row-on" | "row-sub") {
        let old: HashSet<i32> = db.rows.iter().map(|row| row.id).collect();
        let made = new.rows.iter().find(|row| !old.contains(&row.id));
        MADE.set(made.map_or(0, |row| row.id));
    }
    if new.is_linked() {
        let source = new.identity().to_string();
        if let Some(shelved) = compute::on_shelf(&source)
            && name != "source-set"
            && let Some(changed) = new.into_source(&db, &shelved.to_value())
        {
            // On the shelf at once, for the next change; the page follows.
            compute::shelve(&source, &Rc::new(Database::read_as(&source, &changed)));
            wish(Wish::WriteSource { uid: source, new: new.clone(), before: db, step });
        }
        let own = new.to_value();
        return (own != **data).then_some(Change { data: own, step });
    }
    let data = new.to_value();
    WRITTEN.set(Some(Written { rows: rows_address(&data), db: new }));
    Some(Change { data, step })
}

fn wish_for(db: &Database, block: i32, name: &str, a: i32, b: i32, text: &str) -> Option<Wish> {
    let row = || db.row_at(a).map(|at| &db.rows[at]);
    match name {
        "source-open" => Some(Wish::OpenDatabase(compute::page_of(db.identity())?)),
        "picture-choose" if db.property(b)?.kind == Kind::Files => {
            Some(Wish::AddFile { uid: db.identity().to_string(), row: a, property: b })
        }
        "picture-choose" => Some(Wish::AddPicture { uid: db.identity().to_string(), row: a, property: b }),
        "picture-open" => Some(Wish::OpenPicture(text.to_string())),
        "link-open" => {
            // "example.com" is what people type.
            let url = text.trim();
            let whole = url.contains("://") || url.starts_with("mailto:");
            match db.property(b).map(|p| p.kind) {
                Some(Kind::Email) if !whole => return Some(Wish::OpenAddress(format!("mailto:{url}"))),
                Some(Kind::Phone) => {
                    let digits: String =
                        url.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
                    return Some(Wish::OpenAddress(format!("tel:{digits}")));
                }
                _ => {}
            }
            Some(Wish::OpenAddress(if whole { url.into() } else { format!("https://{url}") }))
        }
        // The row over there that a relation leads to.
        "relation-open" => {
            let property = db.property(b)?;
            let id = *db.related(row()?, property).get(text.parse::<usize>().ok()?)?;
            let page = db.with_target(property, |target| {
                target.rows[target.row_at(id)?].page().cloned()
            });
            match page.flatten() {
                Some(page) => Some(Wish::OpenPage(page)),
                None => Some(Wish::OpenDatabase(compute::page_of(property.to()?)?)),
            }
        }
        "page-open" => {
            let pages = row()?.pages(db.property(b)?);
            Some(Wish::OpenPage(pages.get(text.parse::<usize>().unwrap_or(0))?.clone()))
        }
        "row-open" => Some(match row()?.page() {
            Some(page) => Wish::OpenPage(page.clone()),
            None => {
                let title = row()?.text(&db.properties[0]);
                Wish::MakePage { block, row: a, title }
            }
        }),
        "csv-save" => {
            let name = if db.name.is_empty() { "Database" } else { &db.name };
            Some(Wish::SaveCsv { name: name.to_string(), text: db.view_csv() })
        }
        "csv-read" => Some(Wish::ReadCsv { block }),
        _ => None,
    }
}

// ---- what stays from one layout to the next ----

/// Where everything is. Made anew with every change, and cheap: numbers only.
struct Laid {
    db: Rc<Database>,
    /// Places of the shown columns in `db.properties`.
    columns: Vec<usize>,
    /// Of the table: place in `db.rows`, group and top of each row.
    lines: Vec<(usize, i32, f32)>,
    /// Of a table or list with sub-items: one for each of the lines. Otherwise empty.
    tree: Vec<Branch>,
    groups: Vec<LaidGroup>,
    tiles: Tiles,
    /// Of the calendar: places in `db.rows`.
    days: HashMap<i32, Vec<usize>>,
}

/// Of the gallery. Its tiles stand in `lines`, with the top of each one.
#[derive(Default, Clone, Copy)]
struct Tiles {
    columns: usize,
    w: f32,
    cover_h: f32,
    /// Of every tile: a grid with even lines is calm, and needs no measuring.
    h: f32,
}

struct LaidGroup {
    id: i32,
    cards: Vec<LaidCard>,
}

struct LaidCard {
    row: usize,
    y: f32,
    h: f32,
    title_h: f32,
}

struct Shared {
    laid: RefCell<Rc<Laid>>,
    /// The part of the block that is drawn, from and to.
    part: Cell<(f32, f32)>,
    rows: Rc<VecModel<DbRow>>,
    tiles: Rc<VecModel<DbTile>>,
    cards: RefCell<HashMap<i32, Rc<VecModel<DbCard>>>>,
    days: Rc<VecModel<DbDay>>,
    /// Of the timeline: the days and months in sight.
    ticks: Rc<VecModel<DbTick>>,
    /// The day the calendar shows, with its month or week. 0: today.
    day: Cell<i32>,
    /// Heights of card titles. Measuring text is the slowest part of a board.
    heights: RefCell<HashMap<String, f32>>,
}

impl Shared {
    fn new() -> Rc<Shared> {
        let laid = Laid {
            db: Rc::new(Database::read(&Value::Null)),
            columns: Vec::new(),
            lines: Vec::new(),
            tree: Vec::new(),
            groups: Vec::new(),
            tiles: Tiles::default(),
            days: HashMap::new(),
        };
        let shared = Rc::new(Shared {
            laid: RefCell::new(Rc::new(laid)),
            part: Cell::new((0.0, 2.0 * AROUND)),
            rows: Rc::default(),
            tiles: Rc::default(),
            cards: RefCell::default(),
            days: Rc::default(),
            ticks: Rc::default(),
            day: Cell::new(0),
            heights: RefCell::default(),
        });
        ON_SCREEN.with_borrow_mut(|all| {
            all.retain(|one| one.strong_count() > 0);
            all.push(Rc::downgrade(&shared));
        });
        shared
    }

    fn laid(&self) -> Rc<Laid> {
        self.laid.borrow().clone()
    }

    /// The screen shows this part of the block now.
    fn look_at(&self, top: f32, height: f32) {
        let (from, to) = self.part.get();
        let near_start = top - CLOSE < from && from > 0.0;
        if near_start || top + height + CLOSE > to {
            self.part.set(((top - AROUND).max(0.0), top + height + AROUND));
            self.show_near();
        }
    }

    /// Brings the drawn rows, cards and days in line with what is laid out.
    fn show_near(&self) {
        let laid = self.laid();
        let (from, to) = self.part.get();
        let (from, to) = (from - TOP, to - TOP);
        match laid.db.view().kind {
            ViewKind::Gallery | ViewKind::Feed => {
                let h = laid.tiles.h;
                let start = laid.lines.partition_point(|line| line.2 + h < from);
                let end = laid.lines.partition_point(|line| line.2 < to).max(start);
                let old: HashMap<(i32, i32), ModelRc<DbLine>> =
                    self.tiles.iter().map(|tile| ((tile.id, tile.group), tile.lines)).collect();
                let tiles = (start..end).map(|place| {
                    let (at, group, _) = laid.lines[place];
                    laid.tile(place, old.get(&(laid.db.rows[at].id, group)))
                });
                bring_in_line(&self.tiles, tiles.collect(), |tile| (tile.id, tile.group));
            }
            ViewKind::Chart | ViewKind::Form => {}
            ViewKind::Table | ViewKind::List | ViewKind::Timeline => {
                let start = laid.lines.partition_point(|line| line.2 + laid.line_h() < from);
                let end = laid.lines.partition_point(|line| line.2 < to).max(start);
                let old: HashMap<(i32, i32), ModelRc<DbCell>> =
                    self.rows.iter().map(|row| ((row.id, row.group), row.cells)).collect();
                let rows = (start..end).map(|place| {
                    let (at, group, _) = laid.lines[place];
                    laid.row(place, old.get(&(laid.db.rows[at].id, group)))
                });
                let key = |row: &DbRow| (row.id, row.group);
                bring_in_line(&self.rows, rows.collect(), key);
            }
            ViewKind::Board => {
                let mut models = self.cards.borrow_mut();
                models.retain(|id, _| laid.groups.iter().any(|group| group.id == *id));
                for group in &laid.groups {
                    let model = models.entry(group.id).or_default();
                    let start = group.cards.partition_point(|card| card.y + card.h < from);
                    let end = group.cards.partition_point(|card| card.y < to).max(start);
                    let cards = (start..end).map(|place| {
                        let id = laid.db.rows[group.cards[place].row].id;
                        let old = model.iter().find(|card| card.id == id);
                        laid.card(group, place, old.map(|card| card.lines).as_ref())
                    });
                    let cards = cards.collect();
                    bring_in_line(model, cards, |card| card.id);
                }
            }
            ViewKind::Calendar => self.show_days(&laid),
        }
    }

    /// The timeline shows the days `from` to `to`, counted from 1970.
    fn name_days(&self, from: i32, to: i32) {
        let scale = self.laid().db.view().scale();
        // A little more than fits, so that scrolling does not outrun it.
        let around = [14, 60, 200][scale as usize];
        let (from, to) = (from - around, (to + around).min(from + 4000));
        let date = |day: i32| add_days(1970_01_01, day);
        let number = |date: i32| days_between(1970_01_01, date) as i32;
        let next_month = |date: i32| {
            let (year, month) = (date / 10_000, date / 100 % 100);
            if month == 12 { (year + 1) * 10_000 + 101 } else { year * 10_000 + (month + 1) * 100 + 1 }
        };
        let mut ticks = Vec::new();
        // Months, or years when a month is narrow.
        let mut start = if scale == 2 { date(from) / 10_000 * 10_000 + 101 } else { date(from) / 100 * 100 + 1 };
        while number(start) <= to {
            let (year, month) = (start / 10_000, start / 100 % 100);
            let next = if scale == 2 { (year + 1) * 10_000 + 101 } else { next_month(start) };
            let name = MONTHS[(month - 1) as usize];
            let label = if scale == 2 { year.to_string() } else { format!("{name} {year}") };
            let (day, to) = (number(start), number(next));
            ticks.push(DbTick { day, to, label: label.into(), big: true, rest: false });
            start = next;
        }
        match scale {
            0 => ticks.extend((from..=to).map(|day| {
                let date = date(day);
                let label = (date % 100).to_string().into();
                DbTick { day, to: day + 1, label, big: false, rest: weekday(date) > 4 }
            })),
            1 => {
                let monday = from - weekday(date(from));
                ticks.extend((monday..=to).step_by(7).map(|day| {
                    let label = (date(day) % 100).to_string().into();
                    DbTick { day, to: day + 7, label, big: false, rest: false }
                }));
            }
            _ => {
                let mut start = date(from) / 100 * 100 + 1;
                while number(start) <= to {
                    let next = next_month(start);
                    let name = &MONTHS[(start / 100 % 100 - 1) as usize][..3];
                    let (day, to) = (number(start), number(next));
                    ticks.push(DbTick { day, to, label: name.into(), big: false, rest: false });
                    start = next;
                }
            }
        }
        sync(Some(&ModelRc::from(self.ticks.clone())), ticks);
    }

    fn show_days(&self, laid: &Laid) {
        let today = database::today();
        let day = if self.day.get() > 0 { self.day.get() } else { today };
        let week = laid.db.view().week;
        let (first, count, most) = if week {
            (add_days(day, -weekday(day)), 7, 23)
        } else {
            let first = day / 100 * 100 + 1;
            (add_days(first, -weekday(first)), 42, 3)
        };
        let days = (0..count).map(|i| {
            let date = add_days(first, i);
            let rows = laid.days.get(&date).map(Vec::as_slice).unwrap_or_default();
            // One line is better used for the last entry than for "1 more".
            let shown = if rows.len() <= most + 1 { rows.len() } else { most };
            let old = self.days.row_data(i as usize).map(|day| day.entries);
            let entries = rows[..shown].iter().map(|at| laid.entry(*at)).collect();
            DbDay {
                date,
                number: date % 100,
                here: week || date / 100 == day / 100,
                today: date == today,
                entries: sync(old.as_ref(), entries),
                more: (rows.len() - shown) as i32,
            }
        });
        let days = days.collect();
        sync(Some(&ModelRc::from(self.days.clone())), days);
    }
}

impl Laid {
    fn properties(&self) -> impl Iterator<Item = &Property> {
        self.columns.iter().map(|at| &self.db.properties[*at])
    }

    /// How high a line of the table, list or timeline is.
    fn line_h(&self) -> f32 {
        if self.db.view().wraps() { TALL_LINE } else { ROW }
    }

    fn row(&self, place: usize, old: Option<&ModelRc<DbCell>>) -> DbRow {
        let (at, group, y) = self.lines[place];
        let row = &self.db.rows[at];
        let cell = |(i, property)| make_cell(row, property, old.and_then(|old| old.row_data(i)));
        let cells = self.properties().enumerate().map(cell).collect();
        let branch = self.tree.get(place);
        let timeline = self.db.view().kind == ViewKind::Timeline;
        let (from, last) = Some(at).filter(|_| timeline).and_then(|at| days_of(&self.db, at)).unwrap_or((0, -1));
        DbRow {
            from,
            last,
            id: row.id,
            y,
            place: place as i32,
            group,
            depth: branch.map_or(0, |one| one.depth.min(12)),
            parent: branch.is_some_and(|one| one.parent),
            closed: branch.is_some_and(|one| one.closed),
            paint: self.db.paint(row),
            has_page: row.page().is_some(),
            cells: sync(old, cells),
        }
    }

    /// Any row, whether the view shows it or not, with all of its properties.
    fn whole_row(&self, at: usize) -> DbRow {
        let row = &self.db.rows[at];
        let cells = self.db.properties.iter().map(|property| make_cell(row, property, None));
        DbRow {
            id: row.id,
            place: at as i32,
            has_page: row.page().is_some(),
            cells: ModelRc::new(VecModel::from(cells.collect::<Vec<_>>())),
            ..Default::default()
        }
    }

    fn card(&self, group: &LaidGroup, place: usize, old: Option<&ModelRc<DbLine>>) -> DbCard {
        let card = &group.cards[place];
        let row = &self.db.rows[card.row];
        let mut lines = Vec::new();
        for property in self.card_lines(row) {
            let old = old.and_then(|old| old.row_data(lines.len()));
            lines.push(DbLine {
                prop: property.id,
                name: (&property.name).into(),
                kind: property.kind as i32,
                cell: make_cell(row, property, old.map(|line| line.cell)),
            });
        }
        DbCard {
            id: row.id,
            place: place as i32,
            y: card.y,
            h: card.h,
            title: row.text(&self.db.properties[0]).into(),
            title_h: card.title_h,
            paint: self.db.paint(row),
            lines: sync(old, lines),
        }
    }

    fn tile(&self, place: usize, old: Option<&ModelRc<DbLine>>) -> DbTile {
        let (at, group, y) = self.lines[place];
        let row = &self.db.rows[at];
        let face = row.page().and_then(face);
        let cover = self.db.view().cover;
        let cells = self.db.properties.iter().filter(|p| match cover {
            Cover::Auto => p.kind == Kind::Picture,
            Cover::None => false,
            Cover::Property(id) => p.id == id,
        });
        let cell = cells.flat_map(|p| row.pictures(p)).map(|(file, _)| file.to_string()).next();
        let (mut file, mut color) = (cell.unwrap_or_default(), 0);
        let mut text = SharedString::new();
        let (mut icon, mut cover_place) = (0, 50.0);
        if let Some(face) = face {
            icon = face.icon;
            if cover == Cover::Auto {
                // A cover that somebody chose says more than a picture somewhere in the row.
                if face.color > 0 {
                    color = face.color;
                    file.clear();
                } else if !face.file.is_empty() {
                    file = face.file;
                    cover_place = face.place as f32;
                }
            }
            if file.is_empty() && color == 0 {
                text = face.text.into();
            }
        }
        let image = if file.is_empty() { None } else { picture(&file) };
        let mut lines = Vec::new();
        for property in self.card_lines(row).filter(|p| p.kind != Kind::Picture) {
            let old = old.and_then(|old| old.row_data(lines.len()));
            lines.push(DbLine {
                prop: property.id,
                name: (&property.name).into(),
                kind: property.kind as i32,
                cell: make_cell(row, property, old.map(|line| line.cell)),
            });
        }
        // Tiles of a group start a new line, so the column comes from the first one of the group.
        let first = self.lines[..place].partition_point(|line| line.2 < y);
        DbTile {
            id: row.id,
            place: place as i32,
            group,
            x: (place - first) as f32 * (self.tiles.w + TILE_GAP),
            y,
            title: row.text(&self.db.properties[0]).into(),
            has_page: row.page().is_some(),
            icon,
            color,
            text,
            has_picture: image.is_some(),
            picture: image.unwrap_or_default(),
            cover_place,
            paint: self.db.paint(row),
            lines: sync(old, lines),
        }
    }

    /// The properties a card shows under its title.
    fn card_lines<'a>(&'a self, row: &'a Row) -> impl Iterator<Item = &'a Property> {
        let grouped_by = self.db.group_property().map(|p| p.id);
        self.properties()
            .skip(1)
            .filter(move |p| Some(p.id) != grouped_by && !row.is_empty(p))
    }

    fn entry(&self, at: usize) -> DbEntry {
        let row = &self.db.rows[at];
        let mut options = self.db.properties.iter().filter(|p| p.kind.has_options());
        let tint = options.find_map(|p| row.choices(p).first().map(|choice| choice.tint));
        let mut checks = self.db.properties.iter().filter(|p| p.kind == Kind::Check);
        DbEntry {
            id: row.id,
            title: row.text(&self.db.properties[0]).into(),
            tint: tint.unwrap_or(0),
            done: checks.any(|p| row.is_checked(p)) || self.db.is_finished(row),
        }
    }
}

/// The arrows of the timeline, from the end of one row to the start of the one that waits for it.
fn arrows(laid: &Laid) -> Vec<DbArrow> {
    if laid.db.view().kind != ViewKind::Timeline {
        return Vec::new();
    }
    let rows = &laid.db.rows;
    let place = |id: i32| laid.lines.iter().find(|line| rows[line.0].id == id);
    let mut out = Vec::new();
    for (at, _, y) in &laid.lines {
        for id in rows[*at].after() {
            let Some((other, _, other_y)) = place(id) else { continue };
            let (Some(from), Some(to)) = (days_of(&laid.db, *other), days_of(&laid.db, *at)) else { continue };
            let (row, before) = (rows[*at].id, id);
            out.push(DbArrow { row, before, from: from.1 + 1, from_y: *other_y, to: to.0, to_y: *y });
        }
    }
    out
}

/// The first and last day of a row in the timeline, counted from 1970.
fn days_of(db: &Database, at: usize) -> Option<(i32, i32)> {
    let (row, property) = (&db.rows[at], db.date_property()?);
    let first = row.date(property);
    let last = row.when(property).map_or(first, |when| when.last());
    let number = |day: i32| days_between(1970_01_01, day) as i32;
    (first > 0).then(|| (number(first), number(last)))
}

/// Everything a view shows, made one by one when asked for.
struct Everything<T> {
    count: usize,
    make: Box<dyn Fn(usize) -> T>,
    shared: Rc<Shared>,
}

impl<T: 'static> Model for Everything<T> {
    type Data = T;

    fn row_count(&self) -> usize {
        self.count
    }

    fn row_data(&self, row: usize) -> Option<T> {
        (row < self.count).then(|| (self.make)(row))
    }

    // Each change of the data makes a new one of these.
    fn model_tracker(&self) -> &dyn ModelTracker {
        &()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn everything<T: Clone + 'static>(
    shared: &Rc<Shared>,
    count: usize,
    make: impl Fn(usize) -> T + 'static,
) -> ModelRc<T> {
    ModelRc::new(Everything { count, make: Box::new(make), shared: shared.clone() })
}

fn shared_of(view: &DatabaseView) -> Option<Rc<Shared>> {
    view.rows.as_any().downcast_ref::<Everything<DbRow>>().map(|rows| rows.shared.clone())
}

// ---- layout ----

/// See `table::lay_out`.
pub fn lay_out(
    uid: &str,
    data: &Rc<Value>,
    width: f32,
    old: Option<&DatabaseView>,
    measure: &mut Measure,
) -> (DatabaseView, f32) {
    let db = read(uid, data);
    let view = db.view();
    let mut out = old.cloned().unwrap_or_default();
    let shared = shared_of(&out).unwrap_or_else(Shared::new);

    let form = view.kind == ViewKind::Form;
    let columns: Vec<usize> = {
        let shown: HashSet<i32> = db.shown_properties().iter().map(|p| p.id).collect();
        let asked = |p: &Property| {
            let made = [Kind::Created, Kind::Edited, Kind::Id, Kind::Formula, Kind::Rollup, Kind::Button];
            shown.contains(&p.id) && !(form && made.contains(&p.kind))
        };
        (0..db.properties.len()).filter(|at| asked(&db.properties[*at])).collect()
    };
    let mut shown = db.shown_rows();
    let search = SEARCHES.with_borrow(|all| all.get(uid).cloned()).unwrap_or_default();
    if !search.trim().is_empty() {
        let words: Vec<String> = search.to_lowercase().split_whitespace().map(Into::into).collect();
        let made = MADE.get();
        shown.retain(|at| {
            let row = &db.rows[*at];
            let mut text = String::new();
            for property in &db.properties {
                text.push_str(&row.text(property).to_lowercase());
                text.push('\n');
            }
            // A row that was only just made has to stay to be filled in.
            row.id == made || words.iter().all(|word| text.contains(word.as_str()))
        });
    }
    let mut laid = Laid {
        db: db.clone(),
        columns,
        lines: Vec::new(),
        tree: Vec::new(),
        groups: Vec::new(),
        tiles: Tiles::default(),
        days: HashMap::new(),
    };

    let table = view.kind == ViewKind::Table;
    let mut props = Vec::new();
    let mut w = 0.0;
    for property in laid.properties() {
        let before = out.props.iter().find(|p| p.id == property.id);
        let mut prop = make_prop(&db, property, before.as_ref());
        prop.x = w;
        w += property.width;
        let total = view.totals.iter().find(|(id, _)| *id == property.id).filter(|_| table);
        if let Some((_, total)) = total {
            prop.total = total.label().into();
            prop.total_value = db.total(property, *total, &shown).into();
        }
        props.push(prop);
    }
    let all = db.properties.iter().map(|property| {
        let before = out.all_props.iter().find(|p| p.id == property.id);
        make_prop(&db, property, before.as_ref())
    });
    let all = all.collect();

    let mut heads = Vec::new();
    let mut groups = Vec::new();
    let mut h = CALENDAR_H;
    let mut loose = Vec::new();
    let mut loose_count = 0;
    match view.kind {
        ViewKind::Gallery | ViewKind::Feed => {
            let feed = view.kind == ViewKind::Feed;
            let least = TILES[view.size as usize];
            let columns = ((width + TILE_GAP) / (least + TILE_GAP)).floor().max(1.0);
            let columns = if feed { 1.0 } else { columns };
            let tile_w = ((width + TILE_GAP) / columns - TILE_GAP).floor();
            let tile_w = if feed { tile_w.min(FEED_W) } else { tile_w };
            let part = if feed { 0.34 } else { 0.58 };
            let cover_h = if view.cover == Cover::None { 0.0 } else { (tile_w * part).round() };
            // As many lines as the fullest card has. Looking at the first thousand is enough to
            // be right almost always, and the others cut what does not fit.
            let pictures = |p: &&Property| p.kind != Kind::Picture;
            let most = shown.iter().take(1000);
            let most = most.map(|at| laid.card_lines(&db.rows[*at]).filter(pictures).count()).max();
            let lines = most.unwrap_or(0) as f32 * TILE_LINE;
            let h_tile = cover_h + TILE_TITLE + lines + TILE_END;
            let columns = columns as usize;
            laid.tiles = Tiles { columns, w: tile_w, cover_h, h: h_tile };
            let step = h_tile + TILE_GAP;
            let mut y = 4.0;
            let grouped = db.group_property().is_some();
            for group in db.groups_of(shown) {
                let folded = view.folded.contains(&group.id);
                if grouped {
                    heads.push(make_head(&group, folded, y));
                    y += ROW + 8.0;
                }
                if !folded {
                    let places = group.rows.iter().enumerate();
                    laid.lines.extend(places.map(|(i, at)| {
                        (*at, if grouped { group.id } else { 0 }, y + (i / columns) as f32 * step)
                    }));
                    // Without groups, the last tile is the one that adds a row.
                    let count = group.rows.len() + usize::from(!grouped);
                    y += count.div_ceil(columns) as f32 * step;
                }
            }
            out.rows_h = y;
            w = 0.0;
            h = y;
        }
        ViewKind::Table | ViewKind::List | ViewKind::Timeline => {
            let timeline = view.kind == ViewKind::Timeline;
            let line_h = laid.line_h();
            // A list has no line with the names of the columns.
            let mut y = if table { ROW } else if timeline { DAYS_H } else { 0.0 };
            if db.group_property().is_some() {
                for group in db.groups_of(shown) {
                    let folded = view.folded.contains(&group.id);
                    heads.push(make_head(&group, folded, y));
                    y += ROW;
                    let parts = if folded { Vec::new() } else { db.parts_of(&group) };
                    for part in &parts {
                        let folded = view.folded.contains(&part.id);
                        heads.push(DbHead { depth: 1, ..make_head(part, folded, y) });
                        y += ROW;
                        for at in part.rows.iter().filter(|_| !folded) {
                            // A row that is dropped here gets the value of the group.
                            laid.lines.push((*at, group.id, y));
                            y += line_h;
                        }
                    }
                    if !folded && parts.is_empty() {
                        for at in group.rows {
                            laid.lines.push((at, group.id, y));
                            y += line_h;
                        }
                    }
                }
            } else if db.has_tree() {
                laid.tree = db.tree(&shown);
                for one in &laid.tree {
                    laid.lines.push((one.row, 0, y));
                    y += line_h;
                }
            } else {
                for at in shown {
                    laid.lines.push((at, 0, y));
                    y += line_h;
                }
            }
            // The line that adds a row, and the totals.
            out.rows_h = y;
            h = y + if table { 2.0 * ROW } else { ROW };
            if !table {
                w = 0.0;
            }
            if timeline {
                let number = |day: i32| days_between(1970_01_01, day) as i32;
                let now = number(database::today());
                let (mut first, mut last) = (now, now);
                for (from, to) in laid.lines.iter().filter_map(|line| days_of(&db, line.0)) {
                    first = first.min(from);
                    last = last.max(to);
                }
                // One wrong year must not make the others unreachable.
                let (first, last) = (first.max(now - 11_000), last.min(now + 11_000));
                // From the start of a month, with room before and after.
                let start = add_days(1970_01_01, first - 70) / 100 * 100 + 1;
                out.first_day = number(start);
                out.today_day = now;
                out.day_w = DAY_W[view.scale() as usize];
                let names = if width > 620.0 { 190.0 } else if width > 420.0 { 120.0 } else { 0.0 };
                w = names + (last + 200 - out.first_day) as f32 * out.day_w;
            }
        }
        ViewKind::Form => {
            w = 0.0;
            laid.lines = db.draft().map(|at| (at, 0, 0.0)).into_iter().collect();
            h = 98.0 + props.len() as f32 * 76.0 + 72.0;
        }
        ViewKind::Board => {
            (laid.groups, groups, h) = lay_out_board(&laid, shown, &shared, measure);
            w = (groups.len() as f32 * (GROUP_W + GROUP_GAP) - GROUP_GAP).max(0.0);
        }
        ViewKind::Chart => {
            w = 0.0;
            (out.chart, h) = crate::database_chart::lay_out(&db, &shown, width, &out.chart);
        }
        ViewKind::Calendar => {
            w = 0.0;
            if let Some(property) = db.date_property() {
                for at in shown {
                    match db.rows[at].date(property) {
                        0 => {
                            loose_count += 1;
                            if loose.len() < MOST_LOOSE {
                                loose.push(laid.entry(at));
                            }
                        }
                        date => laid.days.entry(date).or_default().push(at),
                    }
                }
            }
        }
    }
    let laid = Rc::new(laid);
    shared.laid.replace(laid.clone());
    shared.show_near();

    for (g, group) in groups.iter_mut().enumerate() {
        let from = laid.clone();
        let make = move |place| from.card(&from.groups[g], place, None);
        group.cards = everything(&shared, laid.groups[g].cards.len(), make);
        group.near = shared.cards.borrow().get(&group.id).cloned().unwrap_or_default().into();
    }

    let views = db.views.iter().map(|view| {
        let name = match view.kind {
            _ if !view.name.is_empty() => view.name.as_str(),
            ViewKind::Table => "Table",
            ViewKind::Board => "Board",
            ViewKind::Calendar => "Calendar",
            ViewKind::Gallery => "Gallery",
            ViewKind::List => "List",
            ViewKind::Chart => "Chart",
            ViewKind::Timeline => "Timeline",
            ViewKind::Form => "Form",
            ViewKind::Feed => "Feed",
        };
        let icon = if view.icon.is_empty() { -1 } else { crate::page_icon::number(&view.icon) };
        DbView { name: name.into(), kind: view.kind as i32, icon }
    });
    let sorts = view.sorts.iter().filter_map(|sort| {
        let name = (&db.property(sort.property)?.name).into();
        Some(DbSort { prop: sort.property, name, down: sort.down })
    });
    let templates = db.templates.iter();
    let templates =
        templates.map(|t| DbOption { id: t.id, name: (&t.name).into(), tint: t.every() }).collect();

    out.name = (&db.name).into();
    out.linked = db.is_linked();
    out.lost = db.is_source_lost();
    out.intro = view.intro().into();
    out.scale = view.scale();
    out.wrap = view.wraps();
    out.ticks = shared.ticks.clone().into();
    out.arrows = sync(Some(&out.arrows), arrows(&laid));
    out.draft = db.draft().map_or(0, |at| db.rows[at].id);
    out.search = search.into();
    out.tree = !laid.tree.is_empty();
    out.paint = view.paint();
    out.views = sync(Some(&out.views), views.collect());
    out.tab_chars = out.views.iter().map(|view| view.name.chars().count() as i32).sum();
    out.active = db.active as i32;
    out.kind = view.kind as i32;
    out.kinds = sync(Some(&out.kinds), laid.properties().map(|p| p.kind as i32).collect());
    out.props = sync(Some(&out.props), props);
    out.all_props = sync(Some(&out.all_props), all);
    let (from, everyone) = (laid.clone(), laid.clone());
    out.rows = everything(&shared, laid.lines.len(), move |place| from.row(place, None));
    out.all = everything(&shared, db.rows.len(), move |at| everyone.whole_row(at));
    out.near = shared.rows.clone().into();
    out.tiles = shared.tiles.clone().into();
    out.tile_columns = laid.tiles.columns as i32;
    out.tile_w = laid.tiles.w;
    out.tile_h = laid.tiles.h;
    out.cover_h = laid.tiles.cover_h;
    out.size = view.size;
    out.fit = view.fit;
    out.cover = match view.cover {
        Cover::Auto => 0,
        Cover::None => -1,
        Cover::Property(id) => id,
    };
    out.heads = sync_by(Some(&out.heads), heads, |head| head.id);
    out.groups = sync_by(Some(&out.groups), groups, |group| group.id);
    out.rules = sync(Some(&out.rules), rule_lines(&db, &out.rules));
    out.rule_count = view.rules.len() as i32;
    out.sorts = sync(Some(&out.sorts), sorts.collect());
    out.templates = sync(Some(&out.templates), templates);
    let stage = db.stage_property();
    out.stage_prop = stage.map_or(0, |p| p.id);
    out.stage_name = stage.map_or("", |p| p.name.as_str()).into();
    out.hides_done = view.hides_done();
    out.stages = sync_by(Some(&out.stages), stage_lines(&db), |line| if line.id > 0 { line.id } else { -line.level });
    out.group = db.group_property().map_or(0, |p| p.id);
    out.then = db.second_property().map_or(0, |p| p.id);
    out.can_drop = db.group_property().is_none_or(|p| p.kind.can_group());
    out.date_prop = db.date_property().map_or(0, |p| p.id);
    out.can_plan = db.date_property().is_some_and(|p| p.kind == Kind::Date);
    out.week = view.week;
    out.days = shared.days.clone().into();
    out.loose = sync_by(Some(&out.loose), loose, |entry| entry.id);
    out.loose_count = loose_count;
    out.made = MADE.get();
    out.today = database::today();
    // Room for the list of databases to pick from.
    let h = if out.lost { 340.0 } else { h };
    out.w = w;
    out.h = h;
    (out, TOP + h + BELOW)
}

/// The stages for the menu that changes them, with a line above those of each level.
fn stage_lines(db: &Database) -> Vec<DbStage> {
    let Some(property) = db.stage_property() else { return Vec::new() };
    let lines = property.stage_lines().into_iter();
    let line = |line| match line {
        Line::Level(level) => {
            let name = LEVELS[(level - 1).clamp(0, 2) as usize].into();
            DbStage { level, name, ..Default::default() }
        }
        Line::Stage(option) => DbStage {
            id: option.id,
            level: property.level(option),
            name: (&option.name).into(),
            tint: option.tint,
            most: option.most,
            count: db.count_in(property, option.id) as i32,
        },
    };
    lines.map(line).collect()
}

fn make_head(group: &database::Group, folded: bool, y: f32) -> DbHead {
    DbHead {
        id: group.id,
        name: (&group.name).into(),
        tint: group.tint,
        count: group.rows.len() as i32,
        folded,
        y,
        depth: 0,
    }
}

pub fn make_prop(db: &Database, property: &Property, before: Option<&DbProp>) -> DbProp {
    let view = db.view();
    let options = property.options.iter();
    let options = options.map(|o| DbOption { id: o.id, name: (&o.name).into(), tint: o.tint });
    let sorted = view.sorts.iter().find(|sort| sort.property == property.id);
    let totals = Total::of(property.kind).iter().map(|t| SharedString::from(t.label())).collect();
    let settings = db.settings(property).into_iter().map(|setting| DbSetting {
        key: setting.key.into(),
        label: setting.label.into(),
        value: setting.value.into(),
        typed: setting.choices.is_empty(),
    });
    let settings = settings.collect();
    DbProp {
        id: property.id,
        name: (&property.name).into(),
        kind: property.kind as i32,
        x: 0.0,
        w: property.width,
        sort: sorted.map_or(0, |sort| if sort.down { -1 } else { 1 }),
        can_group: property.kind.can_group()
            || (view.kind != ViewKind::Board && property.kind != Kind::Picture),
        hidden: view.hidden.contains(&property.id) && property.kind != Kind::Title,
        options: sync(before.map(|p| &p.options), options.collect()),
        totals: sync(before.map(|p| &p.totals), totals),
        settings: sync(before.map(|p| &p.settings), settings),
        fixed: property.is_computed(),
        ..Default::default()
    }
}

/// The filter menu, line by line: a group's rules stand together, with a line to add one.
fn rule_lines(db: &Database, old: &ModelRc<DbRule>) -> Vec<DbRule> {
    let view = db.view();
    let mut lines: Vec<DbRule> = Vec::new();
    let mut done: Vec<i32> = Vec::new();
    let mut parts = 0;
    let word = |any: bool| if any { "or" } else { "and" };
    for (i, first) in view.rules.iter().enumerate() {
        if first.group != 0 && done.contains(&first.group) {
            continue;
        }
        let group: Option<&RuleGroup> = view.rule_groups.iter().find(|g| g.id == first.group);
        done.push(first.group);
        let members: Vec<usize> = match group {
            Some(group) => {
                (0..view.rules.len()).filter(|at| view.rules[*at].group == group.id).collect()
            }
            None => vec![i],
        };
        for (inside, at) in members.into_iter().enumerate() {
            let rule = &view.rules[at];
            let Some(property) = db.property(rule.property) else { continue };
            let names = Op::of(property.kind);
            let before = old.row_data(lines.len()).map(|line| line.ops);
            let ops = names.iter().map(|op| SharedString::from(op.label())).collect();
            // The word before a rule, and what a click on it changes: only the second one of
            // each kind can be clicked, because it decides for all of them.
            let (lead, joint) = match (inside, parts) {
                (0, 0) => ("Where", -1),
                (0, 1) => (word(view.any), 0),
                (0, _) => (word(view.any), -1),
                (1, _) => (word(group.is_some_and(|g| g.any)), rule.group),
                _ => (word(group.is_some_and(|g| g.any)), -1),
            };
            lines.push(DbRule {
                at: at as i32,
                group: rule.group,
                lead: lead.into(),
                joint,
                prop: property.id,
                name: (&property.name).into(),
                kind: property.kind as i32,
                op: names.iter().position(|op| *op == rule.op).unwrap_or(0) as i32,
                ops: sync(before.as_ref(), ops),
                needs_value: rule.op.needs_value(),
                value: rule.value_text(property).into(),
                date: rule
                    .value
                    .as_str()
                    .filter(|_| property.kind.is_date())
                    .map_or(0, date_number),
            });
        }
        if let Some(group) = group {
            lines.push(DbRule { at: -1, group: group.id, joint: -1, ..Default::default() });
        }
        parts += 1;
    }
    lines
}

/// The groups still lack their cards.
fn lay_out_board(
    laid: &Laid,
    shown: Vec<usize>,
    shared: &Shared,
    measure: &mut Measure,
) -> (Vec<LaidGroup>, Vec<DbGroup>, f32) {
    let db = &laid.db;
    let mut heights = shared.heights.borrow_mut();
    if heights.len() > 20_000 {
        heights.clear();
    }
    let mut places = Vec::new();
    let mut groups = Vec::new();
    let mut tallest: f32 = 0.0;
    let most = |id: i32| {
        let options = db.group_property().into_iter().flat_map(|p| &p.options);
        options.filter(|option| option.id == id).map(|option| option.most).next().unwrap_or(0)
    };
    for (i, group) in db.groups_of(shown).into_iter().enumerate() {
        let mut y = GROUP_HEAD;
        let mut cards = Vec::with_capacity(group.rows.len());
        for at in &group.rows {
            let row = &db.rows[*at];
            let title = row.text(&db.properties[0]);
            // The widest letter is about 13 pixels, so this always fits one line.
            let title_h = if title.chars().count() <= 18 && !title.contains('\n') {
                18.0
            } else if let Some(known) = heights.get(&title) {
                *known
            } else {
                let h = measure(&title, TEXT, false, GROUP_W - 2.0 * CARD_PAD).ceil().max(18.0);
                heights.insert(title, h);
                h
            };
            let lines = laid.card_lines(row).count();
            let h = CARD_PAD + title_h + lines as f32 * LINE + CARD_PAD;
            cards.push(LaidCard { row: *at, y, h, title_h });
            y += h + CARD_GAP;
        }
        // The line that adds a card.
        tallest = tallest.max(y + ROW + CARD_GAP);
        groups.push(DbGroup {
            id: group.id,
            name: (&group.name).into(),
            tint: group.tint,
            x: i as f32 * (GROUP_W + GROUP_GAP),
            count: group.rows.len() as i32,
            most: most(group.id),
            add_y: y,
            ..Default::default()
        });
        places.push(LaidGroup { id: group.id, cards });
    }
    (places, groups, tallest)
}

pub fn make_cell(row: &Row, property: &Property, old: Option<DbCell>) -> DbCell {
    let kind = property.kind;
    let chosen = if kind.has_options() { row.choices(property) } else { Vec::new() };
    let tags = if kind == Kind::Page {
        let names = row.pages(property).len();
        let text = row.text(property);
        // One title can have a comma in it, so several are only split where that is certain.
        let titles: Vec<&str> = if names == 1 { vec![&text] } else { text.split(", ").collect() };
        titles
            .iter()
            .filter(|title| !title.is_empty())
            .map(|title| DbTag { name: SharedString::from(*title), ..Default::default() })
            .collect()
    } else if kind == Kind::Relation {
        let titles = row.relation_titles(property).into_iter();
        titles.map(|title| DbTag { name: title.into(), ..Default::default() }).collect()
    } else {
        let tag = |c: &&database::Choice| DbTag {
            name: (&c.name).into(),
            tint: c.tint,
            ..Default::default()
        };
        chosen.iter().map(tag).collect()
    };
    let marks = if kind.has_options() {
        property.options.iter().map(|o| chosen.iter().any(|c| c.id == o.id)).collect()
    } else {
        Vec::new()
    };
    let runs = if kind == Kind::Rich { row.runs(property) } else { Vec::new() };
    let runs = runs.into_iter().map(|run| DbRun {
        // One line in the cell, and spaces at the end of a piece must keep their width.
        text: run.text.replace('\n', " ").replace(' ', "\u{a0}").into(),
        bold: run.bold,
        italic: run.italic,
        underline: run.underline || !run.link.is_empty(),
        strike: run.strike,
        code: run.code,
    });
    let files = if kind.has_files() { row.pictures(property) } else { Vec::new() };
    let first = files.first().filter(|_| kind == Kind::Picture).and_then(|(file, _)| picture(file));
    let names = files.iter().map(|(file, name)| DbTag {
        name: SharedString::from(*name),
        file: SharedString::from(*file),
        tint: 0,
    });
    let tags = if kind.has_files() { names.collect() } else { tags };
    let part = if kind == Kind::Progress { row.number(property) } else { None };
    let when = row.when(property);
    let when = when.map(|when| DbWhen {
        time: when.time.map(database::show_time).unwrap_or_default().into(),
        end: when.end,
        end_time: when.end_time.map(database::show_time).unwrap_or_default().into(),
        remind: when.remind.unwrap_or(-1),
    });
    let label = property.setting("label");
    let shown = match kind {
        Kind::Button if label.is_empty() => property.name.clone(),
        Kind::Button => label.to_string(),
        _ => row.shown(property),
    };
    DbCell {
        text: shown.into(),
        raw: row.text(property).into(),
        when: when.unwrap_or(DbWhen { remind: -1, ..Default::default() }),
        on: kind == Kind::Check && row.is_checked(property),
        date: if kind.is_date() { row.date(property) } else { 0 },
        part: part.unwrap_or(0.0) as f32 / 100.0,
        has_picture: first.is_some(),
        picture: first.unwrap_or_default(),
        tags: sync(old.as_ref().map(|cell| &cell.tags), tags),
        marks: sync(old.as_ref().map(|cell| &cell.marks), marks),
        runs: sync(old.as_ref().map(|cell| &cell.runs), runs.collect()),
    }
}

/// `2026-12-26` to 20261226.
fn date_number(text: &str) -> i32 {
    text.replace('-', "").parse().unwrap_or(0)
}

/// Such as 20261226.
pub fn today() -> i32 {
    database::today()
}

// ---- questions ----

/// The questions of the pickers, which the fields of an entry's page ask too.
pub fn look_up(db: &Database, name: &str, a: f32, text: &str) -> Option<i32> {
    let place = |at: Option<usize>| at.map_or(-1, |at| at as i32);
    Some(match name {
        // The place of the option of property number `a` with this name, or -1.
        "option-named" => {
            let wanted = text.trim().to_lowercase();
            let property = db.properties.get(a as usize);
            place(property.and_then(|p| {
                p.options.iter().position(|option| option.name.to_lowercase() == wanted)
            }))
        }
        // Fills `found` with the rows that a relation can lead to: "row property text".
        "relatable" => {
            let mut parts = text.splitn(3, ' ');
            let mut number = || parts.next().and_then(|n| n.parse::<i32>().ok()).unwrap_or(0);
            let (row, property) = (number(), number());
            let known = db.property(property);
            let rows = if known.is_some_and(|p| p.is_computed()) {
                Vec::new()
            } else {
                db.relatable(row, property, parts.next().unwrap_or(""), 8)
            };
            let rows: Vec<DbOption> =
                rows.into_iter().map(|(id, name, has)| DbOption { id, name: name.into(), tint: has as i32 }).collect();
            let count = rows.len();
            FOUND.with(|found| sync(Some(found), rows));
            count as i32
        }
        // Fills `found` with pages whose title has this text.
        "pages" => {
            let pages = database::find_pages(text, 8).into_iter();
            let pages = pages.map(|(at, name)| DbOption { id: at as i32, name: name.into(), tint: 0 });
            let pages: Vec<DbOption> = pages.collect();
            let count = pages.len();
            FOUND.with(|found| sync(Some(found), pages));
            count as i32
        }
        _ => return None,
    })
}

/// Questions from the screen. They change nothing in the data. Ids and dates come as text: `a` and
/// `b` cannot hold large numbers exactly.
pub fn ask(view: &DatabaseView, name: &str, a: f32, b: f32, text: &str) -> i32 {
    let Some(shared) = shared_of(view) else { return 0 };
    let laid = shared.laid();
    if let Some(answer) = look_up(&laid.db, name, a, text) {
        return answer;
    }
    let id = || text.parse::<i32>().unwrap_or(0);
    match name {
        // The screen shows the part from `a`, `b` high.
        "near" => {
            shared.look_at(a, b);
            0
        }
        // The timeline shows the days from `a` to `b`.
        "days" => {
            shared.name_days(a as i32, b as i32);
            0
        }
        // The place of the property at this distance from the left.
        "col-at" => last(view.props.iter().map(|p| p.x), a),
        // The place of the row at this height, or -1.
        "y-at" => {
            let after = laid.lines.partition_point(|line| line.2 <= a);
            place(after.checked_sub(1).filter(|at| laid.lines[*at].2 + laid.line_h() > a))
        }
        // The place that a row gets when it is let go at this height.
        "drop-at" => laid.lines.partition_point(|line| line.2 + laid.line_h() / 2.0 < a) as i32,
        // In the gallery: the place of the tile above (`b` -1) or below (`b` 1) number `a`.
        "tile-step" => {
            let Some((_, _, y)) = laid.lines.get(a as usize) else { return -1 };
            let line = |y: f32| {
                let start = laid.lines.partition_point(|line| line.2 < y);
                (start, laid.lines.partition_point(|line| line.2 <= y))
            };
            let (start, end) = line(*y);
            let next = if b < 0.0 { start.checked_sub(1) } else { Some(end) };
            place(next.and_then(|at| laid.lines.get(at)).map(|(_, _, y)| {
                let (first, end) = line(*y);
                (first + a as usize - start).min(end - 1)
            }))
        }
        // In the gallery: how far from the left tile number `a` is.
        "tile-x" => {
            let at = (a.max(0.0) as usize).min(laid.lines.len());
            let first = laid.lines.get(at).map_or(at, |(_, _, y)| {
                laid.lines[..at].partition_point(|line| line.2 < *y)
            });
            ((at - first) as f32 * (laid.tiles.w + TILE_GAP)) as i32
        }
        // In the gallery: where a tile goes when it is let go here.
        "tile-drop" => {
            let tiles = laid.tiles;
            let line = laid.lines.partition_point(|line| line.2 + tiles.h + TILE_GAP / 2.0 < b);
            let Some((_, _, y)) = laid.lines.get(line) else { return laid.lines.len() as i32 };
            let end = laid.lines.partition_point(|line| line.2 <= *y);
            let column = ((a / (tiles.w + TILE_GAP)).round().max(0.0)) as usize;
            (line + column).min(end) as i32
        }
        // The group of the table that this height belongs to.
        "head-at" => {
            let above = view.heads.iter().filter(|head| head.y <= a).last();
            above.or_else(|| view.heads.row_data(0)).map_or(0, |head| head.id)
        }
        // The place of a row or a property by its id, or -1.
        "row-at" => {
            let id = id();
            place(laid.lines.iter().position(|line| laid.db.rows[line.0].id == id))
        }
        "any-at" => place(laid.db.row_at(id())),
        "prop-at" => place(view.all_props.iter().position(|p| p.id == id())),
        // Whether a pressed key types something. Slint gives the others private characters.
        "printable" => {
            let types = |c: char| !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c);
            (!text.is_empty() && text.chars().all(types)) as i32
        }
        "is-grid" => is_grid(text) as i32,
        // In group number `a`, the place a card gets when it is let go at height `b`.
        "card-at" => laid.groups.get(a as usize).map_or(0, |group| {
            group.cards.partition_point(|card| card.y + card.h / 2.0 < b) as i32
        }),
        // Fills `choices` with what the setting number `a` of a property can be.
        "choices" => {
            let Some(property) = laid.db.property(id()) else { return 0 };
            let setting = laid.db.settings(property).into_iter().nth(a as usize);
            let choices: Vec<DbChoice> = setting
                .into_iter()
                .flat_map(|setting| {
                    let now = setting.value;
                    setting.choices.into_iter().map(move |(value, name)| {
                        DbChoice { on: name == now, value: value.into(), name: name.into() }
                    })
                })
                .collect();
            let count = choices.len();
            CHOICES.with(|found| sync(Some(found), choices));
            count as i32
        }
        // Fills `found` with the databases that have this text in their name.
        "databases" => {
            let wanted = text.trim().to_lowercase();
            let all = compute::all_shelved().into_iter().enumerate();
            let found = all.filter(|(_, (_, name))| name.to_lowercase().contains(&wanted));
            show_found(found.map(|(at, (_, name))| (at as i32, name)).take(8).collect());
            0
        }
        // Bytes to characters, for the selection in a formatted cell.
        "chars" => {
            let end = (0..=(a.max(0.0) as usize).min(text.len()))
                .rev()
                .find(|end| text.is_char_boundary(*end));
            text[..end.unwrap_or(0)].chars().count() as i32
        }
        // ---- the calendar ----
        // Shows the month or week of this day. 0: today.
        "calendar" => {
            shared.day.set(id());
            shared.show_near();
            0
        }
        // The day one month or week on.
        "turn" => {
            let day = if id() > 0 { id() } else { database::today() };
            if laid.db.view().week {
                return add_days(day, 7 * a as i32);
            }
            let month = day / 10_000 * 12 + day / 100 % 100 - 1 + a as i32;
            let (year, month) = (month.div_euclid(12), month.rem_euclid(12) + 1);
            year * 10_000 + month * 100 + (day % 100).min(days_in_month(year, month))
        }
        "add-days" => add_days(id(), a as i32),
        // Fills `day-entries` with all entries of a day.
        "day" => {
            let rows = laid.days.get(&id()).map(Vec::as_slice).unwrap_or_default();
            let entries: Vec<DbEntry> = rows.iter().take(100).map(|at| laid.entry(*at)).collect();
            let count = entries.len();
            DAY.with(|day| sync(Some(day), entries));
            count as i32
        }
        _ => 0,
    }
}

thread_local! {
    /// The pages that a picker shows. Only one can be open.
    static FOUND: ModelRc<DbOption> = ModelRc::new(VecModel::default());
    static CHOICES: ModelRc<DbChoice> = ModelRc::new(VecModel::default());
    /// The entries of the day whose list is open.
    static DAY: ModelRc<DbEntry> = ModelRc::new(VecModel::default());
}

/// Once at the start: hands the lists above to the screen, and the clock to the model.
pub fn start(app: &crate::ui::App) {
    use slint::ComponentHandle;
    let lists = app.global::<crate::ui::DbLists>();
    FOUND.with(|found| lists.set_found(found.clone()));
    DAY.with(|day| lists.set_day(day.clone()));
    CHOICES.with(|choices| lists.set_choices(choices.clone()));
    crate::database_files::start_clock();
    crate::database_files::start_reminders();
}

fn place(found: Option<usize>) -> i32 {
    found.map_or(-1, |place| place as i32)
}

/// Like `sync`, for things that have an id and that the screen may move: those that stay keep
/// their place on the screen, and glide from there to the new one.
fn sync_by<T: Clone + PartialEq + 'static>(
    old: Option<&ModelRc<T>>,
    new: Vec<T>,
    id: fn(&T) -> i32,
) -> ModelRc<T> {
    let model = old.and_then(|old| old.as_any().downcast_ref::<VecModel<T>>());
    let (Some(old), Some(model)) = (old, model) else {
        return ModelRc::new(VecModel::from(new));
    };
    bring_in_line(model, new, id);
    old.clone()
}

/// Makes `model` equal to `new`. Each key must be there only once.
fn bring_in_line<T: Clone + PartialEq + 'static, K: PartialEq + Eq + std::hash::Hash>(
    model: &VecModel<T>,
    new: Vec<T>,
    key: impl Fn(&T) -> K,
) {
    let keys: HashSet<K> = new.iter().map(&key).collect();
    for i in (0..model.row_count()).rev() {
        if model.row_data(i).is_some_and(|item| !keys.contains(&key(&item))) {
            model.remove(i);
        }
    }
    let count = new.len();
    for (i, item) in new.into_iter().enumerate() {
        match model.row_data(i) {
            Some(before) if before == item => {}
            Some(before) if key(&before) == key(&item) => model.set_row_data(i, item),
            _ => {
                let later = (i + 1..model.row_count())
                    .find(|j| model.row_data(*j).is_some_and(|other| key(&other) == key(&item)));
                if let Some(j) = later {
                    model.remove(j);
                }
                model.insert(i, item);
            }
        }
    }
    while model.row_count() > count {
        model.remove(model.row_count() - 1);
    }
}
