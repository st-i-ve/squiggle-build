//! A simple table keeps its cells by position. For merging they need names: this turns
//! `{"columns": [{"id": "c"}], "rows": [{"id": "r", "cells": ["text"]}]}` into rows whose cells are
//! `{"c": "text"}`, and back. Empty cells are left out in between.

use serde_json::{Map, Value};

fn list<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn id(value: &Value) -> &str {
    value.get("id").and_then(Value::as_str).unwrap_or("")
}

/// Expects ids on every row and column: see `merge::fill_ids`.
pub fn from_table(data: &Value) -> Value {
    let mut out = data.as_object().cloned().unwrap_or_default();
    let columns = list(data, "columns");
    let rows = list(data, "rows").iter().map(|row| {
        let mut new = row.as_object().cloned().unwrap_or_default();
        let cells: Map<String, Value> = list(row, "cells")
            .iter()
            .zip(columns)
            .filter(|(cell, _)| !is_empty(cell))
            .map(|(cell, column)| (id(column).to_string(), cell.clone()))
            .collect();
        new.insert("cells".into(), Value::Object(cells));
        Value::Object(new)
    });
    out.insert("rows".into(), rows.collect());
    Value::Object(out)
}

pub fn to_table(keyed: Value) -> Value {
    let columns: Vec<String> = list(&keyed, "columns").iter().map(|c| id(c).to_string()).collect();
    let mut keyed = keyed;
    let rows = keyed.get_mut("rows").and_then(Value::as_array_mut);
    for row in rows.into_iter().flatten() {
        let cell = |column: &String| {
            row.get("cells").and_then(|cells| cells.get(column)).cloned().unwrap_or("".into())
        };
        let cells: Vec<Value> = columns.iter().map(cell).collect();
        if let Some(row) = row.as_object_mut() {
            row.insert("cells".into(), Value::Array(cells));
        }
    }
    keyed
}

pub fn is_empty(cell: &Value) -> bool {
    match cell {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}
