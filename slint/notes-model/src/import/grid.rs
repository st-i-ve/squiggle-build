//! Notion's databases, from CSV and from HTML tables, as the data of a database block.

use serde_json::{Value, json};

use super::html::Node;

use crate::database::Database;
use crate::database::stages::{guess_level, is_stage_name};

/// A cell before the type of its column is settled.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    /// Chosen options with their colours. 0: not known.
    pub tags: Vec<(String, u32)>,
    pub check: Option<bool>,
    /// Where the links in it go, if there is nothing but links.
    pub links: Vec<String>,
    /// The pages of the export that all of those links lead to.
    pub docs: Vec<usize>,
    /// The names of those pages here.
    pub pages: Vec<String>,
    /// Files that all of those links lead to, by their place in `Plan::files`.
    pub files: Vec<usize>,
    /// The text with its looks, if it has any, and later as the spans of a block.
    pub styled: Vec<Node>,
    pub spans: Value,
}

impl Cell {
    pub fn plain(text: &str) -> Cell {
        Cell { text: text.trim().to_string(), ..Cell::default() }
    }

    /// Text that can be a list of pages, as Notion writes it: "Name (Path%20to/Page.md), …".
    pub fn listed(text: &str) -> Cell {
        let mut cell = Cell::plain(text);
        let whole = cell.text.clone();
        let mut rest = whole.as_str();
        while let Some((_, after)) = rest.split_once(" (") {
            let Some((address, next)) = after.split_once(')') else { break };
            let page = address.ends_with(".md") || address.starts_with("https://www.notion.so/");
            if !page || address.contains(' ') || !(next.is_empty() || next.starts_with(", ")) {
                break;
            }
            cell.links.push(address.to_string());
            rest = next.trim_start_matches(", ");
        }
        if !rest.is_empty() {
            cell.links.clear();
        }
        cell
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.tags.is_empty() && self.check.is_none()
    }

    pub fn shown(&self) -> String {
        if !self.tags.is_empty() {
            let names: Vec<&str> = self.tags.iter().map(|(name, _)| name.as_str()).collect();
            return names.join(", ");
        }
        match self.check {
            Some(true) => "Yes".into(),
            Some(false) => "No".into(),
            None => self.text.clone(),
        }
    }

    fn checked(&self) -> Option<bool> {
        self.check.or(match self.text.to_ascii_lowercase().as_str() {
            "yes" | "true" => Some(true),
            "no" | "false" => Some(false),
            _ => None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    /// CSV does not say. The values decide.
    Unknown,
    Title,
    Text,
    Number,
    Select,
    Multi,
    Date,
    Check,
    Link,
    /// The row's own times.
    Created,
    Edited,
    Pages,
    Pictures,
    /// Text with looks.
    Rich,
}

/// What Notion calls a type, in a class of its HTML: `property-row-multi_select` or
/// `typesMultipleSelect`. The text is set for types this app does not have.
pub fn hint(class: &str) -> (Hint, Option<&'static str>) {
    let name = class.strip_prefix("property-row-").or(class.strip_prefix("types")).unwrap_or("");
    let name: String =
        name.chars().filter(char::is_ascii_alphabetic).collect::<String>().to_ascii_lowercase();
    match name.as_str() {
        "title" => (Hint::Title, None),
        "text" | "richtext" => (Hint::Text, None),
        "number" => (Hint::Number, None),
        "select" => (Hint::Select, None),
        "status" => (Hint::Select, Some("status")),
        "multiselect" | "multipleselect" => (Hint::Multi, None),
        "date" => (Hint::Date, None),
        "checkbox" => (Hint::Check, None),
        "createdtime" | "createdat" => (Hint::Created, None),
        "lasteditedtime" | "lasteditedat" => (Hint::Edited, None),
        "autoincrementid" | "uniqueid" | "id" => (Hint::Number, Some("ID")),
        "relation" => (Hint::Pages, None),
        "rollup" => (Hint::Unknown, Some("rollup")),
        "formula" => (Hint::Unknown, Some("formula")),
        "person" | "people" => (Hint::Text, Some("person")),
        "createdby" => (Hint::Text, Some("created by")),
        "lasteditedby" => (Hint::Text, Some("last edited by")),
        "file" | "files" => (Hint::Pictures, None),
        "url" => (Hint::Link, None),
        "email" => (Hint::Text, Some("email")),
        "phone" | "phonenumber" => (Hint::Text, Some("phone")),
        "place" | "location" => (Hint::Text, Some("place")),
        "" => (Hint::Unknown, None),
        _ => (Hint::Text, Some("other")),
    }
}

/// The colour of a name such as `pink_background`: a place in `COLORS` counted from 1, or 0.
/// Notion's teal is what it shows as green. Pink becomes red and brown becomes orange.
pub fn color(name: &str) -> u32 {
    let name = name.to_ascii_lowercase();
    let known = [
        ("gray", 1), ("red", 2), ("pink", 2), ("orange", 3), ("brown", 3), ("yellow", 4),
        ("green", 5), ("teal", 5), ("blue", 7), ("purple", 8),
    ];
    known.iter().find(|(word, _)| name.contains(word)).map_or(0, |(_, color)| *color)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub hint: Hint,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// As many as there are columns.
    pub cells: Vec<Cell>,
    /// The page of this row.
    pub page: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

/// Which number of 03/04/2024 is the day. `None`: nothing in the export tells.
pub type DayFirst = Option<bool>;

const MONTHS: [&str; 12] = [
    "january", "february", "march", "april", "may", "june", "july", "august", "september",
    "october", "november", "december",
];

fn month(word: &str) -> Option<u32> {
    let word = word.trim_end_matches('.').to_ascii_lowercase();
    if word.len() < 3 {
        return None;
    }
    let at = MONTHS.iter().position(|name| name.starts_with(&word));
    at.map(|at| at as u32 + 1)
}

fn numbers(word: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = word
        .split(['/', '-', '.'])
        .map(|part| part.parse().ok().filter(|_| part.len() <= 4))
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// Whether a date such as 25/12/2024 shows which number is the day.
pub fn day_first(text: &str) -> DayFirst {
    let word = text.trim().trim_start_matches('@').split_whitespace().next()?;
    match numbers(word)? {
        [first, second, year] if year > 999 && second <= 12 && first > 12 => Some(true),
        [first, second, year] if year > 999 && first <= 12 && second > 12 => Some(false),
        _ => None,
    }
}

/// Reads a date as `YYYY-MM-DD`. The second value is false if there was more, such as a time or
/// an end date. Months are read in English only.
pub fn day(text: &str, first: DayFirst) -> Option<(String, bool)> {
    let mut whole = true;
    let mut text = text.trim().trim_start_matches('@').trim();
    if let Some((start, _)) = text.split_once('→') {
        text = start.trim();
        whole = false;
    }
    let text = text.replace(',', " ");
    let mut words: Vec<&str> = text.split_whitespace().collect();
    // "2024-03-01T08:00"
    if let Some((date, time)) = words.first().copied().and_then(|word: &str| word.split_once('T'))
        && date.len() == 10
        && !time.is_empty()
    {
        words[0] = date;
        whole = false;
    }
    let number = |word: &str| word.trim_end_matches('.').parse::<u32>().ok();
    let one = words.first().and_then(|word| numbers(word));
    let (year, month, date, used) = if let Some([a, b, c]) = one {
        if a > 999 {
            (a, b, c, 1)
        } else {
            let first = match (a > 12, b > 12) {
                (true, _) => true,
                (_, true) => false,
                _ if a == b => true,
                _ => first?,
            };
            if first { (c, b, a, 1) } else { (c, a, b, 1) }
        }
    } else {
        let &[a, b, year, ..] = words.as_slice() else { return None };
        let (month, date) = match month(a) {
            Some(month) => (month, number(b)?),
            None => (month(b)?, number(a)?),
        };
        (number(year)?, month, date, 3)
    };
    // What follows can only be a time: "8:45 AM (GMT+2)".
    match words.get(used) {
        Some(word) if word.contains(':') => whole = false,
        Some(_) => return None,
        None => {}
    }
    let longest = crate::database::days_in_month(year as i32, month as i32) as u32;
    let good = (1000..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=longest).contains(&date);
    good.then(|| (format!("{year:04}-{month:02}-{date:02}"), whole))
}

/// Nothing, a sign such as "%", "€" or "R$", or a currency such as "CHF".
fn is_unit(text: &str) -> bool {
    let letters = text.chars().filter(char::is_ascii_alphabetic).count();
    text.chars().count() <= 3
        && !text.contains(['+', '#', '(', ')', '/', '.', ':', '\"', '\''])
        && (letters == 0
            || (letters == 3 && text.chars().all(|c| c.is_ascii_uppercase()))
            || (letters < 3 && text.ends_with('$')))
}

/// The minutes since 1970 of a date with a time, as the clock on the wall shows it.
fn minutes(text: &str, first: DayFirst) -> Option<i64> {
    let (date, _) = day(text, first)?;
    let mut parts = date.split('-').filter_map(|part| part.parse::<i64>().ok());
    let (year, month, date) = (parts.next()?, parts.next()?, parts.next()?);
    // Days since 1970, with March as the first month so that leap days come last.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + date - 1 - 719_468;
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c == 'T').collect();
    let at = words.iter().position(|word| word.contains(':'));
    let mut time = 0;
    if let Some(at) = at {
        let low = words[at].to_ascii_lowercase();
        let clock = low.trim_end_matches(char::is_alphabetic);
        let mut numbers = clock.split(':').map(|part| part.parse::<i64>().ok());
        let (mut hour, minute) = (numbers.next()??, numbers.next()??);
        let half = words.get(at + 1).copied().unwrap_or_default().to_ascii_lowercase();
        if (low.ends_with("pm") || half == "pm") && hour < 12 {
            hour += 12;
        } else if (low.ends_with("am") || half == "am") && hour == 12 {
            hour = 0;
        }
        if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
            return None;
        }
        time = hour * 60 + minute;
    }
    Some(days * 1440 + time)
}

/// "$1,234.56" is ("$", 1234.56, "").
fn amount(text: &str) -> Option<(String, f64, String)> {
    let text = text.trim();
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let end = text.rfind(|c: char| c.is_ascii_digit())? + 1;
    let mut before = text[..start].trim().to_string();
    let after = text[end..].trim().to_string();
    let mut minus = false;
    if before.contains('-') {
        minus = true;
        before = before.replacen('-', "", 1).trim().to_string();
    }
    let mut digits = text[start..end].to_string();
    if digits.contains(',') {
        // Only as "1,234,567.8".
        let whole = digits.split('.').next().unwrap_or_default();
        let mut groups = whole.split(',');
        let first = groups.next().unwrap_or_default();
        if !(1..=3).contains(&first.len()) || groups.any(|group| group.len() != 3) {
            return None;
        }
        digits = digits.replace(',', "");
    }
    // "007" is a code, not a number, and so is a very long one.
    if (digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0."))
        || digits.len() > 15
        || !is_unit(&before)
        || !is_unit(&after)
        || (minus && before.contains(char::is_alphabetic))
    {
        return None;
    }
    let number: f64 = digits.parse().ok()?;
    Some((before, if minus { -number } else { number }, after))
}

/// Reads CSV: quotes, quotes in quotes, and line ends in quotes.
pub fn read_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
    rows
}

impl Grid {
    /// The place of a column, which is added if it is new.
    pub fn column(&mut self, name: &str, hint: Hint) -> usize {
        if let Some(at) = self.columns.iter().position(|column| column.name == name) {
            if self.columns[at].hint == Hint::Unknown {
                self.columns[at].hint = hint;
            }
            return at;
        }
        self.columns.push(Column { name: name.to_string(), hint });
        for row in &mut self.rows {
            row.cells.push(Cell::default());
        }
        self.columns.len() - 1
    }

    /// Fills a cell unless it has something in it.
    pub fn fill(&mut self, row: usize, column: usize, cell: &Cell) {
        if let Some(old) = self.rows.get_mut(row).and_then(|row| row.cells.get_mut(column))
            && old.is_empty()
        {
            *old = cell.clone();
        }
    }

    pub fn add_row(&mut self, page: Option<String>) -> usize {
        self.rows.push(Row { cells: vec![Cell::default(); self.columns.len()], page });
        self.rows.len() - 1
    }

    /// The data of a database block. `offset` is how many minutes this PC's clock is ahead of
    /// UTC, and `note` is told what does not fit.
    pub fn to_value(&self, first: DayFirst, offset: i64, note: &mut dyn FnMut(&str, &str)) -> Value {
        // An own answer in this database counts more than one from elsewhere in the export.
        let texts = || self.rows.iter().flat_map(|row| &row.cells).map(|cell| cell.text.as_str());
        let first = texts().find_map(day_first).or(first);

        let title = self.columns.iter().position(|column| column.hint == Hint::Title).unwrap_or(0);
        let mut ids = 0;
        let mut id = || {
            ids += 1;
            ids
        };
        let mut properties = Vec::new();
        let mut times: Vec<[Option<i64>; 2]> = vec![[None; 2]; self.rows.len()];
        let mut rows: Vec<serde_json::Map<String, Value>> =
            self.rows.iter().map(|_| serde_json::Map::new()).collect();
        let order = std::iter::once(title).chain((0..self.columns.len()).filter(|at| *at != title));
        for at in order.filter(|at| *at < self.columns.len()) {
            let column = &self.columns[at];
            let cells: Vec<&Cell> = self.rows.iter().map(|row| &row.cells[at]).collect();
            let mut name = column.name.clone();
            let hint = if at == title { Hint::Title } else { settle(column.hint, &cells, first) };
            let property = id();
            let mut set = |row: usize, property: i32, value: Value| {
                rows[row].insert(property.to_string(), value);
            };
            let mut options: Vec<Value> = Vec::new();
            let mut extra = None;
            let stages = hint == Hint::Select && is_stage_name(&column.name);
            let kind = match hint {
                Hint::Select if stages => "status",
                Hint::Title => "title",
                Hint::Text | Hint::Unknown => "text",
                Hint::Check => "checkbox",
                Hint::Number => "number",
                Hint::Date => "date",
                Hint::Select => "select",
                Hint::Multi => "multi-select",
                Hint::Link => "link",
                Hint::Created => "created-time",
                Hint::Edited => "edited-time",
                Hint::Pages => "page",
                Hint::Pictures => "picture",
                Hint::Rich => "rich-text",
            };
            match hint {
                Hint::Link => {
                    for (row, cell) in cells.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                        set(row, property, json!(cell.text));
                    }
                }
                Hint::Created | Hint::Edited => {
                    for (row, cell) in cells.iter().enumerate() {
                        let time = minutes(&cell.text, first).map(|time| (time - offset) * 60_000);
                        times[row][usize::from(hint == Hint::Edited)] = time;
                    }
                }
                Hint::Pages => {
                    for (row, cell) in cells.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                        set(row, property, json!(cell.pages));
                    }
                }
                Hint::Pictures => {
                    for (row, cell) in cells.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                        // The names of the copies take their place later.
                        let files: Vec<Value> =
                            cell.files.iter().map(|file| json!({ "use": file })).collect();
                        set(row, property, json!(files));
                    }
                }
                Hint::Rich => {
                    for (row, cell) in cells.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                        let plain = || json!([{ "t": cell.text }]);
                        set(row, property, if cell.spans.is_null() { plain() } else { cell.spans.clone() });
                    }
                }
                Hint::Title | Hint::Text | Hint::Unknown => {
                    for (row, cell) in cells.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                        set(row, property, json!(cell.shown()));
                    }
                }
                Hint::Check => {
                    for (row, _) in cells.iter().enumerate().filter(|(_, c)| c.checked() == Some(true)) {
                        set(row, property, json!(true));
                    }
                }
                Hint::Number => {
                    for (row, cell) in cells.iter().enumerate() {
                        if let Some((before, number, after)) = amount(&cell.text) {
                            set(row, property, json!(number));
                            let sign = format!("{before}{after}");
                            // The same for every row: `settle` made sure of that.
                            if !sign.is_empty() && name == column.name {
                                name = format!("{} ({sign})", column.name);
                            }
                        }
                    }
                }
                Hint::Date => {
                    let mut whole = true;
                    for (row, cell) in cells.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                        match day(&cell.text, first) {
                            Some((date, all)) => {
                                set(row, property, json!(date));
                                whole &= all;
                            }
                            None => whole = false,
                        }
                    }
                    if !whole {
                        let full = id();
                        note(
                            "Times and end dates: this app's dates are single days, so the whole text is in a column of its own",
                            &format!("{}: {}", self.name, column.name),
                        );
                        for (row, cell) in cells.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
                            set(row, full, json!(cell.text));
                        }
                        extra = Some(json!({
                            "id": full, "name": format!("{} (full)", column.name), "type": "text"
                        }));
                    }
                }
                Hint::Select | Hint::Multi => {
                    let mut known: Vec<(String, i32)> = Vec::new();
                    for (row, cell) in cells.iter().enumerate() {
                        let mut chosen = Vec::new();
                        for (tag, tint) in tags(cell, hint) {
                            let found = known.iter().find(|(name, _)| *name == tag).map(|(_, id)| *id);
                            chosen.push(found.unwrap_or_else(|| {
                                let option = id();
                                let next = known.len() as u32 % 8 + 1;
                                let tint = if tint > 0 { tint } else { next };
                                options.push(json!({ "id": option, "name": tag, "tint": tint }));
                                known.push((tag, option));
                                option
                            }));
                        }
                        match (hint, chosen.first()) {
                            (_, None) => {}
                            (Hint::Select, Some(one)) => set(row, property, json!(one)),
                            _ => set(row, property, json!(chosen)),
                        }
                    }
                }
            }
            if stages {
                for option in &mut options {
                    option["level"] = json!(guess_level(option["name"].as_str().unwrap_or_default()));
                }
                options.sort_by_key(|option| option["level"].as_i64());
            }
            properties.push(json!({
                "id": property, "name": name, "type": kind, "options": options
            }));
            properties.extend(extra);
        }

        let rows: Vec<Value> = rows
            .into_iter()
            .zip(&self.rows)
            .zip(times)
            .map(|((cells, row), [created, edited])| {
                let mut value = json!({ "id": id(), "cells": cells });
                if let Some(page) = &row.page {
                    value["page"] = json!(page);
                }
                if let Some(time) = created.or(edited) {
                    value["created"] = json!(time);
                    value["edited"] = json!(edited.unwrap_or(time));
                }
                value
            })
            .collect();
        let views = views(&properties);
        let data = json!({ "name": self.name, "properties": properties, "rows": rows, "views": views });
        Database::read(&data).to_value()
    }
}

/// An export has every database as a table only. One with tasks in it, or anything else that has a
/// state or a date, also gets the views that show those.
fn views(properties: &[Value]) -> Vec<Value> {
    let named = |property: &&Value, words: &[&str]| {
        let name = property["name"].as_str().unwrap_or_default().to_lowercase();
        words.iter().any(|word| name.split(|c: char| !c.is_alphanumeric()).any(|part| part == *word))
    };
    let mut out = vec![json!({ "type": "table" })];
    let stage = properties.iter().find(|p| p["type"] == "status").map(|p| p["id"].clone());
    if let Some(stage) = &stage {
        out.push(json!({ "type": "board", "name": "Stages", "group": stage }));
        out.push(json!({ "type": "list", "name": "Open tasks", "group": stage, "hide-done": true }));
    }
    let days = ["due", "deadline", "date", "dates", "day", "when", "start"];
    let date = properties.iter().find(|p| p["type"] == "date" && named(p, &days));
    if let Some(date) = date {
        out.push(json!({ "type": "calendar", "date": date["id"].clone() }));
    }
    out
}

fn tags(cell: &Cell, hint: Hint) -> Vec<(String, u32)> {
    if !cell.tags.is_empty() {
        return cell.tags.clone();
    }
    let text = cell.shown();
    let parts = if hint == Hint::Multi { text.split(", ").collect() } else { vec![text.as_str()] };
    let mut out: Vec<(String, u32)> = Vec::new();
    for part in parts.into_iter().map(str::trim).filter(|part| !part.is_empty()) {
        if !out.iter().any(|(name, _)| name == part) {
            out.push((part.to_string(), 0));
        }
    }
    out
}

/// The type a column gets. A type that its values do not fit becomes text, so nothing is lost.
fn settle(hint: Hint, cells: &[&Cell], first: DayFirst) -> Hint {
    let full: Vec<&Cell> = cells.iter().copied().filter(|cell| !cell.is_empty()).collect();
    let numbers = || {
        let mut signs = None;
        full.iter().all(|cell| match amount(&cell.text) {
            Some((before, _, after)) => *signs.get_or_insert((before.clone(), after.clone())) == (before, after),
            None => false,
        })
    };
    let checks = || full.iter().all(|cell| cell.checked().is_some());
    match hint {
        Hint::Title | Hint::Text if full.iter().any(|cell| !cell.spans.is_null()) => Hint::Rich,
        Hint::Title | Hint::Text | Hint::Rich => Hint::Text,
        Hint::Link => {
            let web = |cell: &&Cell| {
                let low = cell.text.to_ascii_lowercase();
                (low.starts_with("http://") || low.starts_with("https://")) && !low.contains(char::is_whitespace)
            };
            if full.iter().all(web) { Hint::Link } else { Hint::Text }
        }
        Hint::Pages if full.iter().all(|cell| !cell.pages.is_empty()) => Hint::Pages,
        Hint::Pictures if full.iter().all(|cell| !cell.files.is_empty()) => Hint::Pictures,
        Hint::Pages | Hint::Pictures => Hint::Text,
        // Every row needs one, because an empty time cannot be shown.
        Hint::Created | Hint::Edited => {
            let all = cells.iter().all(|cell| minutes(&cell.text, first).is_some());
            if all { hint } else { settle(Hint::Date, cells, first) }
        }
        Hint::Number if numbers() => Hint::Number,
        Hint::Check if checks() => Hint::Check,
        Hint::Number | Hint::Check => Hint::Text,
        Hint::Date => {
            let some = full.is_empty() || full.iter().any(|cell| day(&cell.text, first).is_some());
            if some { Hint::Date } else { Hint::Text }
        }
        Hint::Select if full.iter().any(|cell| cell.tags.len() > 1) => Hint::Multi,
        Hint::Select | Hint::Multi => hint,
        Hint::Unknown if full.is_empty() => Hint::Text,
        Hint::Unknown if full.iter().all(|cell| !cell.pages.is_empty()) => Hint::Pages,
        Hint::Unknown if checks() => Hint::Check,
        Hint::Unknown if numbers() => Hint::Number,
        Hint::Unknown if full.iter().all(|cell| day(&cell.text, first).is_some()) => Hint::Date,
        Hint::Unknown => guess(&full),
    }
}

/// Short texts that come back again and again were most likely options to choose from.
fn guess(full: &[&Cell]) -> Hint {
    let short = |text: &str| text.chars().count() <= 40 && !text.contains('\n');
    let repeats = |hint: Hint| {
        let all: Vec<String> =
            full.iter().flat_map(|cell| tags(cell, hint)).map(|(name, _)| name).collect();
        let mut names = all.clone();
        names.sort();
        names.dedup();
        all.len() >= 4 && names.len() <= 20 && names.len() * 2 <= all.len()
            && names.iter().all(|name| short(name))
    };
    if repeats(Hint::Select) && !full.iter().any(|cell| cell.text.contains(", ")) {
        Hint::Select
    } else if repeats(Hint::Multi) {
        Hint::Multi
    } else {
        Hint::Text
    }
}
