use notes_model::database::{Database, Kind, ViewKind, apply, new_data, plain_text};
use notes_model::table::Step;
use serde_json::{Value, json};

const TITLE: i32 = 1;
const STATUS: i32 = 2;
const TODO: i32 = 3;
const DONE: i32 = 4;
const COUNT: i32 = 5;
const TAGS: i32 = 6;
const RED: i32 = 7;
const BLUE: i32 = 8;
const DAY: i32 = 9;
const PAID: i32 = 10;

fn sample() -> Value {
    json!({
        "name": "Tasks", "next": 30, "views": [{ "type": "table" }, { "type": "board" }],
        "properties": [
            { "id": 1, "name": "Name", "type": "title" },
            { "id": 2, "name": "Status", "type": "select", "options": [
                { "id": 3, "name": "To do", "tint": 1 }, { "id": 4, "name": "Done", "tint": 5 }] },
            { "id": 5, "name": "Count", "type": "number" },
            { "id": 6, "name": "Tags", "type": "multi-select", "options": [
                { "id": 7, "name": "Red", "tint": 2 }, { "id": 8, "name": "Blue", "tint": 7 }] },
            { "id": 9, "name": "Day", "type": "date" },
            { "id": 10, "name": "Paid", "type": "checkbox" }
        ],
        "rows": [
            { "id": 21, "cells": { "1": "b", "2": 4, "5": 10, "6": [7], "9": "2026-12-26" } },
            { "id": 22, "cells": { "1": "A", "2": 3, "5": 9, "6": [8, 7], "10": true } },
            { "id": 23, "cells": { "1": "c" } }
        ]
    })
}

fn after(data: &Value, steps: &[(&str, i32, i32, &str)]) -> Value {
    let mut data = data.clone();
    for (name, a, b, text) in steps {
        data = apply(&data, name, *a, *b, text).unwrap_or_else(|| panic!("{name}")).data;
    }
    data
}

fn shown(data: &Value) -> Vec<i32> {
    let db = Database::read(data);
    db.shown_rows().iter().map(|at| db.rows[*at].id).collect()
}

fn cell(data: &Value, row: i32, property: i32) -> String {
    let db = Database::read(data);
    let row = db.rows.iter().find(|r| r.id == row).unwrap();
    row.text(db.property(property).unwrap())
}

fn groups(data: &Value) -> Vec<(String, Vec<i32>)> {
    let db = Database::read(data);
    let ids = |rows: &[usize]| rows.iter().map(|at| db.rows[*at].id).collect();
    db.groups().iter().map(|g| (g.name.clone(), ids(&g.rows))).collect()
}

#[test]
fn a_new_database_is_a_small_task_board() {
    let data = new_data();
    let db = Database::read(&data);
    assert_eq!((db.properties.len(), db.rows.len(), db.views.len()), (3, 3, 2));
    let data = after(&data, &[("view", 1, 0, "")]);
    let names: Vec<String> = groups(&data).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["To do", "In progress", "Done"]);
}

#[test]
fn reading_repairs_and_keeps_what_it_does_not_know() {
    for bad in [json!(null), json!(3), json!({ "rows": 1, "properties": [1], "views": [[]] })] {
        let db = Database::read(&bad);
        assert_eq!((db.properties.len(), db.properties[0].kind), (1, Kind::Title));
    }
    let odd = json!({
        "later": 1,
        "properties": [
            { "id": 5, "name": "Where", "type": "map", "zoom": 3 },
            { "id": 5, "name": "Name", "type": "title" }
        ],
        "rows": [{ "id": 5, "cells": { "5": { "x": 1 } }, "seen": true }, {}]
    });
    let db = Database::read(&odd);
    let mut ids: Vec<i32> = db.properties.iter().map(|p| p.id).collect();
    ids.extend(db.rows.iter().map(|row| row.id));
    ids.sort_unstable();
    let count = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), count, "ids are unique");
    let back = db.to_value();
    assert_eq!(back["later"], 1);
    assert_eq!(back["properties"][1]["type"], "map");
    assert_eq!(back["properties"][1]["zoom"], 3);
    assert_eq!(back["rows"][0]["seen"], true);
    assert_eq!(back["rows"][0]["cells"]["5"]["x"], 1);
    assert_eq!(back["views"].as_array().unwrap().len(), 1);
    assert_eq!(Database::read(&back), db);
}

#[test]
fn cells() {
    let data = sample();
    let typed = apply(&data, "text", 21, TITLE, "bb").unwrap();
    assert_eq!(typed.step, Step::Typing);
    assert_eq!(cell(&typed.data, 21, TITLE), "bb");
    assert_eq!(cell(&after(&data, &[("text", 21, COUNT, "1,200.5")]), 21, COUNT), "1200.5");
    assert_eq!(cell(&after(&data, &[("text", 21, COUNT, "2,5")]), 21, COUNT), "2.5");
    for wrong in ["12a", "inf", "NaN", "-"] {
        assert_eq!(apply(&data, "text", 21, COUNT, wrong), None, "{wrong}");
    }
    assert_eq!(cell(&after(&data, &[("date", 23, DAY, "20280229")]), 23, DAY), "2028-02-29");
    assert_eq!(cell(&after(&data, &[("date", 21, DAY, "20270229")]), 21, DAY), "");
    assert_eq!(cell(&after(&data, &[("check", 23, PAID, "")]), 23, PAID), "Yes");
    assert_eq!(cell(&after(&data, &[("check", 22, PAID, "")]), 22, PAID), "");
    assert_eq!(cell(&after(&data, &[("clear", 22, TAGS, "")]), 22, TAGS), "");
}

#[test]
fn options() {
    let data = sample();
    assert_eq!(cell(&after(&data, &[("pick", 21, STATUS, "3")]), 21, STATUS), "To do");
    assert_eq!(cell(&after(&data, &[("pick", 21, TAGS, "8")]), 21, TAGS), "Red, Blue");
    assert_eq!(cell(&after(&data, &[("pick", 21, TAGS, "7")]), 21, TAGS), "");
    assert_eq!(apply(&data, "pick", 21, STATUS, "7"), None, "another property's option");

    let made = after(&data, &[("option-new", 21, STATUS, "Later")]);
    assert_eq!(cell(&made, 21, STATUS), "Later");
    assert_eq!(cell(&after(&data, &[("option-new", 21, STATUS, "to DO")]), 21, STATUS), "To do");

    let renamed = after(&data, &[("option-name", TODO, STATUS, "Next")]);
    assert_eq!(cell(&renamed, 22, STATUS), "Next");
    let gone = after(&data, &[("option-delete", RED, TAGS, "")]);
    assert_eq!((cell(&gone, 21, TAGS), cell(&gone, 22, TAGS)), ("".into(), "Blue".into()));
}

#[test]
fn new_ids_do_not_count_up() {
    let mut data = sample();
    let mut seen = Vec::new();
    for _ in 0..50 {
        let next = Database::read(&data).next;
        assert_eq!(Database::read(&data).next, next); // Everybody agrees on the next one.
        assert!((1..1_000_000_000).contains(&next) && !seen.contains(&next));
        data = after(&data, &[("row-add", 0, 0, "")]);
        assert_eq!(Database::read(&data).rows.last().unwrap().id, next);
        seen.push(next);
    }
    assert!(seen.windows(2).any(|pair| pair[0] > pair[1]));
}

#[test]
fn rows() {
    let data = sample();
    let new = Database::read(&data).next;
    assert_eq!(shown(&after(&data, &[("row-add", 21, 0, "")])), [21, new, 22, 23]);
    assert_eq!(shown(&after(&data, &[("row-add", 0, 0, "")])), [21, 22, 23, new]);
    assert_eq!(shown(&after(&data, &[("row-copy", 22, 0, "")])), [21, 22, new, 23]);
    assert_eq!(shown(&after(&data, &[("row-delete", 22, 0, "")])), [21, 23]);
    assert_eq!(shown(&after(&data, &[("row-move", 21, 23, "")])), [22, 21, 23]);
    assert_eq!(shown(&after(&data, &[("row-move", 21, 0, "")])), [22, 23, 21]);
    assert_eq!(apply(&data, "row-move", 23, 0, ""), None);
    assert_eq!(apply(&data, "row-delete", 99, 0, ""), None);
}

#[test]
fn sorting_puts_empty_cells_last() {
    let data = sample();
    assert_eq!(shown(&after(&data, &[("sort", TITLE, 1, "")])), [22, 21, 23]);
    assert_eq!(shown(&after(&data, &[("sort", COUNT, 1, "")])), [22, 21, 23]);
    assert_eq!(shown(&after(&data, &[("sort", COUNT, -1, "")])), [21, 22, 23]);
    assert_eq!(shown(&after(&data, &[("sort", STATUS, 1, "")])), [22, 21, 23]);
    assert_eq!(shown(&after(&data, &[("sort", PAID, -1, "")])), [22, 21, 23]);
    let off = after(&data, &[("sort", COUNT, 1, ""), ("sort", COUNT, 0, "")]);
    assert_eq!(shown(&off), [21, 22, 23]);
}

/// The place of an operator in the filter menu.
fn op(kind: Kind, label: &str) -> i32 {
    let ops = notes_model::database::Op::of(kind);
    ops.iter().position(|op| op.label() == label).unwrap() as i32
}

#[test]
fn filters() {
    let data = sample();
    let filter = |property: i32, kind: Kind, label: &str, value: &str| {
        let mut data = after(&data, &[("filter-add", property, 0, "")]);
        // The first operator is there already, and asking for it changes nothing.
        if let Some(change) = apply(&data, "filter-op", 0, op(kind, label), "") {
            data = change.data;
        }
        if !value.is_empty() {
            data = after(&data, &[("filter-value", 0, 0, value)]);
        }
        shown(&data)
    };
    assert_eq!(filter(TITLE, Kind::Title, "contains", ""), [21, 22, 23], "not filled in yet");
    assert_eq!(filter(TITLE, Kind::Title, "contains", "a"), [22]);
    assert_eq!(filter(TITLE, Kind::Title, "does not contain", "a"), [21, 23]);
    assert_eq!(filter(COUNT, Kind::Number, "is at least", "10"), [21]);
    assert_eq!(filter(COUNT, Kind::Number, "is not", "10"), [22, 23]);
    assert_eq!(filter(STATUS, Kind::Select, "is", "4"), [21]);
    assert_eq!(filter(STATUS, Kind::Select, "is not", "4"), [22, 23]);
    assert_eq!(filter(TAGS, Kind::Multi, "has", "8"), [22]);
    assert_eq!(filter(TAGS, Kind::Multi, "is empty", ""), [23]);
    assert_eq!(filter(DAY, Kind::Date, "is before", "20270101"), [21]);
    assert_eq!(filter(PAID, Kind::Check, "is checked", ""), [22]);
    assert_eq!(filter(PAID, Kind::Check, "is not checked", ""), [21, 23]);

    let two = after(
        &data,
        &[
            ("filter-add", STATUS, 0, ""),
            ("filter-value", 0, 0, "4"),
            ("filter-add", PAID, 0, ""),
        ],
    );
    assert!(shown(&two).is_empty());
    assert_eq!(shown(&after(&two, &[("filter-any", 0, 0, "")])), [21, 22]);
    assert_eq!(shown(&after(&two, &[("filter-remove", 1, 0, "")])), [21]);
}

#[test]
fn a_new_row_fits_the_filter() {
    let data = after(&sample(), &[("filter-add", STATUS, 0, ""), ("filter-value", 0, 0, "4")]);
    let new = Database::read(&data).next;
    assert_eq!(shown(&after(&data, &[("row-add", 0, 0, "")])), [21, new]);
}

#[test]
fn board_groups() {
    let board = after(&sample(), &[("view", 1, 0, "")]);
    let expected = [("No status", vec![23]), ("To do", vec![22]), ("Done", vec![21])];
    assert_eq!(groups(&board), expected.map(|(name, rows)| (name.to_string(), rows)));

    let tags = after(&board, &[("group", TAGS, 0, "")]);
    assert_eq!(groups(&tags)[1], ("Red".to_string(), vec![21, 22]));
    assert_eq!(groups(&tags)[2], ("Blue".to_string(), vec![22]));

    let paid = after(&board, &[("group", PAID, 0, "")]);
    assert_eq!(groups(&paid)[0], ("Not paid".to_string(), vec![21, 23]));
    assert_eq!(groups(&paid)[1], ("Paid".to_string(), vec![22]));
}

#[test]
fn dropping_a_card() {
    let board = after(&sample(), &[("view", 1, 0, "")]);
    let moved = after(&board, &[("card-drop", 21, 22, "4 3")]);
    assert_eq!(groups(&moved)[1], ("To do".to_string(), vec![21, 22]));
    let moved = after(&board, &[("card-drop", 21, 0, "4 3")]);
    assert_eq!(groups(&moved)[1], ("To do".to_string(), vec![22, 21]));
    let none = after(&board, &[("card-drop", 21, 0, "4 0")]);
    assert_eq!(cell(&none, 21, STATUS), "");

    // Out of Red, into Blue; the other tags stay.
    let tags = after(&board, &[("group", TAGS, 0, "")]);
    assert_eq!(cell(&after(&tags, &[("card-drop", 21, 0, "7 8")]), 21, TAGS), "Blue");
    let paid = after(&board, &[("group", PAID, 0, "")]);
    assert_eq!(cell(&after(&paid, &[("card-drop", 21, 0, "0 1")]), 21, PAID), "Yes");
}

#[test]
fn a_new_card_belongs_to_its_group() {
    let board = after(&sample(), &[("view", 1, 0, "")]);
    let new = Database::read(&board).next;
    let board = after(&board, &[("row-add", 0, DONE, "")]);
    assert_eq!(groups(&board)[2], ("Done".to_string(), vec![21, new]));
}

#[test]
fn views_have_their_own_sorting_and_are_not_undone() {
    let sorted = after(&sample(), &[("sort", TITLE, 1, "")]);
    let change = apply(&sorted, "view", 1, 0, "").unwrap();
    assert_eq!(change.step, Step::Quiet);
    assert_eq!(shown(&change.data), [21, 22, 23]);
}

#[test]
fn properties() {
    let data = sample();
    let ids = |data: &Value| -> Vec<i32> {
        Database::read(data).properties.iter().map(|p| p.id).collect()
    };
    let more = after(&data, &[("property-add", Kind::Date as i32, 0, "")]);
    assert_eq!(Database::read(&more).properties[6].name, "Date");
    assert_eq!(ids(&after(&data, &[("property-move", DAY, STATUS, "")])), [1, 9, 2, 5, 6, 10]);
    assert_eq!(ids(&after(&data, &[("property-move", STATUS, 0, "")])), [1, 5, 6, 9, 10, 2]);
    assert_eq!(ids(&after(&data, &[("property-move", DAY, TITLE, "")])), [1, 9, 2, 5, 6, 10]);
    assert_eq!(apply(&data, "property-move", TITLE, 0, ""), None);
    assert_eq!(apply(&data, "property-delete", TITLE, 0, ""), None);

    let filtered = after(&data, &[("filter-add", PAID, 0, ""), ("property-delete", PAID, 0, "")]);
    assert_eq!(shown(&filtered), [21, 22, 23]);
    assert_eq!(ids(&filtered), [1, 2, 5, 6, 9]);
}

#[test]
fn changing_a_type_keeps_what_fits() {
    let data = sample();
    let to = |property: i32, kind: Kind| after(&data, &[("property-type", property, kind as i32, "")]);
    assert_eq!(cell(&to(STATUS, Kind::Text), 21, STATUS), "Done");
    assert_eq!(cell(&to(COUNT, Kind::Text), 21, COUNT), "10");
    assert_eq!(cell(&to(COUNT, Kind::Date), 21, COUNT), "");
    let select = to(TAGS, Kind::Select);
    assert_eq!(cell(&select, 22, TAGS), "Red");
    assert_eq!(Database::read(&select).property(TAGS).unwrap().options.len(), 2);
    let multi = to(STATUS, Kind::Multi);
    assert_eq!(cell(&multi, 21, STATUS), "Done");
    let back = after(&to(STATUS, Kind::Text), &[("property-type", STATUS, Kind::Select as i32, "")]);
    assert_eq!(cell(&back, 22, STATUS), "To do");
}

#[test]
fn pasting_cells() {
    let data = after(&sample(), &[("paste", 23, TITLE, "x\tNew\t3\r\ny\tDone\tno number\r\n")]);
    let new = Database::read(&data).rows[3].id;
    assert_eq!(shown(&data), [21, 22, 23, new]);
    assert_eq!((cell(&data, 23, STATUS), cell(&data, 23, COUNT)), ("New".into(), "3".into()));
    assert_eq!((cell(&data, new, TITLE), cell(&data, new, COUNT)), ("y".into(), "".into()));
}

#[test]
fn as_plain_text() {
    let text = plain_text(&sample());
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Tasks");
    assert_eq!(lines[1], "Name\tStatus\tCount\tTags\tDay\tPaid");
    assert_eq!(lines[3], "A\tTo do\t9\tRed, Blue\t\tYes");
    assert_eq!(lines.len(), 5);
}

#[test]
fn odd_actions_change_nothing() {
    let data = sample();
    for name in [
        "format", "picture-add", "picture-remove", "page-pick", "row-page", "day-drop",
        "template-add", "template-delete", "hide", "total", "calendar-date", "view-add", "view-move", "card-cover",
        "text", "date", "check", "pick", "option-name", "option-tint", "option-delete", "paste",
        "row-copy", "row-move", "card-drop", "property-name", "property-type", "property-move",
        "property-width", "view", "group", "sort", "filter-add", "filter-op", "filter-value",
        "filter-remove", "filter-property", "no-such-action",
    ] {
        assert_eq!(apply(&data, name, -5, -5, "x"), None, "{name}");
        assert_eq!(apply(&data, name, 999, 999, ""), None, "{name}");
    }
    let _ = (BLUE, TODO);
}

fn last_property(data: &Value) -> i32 {
    Database::read(data).properties.last().unwrap().id
}

#[test]
fn a_type_can_be_changed_back() {
    let data = sample();
    let change = |data: &Value, kind: Kind| after(data, &[("property-type", COUNT, kind as i32, "")]);
    let dates = change(&data, Kind::Date);
    assert_eq!(cell(&dates, 21, COUNT), "", "10 is no date");
    assert_eq!(cell(&change(&dates, Kind::Number), 21, COUNT), "10");
    // Through a third type, and through a file.
    let texts = change(&dates, Kind::Text);
    let saved: Value = serde_json::from_str(&texts.to_string()).unwrap();
    assert_eq!(cell(&change(&saved, Kind::Number), 22, COUNT), "9");
    // A cell that was changed in between keeps the new value.
    let edited = after(&dates, &[("date", 21, COUNT, "20260101")]);
    let back = change(&edited, Kind::Number);
    assert_eq!((cell(&back, 21, COUNT), cell(&back, 22, COUNT)), ("".into(), "9".into()));

    let status = after(&data, &[("property-type", STATUS, Kind::Check as i32, "")]);
    let status = after(&status, &[("property-type", STATUS, Kind::Select as i32, "")]);
    assert_eq!(cell(&status, 21, STATUS), "Done");
    assert_eq!(Database::read(&status).property(STATUS).unwrap().options.len(), 2);
}

#[test]
fn new_types_read_text() {
    let add = |kind: Kind, text: &str| {
        let data = after(&sample(), &[("property-add", kind as i32, 0, "")]);
        let id = last_property(&data);
        apply(&data, "text", 21, id, text).map(|change| cell(&change.data, 21, id))
    };
    assert_eq!(add(Kind::Progress, "40%"), Some("40%".into()));
    assert_eq!(add(Kind::Progress, "250"), Some("100%".into()));
    assert_eq!(add(Kind::Progress, "x"), None);
    assert_eq!(add(Kind::Link, " https://a.b "), Some("https://a.b".into()));
    assert_eq!(add(Kind::Rich, "word"), Some("word".into()));
    assert_eq!(add(Kind::Created, "2026-01-01"), None);
}

#[test]
fn formatted_text() {
    let data = after(&sample(), &[("property-add", Kind::Rich as i32, 0, "")]);
    let id = last_property(&data);
    let data = after(
        &data,
        &[("text", 21, id, "one two"), ("format", 21, id, "b 4 7"), ("text", 21, id, "one twos")],
    );
    let runs = |data: &Value| {
        let db = Database::read(data);
        let runs = db.rows[0].runs(db.property(id).unwrap());
        runs.into_iter().map(|run| (run.text, run.bold)).collect::<Vec<_>>()
    };
    assert_eq!(runs(&data), [("one ".to_string(), false), ("twos".to_string(), true)]);
    let plain = after(&data, &[("format", 21, id, "b 4 8")]);
    assert_eq!(runs(&plain), [("one twos".to_string(), false)]);
    assert_eq!(apply(&data, "format", 21, id, "b 4 99"), None);
}

#[test]
fn times_of_rows() {
    let made = after(&sample(), &[("row-add", 0, 0, "")]);
    let db = Database::read(&made);
    let new = db.rows.last().unwrap();
    assert!(new.created > 0 && new.created == new.edited);
    assert_eq!((db.rows[0].created, db.rows[0].edited), (0, 0), "old rows are left alone");
    let typed = Database::read(&after(&made, &[("text", 21, TITLE, "x")]));
    assert!(typed.rows[0].edited > 0 && typed.rows[0].created == 0);
}

#[test]
fn pages_and_pictures() {
    notes_model::database::set_pages(vec![(json!(4), "Garden".into()), (json!("k9"), "Dogs".into())]);
    let data = after(&sample(), &[("property-add", Kind::Page as i32, 0, "")]);
    let page = last_property(&data);
    let data = after(&data, &[("property-add", Kind::Picture as i32, 0, "")]);
    let picture = last_property(&data);
    let data = after(
        &data,
        &[
            ("page-pick", 21, page, "1"),
            ("page-pick", 21, page, "0"),
            ("text", 22, page, "garden"),
            ("picture-add", 21, picture, "3.png\tdog.png"),
        ],
    );
    assert_eq!(cell(&data, 21, page), "Dogs, Garden");
    assert_eq!(cell(&data, 22, page), "Garden");
    assert_eq!(cell(&data, 21, picture), "dog.png");
    assert_eq!(cell(&after(&data, &[("page-pick", 21, page, "1")]), 21, page), "Garden");
    assert_eq!(cell(&after(&data, &[("picture-remove", 21, picture, "0")]), 21, picture), "");
}

#[test]
fn totals() {
    use notes_model::database::Total;
    let db = Database::read(&sample());
    let of = |id: i32, total| db.total(db.property(id).unwrap(), total, &[0, 1, 2]);
    let numbers = [Total::Sum, Total::Average, Total::Median, Total::Min, Total::Max, Total::Range];
    assert_eq!(numbers.map(|total| of(COUNT, total)), ["19", "9.5", "9.5", "9", "10", "1"]);
    let counts = [Total::Count, Total::Filled, Total::Blank, Total::Unique];
    assert_eq!(counts.map(|total| of(STATUS, total)), ["3", "2", "1", "2"]);
    assert_eq!(of(PAID, Total::Ticked), "33%");
    assert_eq!(of(DAY, Total::Range), "0 days");
    assert_eq!(db.total(db.property(COUNT).unwrap(), Total::Sum, &[]), "");
    let data = after(&sample(), &[("total", COUNT, 4, "")]);
    assert_eq!(Database::read(&data).view().totals, [(COUNT, Total::Sum)]);
}

#[test]
fn groups_of_rules() {
    // Done and (Red or Blue), then with a second group.
    let data = after(
        &sample(),
        &[
            ("filter-add", TAGS, -1, ""),
            ("filter-value", 0, 0, "7"),
            ("filter-add", TAGS, 1, ""),
            ("filter-value", 1, 0, "8"),
        ],
    );
    assert_eq!(shown(&data), [21, 22]);
    let both = after(&data, &[("filter-any", 1, 0, "")]);
    assert_eq!(shown(&both), [22]);
    let status = after(&data, &[("filter-add", STATUS, 0, ""), ("filter-value", 2, 0, "4")]);
    assert_eq!(shown(&status), [21]);
    let gone = after(&status, &[("filter-remove", 0, 0, ""), ("filter-remove", 0, 0, "")]);
    assert!(Database::read(&gone).view().rule_groups.is_empty());
}

#[test]
fn a_later_rule_stays_in_the_file() {
    let mut data = sample();
    data["views"] = json!([{ "type": "table", "rules": [{ "property": 1, "op": "sounds-like" }] },
                           { "type": "map", "zoom": 2 }]);
    let back = Database::read(&data).to_value();
    assert_eq!(back["views"][0]["rules"][0]["op"], "sounds-like");
    assert_eq!(back["views"][1]["zoom"], 2);
}

#[test]
fn hidden_columns_and_grouped_tables() {
    let data = after(&sample(), &[("hide", STATUS, 0, ""), ("group", DAY, 0, "")]);
    let ids: Vec<i32> = Database::read(&data).shown_properties().iter().map(|p| p.id).collect();
    assert_eq!(ids, [1, 5, 6, 9, 10]);
    let expected = [("December 2026", vec![21]), ("No day", vec![22, 23])];
    assert_eq!(groups(&data), expected.map(|(name, rows)| (name.to_string(), rows)));
    let pasted = after(&data, &[("paste", 21, TITLE, "x\t5\n")]);
    assert_eq!(cell(&pasted, 21, COUNT), "5");
}

#[test]
fn the_calendar() {
    use notes_model::database::{add_days, weekday};
    assert_eq!(weekday(20261226), 5);
    assert_eq!((add_days(20261231, 1), add_days(20240301, -1)), (20270101, 20240229));
    let data = after(&sample(), &[("view-add", 2, 0, ""), ("day-drop", 23, 20270102, "")]);
    assert_eq!(cell(&data, 23, DAY), "2027-01-02");
    assert_eq!(cell(&after(&data, &[("day-drop", 23, 0, "")]), 23, DAY), "");
    let new = Database::read(&data).next;
    assert_eq!(cell(&after(&data, &[("row-on", 0, 20270103, "")]), new, DAY), "2027-01-03");
}

#[test]
fn templates_and_views() {
    let data = after(&sample(), &[("template-add", 21, 0, "")]);
    let template = Database::read(&data).templates[0].id;
    let new = Database::read(&data).next;
    let data = after(&data, &[("row-add", 0, 0, &template.to_string())]);
    assert_eq!((cell(&data, new, TITLE), cell(&data, new, STATUS)), ("b".into(), "Done".into()));
    let data = after(&data, &[("view-add", 1, 0, ""), ("view-name", 0, 0, "Mine")]);
    assert_eq!(Database::read(&data).view().name, "Mine");
    assert_eq!(Database::read(&after(&data, &[("view-delete", 0, 0, "")])).views.len(), 2);

    let kinds = |data: &Value| -> Vec<ViewKind> {
        Database::read(data).views.iter().map(|view| view.kind).collect()
    };
    use ViewKind::*;
    let data = after(&sample(), &[("view-add", 3, 0, ""), ("card-size", 2, 0, ""), ("view-copy", 0, 0, "")]);
    assert_eq!(kinds(&data), [Table, Board, Gallery, Gallery]);
    assert_eq!(Database::read(&data).view().size, 2);
    let moved = after(&data, &[("view-move", 3, 0, "")]);
    assert_eq!((kinds(&moved), Database::read(&moved).active), (vec![Gallery, Table, Board, Gallery], 0));
    assert_eq!(Database::read(&after(&data, &[("view-move", 0, 3, "")])).active, 2);
    // The rows belong to the database: a view that goes takes none with it.
    let few = after(&data, &[("view-delete", 0, 0, ""), ("view-delete", 0, 0, ""), ("view-delete", 0, 0, "")]);
    assert_eq!((kinds(&few), Database::read(&few).rows.len()), (vec![Table], 3));
    assert_eq!(apply(&few, "view-delete", 0, 0, ""), None);
    for kind in [Table, Board, Calendar, Gallery, List] {
        assert_eq!(kinds(&notes_model::database::new_view(kind)), [kind]);
    }
}

#[test]
fn csv() {
    use notes_model::database::{from_csv, to_csv};
    let text = "Name,Price,Day,Say\r\nTea,\"1,200.5\",2026-01-02,\"a \"\"b\"\", c\"\r\nJam,3,2026-01-03,\r\n";
    let data = from_csv(text, "Shop");
    let kinds: Vec<Kind> = Database::read(&data).properties.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [Kind::Title, Kind::Number, Kind::Date, Kind::Text]);
    let out = to_csv(&data);
    assert_eq!(out.lines().nth(1), Some("Tea,1200.5,2026-01-02,\"a \"\"b\"\", c\""));
    assert_eq!(to_csv(&from_csv(&out, "")), out);
    // Into columns that are there, whatever their order.
    let new = Database::read(&sample()).next;
    let more = after(&sample(), &[("csv-add", 0, 0, "Count;Name\n7;Seven\n")]);
    assert_eq!((cell(&more, new, TITLE), cell(&more, new, COUNT)), ("Seven".into(), "7".into()));
}


#[test]
fn a_copied_column_has_options_of_its_own() {
    let data = after(&sample(), &[("property-copy", TAGS, 0, "")]);
    let db = Database::read(&data);
    let copy = db.properties[4].clone();
    assert_eq!((copy.name.as_str(), cell(&data, 22, copy.id)), ("Tags 2", "Red, Blue".into()));
    assert!(copy.options[0].id != RED);
    let gone = after(&data, &[("option-delete", RED, TAGS, "")]);
    assert_eq!(cell(&gone, 21, copy.id), "Red");
}

#[test]
fn days_run_over_the_ends_of_months() {
    use notes_model::database::add_days;
    assert_eq!(add_days(20261226, 1), 20261227);
    assert_eq!(add_days(20261231, 1), 20270101);
    assert_eq!(add_days(20270101, -1), 20261231);
    assert_eq!(add_days(20280228, 2), 20280301);
}
