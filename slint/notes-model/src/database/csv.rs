//! Spreadsheets as comma-separated text (RFC 4180), in and out.

use std::collections::HashSet;
use std::rc::Rc;

use serde_json::Value;

use super::{Database, Kind, Property, Row, parse_date, parse_number};

/// The whole database: names first, then every row in its own order.
pub fn to_csv(data: &Value) -> String {
    let db = Database::read(data);
    let rows: Vec<usize> = (0..db.rows.len()).collect();
    let properties: Vec<&Property> = db.properties.iter().collect();
    db.csv(&properties, &rows)
}

impl Database {
    /// The open view: its columns and its rows, filtered and sorted.
    pub fn view_csv(&self) -> String {
        self.csv(&self.shown_properties(), &self.shown_rows())
    }

    fn csv(&self, properties: &[&Property], rows: &[usize]) -> String {
        let mut out = String::new();
        line(&mut out, properties.iter().map(|p| p.name.clone()));
        for at in rows {
            line(&mut out, properties.iter().map(|p| self.rows[*at].text(p)));
        }
        out
    }
}

fn line(out: &mut String, cells: impl Iterator<Item = String>) {
    for (i, cell) in cells.enumerate() {
        if i > 0 {
            out.push(',');
        }
        let quote = cell.contains([',', ';', '"', '\n', '\r', '\t'])
            || cell.starts_with(' ')
            || cell.ends_with(' ');
        if quote {
            out.push('"');
            out.push_str(&cell.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(&cell);
        }
    }
    out.push_str("\r\n");
}

/// A new database from a CSV file. The first row has the names; the types are guessed.
pub fn from_csv(text: &str, name: &str) -> Value {
    let mut db = Database::read(&Value::Null);
    db.name = name.to_string();
    let first = parse(text).into_iter().next().and_then(|row| row.into_iter().next());
    if let Some(first) = first.filter(|first| !first.trim().is_empty()) {
        db.properties[0].name = first.trim().to_string();
    }
    let _ = add(&mut db, text);
    db.to_value()
}

/// Adds the rows of a CSV file. Columns go by their names, and those that are missing are made.
pub(super) fn add(db: &mut Database, text: &str) -> Option<()> {
    let mut rows = parse(text).into_iter();
    let names = rows.next()?;
    let rows: Vec<Vec<String>> =
        rows.filter(|row| row.iter().any(|cell| !cell.trim().is_empty())).collect();
    let mut taken = HashSet::new();
    let mut columns = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let name = name.trim();
        let cells: Vec<&str> =
            rows.iter().filter_map(|row| row.get(i)).map(|cell| cell.trim()).collect();
        let wanted = name.to_lowercase();
        let known = db
            .properties
            .iter()
            .find(|p| p.name.to_lowercase() == wanted && !taken.contains(&p.id))
            .map(|p| p.id);
        let id = match known {
            Some(id) => id,
            None if name.is_empty() && cells.iter().all(|cell| cell.is_empty()) => 0,
            None => {
                let id = db.claim();
                let name = if name.is_empty() { "Column" } else { name };
                let name = super::free_name(db, name);
                db.properties.push(Property::new(id, &name, guess(&cells)));
                id
            }
        };
        taken.insert(id);
        columns.push(id);
    }
    for cells in rows {
        let id = db.claim();
        let mut row = Row { id, ..Row::default() };
        for (cell, column) in cells.iter().zip(&columns) {
            if let Some(value) = db.parse(*column, cell) {
                row.set(*column, value);
            }
        }
        db.rows.push(Rc::new(row));
    }
    Some(())
}

/// The type that every filled cell of a column fits.
fn guess(cells: &[&str]) -> Kind {
    let filled: Vec<&str> = cells.iter().copied().filter(|cell| !cell.is_empty()).collect();
    if filled.is_empty() {
        return Kind::Text;
    }
    let all = |fits: &dyn Fn(&str) -> bool| filled.iter().all(|cell| fits(cell));
    let answers = ["yes", "no", "true", "false", "checked", "unchecked"];
    if all(&|cell| answers.contains(&cell.to_lowercase().as_str())) {
        return Kind::Check;
    }
    // A number with a zero in front is a code or a phone number.
    let code = |cell: &str| {
        cell.starts_with('+') || (cell.starts_with('0') && cell[1..].starts_with(|c: char| c.is_ascii_digit()))
    };
    if all(&|cell| parse_number(cell).is_some() && !code(cell)) {
        return Kind::Number;
    }
    if all(&|cell| cell.ends_with('%') && parse_number(&cell[..cell.len() - 1]).is_some_and(|n| (0.0..=100.0).contains(&n) && n.fract() == 0.0)) {
        return Kind::Progress;
    }
    if all(&|cell| parse_date(cell).is_some()) {
        return Kind::Date;
    }
    if all(&|cell| cell.starts_with("https://") || cell.starts_with("http://")) {
        return Kind::Link;
    }
    let different: HashSet<&str> = filled.iter().copied().collect();
    let short = filled.iter().all(|cell| cell.chars().count() <= 30 && !cell.contains('\n'));
    if short && different.len() <= 12 && different.len() * 3 <= filled.len() {
        return Kind::Select;
    }
    Kind::Text
}

/// Also takes semicolons and tabs, which some spreadsheets write: the first line decides.
fn parse(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let mut counts = [(',', 0), (';', 0), ('\t', 0)];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            _ if !quoted => counts.iter_mut().filter(|(mark, _)| *mark == c).for_each(|m| m.1 += 1),
            _ => {}
        }
    }
    // Of equal counts the last one would win, so the comma goes last.
    let mark = counts.iter().rev().max_by_key(|(_, count)| *count).map_or(',', |(mark, _)| *mark);

    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            _ if quoted => cell.push(c),
            '"' if cell.is_empty() => quoted = true,
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            _ if c == mark => row.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}
