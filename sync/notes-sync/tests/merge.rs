//! The table in DESIGN.md, line by line.

use notes_sync::merge::{fill_ids, merge};
use notes_sync::{Kind, new_uid};
use serde_json::{Value, json};

fn uid(n: u64) -> String {
    format!("{n:032x}")
}

fn p(id: u64, text: &str) -> Value {
    json!({ "id": uid(id), "type": "p", "text": [{ "t": text }] })
}

fn page(blocks: &[Value]) -> Value {
    json!({ "blocks": blocks })
}

fn join(base: &Value, local: &Value, remote: &Value) -> Value {
    let merged = merge(Kind::Page, Some(base), local, remote, &mut new_uid);
    let mut filled = merged.clone();
    assert!(!fill_ids(&mut filled, &mut new_uid), "every id is there and used once");
    merged
}

/// The text of every block, one per line.
fn texts(page: &Value) -> Vec<String> {
    let blocks = page["blocks"].as_array().unwrap();
    let text = |block: &Value| {
        let spans = block["text"].as_array().into_iter().flatten();
        spans.map(|span| span["t"].as_str().unwrap()).collect::<String>()
    };
    blocks.iter().map(text).collect()
}

#[test]
fn different_blocks() {
    let base = page(&[p(1, "one"), p(2, "two"), p(3, "three")]);
    let local = page(&[p(1, "one!"), p(2, "two"), p(4, "new here"), p(3, "three")]);
    let remote = page(&[p(5, "new there"), p(1, "one"), p(2, "two"), p(3, "three?")]);
    let merged = join(&base, &local, &remote);
    assert_eq!(texts(&merged), ["new there", "one!", "two", "new here", "three?"]);
}

#[test]
fn a_collision_shows_both() {
    let base = page(&[p(1, "Meet at 5"), p(2, "end")]);
    let local = page(&[p(1, "Meet at 6"), p(2, "end")]);
    let remote = page(&[p(1, "Meet at 7"), p(2, "end")]);
    let merged = texts(&join(&base, &local, &remote));
    assert_eq!(merged.len(), 4);
    assert_eq!((merged[0].as_str(), merged[2].as_str()), ("Meet at 6", "Meet at 7"));
    assert!(merged[1].starts_with("Edited in two places"));
}

#[test]
fn the_note_goes_below_nested_blocks() {
    let nested = json!({ "id": uid(2), "type": "p", "depth": 1, "text": [{ "t": "inside" }] });
    let base = page(&[p(1, "a 1"), nested.clone(), p(3, "end")]);
    let local = page(&[p(1, "a 2"), nested.clone(), p(3, "end")]);
    let remote = page(&[p(1, "a 3"), nested, p(3, "end")]);
    let merged = texts(&join(&base, &local, &remote));
    assert_eq!((merged[1].as_str(), merged[3].as_str(), merged[4].as_str()), ("inside", "a 3", "end"));
}

#[test]
fn an_edit_wins_over_a_delete() {
    let base = page(&[p(1, "one"), p(2, "two"), p(3, "three")]);
    let deleted = page(&[p(1, "one"), p(3, "three")]);
    let edited = page(&[p(1, "one"), p(2, "two and more"), p(3, "three")]);
    let expected = ["one", "two and more", "three"];
    assert_eq!(texts(&join(&base, &deleted, &edited)), expected);
    assert_eq!(texts(&join(&base, &edited, &deleted)), expected);
    // Without an edit it goes.
    assert_eq!(texts(&join(&base, &deleted, &page(&[p(1, "1"), p(2, "two"), p(3, "three")]))),
        ["1", "three"]);
}

#[test]
fn moved_and_edited() {
    let base = page(&[p(1, "a"), p(2, "b"), p(3, "c")]);
    let moved = page(&[p(3, "c"), p(1, "a"), p(2, "b")]);
    let edited = page(&[p(1, "a"), p(2, "b"), p(3, "c d")]);
    assert_eq!(texts(&join(&base, &moved, &edited)), ["c d", "a", "b"]);
    assert_eq!(texts(&join(&base, &edited, &moved)), ["c d", "a", "b"]);
}

fn table(columns: &[u64], rows: &[(u64, &[&str])]) -> Value {
    let columns: Vec<Value> =
        columns.iter().map(|c| json!({ "id": uid(*c), "width": 180.0 })).collect();
    let rows: Vec<Value> =
        rows.iter().map(|(id, cells)| json!({ "id": uid(*id), "cells": cells })).collect();
    json!({ "id": uid(1), "type": "table",
        "data": { "header": true, "columns": columns, "rows": rows } })
}

fn cells(page: &Value) -> Vec<Vec<String>> {
    let rows = page["blocks"][0]["data"]["rows"].as_array().unwrap();
    rows.iter().map(|row| serde_json::from_value(row["cells"].clone()).unwrap()).collect()
}

#[test]
fn tables() {
    let base = page(&[table(&[10, 11], &[(20, &["a", "b"]), (21, &["c", "d"])])]);
    // Here: a new column in the middle, and a cell. There: a new row, a cell, and rows swapped.
    let local = page(&[table(&[10, 12, 11], &[(20, &["a", "new", "b"]), (21, &["C", "", "d"])])]);
    let remote =
        page(&[table(&[10, 11], &[(21, &["c", "D"]), (20, &["a", "b"]), (22, &["x", "y"])])]);
    let merged = join(&base, &local, &remote);
    assert_eq!(cells(&merged), [["C", "", "D"], ["a", "new", "b"], ["x", "", "y"]]);
    assert_eq!(merged["blocks"].as_array().unwrap().len(), 1);
}

#[test]
fn table_collisions_and_deletes() {
    let base = page(&[table(&[10, 11], &[(20, &["5", "b"]), (21, &["c", "d"])])]);
    let local = page(&[table(&[10, 11], &[(20, &["6", "b"])])]);
    let remote = page(&[table(&[10, 11], &[(20, &["7", "b"]), (21, &["c", "edited"])])]);
    let merged = join(&base, &local, &remote);
    // The deleted row was edited there, so it stays.
    assert_eq!(cells(&merged), [["6", "b"], ["c", "edited"]]);
    assert!(texts(&merged)[1].ends_with("row 1, column 1: 7"), "{:?}", texts(&merged));

    // A deleted column comes back if one of its cells was edited.
    let local = page(&[table(&[11], &[(20, &["b"]), (21, &["d"])])]);
    let merged = join(&base, &local, &remote);
    let all: Vec<String> = cells(&merged).concat();
    assert!(all.contains(&"7".to_string()) && all.contains(&"edited".to_string()));
}

fn database(rows: Value, change: impl Fn(&mut Value)) -> Value {
    let mut data = json!({
        "name": "Tasks", "next": 5, "active": 0,
        "properties": [
            { "id": 1, "name": "Name", "type": "title", "width": 280.0 },
            { "id": 2, "name": "Status", "type": "select",
              "options": [{ "id": 3, "name": "To do", "tint": 1 }, { "id": 4, "name": "Done", "tint": 5 }] },
            { "id": 5, "name": "Tags", "type": "multi-select",
              "options": [{ "id": 6, "name": "A", "tint": 1 }, { "id": 7, "name": "B", "tint": 5 }] },
            { "id": 8, "name": "Price", "type": "number" }],
        "rows": rows,
        "views": [{ "type": "table", "sorts": [] }, { "type": "board", "group": 2 }]
    });
    change(&mut data);
    page(&[json!({ "id": uid(1), "type": "database", "data": data })])
}

fn data(page: &Value) -> &Value {
    &page["blocks"][0]["data"]
}

#[test]
fn database_cells() {
    let base = database(json!([{ "id": 9, "cells": { "1": "Fleece", "2": 3, "5": [6], "8": 5 } }]), |_| ());
    let local = database(json!([
        { "id": 9, "cells": { "1": "Fleece jacket", "2": 4, "5": [6, 7], "8": 6 } },
        { "id": 77, "cells": { "1": "from here" } }
    ]), |_| ());
    let remote = database(json!([
        { "id": 9, "cells": { "1": "Red Fleece", "2": 3, "5": [], "8": 7 } },
        { "id": 77, "cells": { "1": "from there" } }
    ]), |_| ());
    let merged = join(&base, &local, &remote);
    let rows = data(&merged)["rows"].as_array().unwrap();
    assert_eq!(rows[0]["cells"], json!({ "1": "Red Fleece jacket", "2": 4, "5": [7], "8": 6 }));
    // Two new rows with the same number are two rows.
    let names: Vec<&str> = rows.iter().map(|r| r["cells"]["1"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 3);
    assert!(names.contains(&"from here") && names.contains(&"from there"));
    assert!(texts(&merged)[1].contains("\"Red Fleece jacket\", Price: 7"), "{:?}", texts(&merged));
}

#[test]
fn database_columns() {
    let rows = json!([{ "id": 9, "cells": { "1": "Fleece", "2": 3, "8": 5 } }]);
    let base = database(rows.clone(), |_| ());
    // Here the option and the price column go; there the row gets that option and a new price.
    let local = database(json!([{ "id": 9, "cells": { "1": "Fleece", "2": 3 } }]), |data| {
        data["properties"].as_array_mut().unwrap().pop();
        data["properties"][1]["options"].as_array_mut().unwrap().pop();
    });
    let remote =
        database(json!([{ "id": 9, "cells": { "1": "Fleece", "2": 4, "8": 50 } }]), |_| ());
    let merged = join(&base, &local, &remote);
    assert_eq!(data(&merged)["rows"][0]["cells"], json!({ "1": "Fleece", "2": 4, "8": 50 }));
    let properties = data(&merged)["properties"].to_string();
    assert!(properties.contains("Done") && properties.contains("Price"));

    // A column becomes text here while a number is typed there.
    let local = database(json!([{ "id": 9, "cells": { "1": "Fleece", "2": 3, "8": "5" } }]),
        |data| data["properties"][3]["type"] = "text".into());
    let remote = database(json!([{ "id": 9, "cells": { "1": "Fleece", "2": 3, "8": 6 } }]), |_| ());
    for merged in [join(&base, &local, &remote), join(&base, &remote, &local)] {
        assert_eq!(data(&merged)["rows"][0]["cells"]["8"], "5");
        assert!(texts(&merged)[1].contains("Price: 6"), "{:?}", texts(&merged));
    }
}

#[test]
fn a_later_version_row_time() {
    let row = |created: i64, edited: i64, name: &str, price: i64| {
        database(json!([{ "id": 9, "created": created, "edited": edited,
            "cells": { "1": name, "8": price } }]), |_| ())
    };
    let merged = join(&row(10, 10, "a", 1), &row(10, 20, "a b", 1), &row(10, 30, "a", 2));
    assert_eq!(data(&merged)["rows"][0],
        json!({ "id": 9, "created": 10, "edited": 30, "cells": { "1": "a b", "8": 2 } }));
}

#[test]
fn data_nobody_told_us_about() {
    let page = |x: i64, label: &str, tags: Value, mood: &str| {
        json!({
            "blocks": [p(1, "text")],
            "tags": tags,
            "properties": { "Mood": mood },
            "canvas": { "elements": [
                { "id": "a", "type": "shape", "x": x, "y": 0, "text": label },
                { "id": "b", "type": "pen", "points": [1, 2, 3] }] }
        })
    };
    let base = page(0, "old", json!(["x"]), "good");
    let local = page(5, "mine", json!(["x", "y"]), "fine");
    let remote = page(9, "theirs", json!(["z"]), "bad");
    let merged = join(&base, &local, &remote);
    assert_eq!(merged["tags"], json!(["y", "z"]));
    let elements = merged["canvas"]["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 3);
    assert_eq!((&elements[0]["text"], &elements[0]["x"]), (&json!("mine"), &json!(5)));
    assert_eq!(elements[1]["text"], "theirs");
    assert_eq!(merged["properties"]["Mood"], "fine");
    assert!(texts(&merged)[1].contains("properties, Mood: bad"), "{:?}", texts(&merged));
}

#[test]
fn page_records() {
    let meta = |title: &str, place: i64, trashed: bool| {
        json!({ "title": title, "place": place, "trashed": trashed })
    };
    let join = |base: Option<&Value>, local: &Value, remote: &Value| {
        merge(Kind::Meta, base, local, remote, &mut new_uid)
    };
    let base = meta("Plan", 1, false);
    assert_eq!(join(Some(&base), &meta("Plan A", 1, false), &meta("Plan", 5, true)),
        meta("Plan A", 5, true));
    assert_eq!(join(Some(&base), &meta("One", 1, false), &meta("Two", 1, false))["title"],
        "One / Two");
    assert_eq!(join(None, &meta("Plan", 1, true), &meta("Plan", 1, false))["trashed"], false);
}

#[test]
fn without_a_common_version_nothing_is_deleted() {
    let local = page(&[p(1, "same"), p(2, "only here"), p(3, "short")]);
    let remote = page(&[p(1, "same"), p(3, "short and long"), p(4, "only there")]);
    let merged = merge(Kind::Page, None, &local, &remote, &mut new_uid);
    let texts = texts(&merged);
    for text in ["same", "only here", "short and long", "only there"] {
        assert_eq!(texts.iter().filter(|t| *t == text).count(), 1, "{text} in {texts:?}");
    }
}

#[test]
fn ids_for_old_pages() {
    let mut old = json!({ "blocks": [
        { "type": "p", "text": [] },
        { "type": "table", "data": { "columns": [{}], "rows": [{ "cells": ["a", "b"] }] } }] });
    assert!(fill_ids(&mut old, &mut new_uid));
    assert_eq!(old["blocks"][1]["data"]["columns"].as_array().unwrap().len(), 2);
    assert!(!fill_ids(&mut old, &mut new_uid));
}

#[test]
fn page_fields() {
    let page = |edited: i64, mood: &str, footnote: &str, replies: Value| {
        json!({
            "blocks": [p(1, "text")], "created": 1, "edited": edited,
            "props": [{ "name": "Mood", "type": "text", "value": mood }],
            "footnotes": { "f": footnote },
            "comments": [{ "id": "c", "at": 5, "text": "why", "done": false, "replies": replies }]
        })
    };
    let base = page(1, "good", "see page", json!([]));
    let local = page(2, "fine", "see page 5", json!([{ "at": 7, "text": "because" }]));
    let remote = page(3, "bad", "please see page", json!([{ "at": 8, "text": "why not" }]));
    let merged = join(&base, &local, &remote);
    assert_eq!(merged["edited"], 3);
    assert_eq!(merged["footnotes"]["f"], "please see page 5");
    assert_eq!(merged["comments"][0]["replies"].as_array().unwrap().len(), 2);
    assert_eq!(merged["props"].as_array().unwrap().len(), 1);
    assert_eq!(merged["props"][0]["value"], "fine");
    assert!(texts(&merged)[1].contains("bad"), "{:?}", texts(&merged));
}

#[test]
fn covers() {
    let page = |cover: Value| json!({ "blocks": [p(1, "text")], "cover": cover });
    let join = |base: Value, local: Value, remote: Value| {
        let merged = join(&page(base), &page(local), &page(remote));
        assert_eq!(texts(&merged), ["text"]);
        merged["cover"].clone()
    };
    let picture = |file: &str, y: i64| json!({ "file": file, "name": file, "y": y });
    // Another picture here, moved up there.
    assert_eq!(join(picture("a", 50), picture("b", 50), picture("a", 20)), picture("b", 20));
    // Never a mix of two pictures, or of a colour and a picture.
    assert_eq!(join(picture("a", 50), picture("b", 50), picture("c", 20)), picture("b", 50));
    assert_eq!(join(picture("a", 1), json!({ "color": 3 }), picture("a", 1)), json!({ "color": 3 }));
    let red = json!({ "color": "red" });
    assert_eq!(join(picture("a", 1), red.clone(), picture("b", 1)), red);
}

#[test]
fn icons() {
    let meta = |icon: Value| json!({ "title": "x", "trashed": false, "place": 1, "icon": icon });
    let join = |base: Value, local: Value, remote: Value| {
        merge(Kind::Meta, Some(&meta(base)), &meta(local), &meta(remote), &mut new_uid)["icon"].clone()
    };
    assert_eq!(join(json!("star"), json!("heart"), json!("star:red")), "heart:red");
    assert_eq!(join(json!("star:red"), json!("heart:red"), json!("sun:blue")), "heart:blue");
    assert_eq!(join(json!("star"), json!("picture:a.png"), json!("star:red")), "picture:a.png");
    assert_eq!(join(json!("picture:a.png"), json!("picture:a.png"), json!("star:red")), "star:red");
    let icon = |name: &str, color: &str| json!({ "name": name, "color": color });
    let merged = join(icon("star", "red"), icon("heart", "red"), icon("star", "blue"));
    assert_eq!(merged["color"], "blue");
    assert_eq!(merged["name"], "heart");
}

#[test]
fn views_of_a_database() {
    let view = |id: i64, name: &str, hidden: Value, size: &str, cover: i64| {
        json!({ "id": id, "type": "gallery", "name": name, "hidden": hidden, "card": size,
                "picture": cover })
    };
    let page = |views: Value| {
        page(&[json!({ "id": uid(1), "type": "database", "data": {
            "name": "Books", "active": 0, "views": views, "rows": [],
            "properties": [{ "id": 1, "name": "Name", "type": "title" }] } })])
    };
    let base = page(json!([view(7, "Shelf", json!([2, 3]), "small", 4)]));
    let local = page(json!([view(7, "Shelf", json!([2, 3, 5]), "large", 4), view(8, "Mine", json!([]), "small", 4)]));
    let remote = page(json!([view(9, "Theirs", json!([]), "small", 4), view(7, "Covers", json!([3]), "small", 6)]));
    let merged = join(&base, &local, &remote);
    let views = &merged["blocks"][0]["data"]["views"];
    assert_eq!(views.as_array().unwrap().len(), 3);
    let one = views.as_array().unwrap().iter().find(|view| view["id"] == 7).unwrap();
    assert_eq!(*one, view(7, "Covers", json!([3, 5]), "large", 6));
    assert_eq!(texts(&merged).len(), 1, "nothing collided");
}

#[test]
fn whiteboards() {
    let item = |text: &str, x: i64| {
        json!({ "type": "note", "order": "a", "box": [x, 0, 10, 10], "text": [{ "t": text }] })
    };
    let board = |items: Value| {
        page(&[json!({ "id": uid(0xb0a), "type": "whiteboard", "data": { "items": items } })])
    };
    let base = board(json!({ "1": item("one", 0), "2": item("two", 0), "3": item("three", 0) }));
    // Here: "one" is moved, "two" gets other words, "three" is deleted, "4" is new.
    let local = board(json!({ "1": item("one", 5), "2": item("here", 0), "4": item("four", 0) }));
    let remote = board(json!({ "1": item("one more", 0), "2": item("there", 0), "3": item("three", 9),
        "5": item("five", 0) }));
    let merged = join(&base, &local, &remote);
    assert_eq!(merged["blocks"].as_array().unwrap().len(), 1, "never two boards");
    let items = merged["blocks"][0]["data"]["items"].as_object().unwrap();
    assert_eq!(items["1"], item("one more", 5));
    assert_eq!(items["2"], item("here", 0));
    assert_eq!(items["3"], item("three", 9));
    assert!(items.contains_key("4") && items.contains_key("5"));
    assert_eq!(items.len(), 6);
    assert!(items.values().any(|item| item["text"][0]["t"] == "there"));
}
