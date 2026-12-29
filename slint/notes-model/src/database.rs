//! The database: rows with typed properties, seen as a table, a board or a calendar. No screen code.
//!
//! ```json
//! { "name": "Tasks", "next": 20, "active": 0,
//!   "properties": [{ "id": 1, "name": "Name", "type": "title", "width": 280 },
//!                  { "id": 2, "name": "Status", "type": "select",
//!                    "options": [{ "id": 3, "name": "To do", "tint": 1 }] }],
//!   "rows": [{ "id": 9, "cells": { "1": "Buy fleece", "2": 3 } }],
//!   "views": [{ "type": "table", "sorts": [{ "property": 1, "down": false }], "any": false,
//!               "rules": [{ "property": 2, "op": "is", "value": 3 }] },
//!             { "type": "board", "group": 2 }] }
//! ```
//!
//! Ids are positive, chosen at random and never used twice in one database. A database can be
//! changed on two devices at once, so counting up would give two things the same id. The order of
//! `rows` is the order the user gave them.
//!
//! An empty cell is not stored. A cell holds, by type: text and link a string;
//! number and progress (0 to 100) a number; select an option id, multi-select a list of them; date
//! `YYYY-MM-DD`; checkbox true; picture `[{"file": "3.png", "name": "x.png"}]`; rich-text a list of
//! spans like the "text" of a block; page a list of page ids. Created and edited time have no cell:
//! a row has `created` and `edited`, in milliseconds since 1970, UTC.
//!
//! A row's `kept` holds, by property id and type name, what a cell was before its type changed.
//! The type may be changed back, and then the value is there again.

pub mod chart;
mod clock;
pub mod compute;
mod csv;
pub mod formula;
mod rich;
mod settings;
pub mod stages;
mod totals;
mod when;

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;
use std::sync::LazyLock;

use serde_json::{Map, Value, json};

use crate::table::{Change, Step};
pub use clock::{add_days, days_between, days_in_month, set_offset, today, weekday};
pub use csv::{from_csv, to_csv};
pub use rich::{Run, runs};
pub use settings::Setting;
pub use totals::Total;
pub use when::{When, parse_time, show_time};

pub const MIN_WIDTH: f32 = 80.0;
pub const MAX_WIDTH: f32 = 800.0;
const TITLE_WIDTH: f32 = 280.0;
const WIDTH: f32 = 180.0;
const TINTS: i32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Kind {
    Title,
    Text,
    Number,
    Select,
    Multi,
    Date,
    Check,
    Progress,
    Link,
    Created,
    Edited,
    Picture,
    Rich,
    Page,
    Status,
    Email,
    Phone,
    Files,
    /// A number that every row gets once.
    Id,
    Formula,
    /// Rows of this or another database.
    Relation,
    /// Something worked out from the rows of a relation.
    Rollup,
    Person,
    Button,
}

impl Kind {
    pub const ALL: [(Kind, &'static str); 24] = [
        (Kind::Title, "title"),
        (Kind::Text, "text"),
        (Kind::Number, "number"),
        (Kind::Select, "select"),
        (Kind::Multi, "multi-select"),
        (Kind::Date, "date"),
        (Kind::Check, "checkbox"),
        (Kind::Progress, "progress"),
        (Kind::Link, "link"),
        (Kind::Created, "created-time"),
        (Kind::Edited, "edited-time"),
        (Kind::Picture, "picture"),
        (Kind::Rich, "rich-text"),
        (Kind::Page, "page"),
        (Kind::Status, "status"),
        (Kind::Email, "email"),
        (Kind::Phone, "phone"),
        (Kind::Files, "files"),
        (Kind::Id, "id"),
        (Kind::Formula, "formula"),
        (Kind::Relation, "relation"),
        (Kind::Rollup, "rollup"),
        (Kind::Person, "person"),
        (Kind::Button, "button"),
    ];

    fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.iter().find(|(_, n)| *n == name).map(|(kind, _)| *kind)
    }

    fn from_number(number: i32) -> Option<Kind> {
        Kind::ALL.iter().find(|(kind, _)| *kind as i32 == number).map(|(kind, _)| *kind)
    }

    fn name(self) -> &'static str {
        Kind::ALL[self as usize].1
    }

    /// Whether a card can be dragged from one group to another.
    pub fn can_group(self) -> bool {
        matches!(self, Kind::Check) || self.has_options()
    }

    pub fn has_options(self) -> bool {
        matches!(self, Kind::Select | Kind::Multi | Kind::Status | Kind::Person)
    }

    /// Several options in one cell.
    pub fn is_multi(self) -> bool {
        matches!(self, Kind::Multi | Kind::Person)
    }

    /// Pictures or other files.
    pub fn has_files(self) -> bool {
        matches!(self, Kind::Picture | Kind::Files)
    }

    /// Whether its numbers can be added up.
    pub fn can_add(self) -> bool {
        self.is_number() || matches!(self, Kind::Formula | Kind::Rollup)
    }

    pub fn is_number(self) -> bool {
        matches!(self, Kind::Number | Kind::Progress)
    }

    pub fn is_date(self) -> bool {
        matches!(self, Kind::Date | Kind::Created | Kind::Edited)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub id: i32,
    pub name: String,
    /// 1 to 8.
    pub tint: i32,
    /// Of a stage: 1 to do, 2 in progress, 3 done. 0: nobody said. See stages.rs.
    pub level: i32,
    /// Of a stage: the most cards it should have at a time. 0: any.
    pub most: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    pub id: i32,
    pub name: String,
    pub kind: Kind,
    pub options: Vec<Choice>,
    pub width: f32,
    /// A type from a later version. It is shown as text and written back by its own name.
    later_type: Option<String>,
    rest: Map<String, Value>,
}

#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: i32,
    /// Milliseconds since 1970, UTC. 0: not known.
    pub created: i64,
    pub edited: i64,
    /// By property id.
    cells: Map<String, Value>,
    /// By property id, then by type name: the values from before a change of type.
    kept: Map<String, Value>,
    /// Formulas and what else is worked out: see compute.rs. Not in the file.
    computed: Map<String, Value>,
    /// Has the row's own page, if it has one.
    rest: Map<String, Value>,
}

/// Without what is worked out: that follows from the rest.
impl PartialEq for Row {
    fn eq(&self, other: &Row) -> bool {
        (self.id, self.created, self.edited) == (other.id, other.created, other.edited)
            && self.cells == other.cells
            && self.kept == other.kept
            && self.rest == other.rest
    }
}

/// New rows can start as a copy of this one.
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub id: i32,
    pub name: String,
    cells: Map<String, Value>,
    rest: Map<String, Value>,
}

impl Template {
    /// How often it makes a row by itself: 0 never, 1 every day, 2 every week, 3 every month.
    pub fn every(&self) -> i32 {
        number(self.rest.get("every")).clamp(0, 3)
    }

    /// The day of its next row.
    fn due(&self) -> i32 {
        number(self.rest.get("due"))
    }

    fn next_after(&self, day: i32) -> i32 {
        match self.every() {
            1 => add_days(day, 1),
            2 => add_days(day, 7),
            _ => {
                // The day it started on, or the last one of a shorter month.
                let wanted = match number(self.rest.get("day")) {
                    known @ 1..=31 => known,
                    _ => day % 100,
                };
                let (year, month) = (day / 10_000, day / 100 % 100);
                let first = if month == 12 { (year + 1) * 10_000 + 100 } else { (year * 100 + month + 1) * 100 };
                (1..=wanted).rev().map(|day| first + day).find(|day| valid_date(*day)).unwrap_or(first + 1)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sort {
    pub property: i32,
    pub down: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub property: i32,
    pub op: Op,
    /// Null until the user fills it in. Such a rule does nothing.
    pub value: Value,
    /// The `RuleGroup` it is in, or 0.
    pub group: i32,
}

/// Rules that are joined with each other first, and then count as one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleGroup {
    pub id: i32,
    pub any: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ViewKind {
    Table,
    Board,
    Calendar,
    Gallery,
    List,
    Chart,
    Timeline,
    /// Questions that make a row.
    Form,
    /// One wide card under the other.
    Feed,
}

/// Which picture a gallery card shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    /// The cover of the row's page, or else its first picture cell, or the first picture in its page.
    Auto,
    None,
    /// The cells of this property.
    Property(i32),
}

impl ViewKind {
    const ALL: [(ViewKind, &'static str); 9] = [
        (ViewKind::Table, "table"),
        (ViewKind::Board, "board"),
        (ViewKind::Calendar, "calendar"),
        (ViewKind::Gallery, "gallery"),
        (ViewKind::List, "list"),
        (ViewKind::Chart, "chart"),
        (ViewKind::Timeline, "timeline"),
        (ViewKind::Form, "form"),
        (ViewKind::Feed, "feed"),
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// 0 in files from before views had one. Then the first view of a kind is meant.
    pub id: i32,
    pub kind: ViewKind,
    pub name: String,
    /// In the same form as the icon of a page. Empty: the icon of its kind.
    pub icon: String,
    /// Cards of a gallery: 0 small, 1 medium, 2 large.
    pub size: i32,
    pub cover: Cover,
    /// The whole picture is shown, and not cut to fill the card.
    pub fit: bool,
    pub sorts: Vec<Sort>,
    /// One matching rule is enough; otherwise all of them have to match.
    pub any: bool,
    pub rules: Vec<Rule>,
    pub rule_groups: Vec<RuleGroup>,
    /// Rules from a later version. They do nothing here and stay in the file.
    later_rules: Vec<Value>,
    /// Properties that this view does not show.
    pub hidden: Vec<i32>,
    /// What the line under the table works out, by property.
    pub totals: Vec<(i32, Total)>,
    /// Groups of the table that are folded.
    pub folded: Vec<i32>,
    /// The property the groups come from. 0: none was chosen.
    group: i32,
    /// The date the calendar goes by. 0: the first one there is.
    date: i32,
    /// The calendar shows one week.
    pub week: bool,
    rest: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Database {
    /// The lasting name of its block, or "". Not in its own data.
    uid: String,
    pub name: String,
    /// The id that the next new row, property or option gets.
    pub next: i32,
    /// What `next` was worked out from: see `free_id`.
    seed: i32,
    pub active: usize,
    /// The first one is the title, and the only title.
    pub properties: Vec<Property>,
    /// Shared, so that a copy of the database for one edit costs next to nothing.
    pub rows: Vec<Rc<Row>>,
    /// At least one.
    pub views: Vec<View>,
    /// Views from a later version, written back as they were.
    later_views: Vec<Value>,
    pub templates: Vec<Template>,
    rest: Map<String, Value>,
}

/// A row as it stands under others. See `Database::tree`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Branch {
    /// Its place in `Database::rows`.
    pub row: usize,
    pub depth: i32,
    /// Others stand under it.
    pub parent: bool,
    pub closed: bool,
}

/// One column of the board. For a checkbox, 0 is off and 1 is on; otherwise it is the option's
/// id, and 0 for rows without one.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub id: i32,
    pub name: String,
    pub tint: i32,
    /// Places in `Database::rows`.
    pub rows: Vec<usize>,
}

macro_rules! ops {
    ($($op:ident $name:literal $label:literal,)*) => {
        /// What a filter rule compares with.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Op { $($op),* }

        impl Op {
            fn name(self) -> &'static str { match self { $(Op::$op => $name),* } }
            pub fn label(self) -> &'static str { match self { $(Op::$op => $label),* } }
        }
    };
}

ops! {
    Contains "contains" "contains",
    Lacks "lacks" "does not contain",
    Is "is" "is",
    IsNot "is-not" "is not",
    Starts "starts" "starts with",
    Ends "ends" "ends with",
    More "more" "is more than",
    Less "less" "is less than",
    AtLeast "at-least" "is at least",
    AtMost "at-most" "is at most",
    Before "before" "is before",
    After "after" "is after",
    Has "has" "has",
    HasNot "has-not" "does not have",
    Checked "checked" "is checked",
    Unchecked "unchecked" "is not checked",
    Empty "empty" "is empty",
    NotEmpty "not-empty" "is not empty",
    Today "today" "is today",
    Past "past" "is before today",
    Week "next-week" "is in the next 7 days",
}

impl Op {
    pub fn of(kind: Kind) -> &'static [Op] {
        use Op::*;
        match kind {
            Kind::Title | Kind::Text | Kind::Link | Kind::Rich | Kind::Email | Kind::Phone => {
                &[Contains, Lacks, Is, IsNot, Starts, Ends, Empty, NotEmpty]
            }
            Kind::Formula | Kind::Rollup => {
                &[Contains, Lacks, Is, IsNot, More, Less, Starts, Ends, Empty, NotEmpty]
            }
            Kind::Id => &[Is, IsNot, More, Less, AtLeast, AtMost],
            Kind::Number | Kind::Progress => &[Is, IsNot, More, Less, AtLeast, AtMost, Empty, NotEmpty],
            Kind::Select | Kind::Status => &[Is, IsNot, Empty, NotEmpty],
            Kind::Multi | Kind::Person => &[Has, HasNot, Empty, NotEmpty],
            Kind::Date => &[Is, Before, After, Today, Past, Week, Empty, NotEmpty],
            Kind::Created | Kind::Edited => &[Is, Before, After, Today, Past],
            Kind::Check => &[Checked, Unchecked],
            Kind::Picture | Kind::Files | Kind::Button => &[NotEmpty, Empty],
            Kind::Page | Kind::Relation => &[Contains, Lacks, Empty, NotEmpty],
        }
    }

    pub fn needs_value(self) -> bool {
        use Op::*;
        !matches!(self, Checked | Unchecked | Empty | NotEmpty | Today | Past | Week)
    }
}

// ---- reading and writing ----

fn object(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn take_list(map: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match map.remove(key) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

fn take_map(map: &mut Map<String, Value>, key: &str) -> Map<String, Value> {
    match map.remove(key) {
        Some(Value::Object(inner)) => inner,
        _ => Map::new(),
    }
}

fn take_text(map: &mut Map<String, Value>, key: &str) -> Option<String> {
    match map.remove(key) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    }
}

fn number(value: Option<&Value>) -> i32 {
    value.and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok()).unwrap_or(0)
}

/// An id, or 0. The limit leaves room to count on.
fn id_in(value: Option<&Value>) -> i32 {
    Some(number(value)).filter(|id| (1..1_000_000_000).contains(id)).unwrap_or(0)
}

thread_local! {
    /// Id and title of every page, for cells that lead to one.
    static PAGES: RefCell<Vec<(Value, String)>> = const { RefCell::new(Vec::new()) };
}

/// The pages a cell can lead to, by the ids that page links use.
pub fn set_pages(pages: Vec<(Value, String)>) {
    PAGES.set(pages);
}

/// The pages whose title has `text` in it, for the picker. Also their places in the list.
pub fn find_pages(text: &str, most: usize) -> Vec<(usize, String)> {
    let wanted = text.trim().to_lowercase();
    PAGES.with_borrow(|pages| {
        let fits = pages.iter().enumerate().filter(|(_, p)| p.1.to_lowercase().contains(&wanted));
        fits.take(most).map(|(i, page)| (i, page.1.clone())).collect()
    })
}

/// An id that is not in use. The same `seed` gives the same one until the program ends, so
/// everybody who reads a database agrees on the next id. Other devices and later starts get
/// others, because the hash has random keys.
fn free_id(seed: i32, used: impl Fn(i32) -> bool) -> i32 {
    static KEYS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let ids = (0u32..).map(|turn| (KEYS.hash_one((seed, turn)) % 999_999_999) as i32 + 1);
    // `ids` never ends, and a database is far too small to use them all.
    ids.into_iter().find(|id| *id != seed && !used(*id)).unwrap_or(1)
}

/// Hands out ids: the one asked for if it is free, or else a new one.
struct Ids {
    used: HashSet<i32>,
    /// Every id in the data, so that a repaired one cannot clash with one that comes later.
    all: HashSet<i32>,
    seed: i32,
}

impl Ids {
    fn claim(&mut self, wish: i32) -> i32 {
        let id = if wish > 0 && !self.used.contains(&wish) {
            wish
        } else {
            self.seed = free_id(self.seed, |id| self.used.contains(&id) || self.all.contains(&id));
            self.seed
        };
        self.used.insert(id);
        id
    }
}

fn collect_ids(value: &Value, out: &mut HashSet<i32>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_ids(item, out)),
        Value::Object(map) => {
            out.insert(id_in(map.get("id")));
            map.values().for_each(|item| collect_ids(item, out));
        }
        _ => {}
    }
}

impl Database {
    /// Never fails: what is missing or damaged is filled in.
    pub fn read(data: &Value) -> Database {
        Database::read_as("", data)
    }

    /// `uid` is the block's, which relations know a database by.
    pub fn read_as(uid: &str, data: &Value) -> Database {
        let mut db = match data.get("source").and_then(Value::as_str) {
            Some(source) => Database::read_linked(uid, source, data),
            None => Database::read_only(uid, data),
        };
        db.compute();
        db
    }

    /// Views of its own on the rows of another database. If that one is not here, there is
    /// nothing to show, and nothing can be changed: see `change`.
    fn read_linked(uid: &str, source: &str, data: &Value) -> Database {
        let mut rest = object(data);
        let Some(from) = compute::on_shelf(source) else {
            let mut db = Database::read_only(uid, &Value::Null);
            db.rest = rest;
            return db;
        };
        let mut db = (*from).clone();
        let active = number(rest.remove("active").as_ref());
        (db.views, db.later_views) = read_views(&mut rest, &db.properties);
        db.active = usize::try_from(active).unwrap_or(0).min(db.views.len() - 1);
        db.rest = rest;
        db.next = free_id(db.seed, |id| db.has_id(id));
        db
    }

    /// It should show another database, and that one is not here.
    pub fn is_source_lost(&self) -> bool {
        self.rest.get("source").and_then(Value::as_str).is_some_and(|uid| compute::on_shelf(uid).is_none())
    }

    /// The columns, rows and name of this linked database, put into the data of its source.
    /// `None`: they are the same as in `before`.
    pub fn into_source(&self, before: &Database, source: &Value) -> Option<Value> {
        let same = self.name == before.name
            && self.seed == before.seed
            && self.properties == before.properties
            && self.rows == before.rows
            && self.templates == before.templates;
        if same || !self.is_linked() {
            return None;
        }
        let mut new = self.whole_value();
        let mut map = object(source);
        for key in ["name", "next", "properties", "rows", "templates"] {
            match new.get_mut(key) {
                Some(value) => drop(map.insert(key.into(), value.take())),
                None => drop(map.remove(key)),
            }
        }
        Some(Value::Object(map))
    }

    /// Without what is worked out.
    fn read_only(uid: &str, data: &Value) -> Database {
        let mut rest = object(data);
        let seed = id_in(rest.remove("next").as_ref());
        let mut ids = Ids { used: HashSet::new(), all: HashSet::new(), seed };
        collect_ids(data, &mut ids.all);
        let name = take_text(&mut rest, "name").unwrap_or_default();
        let active = number(rest.remove("active").as_ref());

        let mut properties: Vec<Property> = take_list(&mut rest, "properties")
            .iter()
            .filter(|value| value.is_object())
            .map(|value| read_property(value, &mut ids))
            .collect();
        match properties.iter().position(|p| p.kind == Kind::Title) {
            Some(at) => {
                let title = properties.remove(at);
                properties.insert(0, title);
            }
            None => properties.insert(0, Property::new(ids.claim(0), "Name", Kind::Title)),
        }
        for extra in &mut properties[1..] {
            if extra.kind == Kind::Title {
                extra.kind = Kind::Text;
            }
        }

        let rows = take_list(&mut rest, "rows")
            .iter()
            .filter(|value| value.is_object())
            .map(|value| {
                let mut rest = object(value);
                let id = ids.claim(id_in(rest.remove("id").as_ref()));
                let time = |value: Option<Value>| value.and_then(|v| v.as_i64()).unwrap_or(0);
                Rc::new(Row {
                    id,
                    created: time(rest.remove("created")),
                    edited: time(rest.remove("edited")),
                    cells: take_map(&mut rest, "cells"),
                    kept: take_map(&mut rest, "kept"),
                    computed: Map::new(),
                    rest,
                })
            })
            .collect();
        let templates = take_list(&mut rest, "templates")
            .iter()
            .filter(|value| value.is_object())
            .map(|value| {
                let mut rest = object(value);
                Template {
                    id: ids.claim(id_in(rest.remove("id").as_ref())),
                    name: take_text(&mut rest, "name").unwrap_or_default(),
                    cells: take_map(&mut rest, "cells"),
                    rest,
                }
            })
            .collect();

        let (views, later_views) = read_views(&mut rest, &properties);
        let active = usize::try_from(active).unwrap_or(0).min(views.len() - 1);
        // Views are not in `used`: old files have some without an id, and that is no fault.
        ids.used.extend(views.iter().map(|view| view.id).filter(|id| *id > 0));
        let seed = ids.seed;
        let next = free_id(seed, |id| ids.used.contains(&id));
        Database {
            uid: uid.to_string(),
            name,
            next,
            seed,
            active,
            properties,
            rows,
            views,
            later_views,
            templates,
            rest,
        }
    }

    pub fn to_value(&self) -> Value {
        if !self.is_linked() {
            return self.whole_value();
        }
        let mut map = self.rest.clone();
        // While the source is not here, `rest` has the views as they were.
        if !self.is_source_lost() {
            let later = self.later_views.iter().cloned();
            map.insert("active".into(), json!(self.active));
            map.insert("views".into(), self.views.iter().map(View::to_value).chain(later).collect());
        }
        Value::Object(map)
    }

    fn whole_value(&self) -> Value {
        let mut map = self.rest.clone();
        map.insert("name".into(), json!(self.name));
        map.insert("next".into(), json!(self.seed));
        map.insert("active".into(), json!(self.active));
        map.insert("properties".into(), self.properties.iter().map(Property::to_value).collect());
        let rows = self.rows.iter().map(|row| {
            let mut map = row.rest.clone();
            map.insert("id".into(), json!(row.id));
            map.insert("cells".into(), Value::Object(row.cells.clone()));
            for (name, time) in [("created", row.created), ("edited", row.edited)] {
                if time != 0 {
                    map.insert(name.into(), json!(time));
                }
            }
            if !row.kept.is_empty() {
                map.insert("kept".into(), Value::Object(row.kept.clone()));
            }
            Value::Object(map)
        });
        map.insert("rows".into(), rows.collect());
        let later = self.later_views.iter().cloned();
        map.insert("views".into(), self.views.iter().map(View::to_value).chain(later).collect());
        if !self.templates.is_empty() {
            let templates = self.templates.iter().map(|template| {
                let mut map = template.rest.clone();
                map.insert("id".into(), json!(template.id));
                map.insert("name".into(), json!(template.name));
                map.insert("cells".into(), Value::Object(template.cells.clone()));
                Value::Object(map)
            });
            map.insert("templates".into(), templates.collect());
        }
        Value::Object(map)
    }

    fn claim(&mut self) -> i32 {
        self.seed = self.next;
        self.next = free_id(self.seed, |id| self.has_id(id));
        self.seed
    }

    /// Whether a template should have made a row by this day.
    pub fn has_due(&self, today: i32) -> bool {
        valid_date(today) && self.templates.iter().any(|t| t.every() > 0 && t.due() <= today)
    }

    fn has_id(&self, id: i32) -> bool {
        self.rows.iter().any(|row| row.id == id)
            || self.properties.iter().any(|p| p.id == id || p.options.iter().any(|o| o.id == id))
            || self.templates.iter().any(|template| template.id == id)
            || self.views.iter().any(|view| view.id == id)
    }

    pub fn identity(&self) -> &str {
        &self.uid
    }

    /// Shows the rows of another database and has none itself.
    pub fn is_linked(&self) -> bool {
        self.rest.get("source").is_some_and(Value::is_string)
    }

    /// Whether this is what `data` says, going by the id that new things get. See `to_value`.
    pub fn is_as_new_as(&self, data: &Value) -> bool {
        id_in(data.get("next")) == self.seed
    }

    /// The columns the open view shows, in order. The title always is.
    pub fn shown_properties(&self) -> Vec<&Property> {
        let hidden = &self.view().hidden;
        let shown = |p: &&Property| p.kind == Kind::Title || !hidden.contains(&p.id);
        self.properties.iter().filter(shown).collect()
    }

    /// The date the calendar goes by, chosen or guessed.
    pub fn date_property(&self) -> Option<&Property> {
        self.property(self.view().date)
            .filter(|p| p.kind.is_date())
            .or_else(|| self.properties.iter().find(|p| p.kind == Kind::Date))
            .or_else(|| self.properties.iter().find(|p| p.kind.is_date()))
    }

    pub fn property(&self, id: i32) -> Option<&Property> {
        self.properties.iter().find(|p| p.id == id)
    }

    fn property_mut(&mut self, id: i32) -> Option<&mut Property> {
        self.properties.iter_mut().find(|p| p.id == id)
    }

    /// The row, ready to be changed.
    fn row_mut(&mut self, at: usize) -> &mut Row {
        Rc::make_mut(&mut self.rows[at])
    }

    pub fn row_at(&self, id: i32) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id)
    }

    pub fn view(&self) -> &View {
        &self.views[self.active]
    }

    fn view_mut(&mut self) -> &mut View {
        &mut self.views[self.active]
    }

    /// The property that makes the groups: in a table only if one was chosen, on a board chosen or
    /// guessed.
    pub fn group_property(&self) -> Option<&Property> {
        let chosen = self.view().group;
        if self.view().kind == ViewKind::Chart {
            let chosen = self.property(chosen).filter(|p| p.kind != Kind::Picture);
            return chosen.or_else(|| self.guess_chart_group());
        }
        if self.view().kind != ViewKind::Board {
            return self.property(chosen).filter(|p| p.kind != Kind::Picture);
        }
        let of = |kind| self.properties.iter().find(|p| p.kind == kind);
        self.property(chosen)
            .filter(|p| p.kind.can_group())
            .or_else(|| of(Kind::Status))
            .or_else(|| of(Kind::Select))
            .or_else(|| of(Kind::Multi))
            .or_else(|| of(Kind::Check))
    }

    /// Some row stands under another one.
    pub fn has_tree(&self) -> bool {
        self.rows.iter().any(|row| row.parent() > 0)
    }

    /// The shown rows, each with those under it right after it. A row whose parent is not shown
    /// stands on its own. Rows under a closed one are left out.
    pub fn tree(&self, shown: &[usize]) -> Vec<Branch> {
        let ids: HashSet<i32> = shown.iter().map(|at| self.rows[*at].id).collect();
        let mut tops = Vec::new();
        let mut under: HashMap<i32, Vec<usize>> = HashMap::new();
        for at in shown {
            let row = &self.rows[*at];
            match row.parent() {
                parent if parent != row.id && ids.contains(&parent) => {
                    under.entry(parent).or_default().push(*at)
                }
                _ => tops.push(*at),
            }
        }
        let closed = self.view().closed();
        let mut out = Vec::with_capacity(shown.len());
        let mut seen = HashSet::new();
        // Rows that stand under each other in a circle have no top: the second round finds them.
        for start in tops.iter().chain(shown) {
            let mut next = vec![(*start, 0, false)];
            while let Some((at, depth, hidden)) = next.pop() {
                if !seen.insert(at) {
                    continue;
                }
                let id = self.rows[at].id;
                let below = under.get(&id).map(Vec::as_slice).unwrap_or_default();
                let shut = !below.is_empty() && closed.contains(&id);
                if !hidden {
                    out.push(Branch { row: at, depth, parent: !below.is_empty(), closed: shut });
                }
                next.extend(below.iter().rev().map(|at| (*at, depth + 1, hidden || shut)));
            }
        }
        out
    }

    /// The place of the row that a form is filling in.
    pub fn draft(&self) -> Option<usize> {
        self.rows.iter().position(|row| row.is_draft())
    }

    fn start_draft(&mut self) {
        if self.draft().is_none() {
            let id = self.claim();
            let mut row = Row { id, ..Row::default() };
            row.rest.insert("draft".into(), json!(true));
            self.rows.push(Rc::new(row));
        }
    }

    /// `row` is `above`, or stands somewhere under it.
    fn is_under(&self, row: i32, above: i32) -> bool {
        let mut at = row;
        for _ in 0..=self.rows.len() {
            if at == above {
                return true;
            }
            match self.row_at(at) {
                Some(row) if self.rows[row].parent() > 0 => at = self.rows[row].parent(),
                _ => return false,
            }
        }
        true
    }

    /// The colour of a row in the open view, or 0.
    pub fn paint(&self, row: &Row) -> i32 {
        let Some(property) = self.property(self.view().paint()) else { return 0 };
        if property.kind == Kind::Check {
            return if row.is_checked(property) { DONE_TINT } else { 0 };
        }
        row.choices(property).first().map_or(0, |choice| choice.tint)
    }

    /// The rows the open view shows, filtered and sorted.
    pub fn shown_rows(&self) -> Vec<usize> {
        let view = self.view();
        let rules: Vec<(&Rule, &Property)> = view
            .rules
            .iter()
            .filter(|rule| !rule.op.needs_value() || !rule.value.is_null())
            .filter_map(|rule| Some((rule, self.property(rule.property)?)))
            .collect();
        // Each rule on its own, and each group as one.
        let mut parts: Vec<(bool, Vec<&(&Rule, &Property)>)> = Vec::new();
        for group in &view.rule_groups {
            let inside: Vec<_> = rules.iter().filter(|(rule, _)| rule.group == group.id).collect();
            if !inside.is_empty() {
                parts.push((group.any, inside));
            }
        }
        parts.extend(rules.iter().filter(|(rule, _)| rule.group == 0).map(|one| (false, vec![one])));
        let today = today();
        let part_fits = |row: &Row, (any, rules): &(bool, Vec<&(&Rule, &Property)>)| {
            let mut answers = rules.iter().map(|(rule, property)| rule.matches(row, property, today));
            if *any { answers.any(|yes| yes) } else { answers.all(|yes| yes) }
        };
        let fits = |row: &Row| {
            let mut answers = parts.iter().map(|part| part_fits(row, part));
            if view.any && !parts.is_empty() {
                answers.any(|yes| yes)
            } else {
                answers.all(|yes| yes)
            }
        };
        // Of tasks: only what is still open, or only what is done.
        let (hides, only) = (view.hides_done(), view.shows_only_done());
        let stage = if hides || only { self.stage_property() } else { None };
        let by_stage = |row: &Row| stage.is_none_or(|property| stages::is_done_in(row, property) == only);
        let mut shown: Vec<usize> = (0..self.rows.len())
            .filter(|i| !self.rows[*i].is_draft() && by_stage(&self.rows[*i]) && fits(&self.rows[*i]))
            .collect();

        let sorts: Vec<(&Property, bool)> = view
            .sorts
            .iter()
            .filter_map(|sort| Some((self.property(sort.property)?, sort.down)))
            .collect();
        if !sorts.is_empty() {
            // The keys are worked out once: comparing needs each of them many times.
            let keys: Vec<Vec<Key>> = self
                .rows
                .iter()
                .map(|row| sorts.iter().map(|(property, _)| Key::of(row, property)).collect())
                .collect();
            shown.sort_by(|a, b| {
                keys[*a]
                    .iter()
                    .zip(&keys[*b])
                    .zip(&sorts)
                    .map(|((a, b), (_, down))| a.compare(b, *down))
                    .find(|order| order.is_ne())
                    .unwrap_or(Ordering::Equal)
            });
        }
        shown
    }

    pub fn groups(&self) -> Vec<Group> {
        self.groups_of(self.shown_rows())
    }

    /// `shown` comes from `shown_rows`.
    pub fn groups_of(&self, shown: Vec<usize>) -> Vec<Group> {
        let Some(property) = self.group_property() else {
            return vec![Group { id: 0, name: "All".into(), tint: 0, rows: shown }];
        };
        self.groups_by(property, shown)
    }

    /// The property that divides each group of a table, list or timeline once more.
    pub fn second_property(&self) -> Option<&Property> {
        let view = self.view();
        let first = self.group_property()?.id;
        let grouped = matches!(view.kind, ViewKind::Table | ViewKind::List | ViewKind::Timeline);
        let chosen = self.property(id_in(view.rest.get("then"))).filter(|p| grouped && p.id != first)?;
        Self::can_be_second(chosen.kind).then_some(chosen)
    }

    /// A row may stand only once in a group.
    fn can_be_second(kind: Kind) -> bool {
        !matches!(kind, Kind::Picture | Kind::Multi | Kind::Person)
    }

    /// The parts of a group that have rows. Their ids say which group they are in.
    pub fn parts_of(&self, group: &Group) -> Vec<Group> {
        let Some(property) = self.second_property() else { return Vec::new() };
        let mut parts = self.groups_by(property, group.rows.clone());
        parts.retain(|part| !part.rows.is_empty());
        for part in &mut parts {
            let mixed = i64::from(group.id) * 1_000_003 + i64::from(part.id);
            part.id = -2 - mixed.rem_euclid(2_000_000_011) as i32;
        }
        parts
    }

    fn groups_by(&self, property: &Property, shown: Vec<usize>) -> Vec<Group> {
        let with = |id: i32| {
            let fits = |i: &usize| self.rows[*i].is_in(property, id);
            shown.iter().copied().filter(fits).collect::<Vec<_>>()
        };
        if !property.kind.can_group() {
            return self.groups_by_value(property, &shown);
        }
        if property.kind == Kind::Check {
            let name = &property.name;
            return vec![
                Group { id: 0, name: format!("Not {}", name.to_lowercase()), tint: 0, rows: with(0) },
                Group { id: 1, name: name.clone(), tint: 0, rows: with(1) },
            ];
        }
        let mut groups = Vec::new();
        let none = with(0);
        if !none.is_empty() || property.options.is_empty() {
            let name = format!("No {}", property.name.to_lowercase());
            groups.push(Group { id: 0, name, tint: 0, rows: none });
        }
        groups.extend(property.options.iter().map(|option| Group {
            id: option.id,
            name: option.name.clone(),
            tint: option.tint,
            rows: with(option.id),
        }));
        groups
    }

    /// One group for each value, in the order in which they come. Dates go by the month.
    fn groups_by_value(&self, property: &Property, shown: &[usize]) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        for at in shown {
            let row = &self.rows[*at];
            let mut name = row.text(property);
            if property.kind.is_date() && !name.is_empty() {
                let date = row.date(property);
                name = format!("{} {}", clock::MONTHS[(date / 100 % 100 - 1) as usize], date / 10_000);
            }
            let place = *places.entry(name.clone()).or_insert_with(|| {
                if name.is_empty() {
                    name = format!("No {}", property.name.to_lowercase());
                }
                groups.push(Group { id: number_of(&name), name, tint: 0, rows: Vec::new() });
                groups.len() - 1
            });
            groups[place].rows.push(*at);
        }
        groups
    }

    /// Takes a property's traces out of the views.
    fn forget(&mut self, property: i32) {
        for view in &mut self.views {
            view.hidden.retain(|id| *id != property);
            view.totals.retain(|(id, _)| *id != property);
            view.sorts.retain(|sort| sort.property != property);
            view.rules.retain(|rule| rule.property != property);
            if view.group == property {
                view.group = 0;
            }
            if view.cover == Cover::Property(property) {
                view.cover = Cover::Auto;
            }
        }
    }
}

/// The same number for the same text, never 0. It names a group from one drawing to the next.
fn number_of(text: &str) -> i32 {
    let hash = text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    (hash >> 3) as i32 | 1
}

fn read_property(value: &Value, ids: &mut Ids) -> Property {
    let mut rest = object(value);
    let id = ids.claim(id_in(rest.remove("id").as_ref()));
    let name = take_text(&mut rest, "name").unwrap_or_default();
    let type_name = take_text(&mut rest, "type").unwrap_or_else(|| "text".into());
    let kind = Kind::from_name(&type_name);
    let options = take_list(&mut rest, "options")
        .iter()
        .filter(|value| value.is_object())
        .map(|value| Choice {
            id: ids.claim(id_in(value.get("id"))),
            name: value["name"].as_str().unwrap_or_default().to_string(),
            tint: number(value.get("tint")).clamp(1, TINTS),
            level: number(value.get("level")).clamp(0, stages::DONE),
            most: number(value.get("most")).max(0),
        })
        .collect();
    let width = rest.remove("width").and_then(|w| w.as_f64()).map(|w| w as f32);
    let default = if kind == Some(Kind::Title) { TITLE_WIDTH } else { WIDTH };
    Property {
        id,
        name,
        kind: kind.unwrap_or(Kind::Text),
        options,
        width: width.unwrap_or(default).clamp(MIN_WIDTH, MAX_WIDTH),
        later_type: kind.is_none().then_some(type_name),
        rest,
    }
}

const SIZES: [&str; 3] = ["small", "medium", "large"];

/// At least one, and those from a later version.
fn read_views(rest: &mut Map<String, Value>, properties: &[Property]) -> (Vec<View>, Vec<Value>) {
    let mut views = Vec::new();
    let mut later_views = Vec::new();
    for stored in take_list(rest, "views") {
        let kind = ViewKind::ALL.iter().find(|(_, name)| stored["type"] == *name);
        match kind {
            Some((kind, _)) => views.push(read_view(&stored, *kind, properties)),
            None if stored.is_object() => later_views.push(stored),
            None => {}
        }
    }
    if views.is_empty() {
        views.push(read_view(&Value::Null, ViewKind::Table, properties));
    }
    (views, later_views)
}

fn read_view(value: &Value, kind: ViewKind, properties: &[Property]) -> View {
    let mut rest = object(value);
    let find = |id: i32| properties.iter().find(|p| p.id == id);
    let sorts = take_list(&mut rest, "sorts")
        .iter()
        .map(|sort| Sort { property: number(sort.get("property")), down: sort["down"] == true })
        .filter(|sort| find(sort.property).is_some())
        .collect();
    let mut rule_groups = Vec::new();
    for group in take_list(&mut rest, "rule-groups") {
        let id = id_in(group.get("id"));
        if id > 0 && !rule_groups.iter().any(|group: &RuleGroup| group.id == id) {
            rule_groups.push(RuleGroup { id, any: group["any"] == true });
        }
    }
    let mut rules = Vec::new();
    let mut later_rules = Vec::new();
    for rule in take_list(&mut rest, "rules") {
        let Some(property) = find(number(rule.get("property"))) else { continue };
        match Op::of(property.kind).iter().find(|op| rule["op"] == op.name()) {
            Some(op) => {
                let group = id_in(rule.get("in"));
                let group = if rule_groups.iter().any(|g| g.id == group) { group } else { 0 };
                let value = rule["value"].clone();
                rules.push(Rule { property: property.id, op: *op, value, group });
            }
            None => later_rules.push(rule),
        }
    }
    let ids = |list: Vec<Value>| -> Vec<i32> {
        list.iter().map(|id| number(Some(id))).filter(|id| *id >= 0).collect()
    };
    let hidden = ids(take_list(&mut rest, "hidden"));
    // Parts of groups have ids below 0: see `parts_of`.
    let folded = take_list(&mut rest, "folded").iter().map(|id| number(Some(id))).collect();
    let totals = take_map(&mut rest, "totals")
        .iter()
        .filter_map(|(id, name)| Some((id.parse().ok()?, Total::from_name(name.as_str()?)?)))
        .collect();
    let any = rest.remove("any") == Some(Value::Bool(true));
    let week = rest.remove("week") == Some(Value::Bool(true));
    let group = number(rest.remove("group").as_ref());
    let date = number(rest.remove("date").as_ref());
    let name = take_text(&mut rest, "name").unwrap_or_default();
    let id = id_in(rest.remove("id").as_ref());
    let icon = take_text(&mut rest, "icon").unwrap_or_default();
    let size = SIZES.iter().position(|size| rest.get("size").is_some_and(|name| name == size));
    rest.remove("size");
    let cover = match rest.remove("cover") {
        Some(Value::String(name)) if name == "none" => Cover::None,
        Some(id) if find(number(Some(&id))).is_some() => Cover::Property(number(Some(&id))),
        _ => Cover::Auto,
    };
    let fit = rest.remove("fit") == Some(Value::Bool(true));
    rest.remove("type");
    View {
        id,
        icon,
        size: size.map_or(1, |size| size as i32),
        cover,
        fit,
        kind,
        name,
        sorts,
        any,
        rules,
        rule_groups,
        later_rules,
        hidden,
        totals,
        folded,
        group,
        date,
        week,
        rest,
    }
}

impl Property {
    fn new(id: i32, name: &str, kind: Kind) -> Property {
        Property {
            id,
            name: name.into(),
            kind,
            options: Vec::new(),
            width: if kind == Kind::Title { TITLE_WIDTH } else { WIDTH },
            later_type: None,
            rest: Map::new(),
        }
    }

    fn to_value(&self) -> Value {
        let mut map = self.rest.clone();
        map.insert("id".into(), json!(self.id));
        map.insert("name".into(), json!(self.name));
        let type_name = self.later_type.as_deref().unwrap_or(self.kind.name());
        map.insert("type".into(), json!(type_name));
        map.insert("width".into(), json!(self.width));
        if !self.options.is_empty() {
            let options = self
                .options
                .iter()
                .map(|o| {
                    let mut option = json!({ "id": o.id, "name": o.name, "tint": o.tint });
                    for (key, value) in [("level", o.level), ("most", o.most)] {
                        if value > 0 {
                            option[key] = json!(value);
                        }
                    }
                    option
                })
                .collect();
            map.insert("options".into(), options);
        }
        Value::Object(map)
    }

    fn option(&self, id: i32) -> Option<&Choice> {
        self.options.iter().find(|option| option.id == id)
    }
}

/// Green, for a row whose box is ticked.
const DONE_TINT: i32 = 5;

impl View {
    /// Rows whose sub-items are not shown.
    pub fn closed(&self) -> Vec<i32> {
        let list = self.rest.get("closed").and_then(Value::as_array);
        list.into_iter().flatten().map(|id| id_in(Some(id))).filter(|id| *id > 0).collect()
    }

    fn set_closed(&mut self, ids: Vec<i32>) {
        if ids.is_empty() {
            self.rest.remove("closed");
        } else {
            self.rest.insert("closed".into(), json!(ids));
        }
    }

    /// Of a timeline: 0 shows weeks, 1 months and 2 quarters.
    pub fn scale(&self) -> i32 {
        number(self.rest.get("scale")).clamp(0, 2)
    }

    /// Rows of the table have room for three lines of text.
    pub fn wraps(&self) -> bool {
        self.kind == ViewKind::Table && self.rest.get("wrap") == Some(&Value::Bool(true))
    }

    /// What a form says under its name.
    pub fn intro(&self) -> &str {
        self.rest.get("intro").and_then(Value::as_str).unwrap_or("")
    }

    /// The property that gives the rows their colour, or 0.
    pub fn paint(&self) -> i32 {
        id_in(self.rest.get("paint"))
    }

    fn to_value(&self) -> Value {
        let sorts: Value =
            self.sorts.iter().map(|s| json!({ "property": s.property, "down": s.down })).collect();
        let rules = self.rules.iter().map(|r| {
            let mut rule = json!({ "property": r.property, "op": r.op.name(), "value": r.value });
            if r.group > 0 {
                rule["in"] = json!(r.group);
            }
            rule
        });
        let rules: Value = rules.chain(self.later_rules.iter().cloned()).collect();
        let mut map = self.rest.clone();
        map.insert("type".into(), json!(ViewKind::ALL[self.kind as usize].1));
        if self.id > 0 {
            map.insert("id".into(), json!(self.id));
        }
        if !self.name.is_empty() {
            map.insert("name".into(), json!(self.name));
        }
        if !self.icon.is_empty() {
            map.insert("icon".into(), json!(self.icon));
        }
        if self.size != 1 {
            map.insert("size".into(), json!(SIZES[self.size.clamp(0, 2) as usize]));
        }
        match self.cover {
            Cover::Auto => {}
            Cover::None => drop(map.insert("cover".into(), json!("none"))),
            Cover::Property(id) => drop(map.insert("cover".into(), json!(id))),
        }
        if self.fit {
            map.insert("fit".into(), json!(true));
        }
        if !self.rule_groups.is_empty() {
            let groups = self.rule_groups.iter().map(|g| json!({ "id": g.id, "any": g.any }));
            map.insert("rule-groups".into(), groups.collect());
        }
        for (name, ids) in [("hidden", &self.hidden), ("folded", &self.folded)] {
            if !ids.is_empty() {
                map.insert(name.into(), json!(ids));
            }
        }
        if !self.totals.is_empty() {
            let totals = self.totals.iter().map(|(id, total)| (id.to_string(), json!(total.name())));
            map.insert("totals".into(), Value::Object(totals.collect()));
        }
        if self.date > 0 {
            map.insert("date".into(), json!(self.date));
        }
        if self.week {
            map.insert("week".into(), json!(true));
        }
        map.insert("sorts".into(), sorts);
        map.insert("any".into(), json!(self.any));
        map.insert("rules".into(), rules);
        map.insert("group".into(), json!(self.group));
        Value::Object(map)
    }
}

// ---- cells ----

impl Row {
    fn get(&self, property: &Property) -> &Value {
        let from = if property.is_computed() { &self.computed } else { &self.cells };
        from.get(&property.id.to_string()).unwrap_or(&Value::Null)
    }

    /// The row this one stands under, or 0.
    pub fn parent(&self) -> i32 {
        id_in(self.rest.get("parent"))
    }

    fn set_parent(&mut self, parent: i32) {
        if parent > 0 {
            self.rest.insert("parent".into(), json!(parent));
        } else {
            self.rest.remove("parent");
        }
    }

    /// The rows this one waits for, on the timeline.
    pub fn after(&self) -> Vec<i32> {
        let list = self.rest.get("after").and_then(Value::as_array).into_iter().flatten();
        list.map(|id| id_in(Some(id))).filter(|id| *id > 0).collect()
    }

    fn set_after(&mut self, after: Vec<i32>) {
        if after.is_empty() {
            self.rest.remove("after");
        } else {
            self.rest.insert("after".into(), json!(after));
        }
    }

    /// Being filled in, in a form that was not sent yet.
    pub fn is_draft(&self) -> bool {
        self.rest.get("draft") == Some(&Value::Bool(true))
    }

    /// The day, time, end and reminder of a date cell.
    pub fn when(&self, property: &Property) -> Option<When> {
        When::read(self.get(property)).filter(|_| property.kind == Kind::Date)
    }

    /// The titles of the rows in a relation cell.
    pub fn relation_titles(&self, property: &Property) -> Vec<&str> {
        let titles = self.computed.get(&format!("{}t", property.id)).and_then(Value::as_array);
        titles.into_iter().flatten().filter_map(Value::as_str).collect()
    }

    /// Null, an empty text, an empty list and false are all "nothing" and are not stored.
    fn set(&mut self, property: i32, value: Value) {
        let nothing = match &value {
            Value::Null | Value::Bool(false) => true,
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.is_empty(),
            _ => false,
        };
        let key = property.to_string();
        // The user has decided: what was here under another type is not coming back.
        self.kept.remove(&key);
        if nothing {
            self.cells.remove(&key);
        } else {
            self.cells.insert(key, value);
        }
    }

    /// The id of the row's own page.
    pub fn page(&self) -> Option<&Value> {
        self.rest.get("page").filter(|page| !page.is_null())
    }

    /// The files of a picture cell: the name in the notes' folder and the name it came with.
    pub fn pictures(&self, property: &Property) -> Vec<(&str, &str)> {
        let list = self.get(property).as_array();
        list.into_iter()
            .flatten()
            .map(|item| {
                let file = item["file"].as_str().unwrap_or_default();
                (file, item["name"].as_str().unwrap_or(file))
            })
            .collect()
    }

    /// Bold and other pieces of a formatted cell.
    pub fn runs(&self, property: &Property) -> Vec<Run> {
        runs(self.get(property))
    }

    /// The number in a number or progress cell.
    pub fn number(&self, property: &Property) -> Option<f64> {
        self.get(property).as_f64().filter(|_| property.kind.can_add() || property.kind == Kind::Id)
    }

    pub fn is_checked(&self, property: &Property) -> bool {
        self.get(property) == true
    }

    /// The chosen options that still exist, in the property's order.
    pub fn choices<'a>(&self, property: &'a Property) -> Vec<&'a Choice> {
        let has = |id: i32| match self.get(property) {
            Value::Array(items) => items.iter().any(|item| number(Some(item)) == id),
            one => number(Some(one)) == id,
        };
        property.options.iter().filter(|option| has(option.id)).collect()
    }

    /// `YYYYMMDD`, or 0.
    pub fn date(&self, property: &Property) -> i32 {
        match property.kind {
            Kind::Created => clock::date_of(self.created),
            Kind::Edited => clock::date_of(self.edited),
            _ => compute::day_in(self.get(property)),
        }
    }

    /// The cell as text, the way it is shown, copied and turned into other types.
    pub fn text(&self, property: &Property) -> String {
        match property.kind {
            Kind::Select | Kind::Multi | Kind::Status | Kind::Person => {
                let names: Vec<&str> =
                    self.choices(property).iter().map(|choice| choice.name.as_str()).collect();
                names.join(", ")
            }
            Kind::Check if self.is_checked(property) => "Yes".to_string(),
            Kind::Check => String::new(),
            Kind::Number => self.get(property).as_f64().map(show_number).unwrap_or_default(),
            Kind::Date => self.when(property).map(|when| when.text()).unwrap_or_default(),
            Kind::Id => match self.get(property).as_i64() {
                Some(number) => match property.setting("prefix") {
                    "" => number.to_string(),
                    prefix => format!("{prefix}-{number}"),
                },
                None => String::new(),
            },
            Kind::Formula | Kind::Rollup => compute::show(self.get(property)),
            Kind::Relation => self.relation_titles(property).join(", "),
            Kind::Button => String::new(),
            Kind::Progress => match self.get(property).as_f64() {
                Some(part) => format!("{}%", show_number(part)),
                None => String::new(),
            },
            Kind::Created => clock::show(self.created),
            Kind::Edited => clock::show(self.edited),
            Kind::Picture | Kind::Files => {
                let names: Vec<&str> = self.pictures(property).iter().map(|p| p.1).collect();
                names.join(", ")
            }
            Kind::Rich => self.runs(property).iter().map(|run| run.text.as_str()).collect(),
            Kind::Page => {
                let titles: Vec<String> = self.pages(property).iter().map(page_title).collect();
                titles.join(", ")
            }
            Kind::Title | Kind::Text | Kind::Link | Kind::Email | Kind::Phone => match self.get(property) {
                Value::String(text) => text.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            },
        }
    }

    /// The ids of the pages in a cell.
    pub fn pages(&self, property: &Property) -> Vec<Value> {
        match self.get(property) {
            Value::Array(items) => items.clone(),
            Value::Null => Vec::new(),
            one => vec![one.clone()],
        }
    }

    pub fn is_empty(&self, property: &Property) -> bool {
        match property.kind {
            Kind::Title | Kind::Text | Kind::Link | Kind::Email | Kind::Phone => match self.get(property) {
                Value::String(text) => text.is_empty(),
                other => other.is_null(),
            },
            Kind::Number | Kind::Progress => self.get(property).as_f64().is_none(),
            Kind::Date | Kind::Created | Kind::Edited => self.date(property) == 0,
            Kind::Check => !self.is_checked(property),
            Kind::Page => self.get(property).is_null(),
            Kind::Picture | Kind::Rich | Kind::Files | Kind::Id | Kind::Formula | Kind::Rollup => {
                self.text(property).is_empty()
            }
            Kind::Relation => self.relation_titles(property).is_empty(),
            Kind::Button => true,
            Kind::Select | Kind::Multi | Kind::Status | Kind::Person => self.choices(property).is_empty(),
        }
    }

    fn is_in(&self, property: &Property, group: i32) -> bool {
        if property.kind == Kind::Check {
            return self.is_checked(property) == (group == 1);
        }
        let choices = self.choices(property);
        if group == 0 { choices.is_empty() } else { choices.iter().any(|c| c.id == group) }
    }
}

fn page_title(id: &Value) -> String {
    PAGES.with_borrow(|pages| {
        let known = pages.iter().find(|page| page.0 == *id);
        known.map_or_else(|| "Page not found".to_string(), |page| page.1.clone())
    })
}

fn show_number(number: f64) -> String {
    // Adding 0 turns -0 into 0.
    (number + 0.0).to_string()
}

/// Also reads "1,200.50" and "1 200", which are common in copied spreadsheets. One comma is a
/// decimal comma unless three digits follow it.
fn parse_number(text: &str) -> Option<f64> {
    let mut plain: String =
        text.trim().chars().filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}')).collect();
    let decimal_comma = plain
        .split_once(',')
        .is_some_and(|(_, after)| after.len() != 3 && !after.contains([',', '.']));
    plain = plain.replace(',', if decimal_comma { "." } else { "" });
    let digits = plain
        .trim_start_matches(['-', '+'])
        .starts_with(|c: char| c.is_ascii_digit() || c == '.');
    plain.parse::<f64>().ok().filter(|n| n.is_finite() && digits)
}

fn valid_date(date: i32) -> bool {
    let (year, month, day) = (date / 10_000, date / 100 % 100, date % 100);
    (1..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
}

/// `YYYY-MM-DD`, also with `/` between and with single digits.
fn parse_date(text: &str) -> Option<i32> {
    let parts: Vec<i32> = text
        .trim()
        .split(['-', '/'])
        .map(|part| part.parse::<i32>().ok().filter(|n| (1..=9999).contains(n)))
        .collect::<Option<_>>()?;
    let &[year, month, day] = parts.as_slice() else { return None };
    let date = year * 10_000 + month * 100 + day;
    (month < 100 && day < 100 && year >= 1000 && valid_date(date)).then_some(date)
}

fn format_date(date: i32) -> String {
    format!("{:04}-{:02}-{:02}", date / 10_000, date / 100 % 100, date % 100)
}

impl Database {
    /// Turns text into a cell value of the property's type. Options that do not exist are made.
    /// `None`: the text does not fit the type.
    fn parse(&mut self, property: i32, text: &str) -> Option<Value> {
        let kind = self.property(property)?.kind;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Some(if matches!(kind, Kind::Title | Kind::Text) { json!(text) } else { Value::Null });
        }
        match kind {
            Kind::Link | Kind::Email | Kind::Phone => Some(json!(trimmed)),
            Kind::Rich => Some(json!([{ "t": text }])),
            Kind::Progress => {
                let part = parse_number(trimmed.trim_end_matches('%'))?;
                Some(json!(part.round().clamp(0.0, 100.0)))
            }
            Kind::Page => {
                let find = |title: &str| {
                    let title = title.to_lowercase();
                    PAGES.with_borrow(|pages| {
                        pages.iter().find(|p| p.1.to_lowercase() == title).map(|p| p.0.clone())
                    })
                };
                let whole = find(trimmed).map(|id| vec![id]);
                let ids =
                    whole.or_else(|| trimmed.split(',').map(|title| find(title.trim())).collect());
                Some(Value::Array(ids?))
            }
            Kind::Created | Kind::Edited | Kind::Picture | Kind::Files => None,
            Kind::Id | Kind::Formula | Kind::Rollup | Kind::Button => None,
            Kind::Relation => {
                let property = self.property(property)?.clone();
                let ids = self.with_target(&property, |target| {
                    let find = |title: &str| {
                        let title = title.to_lowercase();
                        let is = |row: &&Rc<Row>| row.text(&target.properties[0]).to_lowercase() == title;
                        target.rows.iter().find(is).map(|row| row.id)
                    };
                    let whole = find(trimmed).map(|id| vec![id]);
                    whole.or_else(|| trimmed.split(',').map(|title| find(title.trim())).collect())
                });
                Some(json!(ids.flatten().filter(|_| property.back().is_none())?))
            }
            Kind::Title | Kind::Text => Some(json!(text)),
            Kind::Number => parse_number(trimmed).map(|n| json!(n)),
            Kind::Date => When::parse(trimmed).map(|when| when.to_value()),
            Kind::Check => match trimmed.to_lowercase().as_str() {
                "yes" | "true" | "x" | "1" | "checked" => Some(json!(true)),
                "no" | "false" | "0" => Some(Value::Null),
                _ => None,
            },
            Kind::Select | Kind::Status => Some(json!(self.option_named(property, trimmed)?)),
            Kind::Multi | Kind::Person => trimmed
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(|name| self.option_named(property, name))
                .collect::<Option<Vec<i32>>>()
                .map(|ids| json!(ids)),
        }
    }

    /// The option with this name, made if there is none.
    fn option_named(&mut self, property: i32, name: &str) -> Option<i32> {
        let property_at = self.properties.iter().position(|p| p.id == property)?;
        let options = &self.properties[property_at].options;
        let wanted = name.to_lowercase();
        if let Some(option) = options.iter().find(|option| option.name.to_lowercase() == wanted) {
            return Some(option.id);
        }
        let tint = options.len() as i32 % TINTS + 1;
        let id = self.claim();
        let option = Choice { id, name: name.to_string(), tint, level: 0, most: 0 };
        self.properties[property_at].options.push(option);
        Some(id)
    }
}

// ---- filter and sort ----

impl Rule {
    fn matches(&self, row: &Row, property: &Property, today: i32) -> bool {
        match self.op {
            Op::Empty => return row.is_empty(property),
            Op::NotEmpty => return !row.is_empty(property),
            Op::Today => return row.date(property) == today,
            Op::Past => return (1..today).contains(&row.date(property)),
            Op::Week => return (today..=add_days(today, 7)).contains(&row.date(property)),
            Op::Checked => return row.is_checked(property),
            Op::Unchecked => return !row.is_checked(property),
            _ => {}
        }
        match property.kind {
            Kind::Select | Kind::Multi | Kind::Status | Kind::Person => {
                let has = row.is_in(property, number(Some(&self.value)));
                has == matches!(self.op, Op::Is | Op::Has)
            }
            Kind::Number | Kind::Progress | Kind::Id => {
                let wanted = self.value.as_f64().unwrap_or(0.0);
                let Some(is) = row.get(property).as_f64() else { return self.op == Op::IsNot };
                match self.op {
                    Op::Is => is == wanted,
                    Op::IsNot => is != wanted,
                    Op::More => is > wanted,
                    Op::Less => is < wanted,
                    Op::AtLeast => is >= wanted,
                    _ => is <= wanted,
                }
            }
            Kind::Date | Kind::Created | Kind::Edited => {
                let wanted = self.value.as_str().and_then(parse_date).unwrap_or(0);
                let is = row.date(property);
                match self.op {
                    _ if is == 0 => false,
                    Op::Before => is < wanted,
                    Op::After => is > wanted,
                    _ => is == wanted,
                }
            }
            _ if matches!(self.op, Op::More | Op::Less) => {
                let wanted = self.value.as_str().and_then(parse_number);
                let (Some(is), Some(wanted)) = (row.number(property), wanted) else { return false };
                if self.op == Op::More { is > wanted } else { is < wanted }
            }
            _ => {
                let is = row.text(property).to_lowercase();
                let wanted = self.value.as_str().unwrap_or_default().to_lowercase();
                match self.op {
                    Op::Contains => is.contains(&wanted),
                    Op::Lacks => !is.contains(&wanted),
                    Op::Starts => is.starts_with(&wanted),
                    Op::Ends => is.ends_with(&wanted),
                    Op::IsNot => is != wanted,
                    _ => is == wanted,
                }
            }
        }
    }

    /// The value as the filter menu shows it.
    pub fn value_text(&self, property: &Property) -> String {
        match (&self.value, property.kind) {
            (value, kind) if kind.has_options() => property
                .option(number(Some(value)))
                .map(|option| option.name.clone())
                .unwrap_or_default(),
            (Value::String(text), _) => text.clone(),
            (value, _) => value.as_f64().map(show_number).unwrap_or_default(),
        }
    }
}

/// What one cell counts as in a sorted view.
enum Key {
    Empty,
    Number(f64),
    /// By the order of the options, which is what a status means.
    Places(Vec<usize>),
    Text(String),
}

impl Key {
    fn of(row: &Row, property: &Property) -> Key {
        let key = match property.kind {
            Kind::Check => return Key::Number(f64::from(u8::from(row.is_checked(property)))),
            _ if row.is_empty(property) => Key::Empty,
            Kind::Number | Kind::Progress | Kind::Id => {
                Key::Number(row.get(property).as_f64().unwrap_or(0.0))
            }
            Kind::Formula | Kind::Rollup => match row.get(property) {
                Value::Number(number) => Key::Number(number.as_f64().unwrap_or(0.0)),
                Value::Bool(yes) => Key::Number(f64::from(u8::from(*yes))),
                Value::Object(_) if row.date(property) > 0 => Key::Number(f64::from(row.date(property))),
                _ => Key::Text(row.text(property).to_lowercase()),
            },
            Kind::Date => {
                let time = row.when(property).and_then(|when| when.time).unwrap_or(-1);
                Key::Number(f64::from(row.date(property)) + f64::from(time + 1) / 10_000.0)
            }
            Kind::Created => Key::Number(row.created as f64),
            Kind::Edited => Key::Number(row.edited as f64),
            Kind::Select | Kind::Multi | Kind::Status | Kind::Person => {
                let chosen = row.choices(property);
                let place = |c: &&Choice| property.options.iter().position(|o| o.id == c.id);
                Key::Places(chosen.iter().filter_map(place).collect())
            }
            _ => Key::Text(row.text(property).to_lowercase()),
        };
        key
    }

    fn rank(&self) -> u8 {
        match self {
            Key::Number(_) => 0,
            Key::Places(_) => 1,
            Key::Text(_) => 2,
            Key::Empty => 3,
        }
    }

    /// Empty cells come last, whichever way the sorting goes.
    fn compare(&self, other: &Key, down: bool) -> Ordering {
        let order = match (self, other) {
            (Key::Empty, Key::Empty) => return Ordering::Equal,
            (Key::Empty, _) => return Ordering::Greater,
            (_, Key::Empty) => return Ordering::Less,
            (Key::Number(a), Key::Number(b)) => a.total_cmp(b),
            (Key::Places(a), Key::Places(b)) => a.cmp(b),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            // Only a formula can have both.
            (a, b) => a.rank().cmp(&b.rank()),
        };
        if down { order.reverse() } else { order }
    }
}

// ---- actions ----

/// What "/table view" and its like insert.
pub fn new_view(kind: ViewKind) -> Value {
    let mut db = Database::read(&new_data());
    db.views.retain(|view| view.kind == ViewKind::Table);
    if kind != ViewKind::Table {
        let _ = act(&mut db, "view-add", kind as i32, 0, "");
        db.views.remove(0);
        db.active = 0;
    }
    if kind == ViewKind::Gallery {
        db.name = "Gallery".into();
        let _ = act(&mut db, "property-add", Kind::Picture as i32, 0, "");
        let picture = db.properties.last().map(|p| p.id);
        db.view_mut().hidden.extend(picture);
    }
    db.to_value()
}

/// What "/database" inserts: a small task board.
pub fn new_data() -> Value {
    let mut db = Database::read(&Value::Null);
    let title = db.properties[0].id;
    let status = db.claim();
    db.properties.push(Property::new(status, "Status", Kind::Select));
    let statuses: Vec<i32> = ["To do", "In progress", "Done"]
        .iter()
        .filter_map(|name| db.option_named(status, name))
        .collect();
    for (option, tint) in db.properties[1].options.iter_mut().zip([1, 7, 5]) {
        option.tint = tint;
    }
    for status_id in statuses {
        let id = db.claim();
        let mut row = Row { id, ..Row::default() };
        row.set(title, json!(""));
        row.set(status, json!(status_id));
        db.rows.push(Rc::new(row));
    }
    let due = db.claim();
    db.properties.push(Property::new(due, "Due", Kind::Date));
    db.views.push(read_view(&Value::Null, ViewKind::Board, &db.properties));
    for at in 0..db.views.len() {
        db.views[at].id = db.claim();
    }
    db.name = "Tasks".into();
    db.to_value()
}

/// `None`: nothing changed. Rows, properties and options go by id, and 0 is "none" or "the end".
///
/// | name | a | b | text |
/// | --- | --- | --- | --- |
/// | `text` | row | property | the cell as text, while typing |
/// | `date` | row | property | `YYYYMMDD`, or empty |
/// | `check`, `clear` | row | property | |
/// | `pick` | row | property | option id, which is switched on or off |
/// | `option-new` | row, or 0 | property | name |
/// | `option-name` | option | property | name |
/// | `option-tint` | option | property | 1 to 8 |
/// | `option-delete` | option | property | |
/// | `stage-…`, `task-views`, `hide-done` | | | see stages.rs |
/// | `paste` | row | property | tab-separated cells |
/// | `row-add` | after this row | group, or 0 | template, or empty |
/// | `format` | row | property | `b`, `i`, `u`, `s` or `code`, from and to character |
/// | `picture-add` | row | property | file, tab, name |
/// | `picture-remove` | row | property | its place |
/// | `page-pick` | row | property | place in the pages, which is switched on or off |
/// | `row-page` | row | | the id of its page, as JSON |
/// | `row-on` | | `YYYYMMDD` | |
/// | `day-drop` | row | `YYYYMMDD`, or 0 | |
/// | `template-add` | row | | |
/// | `template-name`, `template-delete` | template | | name |
/// | `csv-add` | | | a CSV file |
/// | `date-time`, `date-end-time` | row | property | `14:05`, or nothing |
/// | `date-end` | row | property | `YYYYMMDD`, or nothing |
/// | `date-remind` | row | property | minutes before, or nothing |
/// | `relate` | row | property | the id of the other row |
/// | `press` | row | button | |
/// | `property-set` | property | | setting, tab, value: see settings.rs |
/// | `row-copy`, `row-delete` | row | | |
/// | `template-every` | template | 0 never, 1 day, 2 week, 3 month | today |
/// | `template-due` | | today | |
/// | `group-then` | property that divides the groups, or 0 | | |
/// | `wrap` | | | long text over three lines, or not |
/// | `row-after` | row | the row it comes after, or no longer | |
/// | `row-move` | row | before this row | |
/// | `card-drop` | row | before this row | from group, space, to group |
/// | `property-add` | type | | |
/// | `property-name` | property | | name |
/// | `property-type` | property | type | |
/// | `property-move` | property | before this one | |
/// | `property-width` | property | pixels | |
/// | `property-copy`, `property-delete` | property | | |
/// | `name` | | | the database's name |
/// | `view` | its place | | |
/// | `view-add` | 0 table, 1 board, 2 calendar, 3 gallery, 4 list, 5 chart | | |
/// | `chart-shape` | 0 columns, 1 bars, 2 line, 3 donut, 4 number | | |
/// | `chart-of` | a number, or 0 for how many rows | | |
/// | `chart-total` | | | the name of a `Total` |
/// | `view-name`, `view-icon` | | | for the open view |
/// | `view-copy`, `view-delete` | | | |
/// | `view-move` | from place | to place | |
/// | `card-size` | 0 small, 1 medium, 2 large | | |
/// | `card-cover` | property, 0 chosen by itself, -1 none | | |
/// | `card-fit` | | | |
/// | `group` | property, or 0 | | |
/// | `fold` | group of the table | | |
/// | `hide` | property, which is hidden or shown | | |
/// | `total` | property | place in `Total::of`, or -1 | |
/// | `calendar-date` | property | | |
/// | `calendar-week` | 1 week, 0 month | | |
/// | `sort` | property | 1 up, -1 down, 0 off | |
/// | `filter-add` | property | group of rules, or -1 for a new one | |
/// | `filter-property` | rule's place | property | |
/// | `filter-op` | rule's place | place in `Op::of` | |
/// | `filter-value` | rule's place | | text, option id or `YYYYMMDD` |
/// | `filter-remove` | rule's place | | |
/// | `filter-any` | group of rules, or 0 | | |
pub fn apply(data: &Value, name: &str, a: i32, b: i32, text: &str) -> Option<Change> {
    let (db, step) = change(&Database::read(data), name, a, b, text)?;
    Some(Change { data: db.to_value(), step })
}

/// The same, for a database that was read before.
pub fn change(
    before: &Database,
    name: &str,
    a: i32,
    b: i32,
    text: &str,
) -> Option<(Database, Step)> {
    if name == "source-set" {
        // Starts with the views of the source, which are then its own.
        compute::on_shelf(text).filter(|_| before.is_linked())?;
        let views = compute::on_shelf(text)?.whole_value()["views"].take();
        let data = json!({ "source": text, "views": views });
        return Some((Database::read_as(&before.uid, &data), Step::Whole));
    }
    if before.is_source_lost() {
        return None;
    }
    let mut db = before.clone();
    let step = act(&mut db, name, a, b, text)?;
    if db == *before {
        return None;
    }
    // Changes to a column are not edits of its rows.
    if !name.starts_with("property-") && !name.starts_with("option-") {
        db.stamp_times(before);
    }
    db.count_rows();
    db.compute();
    Some((db, step))
}

impl Database {
    /// Notes the time on rows that are new or changed.
    /// Whether row `a` waits for row `b`, also by way of others.
    fn comes_after(&self, a: i32, b: i32) -> bool {
        let (mut open, mut seen) = (vec![a], Vec::new());
        while let Some(id) = open.pop() {
            if id == b {
                return true;
            }
            if !seen.contains(&id) {
                seen.push(id);
                open.extend(self.row_at(id).map(|at| self.rows[at].after()).unwrap_or_default());
            }
        }
        false
    }

    /// Rows that wait for `first` start after it ends. They move as a whole, and so do the next ones.
    fn push_after(&mut self, property: i32, first: i32) {
        let Some(property) = self.property(property).cloned() else { return };
        let mut open = vec![first];
        // A file could hold a circle.
        for _ in 0..10_000 {
            let Some(id) = open.pop() else { break };
            let Some(when) = self.row_at(id).and_then(|at| self.rows[at].when(&property)) else { continue };
            let last = when.day.max(when.end);
            for at in 0..self.rows.len() {
                let row = &self.rows[at];
                if row.id == first || !row.after().contains(&id) {
                    continue;
                }
                let Some(mut next) = row.when(&property).filter(|next| next.day <= last) else { continue };
                let by = days_between(next.day, last) as i32 + 1;
                next.day = add_days(next.day, by);
                next.end = if next.end > 0 { add_days(next.end, by) } else { 0 };
                if !valid_date(next.day) || (next.end > 0 && !valid_date(next.end)) {
                    continue;
                }
                open.push(row.id);
                self.row_mut(at).set(property.id, next.to_value());
            }
        }
    }

    fn stamp_times(&mut self, before: &Database) {
        let known: HashMap<i32, &Rc<Row>> = before.rows.iter().map(|row| (row.id, row)).collect();
        let now = clock::now();
        for row in &mut self.rows {
            match known.get(&row.id) {
                Some(old) if Rc::ptr_eq(old, row) || old.cells == row.cells => {}
                Some(_) => Rc::make_mut(row).edited = now,
                None => {
                    let row = Rc::make_mut(row);
                    row.created = now;
                    row.edited = now;
                }
            }
        }
    }
}

fn act(db: &mut Database, name: &str, a: i32, b: i32, text: &str) -> Option<Step> {
    let mut step = Step::Whole;
    match name {
        // ---- cells ----
        _ if name.starts_with("stage-") || matches!(name, "task-views" | "hide-done") => {
            step = stages::change(db, name, a, b, text)?;
        }
        "text" => {
            let row = db.row_at(a)?;
            let property = db.property(b)?;
            let value = if property.kind == Kind::Rich {
                rich::retype(db.rows[row].get(property), text)
            } else {
                db.parse(b, text)?
            };
            db.row_mut(row).set(b, value);
            step = Step::Typing;
        }
        "date" => {
            let row = db.row_at(a)?;
            db.property(b).filter(|p| p.kind == Kind::Date)?;
            let property = db.property(b)?;
            let value = match text.parse::<i32>() {
                Ok(date) if valid_date(date) => on_day(db.rows[row].when(property), date),
                _ => Value::Null,
            };
            db.row_mut(row).set(b, value);
        }
        // The other parts of a date. An empty text takes the part away.
        "date-time" | "date-end" | "date-end-time" | "date-remind" => {
            let row = db.row_at(a)?;
            let property = db.property(b).filter(|p| p.kind == Kind::Date)?;
            let mut when = db.rows[row].when(property).unwrap_or_else(|| When::on(today()));
            let text = text.trim();
            match name {
                "date-time" => {
                    when.time = if text.is_empty() { None } else { Some(parse_time(text)?) };
                    if when.time.is_none() {
                        when.end_time = None;
                    }
                }
                "date-end-time" => {
                    when.end_time = if text.is_empty() { None } else { Some(parse_time(text)?) };
                }
                "date-end" => {
                    let end = text.parse::<i32>().unwrap_or(0);
                    if end > 0 && valid_date(end) && end < when.day {
                        // The end was put in front of the start: they change places.
                        (when.day, when.end) = (end, when.day);
                    } else {
                        when.end = if valid_date(end) { end } else { 0 };
                    }
                }
                _ => when.remind = text.parse::<i32>().ok().filter(|before| *before >= 0),
            }
            db.row_mut(row).set(b, when.to_value());
        }
        // Puts a row into a relation cell, or takes it out.
        "relate" => {
            let row = db.row_at(a)?;
            let property = db.property(b).filter(|p| p.kind == Kind::Relation && p.back().is_none())?;
            let other = text.parse::<i32>().ok()?;
            let mut ids = db.related(&db.rows[row], property);
            match ids.iter().position(|id| *id == other) {
                Some(at) => drop(ids.remove(at)),
                None if property.setting("limit") == "one" => ids = vec![other],
                None => ids.push(other),
            }
            db.row_mut(row).set(b, json!(ids));
        }
        // A click on a button: puts its value into another column of the row.
        "press" => {
            let row = db.row_at(a)?;
            let button = db.property(b).filter(|p| p.kind == Kind::Button)?.clone();
            let target = db.property(button.number_setting("property"))?.clone();
            let value = match (target.kind, button.setting("value")) {
                (Kind::Date, "today" | "") => json!(format_date(today())),
                (Kind::Check, "") => json!(!db.rows[row].is_checked(&target)),
                (Kind::Number, value) if value.starts_with('+') || value.starts_with('-') => {
                    let old = db.rows[row].number(&target).unwrap_or(0.0);
                    json!(old + parse_number(value)?)
                }
                (_, value) => db.parse(target.id, value)?,
            };
            db.row_mut(row).set(target.id, value);
        }
        "property-set" => {
            let (key, value) = text.split_once('\t')?;
            db.set_setting(a, key, value)?;
            step = Step::Typing;
        }
        "check" => {
            let row = db.row_at(a)?;
            let property = db.property(b).filter(|p| p.kind == Kind::Check)?;
            let on = db.rows[row].is_checked(property);
            db.row_mut(row).set(b, json!(!on));
        }
        "clear" => {
            let row = db.row_at(a)?;
            db.row_mut(row).set(b, Value::Null);
        }
        "pick" => {
            let row = db.row_at(a)?;
            pick(db, row, b, text.parse().ok()?)?;
        }
        "option-new" => {
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            db.property(b).filter(|p| p.kind.has_options())?;
            let option = db.option_named(b, text)?;
            if let Some(row) = db.row_at(a) {
                let has = db.rows[row].is_in(db.property(b)?, option);
                if !has {
                    pick(db, row, b, option)?;
                }
            }
        }
        "option-name" => {
            option_mut(db, b, a)?.name = text.to_string();
            step = Step::Typing;
        }
        "option-tint" => {
            option_mut(db, b, a)?.tint = text.parse::<i32>().ok()?.clamp(1, TINTS);
        }
        "option-delete" => {
            option_mut(db, b, a)?;
            let property = db.property(b)?.clone();
            for row in &mut db.rows {
                if row.is_in(&property, a) {
                    let row = Rc::make_mut(row);
                    let mut left: Vec<i32> = row.choices(&property).iter().map(|c| c.id).collect();
                    left.retain(|id| *id != a);
                    let value = if property.kind.is_multi() { json!(left) } else { Value::Null };
                    row.set(b, value);
                }
            }
            for view in &mut db.views {
                view.rules.retain(|r| r.property != b || number(Some(&r.value)) != a);
            }
            db.property_mut(b)?.options.retain(|option| option.id != a);
        }
        "paste" => paste(db, a, b, text)?,
        "format" => {
            let row = db.row_at(a)?;
            let property = db.property(b).filter(|p| p.kind == Kind::Rich)?;
            let mut parts = text.split(' ');
            let key = parts.next()?;
            let (from, to) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            let value = rich::format(db.rows[row].get(property), key, from, to)?;
            db.row_mut(row).set(b, value);
        }
        "picture-add" => {
            let row = db.row_at(a)?;
            let property = db.property(b).filter(|p| p.kind.has_files())?;
            let (file, name) = text.split_once('\t')?;
            let mut list = db.rows[row].get(property).as_array().cloned().unwrap_or_default();
            list.push(json!({ "file": file, "name": name }));
            db.row_mut(row).set(b, Value::Array(list));
        }
        "picture-remove" => {
            let row = db.row_at(a)?;
            let property = db.property(b).filter(|p| p.kind.has_files())?;
            let mut list = db.rows[row].get(property).as_array().cloned()?;
            let at = text.parse::<usize>().ok().filter(|at| *at < list.len())?;
            list.remove(at);
            db.row_mut(row).set(b, Value::Array(list));
        }
        "page-pick" => {
            let row = db.row_at(a)?;
            let property = db.property(b).filter(|p| p.kind == Kind::Page)?;
            let at: usize = text.parse().ok()?;
            let id = PAGES.with_borrow(|pages| pages.get(at).map(|page| page.0.clone()))?;
            let mut list = db.rows[row].pages(property);
            match list.iter().position(|one| *one == id) {
                Some(at) => drop(list.remove(at)),
                None => list.push(id),
            }
            db.row_mut(row).set(b, Value::Array(list));
        }
        "row-page" => {
            let row = db.row_at(a)?;
            let id = serde_json::from_str::<Value>(text).ok()?;
            db.row_mut(row).rest.insert("page".into(), id);
        }

        // ---- rows ----
        "row-add" => {
            let after = db.row_at(a);
            let id = db.claim();
            let template = text.parse::<i32>().ok();
            let template = db.templates.iter().find(|t| Some(t.id) == template);
            let cells = template.map(|t| t.cells.clone()).unwrap_or_default();
            let mut row = Row { id, cells, ..Row::default() };
            fill_for_filter(db, &mut row);
            if let Some(property) = db.group_property().filter(|p| p.kind.can_group())
                && (b != 0 || db.view().kind == ViewKind::Board)
            {
                put_in_group(&mut row, property, None, b);
            }
            db.rows.insert(after.map_or(db.rows.len(), |at| at + 1), Rc::new(row));
        }
        // A new row for a day of the calendar.
        "row-on" => {
            let property = db.date_property().filter(|p| p.kind == Kind::Date)?.id;
            let id = db.claim();
            let mut row = Row { id, ..Row::default() };
            fill_for_filter(db, &mut row);
            row.set(property, json!(format_date(Some(b).filter(|date| valid_date(*date))?)));
            db.rows.push(Rc::new(row));
        }
        // The days of a row in the timeline, counted from 1970: from `b` to `text`.
        "plan" => {
            let property = db.date_property().filter(|p| p.kind == Kind::Date)?.id;
            let row = db.row_at(a)?;
            let last = text.parse::<i32>().ok().filter(|last| *last >= b)?;
            let day = |number: i32| Some(add_days(1970_01_01, number)).filter(|day| valid_date(*day));
            let (from, to) = (day(b)?, day(last)?);
            let mut when = db.rows[row].when(db.property(property)?).unwrap_or_default();
            when.day = from;
            when.end = if to > from { to } else { 0 };
            db.row_mut(row).set(property, when.to_value());
            db.push_after(property, a);
        }
        // Row `a` comes after row `b`, or no longer does.
        "row-after" => {
            let (at, _) = (db.row_at(a)?, db.row_at(b)?);
            let mut after = db.rows[at].after();
            if after.contains(&b) {
                after.retain(|id| *id != b);
            } else if a == b || db.comes_after(b, a) {
                return None;
            } else {
                after.push(b);
            }
            db.row_mut(at).set_after(after);
            if let Some(property) = db.date_property().filter(|p| p.kind == Kind::Date).map(|p| p.id) {
                db.push_after(property, b);
            }
        }
        "scale" => {
            db.view_mut().rest.insert("scale".into(), json!(a.clamp(0, 2)));
            step = Step::Quiet;
        }
        "wrap" => {
            let on = !db.view().wraps();
            db.view_mut().rest.insert("wrap".into(), json!(on));
            step = Step::Quiet;
        }
        "form-intro" => {
            db.view_mut().rest.insert("intro".into(), json!(text));
            step = Step::Typing;
        }
        "form-start" => {
            db.start_draft();
            step = Step::Quiet;
        }
        "form-send" => {
            let at = db.draft()?;
            let now = clock::now();
            let row = db.row_mut(at);
            row.rest.remove("draft");
            (row.created, row.edited) = (now, now);
            db.start_draft();
        }
        // To another day of the calendar; 0 takes the date away.
        "day-drop" => {
            let property = db.date_property().filter(|p| p.kind == Kind::Date)?.id;
            let row = db.row_at(a)?;
            let old = db.rows[row].when(db.property(property)?);
            let value = if valid_date(b) { on_day(old, b) } else { Value::Null };
            db.row_mut(row).set(property, value);
        }
        "template-add" => {
            let row = db.rows[db.row_at(a)?].clone();
            let title = row.text(&db.properties[0]);
            let name = if title.is_empty() { "Template".to_string() } else { title };
            let id = db.claim();
            let cells = row.cells.clone();
            db.templates.push(Template { id, name, cells, rest: Map::new() });
        }
        "template-name" => {
            db.templates.iter_mut().find(|t| t.id == a)?.name = text.to_string();
            step = Step::Typing;
        }
        // How often it makes a row by itself, `b`, from the day `text` on.
        "template-every" => {
            let today = text.parse::<i32>().ok().filter(|day| valid_date(*day))?;
            let template = db.templates.iter_mut().find(|t| t.id == a)?;
            if (1..=3).contains(&b) {
                template.rest.insert("every".into(), json!(b));
                template.rest.insert("day".into(), json!(today % 100));
                let next = template.next_after(today);
                template.rest.insert("due".into(), json!(next));
            } else {
                ["every", "day", "due"].iter().for_each(|key| drop(template.rest.remove(*key)));
            }
        }
        // It is the day `b`: makes the rows that are due. One for each template, however long it was.
        "template-due" => {
            if !db.has_due(b) {
                return None;
            }
            let date = db.properties.iter().find(|p| p.kind == Kind::Date).map(|p| p.id);
            for at in 0..db.templates.len() {
                let template = &db.templates[at];
                if template.every() == 0 || template.due() > b {
                    continue;
                }
                let mut due = template.due();
                if !valid_date(due) || due < add_days(b, -400) {
                    due = b;
                }
                while due <= b {
                    due = template.next_after(due);
                }
                let cells = template.cells.clone();
                let id = db.claim();
                let mut row = Row { id, cells, ..Row::default() };
                if let Some(date) = date {
                    row.set(date, json!(format_date(b)));
                }
                db.rows.push(Rc::new(row));
                db.templates[at].rest.insert("due".into(), json!(due));
            }
        }
        "template-delete" => db.templates.retain(|t| t.id != a),
        "csv-add" => csv::add(db, text)?,
        "row-copy" => {
            let at = db.row_at(a)?;
            let id = db.claim();
            let mut copy = Row { id, ..(*db.rows[at]).clone() };
            // A page belongs to one row.
            copy.rest.remove("page");
            db.rows.insert(at + 1, Rc::new(copy));
        }
        "row-delete" => {
            let at = db.row_at(a)?;
            // What stood under it moves up one level.
            let above = db.rows[at].parent();
            for row in &mut db.rows {
                if row.parent() == a {
                    Rc::make_mut(row).set_parent(if above == a { 0 } else { above });
                }
                let after = row.after();
                if after.contains(&a) {
                    Rc::make_mut(row).set_after(after.into_iter().filter(|id| *id != a).collect());
                }
            }
            db.rows.remove(at);
        }
        "row-move" => {
            // It goes under the same row as the one it is dropped before.
            if db.has_tree() && a != b {
                let above = db.row_at(b).map_or(0, |at| db.rows[at].parent());
                if above == 0 || !db.is_under(above, a) {
                    let at = db.row_at(a)?;
                    db.row_mut(at).set_parent(above);
                }
            }
            move_row(db, a, b)?;
        }
        // A new row under row `a`, after those that are there.
        "row-sub" => {
            let at = db.row_at(a)?;
            let last = db.rows.iter().rposition(|row| row.parent() == a).unwrap_or(at).max(at);
            let id = db.claim();
            let mut row = Row { id, ..Row::default() };
            fill_for_filter(db, &mut row);
            row.set_parent(a);
            db.rows.insert(last + 1, Rc::new(row));
            let closed = db.view().closed().into_iter().filter(|id| *id != a).collect();
            db.view_mut().set_closed(closed);
        }
        // Under the row above it on the same level.
        "row-in" => {
            let at = db.row_at(a)?;
            let above = db.rows[at].parent();
            let mut before = db.tree(&db.shown_rows()).into_iter().map(|one| &db.rows[one.row]);
            let before = before.by_ref().take_while(|row| row.id != a);
            let new = before.filter(|row| row.parent() == above).last()?.id;
            db.row_mut(at).set_parent(new);
            // Last among the new ones.
            let row = db.rows.remove(at);
            let last = db.rows.iter().rposition(|row| row.parent() == new);
            let to = last.or(db.row_at(new)).map_or(db.rows.len(), |at| at + 1);
            db.rows.insert(to, row);
            let closed = db.view().closed().into_iter().filter(|id| *id != new).collect();
            db.view_mut().set_closed(closed);
        }
        // One level up, after the row it stood under.
        "row-out" => {
            let at = db.row_at(a)?;
            let above = db.rows[at].parent();
            let over = db.rows[db.row_at(above)?].parent();
            db.row_mut(at).set_parent(over);
            let row = db.rows.remove(at);
            let to = db.row_at(above).map_or(db.rows.len(), |at| at + 1);
            db.rows.insert(to, row);
        }
        // Past the next row on the same level: up for -1, down for 1.
        "row-shift" => {
            let above = db.rows[db.row_at(a)?].parent();
            let tree = db.tree(&db.shown_rows());
            let level: Vec<i32> = tree
                .iter()
                .map(|one| &db.rows[one.row])
                .filter(|row| row.parent() == above)
                .map(|row| row.id)
                .collect();
            let at = level.iter().position(|id| *id == a)?;
            let other = *level.get(at.checked_add_signed(b.signum() as isize)?)?;
            if b < 0 { move_row(db, a, other)? } else { move_row(db, other, a)? }
        }
        "sub-fold" => {
            db.row_at(a)?;
            let mut closed = db.view().closed();
            match closed.iter().position(|id| *id == a) {
                Some(at) => drop(closed.remove(at)),
                None => closed.push(a),
            }
            db.view_mut().set_closed(closed);
            step = Step::Quiet;
        }
        "card-drop" => {
            let (from, to) = text.split_once(' ')?;
            let (from, to) = (from.parse::<i32>().ok()?, to.parse::<i32>().ok()?);
            let at = db.row_at(a)?;
            if from != to {
                let property = db.group_property()?.clone();
                // A value cannot be guessed from the name of a group of texts or months.
                if !property.kind.can_group() {
                    return None;
                }
                put_in_group(db.row_mut(at), &property, Some(from), to);
            }
            // In a sorted view the sorting decides the place.
            if db.view().sorts.is_empty() {
                move_row(db, a, b)?;
            }
        }

        // ---- properties ----
        "property-add" => {
            let kind = Kind::from_number(a).filter(|kind| *kind != Kind::Title)?;
            let id = db.claim();
            let name = match kind {
                Kind::Number => "Number",
                Kind::Select => "Select",
                Kind::Multi => "Tags",
                Kind::Date => "Date",
                Kind::Check => "Done",
                Kind::Progress => "Progress",
                Kind::Link => "Link",
                Kind::Created => "Created",
                Kind::Edited => "Edited",
                Kind::Picture => "Picture",
                Kind::Rich => "Notes",
                Kind::Page => "Page",
                Kind::Status => "Status",
                Kind::Email => "Email",
                Kind::Phone => "Phone",
                Kind::Files => "Files",
                Kind::Id => "ID",
                Kind::Formula => "Formula",
                Kind::Relation => "Relation",
                Kind::Rollup => "Rollup",
                Kind::Person => "Person",
                Kind::Button => "Button",
                Kind::Title | Kind::Text => "Text",
            };
            let name = free_name(db, name);
            db.properties.push(Property::new(id, &name, kind));
            give_stages(db, id);
        }
        "property-name" => {
            db.property_mut(a)?.name = text.to_string();
            step = Step::Typing;
        }
        "property-type" => {
            let kind = Kind::from_number(b).filter(|kind| *kind != Kind::Title)?;
            let old = db.property(a).filter(|p| p.kind != Kind::Title && p.kind != kind)?.clone();
            let old_name = old.later_type.as_deref().unwrap_or(old.kind.name());
            for view in &mut db.views {
                view.rules.retain(|rule| rule.property != a);
            }
            let property = db.property_mut(a)?;
            // The options stay, for the way back.
            property.kind = kind;
            property.later_type = None;
            give_stages(db, a);
            let key = a.to_string();
            for at in 0..db.rows.len() {
                let row = &db.rows[at];
                let was = row.cells.get(&key).cloned();
                let before = row.kept.get(&key).and_then(|kept| kept.get(kind.name())).cloned();
                if was.is_none() && before.is_none() && !matches!(old.kind, Kind::Created | Kind::Edited) && !old.is_computed() {
                    continue;
                }
                let text = row.text(&old);
                let value = before.or_else(|| {
                    // Of several options, a select keeps the first; of a time, a date the day.
                    let text = match (old.kind, kind) {
                        (old, Kind::Select | Kind::Status) if old.is_multi() => text.split(", ").next().unwrap_or(""),
                        (Kind::Created | Kind::Edited, Kind::Date) => text.get(..10).unwrap_or(""),
                        (Kind::Progress, Kind::Number) => text.trim_end_matches('%'),
                        _ => &text,
                    };
                    db.parse(a, text).filter(|value| !value.is_null() && *value != json!(""))
                });
                let row = db.row_mut(at);
                if let Some(was) = was {
                    let kept = row.kept.entry(key.clone()).or_insert_with(|| json!({}));
                    if !kept.is_object() {
                        *kept = json!({});
                    }
                    kept[old_name] = was;
                }
                match value {
                    Some(value) => row.cells.insert(key.clone(), value),
                    None => row.cells.remove(&key),
                };
            }
        }
        "property-copy" => {
            let at = db.properties.iter().position(|p| p.id == a).filter(|at| *at > 0)?;
            let mut copy = db.properties[at].clone();
            copy.name = free_name(db, &copy.name);
            copy.id = db.claim();
            let mut ids: HashMap<i32, i32> = HashMap::new();
            for option in &mut copy.options {
                let id = db.claim();
                ids.insert(option.id, id);
                option.id = id;
            }
            let renamed = |value: &Value| json!(ids.get(&number(Some(value))));
            let (from, to) = (a.to_string(), copy.id.to_string());
            for row in &mut db.rows {
                let value = match row.cells.get(&from) {
                    Some(Value::Array(items)) if copy.kind.is_multi() => {
                        let known = items.iter().map(renamed).filter(|id| !id.is_null());
                        Value::Array(known.collect())
                    }
                    Some(value) if copy.kind.has_options() => renamed(value),
                    Some(value) => value.clone(),
                    None => continue,
                };
                if !value.is_null() {
                    Rc::make_mut(row).cells.insert(to.clone(), value);
                }
            }
            db.properties.insert(at + 1, copy);
        }
        "property-move" => {
            let from = db.properties.iter().position(|p| p.id == a).filter(|at| *at > 0)?;
            if a == b {
                return None;
            }
            let property = db.properties.remove(from);
            let to = db.properties.iter().position(|p| p.id == b).unwrap_or(db.properties.len());
            db.properties.insert(to.max(1), property);
        }
        "property-width" => {
            db.property_mut(a)?.width = (b as f32).clamp(MIN_WIDTH, MAX_WIDTH);
        }
        "property-delete" => {
            db.property(a).filter(|p| p.kind != Kind::Title)?;
            db.properties.retain(|p| p.id != a);
            let key = a.to_string();
            for row in &mut db.rows {
                if row.cells.contains_key(&key) || row.kept.contains_key(&key) {
                    let row = Rc::make_mut(row);
                    row.cells.remove(&key);
                    row.kept.remove(&key);
                }
            }
            for template in &mut db.templates {
                template.cells.remove(&key);
            }
            db.forget(a);
        }

        // ---- the database and its views ----
        "name" => {
            db.name = text.to_string();
            step = Step::Typing;
        }
        "view" => {
            db.active = usize::try_from(a).ok().filter(|at| *at < db.views.len())?;
            step = Step::Quiet;
        }
        "view-add" => {
            let (kind, _) = *ViewKind::ALL.get(usize::try_from(a).ok()?)?;
            let mut view = read_view(&Value::Null, kind, &db.properties);
            view.id = db.claim();
            // Cards and lines start calm: a few properties, and the rest can be shown.
            if matches!(kind, ViewKind::Gallery | ViewKind::List) {
                let quiet = |p: &&Property| !matches!(p.kind, Kind::Title | Kind::Picture);
                let more = db.properties.iter().filter(quiet).skip(3);
                let pictures = db.properties.iter().filter(|p| p.kind == Kind::Picture);
                view.hidden = more.chain(pictures).map(|p| p.id).collect();
            }
            db.views.push(view);
            db.active = db.views.len() - 1;
        }
        "view-copy" => {
            let mut view = db.view().clone();
            view.id = db.claim();
            if !view.name.is_empty() {
                view.name = format!("{} copy", view.name);
            }
            db.active += 1;
            db.views.insert(db.active, view);
        }
        "view-move" => {
            let from = usize::try_from(a).ok().filter(|at| *at < db.views.len())?;
            let to = usize::try_from(b).ok().filter(|at| *at < db.views.len())?;
            let view = db.views.remove(from);
            db.views.insert(to, view);
            db.active = match db.active {
                at if at == from => to,
                at if from < at && at <= to => at - 1,
                at if to <= at && at < from => at + 1,
                at => at,
            };
        }
        "view-icon" => db.view_mut().icon = text.to_string(),
        "chart-shape" | "chart-of" | "chart-total" => {
            let mut chart = db.chart();
            match name {
                "chart-shape" => chart.set_shape(a)?,
                "chart-of" if a == 0 => chart.of = 0,
                "chart-of" => chart.of = db.property(a).filter(|p| p.kind.can_add())?.id,
                _ => chart.total = chart::TOTALS.into_iter().find(|total| total.name() == text)?,
            }
            db.view_mut().rest.insert("chart".into(), chart.to_value());
        }
        "card-size" => db.view_mut().size = a.clamp(0, 2),
        "card-fit" => db.view_mut().fit = !db.view().fit,
        "card-cover" => {
            db.view_mut().cover = match a {
                0 => Cover::Auto,
                -1 => Cover::None,
                id => Cover::Property(
                    db.property(id).filter(|p| p.kind == Kind::Picture)?.id,
                ),
            };
        }
        "view-name" => {
            db.view_mut().name = text.to_string();
            step = Step::Typing;
        }
        "view-delete" => {
            if db.views.len() < 2 {
                return None;
            }
            db.views.remove(db.active);
            db.active = db.active.saturating_sub(1);
        }
        "group" => {
            if a != 0 {
                let on_board = db.view().kind == ViewKind::Board;
                db.property(a).filter(|p| {
                    p.kind.can_group() || (!on_board && p.kind != Kind::Picture)
                })?;
            }
            db.view_mut().group = a;
            db.view_mut().folded.clear();
        }
        "group-then" => {
            if a > 0 {
                db.property(a).filter(|p| Database::can_be_second(p.kind) && p.id != db.view().group)?;
                db.view_mut().rest.insert("then".into(), json!(a));
            } else {
                db.view_mut().rest.remove("then");
            }
        }
        "fold" => {
            let folded = &mut db.view_mut().folded;
            match folded.iter().position(|id| *id == a) {
                Some(at) => drop(folded.remove(at)),
                None => folded.push(a),
            }
            step = Step::Quiet;
        }
        "paint" => {
            if a > 0 {
                db.property(a).filter(|p| p.kind.has_options() || p.kind == Kind::Check)?;
                db.view_mut().rest.insert("paint".into(), json!(a));
            } else {
                db.view_mut().rest.remove("paint");
            }
        }
        "hide" => {
            db.property(a).filter(|p| p.kind != Kind::Title)?;
            let hidden = &mut db.view_mut().hidden;
            match hidden.iter().position(|id| *id == a) {
                Some(at) => drop(hidden.remove(at)),
                None => hidden.push(a),
            }
        }
        "total" => {
            let kind = db.property(a)?.kind;
            let total = usize::try_from(b).ok().and_then(|b| Total::of(kind).get(b)).copied();
            let totals = &mut db.view_mut().totals;
            totals.retain(|(id, _)| *id != a);
            totals.extend(total.map(|total| (a, total)));
        }
        "calendar-date" => {
            db.property(a).filter(|p| p.kind.is_date())?;
            db.view_mut().date = a;
        }
        "calendar-week" => {
            db.view_mut().week = a == 1;
            step = Step::Quiet;
        }
        "sort" => {
            db.property(a)?;
            let sorts = &mut db.view_mut().sorts;
            let at = sorts.iter().position(|sort| sort.property == a);
            match (at, b) {
                (Some(at), 0) => drop(sorts.remove(at)),
                (None, 0) => {}
                (Some(at), _) => sorts[at].down = b < 0,
                (None, _) => sorts.push(Sort { property: a, down: b < 0 }),
            }
        }
        "filter-add" => {
            let op = Op::of(db.property(a)?.kind)[0];
            // Into this group; -1 makes a new one, which starts as "or".
            let groups = &mut db.view_mut().rule_groups;
            let group = if b < 0 {
                let id = groups.iter().map(|group| group.id).max().unwrap_or(0) + 1;
                groups.push(RuleGroup { id, any: true });
                id
            } else {
                b
            };
            if group != 0 && !groups.iter().any(|g| g.id == group) {
                return None;
            }
            db.view_mut().rules.push(Rule { property: a, op, value: Value::Null, group });
        }
        "filter-property" => {
            let op = Op::of(db.property(b)?.kind)[0];
            let group = rule_mut(db, a)?.group;
            *rule_mut(db, a)? = Rule { property: b, op, value: Value::Null, group };
        }
        "filter-op" => {
            let property = rule_mut(db, a)?.property;
            let op = *Op::of(db.property(property)?.kind).get(usize::try_from(b).ok()?)?;
            rule_mut(db, a)?.op = op;
        }
        "filter-value" => {
            let property = rule_mut(db, a)?.property;
            let property = db.property(property)?;
            let number_in = text.trim().parse::<i32>().ok();
            let value = match property.kind {
                _ if text.trim().is_empty() => Value::Null,
                kind if kind.has_options() => json!(property.option(number_in?)?.id),
                Kind::Date | Kind::Created | Kind::Edited => json!(format_date(number_in.filter(|date| valid_date(*date))?)),
                Kind::Number | Kind::Progress | Kind::Id => json!(parse_number(text.trim_end_matches('%'))?),
                _ => {
                    step = Step::Typing;
                    json!(text)
                }
            };
            if property.kind.is_number() || property.kind == Kind::Id {
                step = Step::Typing;
            }
            rule_mut(db, a)?.value = value;
        }
        "filter-remove" => {
            rule_mut(db, a)?;
            let view = db.view_mut();
            view.rules.remove(a as usize);
            let rules = &view.rules;
            view.rule_groups.retain(|group| rules.iter().any(|rule| rule.group == group.id));
        }
        "filter-any" if a == 0 => db.view_mut().any = !db.view().any,
        "filter-any" => {
            let group = db.view_mut().rule_groups.iter_mut().find(|group| group.id == a)?;
            group.any = !group.any;
        }
        _ => return None,
    }
    Some(step)
}

fn option_mut(db: &mut Database, property: i32, option: i32) -> Option<&mut Choice> {
    db.property_mut(property)?.options.iter_mut().find(|o| o.id == option)
}

fn rule_mut(db: &mut Database, at: i32) -> Option<&mut Rule> {
    db.view_mut().rules.get_mut(usize::try_from(at).ok()?)
}

/// Select: takes this option. Multi-select: switches it on or off.
fn pick(db: &mut Database, row: usize, property: i32, option: i32) -> Option<()> {
    let property = db.property(property)?.clone();
    property.option(option)?;
    let mut chosen: Vec<i32> = db.rows[row].choices(&property).iter().map(|c| c.id).collect();
    let value = match property.kind {
        Kind::Select | Kind::Status => json!(option),
        Kind::Multi | Kind::Person => {
            if chosen.contains(&option) {
                chosen.retain(|id| *id != option);
            } else {
                chosen.push(option);
            }
            json!(chosen)
        }
        _ => return None,
    };
    db.row_mut(row).set(property.id, value);
    Some(())
}

/// The same time, length and reminder on another day.
fn on_day(old: Option<When>, day: i32) -> Value {
    let Some(mut when) = old else { return json!(format_date(day)) };
    if when.end > 0 {
        when.end = add_days(day, clock::days_between(when.day, when.end) as i32);
    }
    when.day = day;
    when.to_value()
}

/// What a new status column starts with.
fn give_stages(db: &mut Database, property: i32) {
    let empty = |p: &&Property| p.kind == Kind::Status && p.options.is_empty();
    if db.property(property).filter(empty).is_none() {
        return;
    }
    for (name, level, tint) in stages::PRESETS[0].1 {
        let id = db.claim();
        if let Some(property) = db.property_mut(property) {
            property.options.push(Choice { id, name: name.to_string(), tint: *tint, level: *level, most: 0 });
        }
    }
}

/// `from`: the group the row leaves. A multi-select row stays in its other groups.
fn put_in_group(row: &mut Row, property: &Property, from: Option<i32>, to: i32) {
    let value = match property.kind {
        Kind::Check => json!(to == 1),
        Kind::Multi | Kind::Person if to != 0 => {
            let mut chosen: Vec<i32> = row.choices(property).iter().map(|c| c.id).collect();
            chosen.retain(|id| Some(*id) != from && *id != to);
            chosen.push(to);
            json!(chosen)
        }
        _ if to == 0 => Value::Null,
        _ => json!(to),
    };
    row.set(property.id, value);
}

/// `before` 0, or a row that is gone: to the end.
fn move_row(db: &mut Database, row: i32, before: i32) -> Option<()> {
    let from = db.row_at(row)?;
    if row != before {
        let row = db.rows.remove(from);
        let to = db.row_at(before).unwrap_or(db.rows.len());
        db.rows.insert(to, row);
    }
    Some(())
}

/// Gives a new row what the open filter asks for, where that is clear, so that it does not
/// vanish the moment it is made.
fn fill_for_filter(db: &Database, row: &mut Row) {
    let view = db.view();
    if view.any && view.rules.len() > 1 {
        return;
    }
    let loose = |rule: &&Rule| {
        let any = view.rule_groups.iter().any(|group| group.id == rule.group && group.any);
        !any || view.rules.iter().filter(|other| other.group == rule.group).count() == 1
    };
    for rule in view.rules.iter().filter(loose) {
        let Some(property) = db.property(rule.property) else { continue };
        let value = match (rule.op, property.kind) {
            (Op::Checked, _) => json!(true),
            (Op::Has, _) if !rule.value.is_null() => json!([rule.value]),
            (Op::Today, Kind::Date) => json!(format_date(today())),
            (_, Kind::Created | Kind::Edited | Kind::Id | Kind::Formula | Kind::Rollup) => continue,
            (Op::Is, Kind::Rich) if !rule.value.is_null() => json!([{ "t": rule.value }]),
            (Op::Is, _) => rule.value.clone(),
            _ => continue,
        };
        row.set(property.id, value);
    }
}

fn free_name(db: &Database, name: &str) -> String {
    let taken = |name: &str| db.properties.iter().any(|p| p.name == name);
    let mut free = name.to_string();
    let mut number = 2;
    while taken(&free) {
        free = format!("{name} {number}");
        number += 1;
    }
    free
}

/// Fills cells to the right and downwards, in the order that is on the screen. Rows that are
/// missing are added; columns are not. A cell whose text does not fit its type stays as it was.
fn paste(db: &mut Database, row: i32, property: i32, text: &str) -> Option<()> {
    let columns: Vec<i32> = db.shown_properties().iter().map(|p| p.id).collect();
    let left = columns.iter().position(|id| *id == property)?;
    let columns = &columns[left..];
    let shown: Vec<i32> = db.shown_rows().iter().map(|i| db.rows[*i].id).collect();
    let top = shown.iter().position(|id| *id == row)?;
    for (y, cells) in crate::table::parse_grid(text).iter().enumerate() {
        let at = match shown.get(top + y) {
            Some(id) => db.row_at(*id)?,
            None => {
                let id = db.claim();
                db.rows.push(Rc::new(Row { id, ..Row::default() }));
                db.rows.len() - 1
            }
        };
        for (cell, column) in cells.iter().zip(columns) {
            if let Some(value) = db.parse(*column, cell) {
                db.row_mut(at).set(*column, value);
            }
        }
    }
    Some(())
}

/// The name, then the open view's rows, tab-separated under the property names.
pub fn plain_text(data: &Value) -> String {
    let db = Database::read(data);
    let mut lines = Vec::new();
    if !db.name.is_empty() {
        lines.push(db.name.clone());
    }
    let names: Vec<&str> = db.properties.iter().map(|p| p.name.as_str()).collect();
    lines.push(crate::table::to_line(&names));
    for row in db.shown_rows() {
        let cells: Vec<String> = db.properties.iter().map(|p| db.rows[row].text(p)).collect();
        lines.push(crate::table::to_line(&cells));
    }
    lines.join("\n")
}
