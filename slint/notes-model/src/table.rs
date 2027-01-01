//! The simple table: a grid of plain text. No screen code.
//!
//! Stored as `{"header": true, "columns": [{"width": 180}], "rows": [{"cells": ["a"]}]}`.
//! Anything else in there is written back as it was.

use serde_json::{Map, Value, json};

/// What a user's action did to a block's data. Also used by the database block.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub data: Value,
    pub step: Step,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Its own undo step.
    Whole,
    /// Joins the typing before it in the same block.
    Typing,
    /// Saved, but not something to undo.
    Quiet,
}

pub const MIN_WIDTH: f32 = 60.0;
pub const MAX_WIDTH: f32 = 800.0;
const DEFAULT_WIDTH: f32 = 180.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub header: bool,
    pub columns: Vec<Column>,
    /// Every row has as many cells as there are columns.
    pub rows: Vec<Row>,
    rest: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub width: f32,
    rest: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub cells: Vec<String>,
    rest: Map<String, Value>,
}

impl Column {
    fn new() -> Column {
        Column { width: DEFAULT_WIDTH, rest: Map::new() }
    }
}

impl Row {
    fn empty(width: usize) -> Row {
        Row { cells: vec![String::new(); width], rest: Map::new() }
    }
}

fn object(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn list(map: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match map.remove(key) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// Text as it is, and anything else as its JSON, so that nothing is lost.
fn cell_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

impl Table {
    /// Never fails: what is missing or damaged is filled in.
    pub fn read(data: &Value) -> Table {
        let mut rest = object(data);
        let columns = list(&mut rest, "columns");
        let rows = list(&mut rest, "rows");
        let header = !matches!(rest.remove("header"), Some(Value::Bool(false)));

        let mut columns: Vec<Column> = columns
            .iter()
            .map(|value| {
                let mut rest = object(value);
                let width = rest.remove("width").and_then(|w| w.as_f64());
                let width = width.map_or(DEFAULT_WIDTH, |w| w as f32);
                Column { width: width.clamp(MIN_WIDTH, MAX_WIDTH), rest }
            })
            .collect();
        let mut rows: Vec<Row> = rows
            .iter()
            .map(|value| {
                let mut rest = object(value);
                let cells = list(&mut rest, "cells").iter().map(cell_text).collect();
                Row { cells, rest }
            })
            .collect();

        let widest = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
        columns.resize_with(columns.len().max(widest).max(1), Column::new);
        if rows.is_empty() {
            rows.push(Row::default());
        }
        for row in &mut rows {
            row.cells.resize(columns.len(), String::new());
        }
        Table { header, columns, rows, rest }
    }

    pub fn to_value(&self) -> Value {
        let columns = self.columns.iter().map(|column| {
            let mut map = column.rest.clone();
            map.insert("width".into(), json!(column.width));
            Value::Object(map)
        });
        let rows = self.rows.iter().map(|row| {
            let mut map = row.rest.clone();
            map.insert("cells".into(), json!(row.cells));
            Value::Object(map)
        });
        let mut map = self.rest.clone();
        map.insert("header".into(), json!(self.header));
        map.insert("columns".into(), columns.collect());
        map.insert("rows".into(), rows.collect());
        Value::Object(map)
    }

    fn insert_column(&mut self, at: usize) {
        self.columns.insert(at, Column::new());
        for row in &mut self.rows {
            row.cells.insert(at, String::new());
        }
    }
}

/// What "/table" inserts.
pub fn new_data() -> Value {
    Table {
        header: true,
        columns: vec![Column::new(); 3],
        rows: vec![Row::empty(3); 3],
        rest: Map::new(),
    }
    .to_value()
}

/// `None`: nothing changed. The actions:
///
/// | name | a | b | text |
/// | --- | --- | --- | --- |
/// | `type`, `paste` | row | column | the cell's new text, or tab-separated cells |
/// | `row-insert`, `col-insert` | the place of the new one | | |
/// | `row-move`, `col-move` | from | to | |
/// | `row-copy`, `row-clear`, `row-delete`, and the same with `col` | which | | |
/// | `col-width` | column | pixels | |
/// | `header` | | | |
pub fn apply(data: &Value, name: &str, a: i32, b: i32, text: &str) -> Option<Change> {
    let mut table = Table::read(data);
    let before = table.clone();
    let rows = table.rows.len();
    let columns = table.columns.len();
    let below = |value: i32, limit: usize| usize::try_from(value).ok().filter(|v| *v < limit);
    let mut step = Step::Whole;

    match name {
        "type" => {
            table.rows[below(a, rows)?].cells[below(b, columns)?] = text.to_string();
            step = Step::Typing;
        }
        "paste" => {
            let (top, left) = (below(a, rows)?, below(b, columns)?);
            let grid = parse_grid(text);
            let width = grid.iter().map(Vec::len).max().unwrap_or(0);
            while table.columns.len() < left + width {
                table.insert_column(table.columns.len());
            }
            let width = table.columns.len();
            while table.rows.len() < top + grid.len() {
                table.rows.push(Row::empty(width));
            }
            for (y, cells) in grid.into_iter().enumerate() {
                for (x, cell) in cells.into_iter().enumerate() {
                    table.rows[top + y].cells[left + x] = cell;
                }
            }
        }
        "row-insert" => table.rows.insert(below(a, rows + 1)?, Row::empty(columns)),
        "row-move" => {
            let row = table.rows.remove(below(a, rows)?);
            // The list is one shorter now, so every place up to its end is allowed.
            table.rows.insert(below(b, rows)?, row);
        }
        "row-copy" => {
            let at = below(a, rows)?;
            let mut copy = table.rows[at].clone();
            copy.rest.remove("id"); // Syncing gives rows and columns names. A copy gets its own.
            table.rows.insert(at + 1, copy);
        }
        "row-clear" => table.rows[below(a, rows)?].cells.fill(String::new()),
        // The last row and column stay: to be rid of the table, delete the block.
        "row-delete" if rows > 1 => drop(table.rows.remove(below(a, rows)?)),
        "col-insert" => table.insert_column(below(a, columns + 1)?),
        "col-move" => {
            let (from, to) = (below(a, columns)?, below(b, columns)?);
            let column = table.columns.remove(from);
            table.columns.insert(to, column);
            for row in &mut table.rows {
                let cell = row.cells.remove(from);
                row.cells.insert(to, cell);
            }
        }
        "col-copy" => {
            let at = below(a, columns)?;
            let mut copy = table.columns[at].clone();
            copy.rest.remove("id");
            table.columns.insert(at + 1, copy);
            for row in &mut table.rows {
                row.cells.insert(at + 1, row.cells[at].clone());
            }
        }
        "col-clear" => {
            let at = below(a, columns)?;
            table.rows.iter_mut().for_each(|row| row.cells[at].clear());
        }
        "col-delete" if columns > 1 => {
            let at = below(a, columns)?;
            table.columns.remove(at);
            for row in &mut table.rows {
                row.cells.remove(at);
            }
        }
        "col-width" => {
            table.columns[below(a, columns)?].width = (b as f32).clamp(MIN_WIDTH, MAX_WIDTH);
        }
        "header" => table.header = !table.header,
        _ => return None,
    }
    (table != before).then(|| Change { data: table.to_value(), step })
}

/// Tab-separated, one line per row.
pub fn plain_text(data: &Value) -> String {
    let table = Table::read(data);
    let lines: Vec<String> = table.rows.iter().map(|row| to_line(&row.cells)).collect();
    lines.join("\n")
}

/// One line of tab-separated cells, quoted the way spreadsheets do it.
pub fn to_line<T: AsRef<str>>(cells: &[T]) -> String {
    let quoted: Vec<String> = cells
        .iter()
        .map(|cell| {
            let cell = cell.as_ref();
            if cell.contains(['\t', '\n', '\r']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell.to_string()
            }
        })
        .collect();
    quoted.join("\t")
}

/// Whether pasted text is cells of a spreadsheet and not just text. Spreadsheets end every row,
/// also the last one, with a line break; that is how one copied column is told from a paragraph.
pub fn is_grid(text: &str) -> bool {
    text.contains('\t') || (text.ends_with('\n') && text.trim_end().contains('\n'))
}

/// Reads tab-separated cells. A cell in quotes may hold tabs, line breaks and doubled quotes.
pub fn parse_grid(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut at_start = true;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            }
            _ if quoted => {
                if !(c == '\r' && chars.peek() == Some(&'\n')) {
                    cell.push(c);
                }
            }
            '"' if at_start && closes(chars.clone()) => {
                quoted = true;
                at_start = false;
            }
            '\t' => {
                row.push(std::mem::take(&mut cell));
                at_start = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
                at_start = true;
            }
            _ => {
                cell.push(c);
                at_start = false;
            }
        }
    }
    // A line break at the very end closes the last row and does not start another.
    if !row.is_empty() || !cell.is_empty() || !at_start {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// Whether a quote opened here is closed right before a tab, a line break or the end. If not,
/// it is only a quote that somebody typed.
fn closes(rest: impl Iterator<Item = char>) -> bool {
    let mut rest = rest.peekable();
    while let Some(c) = rest.next() {
        if c != '"' {
            continue;
        }
        match rest.peek() {
            Some('"') => {
                rest.next();
            }
            None | Some('\t' | '\n' | '\r') => return true,
            _ => return false,
        }
    }
    false
}
