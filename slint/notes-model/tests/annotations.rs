//! Comments, footnotes, page data, find and outline.

use notes_model::clip::{blocks_from_json, blocks_to_json};
use notes_model::find::{Found, How, matches};
use notes_model::index::{Entry, PageIndex, tag_color};
use notes_model::meta::{PropKind, clean_value};
use notes_model::outline::count;
use notes_model::{
    BOLD, Block, Doc, Kind, Pos, Sel, Text, comments_of, from_json, link, note_of, to_json,
};
use serde_json::{Value, json};

fn page(lines: &[&str]) -> Doc {
    let blocks = lines.iter().map(|line| Block::new(Kind::P, Text::new(line, 0))).collect();
    Doc::new("T".into(), blocks)
}

fn select(doc: &mut Doc, from: (usize, usize), to: (usize, usize)) {
    doc.set_sel(Sel { anchor: Pos::new(from.0, from.1), focus: Pos::new(to.0, to.1) });
}

fn at(doc: &mut Doc, block: usize, off: usize) {
    doc.set_sel(Sel::caret(Pos::new(block, off)));
}

/// The commented text of every block, with "|" between blocks that have some.
fn commented(doc: &Doc, id: &str) -> String {
    let mut parts = Vec::new();
    for block in doc.blocks() {
        let runs = block.text.runs().into_iter();
        let mine = runs.filter(|(_, style)| comments_of(*style).iter().any(|known| known == id));
        let part: String = mine.map(|(range, _)| &block.text.as_str()[range]).collect();
        if !part.is_empty() {
            parts.push(part);
        }
    }
    parts.join("|")
}

fn with_comment() -> (Doc, String) {
    let mut doc = page(&["one two three", "four"]);
    select(&mut doc, (0, 4), (0, 7));
    let (id, _) = doc.add_comment("why?", 5).unwrap();
    (doc, id)
}

#[test]
fn a_comment_follows_typing() {
    let (mut doc, id) = with_comment();
    assert_eq!(commented(&doc, &id), "two");
    at(&mut doc, 0, 0);
    doc.insert_text("zero ");
    assert_eq!(commented(&doc, &id), "two");
    assert_eq!(doc.threads()[0].place, Some(Pos::new(0, 9)));
    // Inside it grows, at either end it does not.
    at(&mut doc, 0, 10);
    doc.insert_text("XX");
    assert_eq!(commented(&doc, &id), "tXXwo");
    at(&mut doc, 0, 14);
    doc.insert_text("!");
    at(&mut doc, 0, 9);
    doc.insert_text("?");
    assert_eq!(commented(&doc, &id), "tXXwo");
    assert_eq!(doc.blocks()[0].text.as_str(), "zero one ?tXXwo! three");
}

#[test]
fn typing_at_the_start_of_a_commented_block_is_outside() {
    let mut doc = page(&["word"]);
    select(&mut doc, (0, 0), (0, 4));
    let (id, _) = doc.add_comment("c", 0).unwrap();
    at(&mut doc, 0, 0);
    doc.insert_text("a ");
    assert_eq!(commented(&doc, &id), "word");
}

#[test]
fn a_comment_survives_split_and_merge() {
    let (mut doc, id) = with_comment();
    at(&mut doc, 0, 5);
    doc.split();
    assert_eq!(commented(&doc, &id), "t|wo");
    assert_eq!(doc.threads()[0].place, Some(Pos::new(0, 4)));
    doc.backspace_at_start();
    assert_eq!(commented(&doc, &id), "two");
    // Merged into the block above.
    let mut doc = page(&["a", "b"]);
    select(&mut doc, (1, 0), (1, 1));
    let (id, _) = doc.add_comment("c", 0).unwrap();
    at(&mut doc, 1, 0);
    doc.backspace_at_start();
    assert_eq!((doc.blocks().len(), commented(&doc, &id).as_str()), (1, "b"));
    assert_eq!(doc.threads()[0].place, Some(Pos::new(0, 1)));
}

#[test]
fn a_comment_on_several_blocks() {
    let mut doc = page(&["one", "two", "three"]);
    select(&mut doc, (0, 1), (2, 2));
    let (id, _) = doc.add_comment("c", 0).unwrap();
    assert_eq!(commented(&doc, &id), "ne|two|th");
    assert_eq!(doc.threads()[0].quote, "ne\ntwo\nth");
    doc.move_blocks(2..3, 0, 0);
    assert_eq!(commented(&doc, &id), "th|ne|two");
    doc.undo();
    doc.undo();
    assert_eq!(commented(&doc, &id), "");
    assert!(doc.threads().is_empty());
    doc.redo();
    assert_eq!(commented(&doc, &id), "ne|two|th");
    assert_eq!(doc.threads().len(), 1);
}

#[test]
fn deleted_text_leaves_the_comment_and_undo_brings_its_place_back() {
    let (mut doc, id) = with_comment();
    select(&mut doc, (0, 3), (0, 8));
    doc.delete_selection();
    let thread = &doc.threads()[0];
    assert_eq!((thread.place, thread.quote.as_str()), (None, "two"));
    doc.undo();
    assert_eq!(doc.threads()[0].place, Some(Pos::new(0, 4)));
    assert_eq!(commented(&doc, &id), "two");
}

#[test]
fn overlapping_comments_stay_apart() {
    let (mut doc, first) = with_comment();
    select(&mut doc, (0, 0), (0, 5));
    let (second, _) = doc.add_comment("also", 6).unwrap();
    assert_eq!((commented(&doc, &first), commented(&doc, &second)), ("two".into(), "one t".into()));
    assert_eq!(doc.comments_at(Pos::new(0, 4)).len(), 2);
    assert_eq!(doc.threads()[0].id, second);
    doc.delete_comment(&second, 0);
    assert_eq!((commented(&doc, &first), commented(&doc, &second)), ("two".into(), "".into()));
    assert_eq!(doc.threads().len(), 1);
    doc.undo();
    assert_eq!(commented(&doc, &second), "one t");
    assert_eq!(doc.threads().len(), 2);
}

#[test]
fn replies_and_resolving() {
    let (mut doc, id) = with_comment();
    assert!(doc.reply(&id, "  ", 6).is_none());
    doc.reply(&id, "because", 6).unwrap();
    doc.reply(&id, "really", 7).unwrap();
    let texts = |doc: &Doc| -> Vec<String> {
        doc.threads()[0].messages.iter().map(|m| m.text.clone()).collect()
    };
    assert_eq!(texts(&doc), ["why?", "because", "really"]);
    doc.rewrite_comment(&id, 1, "so").unwrap();
    doc.rewrite_comment(&id, 0, "what?").unwrap();
    assert!(doc.rewrite_comment(&id, 9, "x").is_none());
    assert_eq!(texts(&doc), ["what?", "so", "really"]);
    doc.delete_comment(&id, 1).unwrap();
    assert!(doc.delete_comment(&id, 5).is_none());
    assert_eq!(texts(&doc), ["what?", "really"]);
    assert_eq!(doc.open_comments(), [id.clone()]);
    doc.resolve_comment(&id, true).unwrap();
    assert!(doc.threads()[0].done && doc.open_comments().is_empty());
    assert_eq!(commented(&doc, &id), "two", "it can be opened again");
    doc.undo();
    assert!(!doc.threads()[0].done);
}

#[test]
fn nothing_to_comment_on() {
    let mut doc = Doc::new(
        "".into(),
        vec![Block::new(Kind::Divider, Text::default()), Block::new(Kind::P, Text::default())],
    );
    select(&mut doc, (0, 0), (1, 0));
    assert!(doc.add_comment("c", 0).is_none());
    at(&mut doc, 1, 0);
    assert!(doc.add_comment("c", 0).is_none());
}

#[test]
fn bold_code_and_duplicates() {
    let (mut doc, id) = with_comment();
    select(&mut doc, (0, 0), (0, 13));
    doc.toggle_style(BOLD);
    assert_eq!(commented(&doc, &id), "two");
    doc.set_kind(Kind::Code);
    assert_eq!(commented(&doc, &id), "two");
    assert!(!doc.blocks()[0].text.all_have(0..3, BOLD));
    doc.duplicate_blocks(0..1);
    assert_eq!(commented(&doc, &id), "two", "only one of the two has it");
}

#[test]
fn a_line_break_inside_a_comment() {
    let (mut doc, id) = with_comment();
    at(&mut doc, 0, 5);
    doc.insert_line_break();
    assert_eq!(commented(&doc, &id), "t\nwo");
}

#[test]
fn comments_and_notes_in_the_file() {
    let (mut doc, id) = with_comment();
    at(&mut doc, 1, 4);
    let (note, _) = doc.add_note().unwrap();
    doc.set_note(&note, "a source");
    let again = from_json(&to_json(&doc)).unwrap();
    assert_eq!(commented(&again, &id), "two");
    assert_eq!(again.threads(), doc.threads());
    assert_eq!(again.notes(), doc.notes());
    assert_eq!(again.notes()[0].text, "a source");
}

#[test]
fn notes_count_in_the_order_of_the_page() {
    let mut doc = page(&["one", "two"]);
    at(&mut doc, 1, 3);
    let (second, _) = doc.add_note().unwrap();
    at(&mut doc, 0, 3);
    let (first, _) = doc.add_note().unwrap();
    let ids = |doc: &Doc| doc.notes().into_iter().map(|note| note.id).collect::<Vec<_>>();
    assert_eq!(ids(&doc), [first.clone(), second.clone()]);
    doc.move_blocks(1..2, 0, 0);
    assert_eq!(ids(&doc), [second.clone(), first.clone()]);
    // The caret stands behind the number; what is typed there is ordinary text.
    let end = doc.blocks()[1].text.len();
    at(&mut doc, 1, end);
    doc.insert_text(" more");
    assert_eq!(doc.blocks()[1].text.plain(0..doc.blocks()[1].text.len()), "one more");
    assert_eq!(doc.blocks()[1].text.runs().iter().filter(|(_, s)| note_of(*s).is_some()).count(), 1);
    assert_eq!(doc.plain_text(), "two\none more\n");
    doc.remove_note(&first).unwrap();
    assert_eq!(ids(&doc), [second.clone()]);
    assert_eq!(doc.sel().focus, Pos::new(1, 8), "the caret stays at the end");
    doc.undo();
    assert_eq!(ids(&doc), [second, first]);
}

#[test]
fn a_note_moves_with_split_merge_and_undo() {
    let mut doc = page(&["left right"]);
    at(&mut doc, 0, 4);
    let (id, _) = doc.add_note().unwrap();
    doc.set_note(&id, "n");
    at(&mut doc, 0, 2);
    doc.split();
    assert_eq!(doc.notes()[0].place, Pos::new(1, 2));
    doc.backspace_at_start();
    assert_eq!(doc.notes()[0].place, Pos::new(0, 4));
    assert_eq!(doc.note_at(Pos::new(0, 4)), Some(id.clone()));
    assert_eq!(doc.note_at(Pos::new(0, 2)), None);
    // Deleting the number and taking that back keeps the words.
    doc.delete_in_block(0, 4..4 + "※".len());
    assert!(doc.notes().is_empty());
    doc.undo();
    assert_eq!(doc.notes()[0].text, "n");
}

#[test]
fn unknown_page_fields_stay() {
    let json = r#"{"title":"T","blocks":[],"later":{"a":[1,2]},"tags":["x"]}"#;
    let mut doc = from_json(json).unwrap();
    doc.add_tag("y").unwrap();
    let out: Value = serde_json::from_str(&to_json(&doc)).unwrap();
    assert_eq!(out["later"], json!({ "a": [1, 2] }));
    assert_eq!(out["tags"], json!(["x", "y"]));
}

#[test]
fn properties() {
    let mut doc = page(&["a"]);
    doc.add_prop("Price", PropKind::Number);
    doc.add_prop("Price", PropKind::Date);
    assert_eq!(doc.props()[1].name, "Price 2");
    assert!(doc.set_prop(0, "abc").is_none());
    doc.set_prop(0, "12,5").unwrap();
    doc.set_prop(1, "31.12.2026").unwrap();
    assert!(doc.set_prop(1, "31.02.2026").is_none());
    doc.rename_prop(1, "Due").unwrap();
    let values: Vec<_> = doc.props().into_iter().map(|p| (p.name, p.value)).collect();
    assert_eq!(values, [("Price".into(), "12.5".into()), ("Due".into(), "2026-12-31".into())]);
    doc.remove_prop(0).unwrap();
    assert_eq!(doc.props().len(), 1);
    for _ in 0..6 {
        doc.undo();
    }
    assert!(doc.props().is_empty());
    assert!(doc.undo().is_none());
    assert_eq!(clean_value(PropKind::Number, "1,234.5"), Some("1234.5".into()));
    assert_eq!(clean_value(PropKind::Date, "2024-2-29"), Some("2024-02-29".into()));
}

#[test]
fn page_tags() {
    let mut doc = page(&["a"]);
    doc.add_tag(" #big   idea ").unwrap();
    assert!(doc.add_tag("Big Idea").is_none());
    assert!(doc.add_tag("#").is_none());
    doc.add_tag("work").unwrap();
    doc.change_tag("work", Some("big idea")).unwrap();
    assert_eq!(doc.tags(), ["big idea"]);
    assert!(doc.change_tag("other", None).is_none());
    doc.change_tag("big idea", None).unwrap();
    assert!(doc.tags().is_empty() && doc.meta().get("tags").is_none());
    assert_eq!(tag_color("work"), tag_color("work"));
    assert!((1..=8).contains(&tag_color("work")));
}

#[test]
fn templates() {
    let (mut template, _) = with_comment();
    template.add_tag("weekly");
    template.set_template(true);
    template.set_time("created", 9);
    let mut doc = page(&[""]);
    doc.set_time("created", 20);
    doc.use_template(&template).unwrap();
    assert_eq!(doc.blocks()[0].text.as_str(), "one two three");
    assert_ne!(doc.blocks()[0].uid, template.blocks()[0].uid);
    assert_eq!((doc.tags(), doc.time("created"), doc.is_template()), (vec!["weekly".into()], Some(20), false));
    assert!(doc.threads().is_empty() && !doc.blocks()[0].text.is_annotated());
    assert!(doc.use_template(&template).is_none(), "only into an empty page");
    doc.undo();
    assert!(doc.is_blank() && doc.tags().is_empty());
}

#[test]
fn finding() {
    let how = How::default();
    assert_eq!(matches("Ähm, ähM", "ähm", how), [0..4, 6..10]);
    assert_eq!(matches("aaaa", "aa", how), [0..2, 2..4]);
    assert_eq!(matches("Cat cat", "cat", How { case: true, ..how }), [4..7]);
    let whole = How { whole_words: true, ..how };
    assert_eq!(matches("cat concat cat's", "cat", whole), [0..3, 11..14]);
    assert!(matches("abc", "", how).is_empty());
}

#[test]
fn replacing() {
    let (mut doc, id) = with_comment();
    select(&mut doc, (0, 4), (0, 7));
    doc.toggle_style(BOLD);
    let found = doc.find("O", How::default());
    assert_eq!(found.len(), 3);
    doc.replace_found(&found, "00").unwrap();
    assert_eq!(doc.blocks()[0].text.as_str(), "00ne tw00 three");
    assert_eq!(doc.blocks()[1].text.as_str(), "f00ur");
    assert_eq!(commented(&doc, &id), "tw00");
    assert!(doc.blocks()[0].text.all_have(5..9, BOLD));
    assert_eq!(doc.sel().focus, Pos::new(1, 3));
    doc.undo();
    assert_eq!(doc.blocks()[1].text.as_str(), "four");
    assert_eq!(doc.blocks()[0].text.as_str(), "one two three");
    // Two in one block, and nothing instead of them.
    let found = doc.find("e", How::default());
    doc.replace_found(&found, "").unwrap();
    assert_eq!(doc.blocks()[0].text.as_str(), "on two thr");
    assert_eq!(doc.sel().focus, Pos::new(0, 10));
}

#[test]
fn a_table_is_found_but_not_changed() {
    let data = json!({ "name": "holiday.png", "file": "a" });
    let mut doc = Doc::new("".into(), vec![Block::with_data(Kind::Image, data)]);
    let found = doc.find("holi", How::default());
    assert_eq!(found, [Found { block: 0, range: None }]);
    assert!(doc.replace_found(&found, "x").is_none());
}

#[test]
fn outline_and_counts() {
    let blocks = vec![
        Block::new(Kind::H2, Text::new(" Plan ", 0)),
        Block::new(Kind::P, Text::new("It's 3.5 well-made words, 你好", 0)),
        Block::new(Kind::H1, Text::default()),
        Block::new(Kind::H3, Text::new("Next", 0)),
    ];
    let doc = Doc::new("".into(), blocks);
    let heads: Vec<_> = doc.outline().into_iter().map(|h| (h.block, h.level, h.text)).collect();
    assert_eq!(heads, [(0, 2, "Plan".into()), (3, 3, "Next".into())]);
    assert_eq!(count("It's 3.5 well-made words, 你好").words, 6);
    assert_eq!(doc.counts().words, 8);
}

#[test]
fn what_links_where() {
    let (a, b) = ("a".repeat(32), "b".repeat(32));
    let mut text = Text::new("see ", 0);
    text.push("this", link(&format!("page:{b}")));
    let blocks = vec![
        Block::new(Kind::P, text),
        Block::with_data(Kind::Page, json!({ "page": b })),
        Block::with_data(Kind::Database, json!({ "rows": [{ "cells": [[format!("page:{b}")]] }] })),
    ];
    let mut doc = Doc::new("".into(), blocks);
    doc.add_tag("x");
    doc.set_template(true);
    let mut index = PageIndex::default();
    index.put(&a, Entry::from_json(&to_json(&doc)).unwrap());
    assert_eq!(index.backlinks(&b), [(a.as_str(), vec!["see this", ""])]);
    assert_eq!(index.outgoing(&a), [b.as_str()]);
    assert_eq!(index.tags(|_| true), [("x".to_string(), 1)]);
    assert_eq!(index.with_tag("x"), [a.as_str()]);
    assert_eq!(index.templates(), [a.as_str()]);
    index.remove(&a);
    assert!(index.backlinks(&b).is_empty());
}

#[test]
fn a_new_version_from_elsewhere_brings_its_page_data() {
    let mut doc = page(&["a"]);
    doc.add_tag("old");
    let mut other = from_json(&to_json(&doc)).unwrap();
    other.add_tag("new");
    assert!(doc.replace_with(other));
    assert_eq!(doc.tags(), ["old", "new"]);
    assert!(doc.undo().is_none(), "undo must not take the new tag away");
}

#[test]
fn copied_footnotes_bring_their_text_to_another_page() {
    let mut doc = page(&["some words"]);
    select(&mut doc, (0, 0), (0, 4));
    doc.add_comment("why", 1).unwrap();
    at(&mut doc, 0, 4);
    let (id, _) = doc.add_note().unwrap();
    doc.set_note(&id, "a source");
    let json = blocks_to_json(&doc.copy_blocks(0..1));

    let mut other = page(&[""]);
    other.paste(blocks_from_json(&json)).unwrap();
    assert_eq!(other.notes()[0].text, "a source");
    assert!(other.blocks()[0].data.is_null());
    let styles = other.blocks()[0].text.runs();
    assert!(styles.iter().all(|(_, style)| comments_of(*style).is_empty()));
    other.undo().unwrap();
    assert!(other.notes().is_empty());

    // In its own page a comment is still the same one.
    doc.insert_blocks(1, blocks_from_json(&json)).unwrap();
    assert!(!comments_of(doc.blocks()[1].text.runs()[0].1).is_empty());
    assert_eq!(doc.notes().len(), 1);
}
