use notes_model::database::{Database, ViewKind, apply, chart};
use serde_json::{Value, json};

fn after(data: &Value, steps: &[(&str, i32, i32, &str)]) -> Value {
    steps.iter().fold(data.clone(), |data, (name, a, b, text)| {
        apply(&data, name, *a, *b, text).unwrap_or_else(|| panic!("{name}")).data
    })
}

fn sample() -> Value {
    json!({
        "name": "Costs", "next": 40, "views": [{ "type": "table" }],
        "properties": [
            { "id": 1, "name": "Name", "type": "title" },
            { "id": 2, "name": "Kind", "type": "select", "options": [
                { "id": 3, "name": "Food", "tint": 5 }, { "id": 4, "name": "Rent", "tint": 7 }] },
            { "id": 5, "name": "Cost", "type": "number" },
            { "id": 9, "name": "Day", "type": "date" }
        ],
        "rows": [
            { "id": 21, "cells": { "1": "a", "2": 3, "5": 10, "9": "2026-10-26" } },
            { "id": 22, "cells": { "1": "b", "2": 3, "5": 5.5, "9": "2026-12-01" } },
            { "id": 23, "cells": { "1": "c", "2": 4, "5": 700, "9": "2026-12-20" } },
            { "id": 24, "cells": { "1": "d", "2": 4 } }
        ]
    })
}

fn points(data: &Value) -> Vec<(String, Option<f64>)> {
    let db = Database::read(data);
    db.chart_points(&db.shown_rows()).into_iter().map(|p| (p.name, p.value)).collect()
}

fn named(list: &[(&str, Option<f64>)]) -> Vec<(String, Option<f64>)> {
    list.iter().map(|(name, value)| (name.to_string(), *value)).collect()
}

#[test]
fn counts_and_sums() {
    let data = after(&sample(), &[("view-add", 5, 0, "")]);
    assert_eq!(Database::read(&data).view().kind, ViewKind::Chart);
    assert_eq!(points(&data), named(&[("Food", Some(2.0)), ("Rent", Some(2.0))]));
    let data = after(&data, &[("chart-of", 5, 0, "")]);
    assert_eq!(points(&data), named(&[("Food", Some(15.5)), ("Rent", Some(700.0))]));
    assert_eq!(Database::read(&data).chart_title(), "Sum of Cost by Kind");
    let data = after(&data, &[("chart-total", 0, 0, "average"), ("chart-shape", 3, 0, "")]);
    assert_eq!(points(&data), named(&[("Food", Some(7.75)), ("Rent", Some(700.0))]));
    let data = after(&data, &[("chart-shape", 4, 0, ""), ("chart-total", 0, 0, "max")]);
    assert_eq!(points(&data), named(&[("", Some(700.0))]));
    assert!(apply(&data, "chart-of", 1, 0, "").is_none(), "a text has no sum");
    assert!(apply(&data, "chart-shape", 9, 0, "").is_none());
}

#[test]
fn months_have_no_holes() {
    let data = after(&sample(), &[("view-add", 5, 0, ""), ("group", 9, 0, ""), ("chart-shape", 2, 0, "")]);
    let wanted = [("Oct 2026", Some(1.0)), ("Nov 2026", Some(0.0)), ("Dec 2026", Some(2.0))];
    assert_eq!(points(&data), named(&wanted));
}

#[test]
fn many_slices_become_one() {
    let mut data = sample();
    data["rows"] = (0..20).map(|i| json!({ "id": 100 + i, "cells": { "1": format!("r{i}"), "5": i + 1 } })).collect();
    let steps = [("view-add", 5, 0, ""), ("group", 1, 0, ""), ("chart-of", 5, 0, ""), ("chart-shape", 3, 0, "")];
    let shown = points(&after(&data, &steps));
    assert_eq!(shown.len(), 8);
    assert_eq!(shown[7].0, "Other");
    assert_eq!(shown.iter().filter_map(|point| point.1).sum::<f64>(), 210.0);
}

#[test]
fn numbers_beside_the_lines() {
    assert_eq!(chart::ticks(0.0, 7.0, true), [0.0, 2.0, 4.0, 6.0, 8.0]);
    assert_eq!(chart::ticks(0.0, 1.0, true), [0.0, 1.0]);
    assert_eq!(chart::ticks(0.0, 0.0, true), [0.0, 1.0]);
    assert_eq!(chart::ticks(-30.0, 100.0, false), [-50.0, 0.0, 50.0, 100.0]);
    assert_eq!(chart::said(1234567.891), "1,234,567.89");
    assert_eq!(chart::said(-999.5), "-999.5");
    assert_eq!(chart::said_short(20000.0, 40000.0), "20K");
}
