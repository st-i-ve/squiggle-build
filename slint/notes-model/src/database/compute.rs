//! Columns that are worked out: formulas, rollups and the other side of a relation. And the shelf
//! of all databases there are, which relations and linked views look things up in.
//!
//! What is worked out is not in the file. It lies in `Row::computed` and is made anew when a
//! database is read or changed.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::formula::{Formula, Val};
use super::when::When;
use super::{Database, Kind, Property, Row, clock, id_in, number, parse_date};

/// A formula may look at other formulas and other databases, but not for ever.
const DEEPEST: u8 = 8;

struct Shelf {
    /// The uid of the block, and of its page.
    uid: String,
    page: String,
    db: Rc<Database>,
}

thread_local! {
    static SHELF: RefCell<Vec<Shelf>> = const { RefCell::new(Vec::new()) };
    /// Goes up with every change on the shelf.
    static EPOCH: Cell<u32> = const { Cell::new(0) };
    static FORMULAS: RefCell<HashMap<String, Rc<Result<Formula, String>>>> = RefCell::new(HashMap::new());
}

/// Another number whenever a database that others may look at has changed.
pub fn epoch() -> u32 {
    EPOCH.get()
}

pub fn new_epoch() {
    EPOCH.set(EPOCH.get().wrapping_add(1) & 0xfff);
}

fn put(uid: &str, page: Option<&str>, db: Rc<Database>) {
    SHELF.with_borrow_mut(|shelf| match shelf.iter_mut().find(|one| one.uid == uid) {
        Some(known) => {
            if let Some(page) = page {
                known.page = page.to_string();
            }
            if !Rc::ptr_eq(&known.db, &db) && *known.db != *db {
                known.db = db;
                new_epoch();
            }
        }
        None => {
            let page = page.unwrap_or_default().to_string();
            shelf.push(Shelf { uid: uid.to_string(), page, db });
            new_epoch();
        }
    });
}

/// Puts all databases of a page on the shelf. `page` is the whole page file.
pub fn shelve_page(uid: &str, page: &Value) {
    let mut found = HashSet::new();
    for block in page["blocks"].as_array().into_iter().flatten() {
        if block["type"] != "database" || !block["data"]["source"].is_null() {
            continue;
        }
        let Some(id) = block["id"].as_str() else { continue };
        found.insert(id.to_string());
        put(id, Some(uid), Rc::new(Database::read_only(id, &block["data"])));
    }
    SHELF.with_borrow_mut(|shelf| {
        let before = shelf.len();
        shelf.retain(|one| one.page != uid || found.contains(&one.uid));
        if shelf.len() != before {
            new_epoch();
        }
    });
}

/// A page is in the Trash or gone.
pub fn unshelve_page(uid: &str) {
    shelve_page(uid, &Value::Null);
}

/// One database was changed.
pub fn shelve(uid: &str, db: &Rc<Database>) {
    if !uid.is_empty() && !db.is_linked() {
        put(uid, None, db.clone());
    }
}

pub fn on_shelf(uid: &str) -> Option<Rc<Database>> {
    SHELF.with_borrow(|shelf| shelf.iter().find(|one| one.uid == uid).map(|one| one.db.clone()))
}

/// The uid of the page that has this database.
pub fn page_of(uid: &str) -> Option<String> {
    SHELF.with_borrow(|shelf| {
        shelf.iter().find(|one| one.uid == uid && !one.page.is_empty()).map(|one| one.page.clone())
    })
}

/// The database and the row that this page belongs to.
pub fn entry_of(page: &str) -> Option<(Rc<Database>, i32)> {
    let row = |db: &Database| {
        let has = |row: &&Rc<Row>| row.page().and_then(Value::as_str) == Some(page);
        db.rows.iter().find(has).map(|row| row.id)
    };
    SHELF.with_borrow(|shelf| shelf.iter().find_map(|one| Some((one.db.clone(), row(&one.db)?))))
}

/// Every page that belongs to a row, with the page that has the database.
pub fn entry_pages() -> HashMap<String, String> {
    let mut out = HashMap::new();
    SHELF.with_borrow(|shelf| {
        for one in shelf.iter().filter(|one| !one.page.is_empty()) {
            let pages = one.db.rows.iter().filter_map(|row| row.page().and_then(Value::as_str));
            out.extend(pages.map(|page| (page.to_string(), one.page.clone())));
        }
    });
    out
}

/// Uid and name of every database.
pub fn all_shelved() -> Vec<(String, String)> {
    let name = |db: &Database| if db.name.trim().is_empty() { "Untitled".into() } else { db.name.clone() };
    SHELF.with_borrow(|shelf| shelf.iter().map(|one| (one.uid.clone(), name(&one.db))).collect())
}

/// A reminder in a date cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Reminder {
    /// The same for the same reminder, and another one if it is moved.
    pub key: String,
    /// Milliseconds since 1970, UTC.
    pub at: i64,
    pub title: String,
    pub text: String,
    /// The uid of the page with the database.
    pub page: String,
}

/// Every reminder there is, in all databases.
pub fn reminders() -> Vec<Reminder> {
    let mut out = Vec::new();
    SHELF.with_borrow(|shelf| {
        for one in shelf {
            for property in one.db.properties.iter().filter(|p| p.kind == Kind::Date) {
                for row in one.db.rows.iter().filter(|row| !row.is_draft()) {
                    let Some(when) = row.when(property) else { continue };
                    let Some(at) = when.reminder() else { continue };
                    let title = row.text(&one.db.properties[0]);
                    out.push(Reminder {
                        key: format!("{}:{}:{}:{at}", one.uid, row.id, property.id),
                        at,
                        title: if title.is_empty() { "Untitled".into() } else { title },
                        text: when.text(),
                        page: one.page.clone(),
                    });
                }
            }
        }
    });
    out
}

// ---- values ----

fn formula(text: &str) -> Rc<Result<Formula, String>> {
    FORMULAS.with_borrow_mut(|known| {
        if known.len() > 500 {
            known.clear();
        }
        known.entry(text.to_string()).or_insert_with(|| Rc::new(Formula::read(text))).clone()
    })
}

pub(super) fn to_json(value: &Val) -> Value {
    match value {
        Val::Empty => Value::Null,
        // JSON has no way to write "not a number" or infinity.
        Val::Number(n) if n.is_finite() => json!((n * 1e9).round() / 1e9),
        Val::Number(_) => Value::Null,
        Val::Text(text) => json!(text),
        Val::Bool(yes) => json!(yes),
        Val::Date(day, time) => {
            let mut when = When::on(*day);
            when.time = *time;
            when.to_value_full()
        }
        Val::List(items) => items.iter().map(to_json).collect(),
    }
}

/// The text of a worked out value.
pub(super) fn show(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(yes) => if *yes { "Yes" } else { "No" }.to_string(),
        Value::Number(n) => super::show_number(n.as_f64().unwrap_or(0.0)),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(show).collect::<Vec<_>>().join(", "),
        Value::Object(map) => match map.get("error").and_then(Value::as_str) {
            Some(error) => format!("Error: {error}"),
            None => When::read(value).map(|when| when.text()).unwrap_or_default(),
        },
    }
}

impl Database {
    /// The database that a relation leads to, `None` if it is this one or not there.
    fn other(&self, property: &Property) -> Option<Rc<Database>> {
        property.to().filter(|uid| *uid != self.identity()).and_then(on_shelf)
    }

    /// Whether a relation leads to a database that is not here.
    pub fn is_lost(&self, property: &Property) -> bool {
        property.to().is_some_and(|uid| uid != self.identity() && on_shelf(uid).is_none())
    }

    /// Calls `f` with the database that a relation leads to.
    pub fn with_target<R>(&self, relation: &Property, f: impl FnOnce(&Database) -> R) -> Option<R> {
        match self.other(relation) {
            Some(other) => Some(f(&other)),
            None if self.is_lost(relation) => None,
            None => Some(f(self)),
        }
    }

    /// Whether something in here can change with another database.
    pub fn looks_elsewhere(&self) -> bool {
        self.is_linked() || self.properties.iter().any(|p| p.kind == Kind::Relation && p.to().is_some())
    }

    /// The ids of the rows in a relation cell, that are still there.
    pub fn related(&self, row: &Row, property: &Property) -> Vec<i32> {
        let ids = |value: &Value| -> Vec<i32> {
            value.as_array().into_iter().flatten().map(|id| id_in(Some(id))).filter(|id| *id > 0).collect()
        };
        let there = self.with_target(property, |target| match property.back() {
            // Every row over there that leads here.
            Some(back) => {
                let Some(back) = target.property(back) else { return Vec::new() };
                let leads = |other: &&Rc<Row>| ids(other.get(back)).contains(&row.id);
                target.rows.iter().filter(leads).map(|other| other.id).collect()
            }
            None => {
                let mut wanted = ids(row.get(property));
                if wanted.len() > 8 {
                    let known: HashSet<i32> = target.rows.iter().map(|row| row.id).collect();
                    wanted.retain(|id| known.contains(id));
                } else {
                    wanted.retain(|id| target.row_at(*id).is_some());
                }
                wanted
            }
        });
        there.unwrap_or_default()
    }

    /// The titles of the rows in a relation cell.
    pub fn related_titles(&self, row: &Row, property: &Property) -> Vec<(i32, String)> {
        let ids = self.related(row, property);
        let titles = self.with_target(property, |target| {
            let title = |id: &i32| {
                let text = target.rows[target.row_at(*id)?].text(&target.properties[0]);
                Some((*id, if text.is_empty() { "Untitled".to_string() } else { text }))
            };
            ids.iter().filter_map(title).collect()
        });
        titles.unwrap_or_default()
    }

    fn value_of(&self, row: &Row, property: &Property, depth: u8) -> Result<Val, String> {
        if depth > DEEPEST {
            return Err("This goes round in a circle".into());
        }
        let list = |items: Vec<String>| Val::List(items.into_iter().map(Val::Text).collect());
        let text = |text: String| if text.is_empty() { Val::Empty } else { Val::Text(text) };
        let time = |time: i64| match clock::day_and_minute(time) {
            (0, _) => Val::Empty,
            (day, minute) => Val::Date(day, Some(minute)),
        };
        Ok(match property.kind {
            Kind::Number | Kind::Progress => row.get(property).as_f64().map_or(Val::Empty, Val::Number),
            Kind::Check => Val::Bool(row.is_checked(property)),
            Kind::Created => time(row.created),
            Kind::Edited => time(row.edited),
            Kind::Date => match row.when(property) {
                None => Val::Empty,
                Some(when) if when.end > 0 || when.end_time.is_some() => Val::List(vec![
                    Val::Date(when.day, when.time),
                    Val::Date(when.last(), when.end_time),
                ]),
                Some(when) => Val::Date(when.day, when.time),
            },
            Kind::Multi | Kind::Person => {
                list(row.choices(property).iter().map(|c| c.name.clone()).collect())
            }
            Kind::Page => list(row.pages(property).iter().map(super::page_title).collect()),
            Kind::Picture | Kind::Files => {
                list(row.pictures(property).iter().map(|p| p.1.to_string()).collect())
            }
            Kind::Relation => list(self.related_titles(row, property).into_iter().map(|r| r.1).collect()),
            Kind::Id => row.get(property).as_f64().map_or(Val::Empty, Val::Number),
            Kind::Formula => {
                if property.setting("formula").trim().is_empty() {
                    return Ok(Val::Empty);
                }
                let formula = formula(property.setting("formula"));
                let formula = formula.as_ref().as_ref().map_err(String::clone)?;
                let failed = RefCell::new(None);
                let find = |name: &str| {
                    let known = self.properties.iter().find(|p| p.name == name);
                    let known = known.or_else(|| {
                        let wanted = name.to_lowercase();
                        self.properties.iter().find(|p| p.name.to_lowercase() == wanted)
                    });
                    match self.value_of(row, known?, depth + 1) {
                        Ok(value) => Some(value),
                        Err(error) => {
                            failed.replace(Some(error));
                            Some(Val::Empty)
                        }
                    }
                };
                let value = formula.value(&find);
                if let Some(error) = failed.take() {
                    return Err(error);
                }
                value?
            }
            Kind::Rollup => self.rollup(row, property, depth)?,
            _ => text(row.text(property)),
        })
    }

    fn rollup(&self, row: &Row, property: &Property, depth: u8) -> Result<Val, String> {
        let relation = self
            .property(property.number_setting("relation"))
            .filter(|p| p.kind == Kind::Relation)
            .ok_or("Choose a relation in the settings of this column")?;
        let rows = self.related(row, relation);
        let values = self.with_target(relation, |target| {
            let wanted = target.property(property.number_setting("property")).unwrap_or(&target.properties[0]);
            let row = |id: &i32| target.row_at(*id).map(|at| &target.rows[at]);
            let values = rows.iter().filter_map(row);
            values.map(|row| target.value_of(row, wanted, depth + 1)).collect::<Result<Vec<Val>, String>>()
        });
        let values = values.ok_or("The other database is not here")??;
        let count = values.len() as f64;
        let filled: Vec<Val> = values.into_iter().flat_map(Val::flat).collect();
        let share = |part: usize| Val::Text(format!("{}%", if count > 0.0 { (part as f64 * 100.0 / count).round() } else { 0.0 }));
        let ticked = || filled.iter().filter(|value| **value == Val::Bool(true)).count();
        let dates = filled.iter().any(|value| matches!(value, Val::Date(..)));
        let mut numbers: Vec<f64> = filled.iter().filter_map(Val::number).collect();
        numbers.sort_by(f64::total_cmp);
        let end = |last: bool| {
            let sorted = |a: &&Val, b: &&Val| a.number().unwrap_or(0.0).total_cmp(&b.number().unwrap_or(0.0));
            let found = if last { filled.iter().max_by(sorted) } else { filled.iter().min_by(sorted) };
            found.cloned().unwrap_or(Val::Empty)
        };
        Ok(match property.setting("calc") {
            "unique" => {
                let mut one: Vec<Val> = Vec::new();
                for value in filled {
                    if !one.contains(&value) {
                        one.push(value);
                    }
                }
                Val::List(one)
            }
            "count" => Val::Number(count),
            "filled" => Val::Number(filled.len() as f64),
            "ticked" => Val::Number(ticked() as f64),
            "percent-ticked" => share(ticked()),
            "sum" => Val::Number(numbers.iter().sum()),
            "average" if !numbers.is_empty() => Val::Number(numbers.iter().sum::<f64>() / numbers.len() as f64),
            "median" if !numbers.is_empty() => {
                Val::Number(f64::midpoint(numbers[(numbers.len() - 1) / 2], numbers[numbers.len() / 2]))
            }
            "min" if !numbers.is_empty() => end(false),
            "max" if !numbers.is_empty() => end(true),
            "range" if !numbers.is_empty() => {
                let range = numbers[numbers.len() - 1] - numbers[0];
                if dates { Val::Text(format!("{} days", (range / 1440.0).round())) } else { Val::Number(range) }
            }
            "average" | "median" | "min" | "max" | "range" => Val::Empty,
            _ => Val::List(filled),
        })
    }

    /// Works out every column that is not in the file.
    pub(super) fn compute(&mut self) {
        let wanted: Vec<Property> = self.properties.iter().filter(|p| p.is_computed()).cloned().collect();
        let relations: Vec<Property> =
            self.properties.iter().filter(|p| p.kind == Kind::Relation).cloned().collect();
        let old = |row: &Row| !row.computed.is_empty();
        if relations.is_empty() && wanted.is_empty() && !self.rows.iter().any(|row| old(row)) {
            return;
        }
        let made: Vec<Map<String, Value>> = self
            .rows
            .iter()
            .map(|row| {
                let mut map = Map::new();
                for property in &wanted {
                    let value = if property.kind == Kind::Relation {
                        json!(self.related(row, property))
                    } else {
                        self.value_of(row, property, 0).map_or_else(|error| json!({ "error": error }), |v| to_json(&v))
                    };
                    if !value.is_null() {
                        map.insert(property.id.to_string(), value);
                    }
                }
                for property in &relations {
                    let titles = self.related_titles(row, property);
                    if !titles.is_empty() {
                        let titles = titles.into_iter().map(|(_, title)| title);
                        map.insert(format!("{}t", property.id), titles.collect());
                    }
                }
                map
            })
            .collect();
        for (at, computed) in made.into_iter().enumerate() {
            if self.rows[at].computed != computed {
                Rc::make_mut(&mut self.rows[at]).computed = computed;
            }
        }
    }

    /// Gives every row a number of its own in the columns that count. A number never comes back,
    /// even if its row is deleted. Of two rows with the same one, made on two devices, the
    /// older keeps it.
    pub(super) fn count_rows(&mut self) {
        let ids: Vec<i32> = self.properties.iter().filter(|p| p.kind == Kind::Id).map(|p| p.id).collect();
        for property in ids {
            let key = property.to_string();
            let mut order: Vec<usize> = (0..self.rows.len()).filter(|at| !self.rows[*at].is_draft()).collect();
            order.sort_by_key(|at| (self.rows[*at].created, self.rows[*at].cells.get(&key).is_none(), *at));
            let has = |row: &Row| number(row.cells.get(&key));
            let most = self.rows.iter().map(|row| has(row)).max().unwrap_or(0);
            let Some(place) = self.properties.iter().position(|p| p.id == property) else { continue };
            let mut last = most.max(self.properties[place].number_setting("last"));
            let mut taken = HashSet::new();
            for at in order {
                let own = has(&self.rows[at]);
                if own <= 0 || !taken.insert(own) {
                    last += 1;
                    taken.insert(last);
                    self.row_mut(at).cells.insert(key.clone(), json!(last));
                }
            }
            if last > 0 {
                self.properties[place].rest.insert("last".into(), json!(last));
            }
        }
    }
}

/// `2026-12-26` or a date with more, as a day.
pub(super) fn day_in(value: &Value) -> i32 {
    match value {
        Value::String(text) => parse_date(text.get(..10).unwrap_or(text)).unwrap_or(0),
        Value::Array(items) => items.first().map_or(0, day_in),
        other => When::read(other).map_or(0, |when| when.day),
    }
}
