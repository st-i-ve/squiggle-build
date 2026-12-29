//! What can be set for a column besides its name and type. The screen shows the settings of any
//! column with one and the same menu: each is a text to type, or one of some choices.

use serde_json::{Value, json};

use super::compute::{all_shelved, on_shelf};
use super::{Database, Kind, Property, Row, clock, format_date, id_in, show_number, show_time};

#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub key: &'static str,
    pub label: &'static str,
    /// The text, or the name of what is chosen.
    pub value: String,
    /// Value and name of everything that can be chosen. Empty: it is typed.
    pub choices: Vec<(String, String)>,
}

const NUMBERS: [(&str, &str); 8] = [
    ("", "1234.5"),
    ("commas", "1,234.5"),
    ("ksh", "KSh 1,234.5"),
    ("dollar", "$1,234.5"),
    ("euro", "€1,234.5"),
    ("pound", "£1,234.5"),
    ("percent", "1234.5%"),
    ("bytes", "1.2 KB"),
];
const DECIMALS: [(&str, &str); 5] = [("", "As typed"), ("0", "0"), ("1", "1"), ("2", "2"), ("3", "3")];
const DATES: [(&str, &str); 6] = [
    ("", "2026-12-26"),
    ("day-first", "26 Dec 2026"),
    ("month-first", "Dec 26, 2026"),
    ("long", "Saturday, 26 December 2026"),
    ("slashes", "26/12/2026"),
    ("relative", "Today, Tomorrow"),
];
const TIMES: [(&str, &str); 2] = [("", "14:05"), ("12", "2:05 pm")];
const CALCS: [(&str, &str); 12] = [
    ("", "Show all"),
    ("unique", "Show each once"),
    ("count", "Count the rows"),
    ("filled", "Count the values"),
    ("ticked", "Count the ticked ones"),
    ("percent-ticked", "Percent ticked"),
    ("sum", "Sum"),
    ("average", "Average"),
    ("median", "Median"),
    ("min", "Smallest or first"),
    ("max", "Largest or last"),
    ("range", "Range"),
];

impl Property {
    /// "" if it was never set.
    pub fn setting(&self, key: &str) -> &str {
        self.rest.get("settings").and_then(|all| all.get(key)).and_then(Value::as_str).unwrap_or("")
    }

    /// The id of another column.
    pub fn number_setting(&self, key: &str) -> i32 {
        match key {
            "last" => super::number(self.rest.get("last")),
            _ => self.setting(key).parse().unwrap_or(0),
        }
    }

    /// The database that a relation leads to. `None`: this one.
    pub fn to(&self) -> Option<&str> {
        Some(self.setting("to")).filter(|uid| !uid.is_empty())
    }

    /// The relation over there that this one is the other side of.
    pub fn back(&self) -> Option<i32> {
        Some(self.number_setting("back")).filter(|id| *id > 0)
    }

    /// Nobody types into it: its values are worked out.
    pub fn is_computed(&self) -> bool {
        matches!(self.kind, Kind::Formula | Kind::Rollup)
            || (self.kind == Kind::Relation && self.back().is_some())
    }
}

fn all(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(value, name)| (value.to_string(), name.to_string())).collect()
}

fn chosen(key: &'static str, label: &'static str, now: &str, choices: Vec<(String, String)>) -> Setting {
    let value = choices.iter().find(|(value, _)| value == now).map(|(_, name)| name.clone());
    Setting { key, label, value: value.unwrap_or_default(), choices }
}

fn typed(key: &'static str, label: &'static str, now: &str) -> Setting {
    Setting { key, label, value: now.to_string(), choices: Vec::new() }
}

impl Database {
    pub fn settings(&self, property: &Property) -> Vec<Setting> {
        let now = |key: &str| property.setting(key);
        let columns = |db: &Database, fits: &dyn Fn(&Property) -> bool| -> Vec<(String, String)> {
            db.properties.iter().filter(|p| fits(p)).map(|p| (p.id.to_string(), p.name.clone())).collect()
        };
        match property.kind {
            Kind::Number => vec![
                chosen("format", "Format", now("format"), all(&NUMBERS)),
                chosen("decimals", "Decimals", now("decimals"), all(&DECIMALS)),
            ],
            Kind::Formula => vec![
                typed("formula", "Formula", now("formula")),
                chosen("format", "Format", now("format"), all(&NUMBERS)),
                chosen("decimals", "Decimals", now("decimals"), all(&DECIMALS)),
            ],
            Kind::Date | Kind::Created | Kind::Edited => vec![
                chosen("date", "Date", now("date"), all(&DATES)),
                chosen("time", "Time", now("time"), all(&TIMES)),
            ],
            Kind::Id => vec![typed("prefix", "Letters in front", now("prefix"))],
            Kind::Relation => {
                let mut places = vec![(String::new(), "This database".to_string())];
                places.extend(all_shelved().into_iter().filter(|(uid, _)| uid != self.identity()));
                let mut list = vec![chosen("to", "Rows of", now("to"), places)];
                // Relations over there that lead here can be shown from this side.
                let leads = |p: &Property| {
                    p.kind == Kind::Relation
                        && p.back().is_none()
                        && p.id != property.id
                        && p.to().unwrap_or(property.to().unwrap_or(self.identity())) == self.identity()
                };
                let mut backs = vec![(String::new(), "No, rows are chosen here".to_string())];
                backs.extend(self.with_target(property, |target| columns(target, &leads)).unwrap_or_default());
                if backs.len() > 1 {
                    list.push(chosen("back", "Other side of", now("back"), backs));
                }
                if property.back().is_none() {
                    let limits = all(&[("", "Any number"), ("one", "One row")]);
                    list.push(chosen("limit", "Holds", now("limit"), limits));
                }
                list
            }
            Kind::Rollup => {
                let relations = columns(self, &|p| p.kind == Kind::Relation);
                let relation = self.property(property.number_setting("relation"));
                let relation = relation.filter(|p| p.kind == Kind::Relation);
                let there = relation.and_then(|relation| {
                    self.with_target(relation, |target| columns(target, &|p| p.id != property.id))
                });
                let mut list = vec![chosen("relation", "Relation", now("relation"), relations)];
                if let Some(there) = there {
                    list.push(chosen("property", "Column there", now("property"), there));
                    list.push(chosen("calc", "Shows", now("calc"), all(&CALCS)));
                }
                list
            }
            Kind::Button => {
                let can = |p: &Property| {
                    !p.is_computed() && !p.kind.has_files() && !matches!(p.kind, Kind::Button | Kind::Id | Kind::Created | Kind::Edited)
                };
                vec![
                    typed("label", "Text on it", now("label")),
                    chosen("property", "Changes", now("property"), columns(self, &can)),
                    typed("value", "Sets it to", now("value")),
                ]
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn set_setting(&mut self, property: i32, key: &str, value: &str) -> Option<()> {
        let known = self.property(property)?.clone();
        let setting = self.settings(&known).into_iter().find(|setting| setting.key == key)?;
        if !setting.choices.is_empty() && !setting.choices.iter().any(|(choice, _)| choice == value) {
            return None;
        }
        let rest = &mut self.property_mut(property)?.rest;
        let all = rest.entry("settings").or_insert_with(|| json!({}));
        if !all.is_object() {
            *all = json!({});
        }
        all[key] = json!(value);
        if known.kind == Kind::Relation && key == "to" {
            // The rows of one database mean nothing in another one.
            all["back"] = json!("");
            let key = property.to_string();
            for row in &mut self.rows {
                if row.cells.contains_key(&key) {
                    std::rc::Rc::make_mut(row).cells.remove(&key);
                }
            }
        }
        Some(())
    }

    /// Fills `out` with the rows a relation can hold: id, title and whether it has it already.
    pub fn relatable(&self, row: i32, property: i32, text: &str, most: usize) -> Vec<(i32, String, bool)> {
        let Some((at, property)) = self.row_at(row).zip(self.property(property)) else { return Vec::new() };
        let has = self.related(&self.rows[at], property);
        let wanted = text.trim().to_lowercase();
        let found = self.with_target(property, |target| {
            let same = target.identity() == self.identity();
            let title = |other: &std::rc::Rc<Row>| (other.id, other.text(&target.properties[0]));
            let rows = target.rows.iter().filter(|other| !other.is_draft() && !(same && other.id == row));
            let mut list: Vec<(i32, String, bool)> = rows
                .map(title)
                .filter(|(_, title)| title.to_lowercase().contains(&wanted))
                .map(|(id, title)| (id, if title.is_empty() { "Untitled".into() } else { title }, has.contains(&id)))
                .collect();
            list.sort_by_key(|(_, _, has)| !has);
            list.truncate(most);
            list
        });
        found.unwrap_or_default()
    }

    /// Where the rows of a relation are: `None` for this database.
    pub fn target_page(&self, property: &Property) -> Option<String> {
        property.to().filter(|uid| *uid != self.identity() && on_shelf(uid).is_some()).map(str::to_string)
    }
}

/// A number the way its column wants it.
fn number_text(number: f64, property: &Property) -> String {
    let decimals = property.setting("decimals").parse::<usize>().ok();
    let format = property.setting("format");
    if format == "bytes" {
        let mut size = number.abs();
        let mut unit = 0;
        while size >= 1000.0 && unit < 4 {
            size /= 1000.0;
            unit += 1;
        }
        let sign = if number < 0.0 { "-" } else { "" };
        let digits = decimals.unwrap_or(usize::from(unit > 0));
        return format!("{sign}{size:.digits$} {}", ["B", "KB", "MB", "GB", "TB"][unit]);
    }
    let plain = match decimals {
        Some(digits) => format!("{:.digits$}", number.abs()),
        None => show_number(number.abs()),
    };
    if format.is_empty() || format == "percent" {
        let sign = if number < 0.0 { "-" } else { "" };
        let after = if format == "percent" { "%" } else { "" };
        return format!("{sign}{plain}{after}");
    }
    let (whole, part) = plain.split_once('.').unwrap_or((&plain, ""));
    let mut grouped = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if !part.is_empty() {
        grouped = format!("{grouped}.{part}");
    }
    let before = match format {
        "ksh" => "KSh ",
        "dollar" => "$",
        "euro" => "€",
        "pound" => "£",
        _ => "",
    };
    format!("{}{before}{grouped}", if number < 0.0 { "-" } else { "" })
}

fn day_text(day: i32, form: &str) -> String {
    let (year, month, date) = (day / 10_000, day / 100 % 100, day % 100);
    let name = super::clock::MONTHS[(month.clamp(1, 12) - 1) as usize];
    match form {
        "day-first" => format!("{date} {} {year}", &name[..3]),
        "month-first" => format!("{} {date}, {year}", &name[..3]),
        "long" => {
            const DAYS: [&str; 7] =
                ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
            let day = DAYS[clock::weekday(day).rem_euclid(7) as usize];
            format!("{day}, {date} {name} {year}")
        }
        "slashes" => format!("{date:02}/{month:02}/{year}"),
        "relative" => match clock::days_between(clock::today(), day) {
            0 => "Today".into(),
            1 => "Tomorrow".into(),
            -1 => "Yesterday".into(),
            days @ 2..=13 => format!("In {days} days"),
            days @ -13..=-2 => format!("{} days ago", -days),
            _ => format!("{date} {} {year}", &name[..3]),
        },
        _ => format_date(day),
    }
}

fn time_text(minutes: i32, form: &str) -> String {
    if form != "12" {
        return show_time(minutes);
    }
    let hour = if minutes / 60 % 12 == 0 { 12 } else { minutes / 60 % 12 };
    format!("{hour}:{:02} {}", minutes % 60, if minutes < 720 { "am" } else { "pm" })
}

impl Row {
    /// The cell the way its column's settings want it. `text` is what is copied and searched.
    pub fn shown(&self, property: &Property) -> String {
        let set = !property.setting("format").is_empty() || !property.setting("decimals").is_empty();
        let (date, time) = (property.setting("date"), property.setting("time"));
        match property.kind {
            Kind::Number | Kind::Formula if set => match self.number(property) {
                Some(number) => number_text(number, property),
                None => self.text(property),
            },
            Kind::Date if !date.is_empty() || !time.is_empty() => {
                let when = self.when(property);
                when.map(|when| when.written(|d| day_text(d, date), |t| time_text(t, time))).unwrap_or_default()
            }
            Kind::Created | Kind::Edited if !date.is_empty() || !time.is_empty() => {
                let at = if property.kind == Kind::Created { self.created } else { self.edited };
                match clock::day_and_minute(at) {
                    (0, _) => String::new(),
                    (day, minute) => format!("{} {}", day_text(day, date), time_text(minute, time)),
                }
            }
            _ => self.text(property),
        }
    }

    /// The ids in a relation cell as they are in the file.
    pub fn relation_ids(&self, property: &Property) -> Vec<i32> {
        let list = self.get(property).as_array();
        list.into_iter().flatten().map(|id| id_in(Some(id))).filter(|id| *id > 0).collect()
    }
}
