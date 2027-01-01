//! Copying and pasting with formatting.

use notes_model::clip::{blocks_from_json, blocks_to_json};
use notes_model::{BOLD, Block, Doc, Kind, Pos, Sel, Text};
use serde_json::json;

fn doc(blocks: &[(Kind, &str)]) -> Doc {
    let blocks = blocks.iter().map(|(kind, text)| Block::new(*kind, Text::new(text, 0))).collect();
    Doc::new(String::new(), blocks)
}

fn show(doc: &Doc) -> Vec<(Kind, String)> {
    doc.blocks().iter().map(|b| (b.kind, b.text.as_str().to_string())).collect()
}

fn select(doc: &mut Doc, from: (usize, usize), to: (usize, usize)) {
    doc.set_sel(Sel { anchor: Pos::new(from.0, from.1), focus: Pos::new(to.0, to.1) });
}

fn row(kind: Kind, text: &str) -> (Kind, String) {
    (kind, text.to_string())
}

/// As it goes through the clipboard.
fn travel(blocks: Vec<Block>) -> Vec<Block> {
    blocks_from_json(&blocks_to_json(&blocks))
}

#[test]
fn a_piece_of_text_goes_into_the_line() {
    let mut d = doc(&[(Kind::H1, "one two"), (Kind::P, "ab")]);
    select(&mut d, (0, 4), (0, 7));
    d.toggle_style(BOLD);
    let copied = travel(d.copy_selection());
    select(&mut d, (1, 1), (1, 1));
    d.paste(copied);
    assert_eq!(show(&d), [row(Kind::H1, "one two"), row(Kind::P, "atwob")]);
    assert!(d.blocks()[1].text.all_have(1..4, BOLD));
    assert!(!d.blocks()[1].text.all_have(0..1, BOLD));
    assert_eq!(d.sel().focus, Pos::new(1, 4));
}

#[test]
fn blocks_keep_their_kind_and_the_rest_stays_behind_them() {
    let mut d = doc(&[(Kind::P, "start"), (Kind::H2, "head"), (Kind::Bullet, "item"), (Kind::P, "xy")]);
    let uid = d.blocks()[1].uid.clone();
    let copied = travel(d.copy_blocks(1..3));
    select(&mut d, (3, 1), (3, 1));
    d.paste(copied.clone());
    // The first piece joins the line that is there.
    assert_eq!(show(&d)[3..], [row(Kind::P, "xhead"), row(Kind::Bullet, "itemy")]);
    d.undo();
    select(&mut d, (3, 0), (3, 2));
    d.delete_selection();
    d.paste(copied);
    assert_eq!(show(&d)[3..], [row(Kind::H2, "head"), row(Kind::Bullet, "item")]);
    assert_ne!(d.blocks()[3].uid, uid);
}

#[test]
fn blocks_without_text_get_a_line_behind_them() {
    let picture = Block::with_data(Kind::Image, json!({ "file": "a.png" }));
    let mut d = doc(&[(Kind::P, "abcd")]);
    select(&mut d, (0, 2), (0, 2));
    d.paste(travel(vec![picture.clone()]));
    let rows = [row(Kind::P, "ab"), row(Kind::Image, ""), row(Kind::P, "cd")];
    assert_eq!(show(&d), rows);
    assert_eq!(d.sel().focus, Pos::new(2, 0));
    assert!(d.paste(Vec::new()).is_none());
    d.insert_blocks(1, vec![picture]);
    assert_eq!(d.sel().focus, Pos::new(3, 0));
    d.undo();
    assert_eq!(show(&d), rows);
}

#[test]
fn code_takes_plain_text() {
    let mut d = doc(&[(Kind::P, "one"), (Kind::P, "two"), (Kind::Code, "x")]);
    let copied = d.copy_blocks(0..2);
    select(&mut d, (2, 1), (2, 1));
    d.paste(copied);
    assert_eq!(show(&d)[2], row(Kind::Code, "xone\ntwo"));
}

#[test]
fn a_link_takes_the_place_of_what_was_typed() {
    let mut d = doc(&[(Kind::P, "see @fo now")]);
    select(&mut d, (0, 7), (0, 7));
    d.replace_text(4..7, "Foo", notes_model::link("page:0123456789abcdef0123456789abcdef"));
    assert_eq!(show(&d), [row(Kind::P, "see Foo now")]);
    assert_eq!(d.sel().focus, Pos::new(0, 7));
    d.insert_text("!");
    assert_eq!(d.blocks()[0].text.runs().len(), 3);
}
