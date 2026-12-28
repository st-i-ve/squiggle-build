//! The column types that work things out, lead elsewhere or do something.

use std::rc::Rc;

use notes_model::database::{Database, When, apply, change, compute, set_offset};
use serde_json::{Value, json};

fn act(uid: &str, data: &Value, name: &str, a: i32, b: i32, text: &str) -> Value {
    // As the program does it: what is on the shelf is what others see.
    let before = Database::read_as(uid, data);
    let (next, _) = change(&before, name, a, b, text).unwrap_or_else(|| panic!("{name} {text}"));
    let data = next.to_value();
    // Changed in place or read from the file: the same is shown.
    assert_eq!(Database::read_as(uid, &data), next);
    compute::shelve(uid, &Rc::new(next));
    data
}

fn shown(uid: &str, data: &Value, row: i32, property: i32) -> String {
    let db = Database::read_as(uid, data);
    let row = db.rows.iter().find(|r| r.id == row).expect("row");
    row.shown(db.property(property).expect("property"))
}

fn tasks() -> Value {
    json!({
        "name": "Tasks", "next": 60, "views": [{ "type": "table" }],
        "properties": [
            { "id": 1, "name": "Name", "type": "title" },
            { "id": 2, "name": "Price", "type": "number" },
            { "id": 3, "name": "Count", "type": "number" },
            { "id": 4, "name": "Done", "type": "checkbox" },
            { "id": 5, "name": "Day", "type": "date" },
            { "id": 6, "name": "Total", "type": "formula",
              "settings": { "formula": "prop(\"Price\") * prop(\"Count\")" } },
            { "id": 7, "name": "Mark", "type": "button",
              "settings": { "label": "Mark done", "property": "4" } }
        ],
        "rows": [
            { "id": 21, "cells": { "1": "Bread", "2": 3.5, "3": 4 } },
            { "id": 22, "cells": { "1": "Milk", "2": 2, "3": 10 } }
        ]
    })
}

fn projects() -> Value {
    json!({
        "name": "Projects", "next": 60, "views": [{ "type": "table" }],
        "properties": [
            { "id": 1, "name": "Name", "type": "title" },
            { "id": 2, "name": "Tasks", "type": "relation", "settings": { "to": "tasks" } },
            { "id": 3, "name": "Cost", "type": "rollup",
              "settings": { "relation": "2", "property": "6", "calc": "sum" } }
        ],
        "rows": [{ "id": 31, "cells": { "1": "Shop" } }]
    })
}

#[test]
fn a_formula_follows_its_cells() {
    let data = tasks();
    assert_eq!(shown("tasks", &data, 21, 6), "14");
    let data = act("tasks", &data, "text", 21, 2, "10");
    assert_eq!(shown("tasks", &data, 21, 6), "40");
    // Not kept in the file.
    // The times of the row could have the same digits.
    assert!(!data["rows"][0]["cells"].to_string().contains("40"));
    let data = act("tasks", &data, "property-set", 6, 0, "formula\tif(prop(\"Done\"), \"Yes\", \"No\")");
    assert_eq!(shown("tasks", &data, 21, 6), "No");
    let data = act("tasks", &data, "check", 21, 4, "");
    assert_eq!(shown("tasks", &data, 21, 6), "Yes");
    let data = act("tasks", &data, "property-set", 6, 0, "formula\t");
    assert_eq!(shown("tasks", &data, 21, 6), "");
}

#[test]
fn a_new_formula_is_empty_and_a_wrong_one_does_not_break_the_table() {
    let data = act("tasks", &tasks(), "property-add", 19, 0, "");
    let id = data["properties"].as_array().and_then(|all| all.last()).expect("one")["id"].as_i64();
    let id = id.expect("id") as i32;
    assert_eq!(shown("tasks", &data, 21, id), "");
    let data = act("tasks", &data, "property-set", id, 0, "formula\tprop(\"Price\" * (");
    let _ = shown("tasks", &data, 21, id);
    assert_eq!(shown("tasks", &data, 21, 6), "14");
}

#[test]
fn relations_and_rollups_look_into_another_database() {
    compute::shelve("tasks", &Rc::new(Database::read_as("tasks", &tasks())));
    let data = act("projects", &projects(), "relate", 31, 2, "21");
    let data = act("projects", &data, "relate", 31, 2, "22");
    let db = Database::read_as("projects", &data);
    let property = db.property(2).expect("relation");
    assert_eq!(db.rows[0].relation_titles(property), ["Bread", "Milk"]);
    assert_eq!(shown("projects", &data, 31, 3), "34");

    // A change over there is seen here.
    let before = compute::epoch();
    act("tasks", &tasks(), "text", 21, 2, "10");
    assert_ne!(compute::epoch(), before);
    assert_eq!(shown("projects", &data, 31, 3), "60");

    let data = act("projects", &data, "relate", 31, 2, "21");
    assert_eq!(shown("projects", &data, 31, 3), "20");
}

#[test]
fn the_other_side_of_a_relation() {
    compute::shelve("tasks", &Rc::new(Database::read_as("tasks", &tasks())));
    let data = act("projects", &projects(), "relate", 31, 2, "22");
    assert!(data.to_string().contains("22"));
    let there = act("tasks", &tasks(), "property-add", 20, 0, "");
    let id = there["properties"].as_array().and_then(|all| all.last()).expect("one")["id"].as_i64();
    let id = id.expect("id") as i32;
    let there = act("tasks", &there, "property-set", id, 0, "to\tprojects");
    let there = act("tasks", &there, "property-set", id, 0, "back\t2");
    let db = Database::read_as("tasks", &there);
    let property = db.property(id).expect("relation");
    assert_eq!(db.rows[1].relation_titles(property), ["Shop"]);
    assert!(db.rows[0].relation_titles(property).is_empty());
    // Rows are chosen on one side only.
    assert!(change(&db, "relate", 21, id, "31").is_none());
}

#[test]
fn shelving_the_same_again_changes_nothing() {
    let read = || Rc::new(Database::read_as("tasks", &tasks()));
    compute::shelve("tasks", &read());
    let before = compute::epoch();
    compute::shelve("tasks", &read());
    compute::shelve_page("page", &json!({ "blocks": [
        { "id": "tasks", "type": "database", "data": tasks() }] }));
    assert_eq!(compute::epoch(), before);
    assert_eq!(compute::page_of("tasks").as_deref(), Some("page"));
    compute::unshelve_page("page");
    assert!(compute::on_shelf("tasks").is_none());
}

#[test]
fn a_button_sets_a_cell() {
    let data = act("tasks", &tasks(), "press", 21, 7, "");
    assert_eq!(data["rows"][0]["cells"]["4"], json!(true));
}

#[test]
fn dates_keep_their_time_when_the_day_moves() {
    set_offset(180);
    let data = act("tasks", &tasks(), "date", 21, 5, "20261226");
    assert_eq!(data["rows"][0]["cells"]["5"], json!("2026-12-26"));
    let data = act("tasks", &data, "date-time", 21, 5, "14:30");
    let data = act("tasks", &data, "date-remind", 21, 5, "10");
    let data = act("tasks", &data, "date", 21, 5, "20261227");
    let db = Database::read_as("tasks", &data);
    let when = db.rows[0].when(db.property(5).expect("day")).expect("date");
    assert_eq!((when.day, when.time, when.remind), (2026_12_27, Some(870), Some(10)));
    // 14:20 in Nairobi is 11:20 UTC.
    assert_eq!(when.reminder(), Some(1_798_370_400_000));
    let data = act("tasks", &data, "date-end", 21, 5, "20261225");
    let db = Database::read_as("tasks", &data);
    let when = db.rows[0].when(db.property(5).expect("day")).expect("date");
    assert_eq!((when.day, when.end), (2026_12_25, 2026_12_27));
    assert_eq!(compute::reminders().iter().filter(|one| one.title == "Bread").count(), 1);
    set_offset(0);
}

#[test]
fn written_dates_are_read_back() {
    for text in ["2026-12-26", "2026-12-26 14:05", "2026-12-26 → 2026-12-28", "2026-12-26 14:05 → 15:00"] {
        assert_eq!(When::parse(text).expect(text).text(), text);
    }
}

#[test]
fn numbers_have_a_format() {
    let data = act("tasks", &tasks(), "text", 21, 2, "1234567.5");
    let data = act("tasks", &data, "property-set", 2, 0, "format\tksh");
    let data = act("tasks", &data, "property-set", 2, 0, "decimals\t2");
    assert_eq!(shown("tasks", &data, 21, 2), "KSh 1,234,567.50");
    let db = Database::read_as("tasks", &data);
    assert_eq!(db.rows[0].text(db.property(2).expect("price")), "1234567.5");
    // Only what is in the list.
    assert!(apply(&data, "property-set", 2, 0, "format\tyen-and-more").is_none());
}

/// Titles of the shown rows, with a dot for every level.
fn outline(data: &Value) -> Vec<String> {
    let db = Database::read_as("t", data);
    let line = |one: &notes_model::database::Branch| {
        let title = db.rows[one.row].text(&db.properties[0]);
        format!("{}{title}{}", ".".repeat(one.depth as usize), if one.closed { "+" } else { "" })
    };
    db.tree(&db.shown_rows()).iter().map(line).collect()
}

#[test]
fn rows_under_rows() {
    let row = |id: i32, name: &str| json!({ "id": id, "cells": { "1": name } });
    let mut data = json!({
        "next": 20, "properties": [{ "id": 1, "name": "Name", "type": "title" }],
        "rows": [row(2, "a"), row(3, "b"), row(4, "c"), row(5, "d")],
        "views": [{ "type": "table" }],
    });
    let mut go = |name: &str, a: i32, b: i32| {
        data = act("t", &data, name, a, b, "");
        outline(&data)
    };
    assert_eq!(go("row-in", 3, 0), ["a", ".b", "c", "d"]);
    assert_eq!(go("row-in", 4, 0), ["a", ".b", ".c", "d"]);
    assert_eq!(go("row-in", 4, 0), ["a", ".b", "..c", "d"]);
    // A new row under b is the last one there.
    assert_eq!(go("row-sub", 3, 0), ["a", ".b", "..c", "..", "d"]);
    assert_eq!(go("sub-fold", 3, 0), ["a", ".b+", "d"]);
    assert_eq!(go("sub-fold", 3, 0), ["a", ".b", "..c", "..", "d"]);
    assert_eq!(go("row-shift", 4, 1), ["a", ".b", "..", "..c", "d"]);
    // Dropped before d, it is on the level of d.
    assert_eq!(go("row-move", 4, 5), ["a", ".b", "..", "c", "d"]);
    assert_eq!(go("row-out", 3, 0), ["a", "b", ".", "c", "d"]);
    // What stood under a deleted row stays.
    assert_eq!(go("row-delete", 3, 0), ["a", "", "c", "d"]);
    // Not under itself: it stands before the other already, so nothing is left to do.
    let made = Database::read_as("t", &data).rows[1].id;
    let nested = act("t", &data, "row-in", made, 0, "");
    assert!(change(&Database::read_as("t", &nested), "row-move", 2, made, "").is_none());
}

#[test]
fn rows_in_a_circle_are_all_shown() {
    let data = json!({
        "next": 9, "properties": [{ "id": 1, "name": "Name", "type": "title" }],
        "rows": [
            { "id": 2, "cells": { "1": "a" }, "parent": 3 },
            { "id": 3, "cells": { "1": "b" }, "parent": 2 },
            { "id": 4, "cells": { "1": "c" }, "parent": 4 },
            { "id": 5, "cells": { "1": "d" }, "parent": 77 },
        ],
        "views": [{ "type": "table" }],
    });
    let mut all = outline(&data);
    all.sort();
    assert_eq!(all.len(), 4);
    assert!(Database::read_as("t", &data).has_tree());
}

#[test]
fn a_property_colours_the_rows() {
    let data = json!({
        "next": 9,
        "properties": [
            { "id": 1, "name": "Name", "type": "title" },
            { "id": 2, "name": "Kind", "type": "select", "options": [{ "id": 7, "name": "x", "tint": 3 }] },
            { "id": 3, "name": "Done", "type": "checkbox" },
        ],
        "rows": [{ "id": 4, "cells": { "2": 7 } }, { "id": 5, "cells": { "3": true } }],
        "views": [{ "type": "table" }],
    });
    let paints = |data: &Value| -> Vec<i32> {
        let db = Database::read_as("t", data);
        db.rows.iter().map(|row| db.paint(row)).collect()
    };
    assert_eq!(paints(&data), [0, 0]);
    let data = act("t", &data, "paint", 2, 0, "");
    assert_eq!(paints(&data), [3, 0]);
    let data = act("t", &data, "paint", 3, 0, "");
    assert_eq!(paints(&data), [0, 5]);
    assert_eq!(paints(&act("t", &data, "paint", 0, 0, "")), [0, 0]);
}

#[test]
fn a_bar_of_the_timeline_moves() {
    let data = json!({
        "next": 9,
        "properties": [
            { "id": 1, "name": "Name", "type": "title" },
            { "id": 2, "name": "When", "type": "date" },
        ],
        "rows": [{ "id": 4, "cells": { "2": { "date": "2026-12-30", "time": "14:05", "end": "2026-12-31" } } }, { "id": 5 }],
        "views": [{ "type": "timeline" }],
    });
    let day = |date: i32| notes_model::database::days_between(1970_01_01, date) as i32;
    let last = day(2027_01_02).to_string();
    let data = act("t", &data, "plan", 4, day(2026_12_31), &last);
    assert_eq!(shown("t", &data, 4, 2), shown("t", &json!({
        "properties": data["properties"],
        "rows": [{ "id": 4, "cells": { "2": { "date": "2026-12-31", "time": "14:05", "end": "2027-01-02" } } }],
    }), 4, 2));
    // One day has no end.
    let data = act("t", &data, "plan", 5, day(2027_01_02), &last);
    assert_eq!(data["rows"][1]["cells"]["2"], "2027-01-02");
    let db = Database::read_as("t", &data);
    assert!(change(&db, "plan", 5, day(2027_01_03), &last).is_none());
    assert_eq!(act("t", &data, "scale", 2, 0, "")["views"][0]["scale"], 2);
}

#[test]
fn a_template_repeats() {
    let data = json!({
        "next": 9,
        "properties": [{ "id": 1, "name": "Name", "type": "title" }, { "id": 2, "name": "When", "type": "date" }],
        "rows": [], "templates": [{ "id": 4, "name": "Pay rent", "cells": { "1": "Pay rent" } }],
        "views": [{ "type": "table" }],
    });
    let due = |data: &Value, day: i32| Database::read_as("t", data).has_due(day);
    assert!(!due(&data, 2026_12_31));
    let data = act("t", &data, "template-every", 4, 3, "20261231");
    assert!(!due(&data, 2027_01_30) && due(&data, 2027_01_31));
    let data = act("t", &data, "template-due", 0, 2027_01_31, "");
    assert_eq!(data["rows"][0]["cells"], json!({ "1": "Pay rent", "2": "2027-01-31" }));
    // A shorter month has its last day, and the next one the old day again.
    assert_eq!(data["templates"][0]["due"], 2027_02_28);
    let data = act("t", &data, "template-due", 0, 2027_02_28, "");
    assert_eq!(data["templates"][0]["due"], 2027_03_31);
    // After a long time there is one row, not one for each month.
    let data = act("t", &data, "template-due", 0, 2027_09_02, "");
    assert_eq!(data["rows"].as_array().map(Vec::len), Some(3));
    assert!(change(&Database::read_as("t", &data), "template-due", 0, 2027_09_02, "").is_none());
    let data = act("t", &data, "template-every", 4, 0, "20270902");
    assert!(!due(&data, 2030_01_01));
}

#[test]
fn a_group_has_parts() {
    let row = |id: i32, kind: i32, done: bool| json!({ "id": id, "cells": { "2": kind, "3": done } });
    let data = json!({
        "next": 30,
        "properties": [{ "id": 1, "name": "Name", "type": "title" },
            { "id": 2, "name": "Kind", "type": "select", "options": [{ "id": 11, "name": "A" }, { "id": 12, "name": "B" }] },
            { "id": 3, "name": "Done", "type": "checkbox" }],
        "rows": [row(21, 11, true), row(22, 12, false), row(23, 11, false), row(24, 11, true)],
        "views": [{ "type": "table", "group": 2 }],
    });
    let parts = |data: &Value| -> Vec<(i32, Vec<usize>)> {
        let db = Database::read_as("t", data);
        let groups = db.groups_of(db.shown_rows());
        groups.iter().flat_map(|group| db.parts_of(group)).map(|part| (part.id, part.rows)).collect()
    };
    assert!(parts(&data).is_empty());
    let data = act("t", &data, "group-then", 3, 0, "");
    let found = parts(&data);
    let rows: Vec<_> = found.iter().map(|part| part.1.clone()).collect();
    assert_eq!(rows, [vec![2], vec![0, 3], vec![1]]);
    // "Not done" is there twice, and each can be folded for itself.
    assert!(found[0].0 != found[2].0 && found.iter().all(|part| part.0 < -1));
    let folded = act("t", &data, "fold", found[0].0, 0, "");
    assert_eq!(folded["views"][0]["folded"], json!([found[0].0]));
    // Not by what it is grouped by already.
    assert!(change(&Database::read_as("t", &data), "group-then", 2, 0, "").is_none());
    assert!(parts(&act("t", &data, "group-then", 0, 0, "")).is_empty());
}

#[test]
fn rows_wait_for_each_other() {
    let row = |id: i32, from: &str, to: &str| json!({ "id": id, "cells": { "2": { "date": from, "end": to } } });
    let data = json!({
        "next": 9,
        "properties": [{ "id": 1, "name": "Name", "type": "title" }, { "id": 2, "name": "When", "type": "date" }],
        "rows": [row(4, "2026-12-01", "2026-12-03"), row(5, "2026-12-05", "2026-12-06"), row(6, "2026-12-07", "2026-12-07")],
        "views": [{ "type": "timeline" }],
    });
    let day = |date: i32| notes_model::database::days_between(1970_01_01, date) as i32;
    let days = |data: &Value| -> Vec<(i32, i32)> {
        let db = Database::read_as("t", data);
        db.rows.iter().map(|row| row.when(&db.properties[1]).map_or((0, 0), |when| (when.day, when.end))).collect()
    };
    let data = act("t", &act("t", &data, "row-after", 5, 4, ""), "row-after", 6, 5, "");
    assert_eq!(data["rows"][2]["after"], json!([5]));
    // There was room, so nothing moved. A circle is not possible.
    assert_eq!(days(&data)[1], (2026_12_05, 2026_12_06));
    let db = Database::read_as("t", &data);
    assert!(change(&db, "row-after", 4, 6, "").is_none() && change(&db, "row-after", 4, 4, "").is_none());
    // The first one takes longer: the others make room, and stay as long as they were.
    let data = act("t", &data, "plan", 4, day(2026_12_01), &day(2026_12_05).to_string());
    let all = days(&data);
    assert_eq!((all[0].1, all[1], all[2].0), (2026_12_05, (2026_12_06, 2026_12_07), 2026_12_08));
    // The second time takes it back, and nothing is left behind by a deleted row.
    let data = act("t", &data, "row-after", 5, 4, "");
    assert!(data["rows"][1].get("after").is_none());
    let data = act("t", &data, "row-delete", 5, 0, "");
    assert!(data["rows"][1].get("after").is_none());
}

#[test]
fn a_form_makes_a_row_when_it_is_sent() {
    let data = json!({
        "next": 9, "properties": [{ "id": 1, "name": "Name", "type": "title" }],
        "rows": [{ "id": 4, "cells": { "1": "old" } }],
        "views": [{ "type": "form" }],
    });
    let seen = |data: &Value| Database::read_as("t", data).shown_rows().len();
    let data = act("t", &data, "form-start", 0, 0, "");
    let db = Database::read_as("t", &data);
    let draft = db.rows[db.draft().expect("draft")].id;
    let data = act("t", &data, "text", draft, 1, "new");
    // Nobody sees it until it is sent.
    assert_eq!(seen(&data), 1);
    let data = act("t", &data, "form-send", 0, 0, "");
    assert_eq!(seen(&data), 2);
    assert_eq!(shown("t", &data, draft, 1), "new");
    // The next one is empty.
    let db = Database::read_as("t", &data);
    let next = &db.rows[db.draft().expect("next")];
    assert!(next.id != draft && next.text(&db.properties[0]).is_empty());
}

#[test]
fn a_linked_database_shows_and_changes_the_other_one() {
    let source = tasks();
    compute::shelve("source", &Rc::new(Database::read_as("source", &source)));
    let empty = Database::read_as("own", &json!({ "source": "" }));
    assert!(empty.is_linked() && empty.is_source_lost());
    // Nothing can be changed, and so nothing lost, while the other one is not here.
    let away = json!({ "source": "gone", "active": 1, "views": [{ "type": "table" }, { "type": "board", "group": 9 }] });
    let lost = Database::read_as("own", &away);
    assert!(change(&lost, "row-add", 0, 0, "").is_none());
    assert_eq!(lost.to_value(), away);

    let (linked, _) = change(&empty, "source-set", 0, 0, "source").expect("a source");
    assert_eq!(linked.rows.len(), 2);
    let own = linked.to_value();
    assert!(own.get("rows").is_none() && own.get("properties").is_none());

    // A view of its own does not touch the source.
    let (sorted, _) = change(&linked, "sort", 1, -1, "").expect("sorted");
    assert!(sorted.into_source(&linked, &source).is_none());
    assert_eq!(sorted.to_value()["views"][0]["sorts"][0]["down"], true);
    assert!(source["views"][0].get("sorts").is_none());

    // A cell belongs to the source, whose views stay as they are.
    let (typed, _) = change(&sorted, "text", 21, 1, "Rolls").expect("typed");
    let changed = typed.into_source(&sorted, &source).expect("a change");
    assert_eq!(changed["rows"][0]["cells"]["1"], "Rolls");
    assert_eq!(changed["views"], source["views"]);
    assert!(changed.get("source").is_none());
    compute::shelve("source", &Rc::new(Database::read_as("source", &changed)));
    let again = Database::read_as("own", &typed.to_value());
    // Rolls, Milk.
    assert_eq!(again.shown_rows(), [0, 1]);
    let title = again.properties[0].clone();
    assert_eq!(again.rows[0].text(&title), "Rolls");
    // An export has what it shows.
    let (_, lines, _) = notes_model::export::grid(&typed.to_value());
    assert_eq!((lines.len(), lines[1][0].as_str()), (3, "Rolls"));
}

#[test]
fn a_page_finds_its_entry() {
    let mut data = tasks();
    data["rows"][1]["page"] = json!("milk-page");
    compute::shelve("errands", &Rc::new(Database::read_as("errands", &data)));
    let (db, row) = compute::entry_of("milk-page").expect("entry");
    assert_eq!((db.identity(), row), ("errands", 22));
    assert!(compute::entry_of("another-page").is_none());
    // Another name goes to the entry and leaves its page alone.
    let data = act("errands", &data, "text", 22, 1, "Oat milk");
    assert_eq!(shown("errands", &data, 22, 1), "Oat milk");
    assert_eq!(compute::entry_of("milk-page").expect("entry").1, 22);
}
