use notes_model::table::{Step, Table, apply, is_grid, new_data, parse_grid, plain_text};
use serde_json::{Value, json};

fn table(rows: &[&[&str]]) -> Value {
    let columns: Vec<Value> = rows[0].iter().map(|_| json!({ "width": 100 })).collect();
    let rows: Vec<Value> = rows.iter().map(|cells| json!({ "cells": cells })).collect();
    json!({ "header": true, "columns": columns, "rows": rows })
}

fn text_after(data: &Value, name: &str, a: i32, b: i32, text: &str) -> String {
    plain_text(&apply(data, name, a, b, text).expect("something changed").data)
}

#[test]
fn a_new_table_is_three_by_three() {
    let new = Table::read(&new_data());
    assert_eq!((new.rows.len(), new.columns.len(), new.header), (3, 3, true));
}

#[test]
fn reading_repairs_and_keeps_what_it_does_not_know() {
    for bad in [json!(null), json!([]), json!({ "rows": 3, "columns": {} })] {
        let table = Table::read(&bad);
        assert_eq!((table.rows.len(), table.columns.len()), (1, 1));
    }
    let odd = json!({
        "columns": [{ "width": 1, "tint": 4 }],
        "rows": [{ "cells": ["a", 5], "id": "x" }, { "cells": [] }],
        "later": { "b": 1 }
    });
    let read = Table::read(&odd);
    assert_eq!(read.columns.len(), 2);
    assert_eq!(read.columns[0].width, 60.0);
    assert_eq!(read.rows[0].cells, ["a", "5"]);
    assert_eq!(read.rows[1].cells, ["", ""]);
    let back = read.to_value();
    assert_eq!(back["columns"][0]["tint"], 4);
    assert_eq!(back["rows"][0]["id"], "x");
    assert_eq!(back["later"]["b"], 1);
    assert_eq!(Table::read(&back), read);
}

#[test]
fn typing_is_marked_as_typing() {
    let data = table(&[&["a", "b"]]);
    let change = apply(&data, "type", 0, 1, "bc").unwrap();
    assert_eq!(change.step, Step::Typing);
    assert_eq!(plain_text(&change.data), "a\tbc");
    assert_eq!(apply(&data, "type", 0, 1, "b"), None);
}

#[test]
fn rows() {
    let data = table(&[&["1"], &["2"], &["3"]]);
    assert_eq!(text_after(&data, "row-insert", 0, 0, ""), "\n1\n2\n3");
    assert_eq!(text_after(&data, "row-insert", 3, 0, ""), "1\n2\n3\n");
    assert_eq!(text_after(&data, "row-move", 0, 2, ""), "2\n3\n1");
    assert_eq!(text_after(&data, "row-move", 2, 1, ""), "1\n3\n2");
    assert_eq!(text_after(&data, "row-copy", 1, 0, ""), "1\n2\n2\n3");
    assert_eq!(text_after(&data, "row-clear", 1, 0, ""), "1\n\n3");
    assert_eq!(text_after(&data, "row-delete", 1, 0, ""), "1\n3");
}

#[test]
fn columns() {
    let data = table(&[&["1", "2", "3"]]);
    assert_eq!(text_after(&data, "col-insert", 1, 0, ""), "1\t\t2\t3");
    assert_eq!(text_after(&data, "col-insert", 3, 0, ""), "1\t2\t3\t");
    assert_eq!(text_after(&data, "col-move", 0, 2, ""), "2\t3\t1");
    assert_eq!(text_after(&data, "col-copy", 0, 0, ""), "1\t1\t2\t3");
    assert_eq!(text_after(&data, "col-clear", 2, 0, ""), "1\t2\t");
    assert_eq!(text_after(&data, "col-delete", 0, 0, ""), "2\t3");
    let wide = apply(&data, "col-width", 1, 250, "").unwrap().data;
    assert_eq!(Table::read(&wide).columns[1].width, 250.0);
    let narrow = apply(&data, "col-width", 1, 5, "").unwrap().data;
    assert_eq!(Table::read(&narrow).columns[1].width, 60.0);
}

#[test]
fn nothing_happens_out_of_range_or_to_the_last_one() {
    let data = table(&[&["1"]]);
    for name in ["row-delete", "col-delete", "no-such-action"] {
        assert_eq!(apply(&data, name, 0, 0, ""), None, "{name}");
    }
    for name in ["type", "paste", "row-move", "row-copy", "row-clear", "col-move", "col-copy"] {
        assert_eq!(apply(&data, name, 5, 5, "x"), None, "{name}");
        assert_eq!(apply(&data, name, -1, -1, "x"), None, "{name}");
    }
}

#[test]
fn pasting_grows_the_table() {
    let data = table(&[&["a", "b"], &["c", "d"]]);
    let after = apply(&data, "paste", 1, 1, "1\t2\r\n3\t4\r\n").unwrap();
    assert_eq!(after.step, Step::Whole);
    assert_eq!(plain_text(&after.data), "a\tb\t\nc\t1\t2\n\t3\t4");
}

#[test]
fn spreadsheet_text() {
    assert_eq!(parse_grid("a\tb\nc"), [vec!["a", "b"], vec!["c"]]);
    assert_eq!(parse_grid("a\t\n"), [["a", ""]]);
    assert_eq!(parse_grid("\"x\ty\"\t\"say \"\"hi\"\"\r\nthere\"\r\n"), [["x\ty", "say \"hi\"\nthere"]]);
    assert_eq!(parse_grid("5\" pipe\t\"odd\" one"), [["5\" pipe", "\"odd\" one"]]);
    assert_eq!(parse_grid("\"open\tb"), [["\"open", "b"]]);
    assert!(parse_grid("").is_empty());

    assert!(is_grid("a\tb"));
    assert!(is_grid("1\r\n2\r\n"));
    assert!(!is_grid("one line\n"));
    assert!(!is_grid("two\nlines"));
}

#[test]
fn copied_cells_can_be_pasted_again() {
    let cells = [["a\nb", "c"], ["d\te", "say \"x\""]];
    let lines: Vec<String> = cells.iter().map(|row| notes_model::table::to_line(row)).collect();
    assert_eq!(parse_grid(&lines.join("\n")), cells);
}
