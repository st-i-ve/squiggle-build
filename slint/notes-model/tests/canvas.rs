//! The whiteboard: the file, undo, and what the mouse and the keys do.

use notes_model::canvas::edit::{self, Layer, Side};
use notes_model::canvas::*;
use notes_model::{Block, Kind, Text, from_json, to_json};
use serde_json::{Value, json};

fn shape(x: f32, y: f32, w: f32, h: f32) -> Item {
    Item::new(Rect::new(x, y, w, h), Body::Shape(Shape { fill: Color(7), ..Shape::default() }))
}

/// Puts a filled rectangle on the board as a step of its own.
fn put(canvas: &mut Canvas, x: f32, y: f32) -> Id {
    let item = shape(x, y, 100.0, 100.0);
    let id = item.id;
    canvas.put(item);
    id
}

fn board() -> Board {
    let mut board = Board::default();
    board.size = (1000.0, 800.0);
    board
}

const NO: Keys = Keys { shift: false, control: false, alt: false };
/// Without snapping.
const CONTROL: Keys = Keys { shift: false, control: true, alt: false };
const SHIFT: Keys = Keys { shift: true, control: false, alt: false };

fn drag(board: &mut Board, canvas: &mut Canvas, from: (f32, f32), to: (f32, f32), keys: Keys) {
    board.press(canvas, pt(from.0, from.1), NO);
    board.moved(canvas, pt((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0), keys);
    board.moved(canvas, pt(to.0, to.1), keys);
    board.release(canvas);
}

fn rect(canvas: &Canvas, id: Id) -> Rect {
    canvas.get(id).unwrap().rect
}

fn order(canvas: &Canvas) -> Vec<Id> {
    canvas.items().map(|item| item.id).collect()
}

#[test]
fn keys_always_have_room() {
    let mut low = order::between(None, None);
    let mut high = order::between(Some(&low), None);
    for i in 0..200 {
        let key = order::between(Some(&low), Some(&high));
        assert!(low < key && key < high, "{low} {key} {high}");
        if i % 3 == 0 { low = key } else { high = key }
    }
    let mut top = order::between(None, None);
    let mut bottom = top.clone();
    for _ in 0..2000 {
        let up = order::between(Some(&top), None);
        let down = order::between(None, Some(&bottom));
        assert!(up > top && down < bottom);
        assert!(up.len() == 5 && down.len() == 5);
        (top, bottom) = (up, down);
    }
    // Two computers made the same key.
    assert!(order::between(Some("V0000"), Some("V0000")) > "V0000".to_string());
    assert!(order::between(Some("zzzzz"), None) > "zzzzz".to_string());
}

#[test]
fn a_board_survives_the_file() {
    let mut doc = from_json(r#"{"title":"T","blocks":[{"type":"p","text":[{"t":"Hi"}]}]}"#).unwrap();
    assert!(!to_json(&doc).contains("whiteboard"));
    let mut item = shape(1.25, -2.0, 30.0, 40.0);
    item.turn = 45.0;
    item.text_mut().unwrap().push("Hello", notes_model::BOLD);
    doc.board.put(item);
    let dots = vec![Dot { x: 0.0, y: 0.0, force: 0.5 }, Dot { x: 5.5, y: 6.0, force: 0.5 }];
    let pen = Pen { dots, color: Color(2), width: 4.0, marker: true };
    doc.board.put(Item::new(Rect::new(0.0, 0.0, 10.0, 10.0), Body::Pen(pen)));
    let mut code = Block::new(Kind::Code, Text::new("a\nb", 0));
    code.data = json!({ "lang": "rust" }).into();
    let note = Note { blocks: vec![Block::new(Kind::H1, Text::new("Title", 0)), code], fill: Color(4) };
    doc.board.put(Item::new(Rect::new(0.0, 0.0, 200.0, 90.0), Body::Note(note)));

    let json = to_json(&doc);
    let back = from_json(&json).unwrap();
    assert_eq!(back.blocks().len(), 1);
    assert_eq!(back.board.len(), 3);
    assert_eq!(order(&back.board), order(&doc.board));
    assert_eq!(to_json(&back), json);
    let first = back.board.items().next().unwrap();
    assert_eq!((first.rect.x, first.turn), (1.25, 45.0));
    assert_eq!(first.text().unwrap().as_str(), "Hello");
    assert!(back.plain_text().contains("Hello") && back.plain_text().contains("Title"));
}

#[test]
fn what_is_newer_than_us_is_kept() {
    let data = json!({
        "grid": "dots",
        "items": {
            "00000000000000aa": { "type": "hologram", "order": "V0001", "box": [1, 2, 3, 4], "depth": 9 },
            "00000000000000ab": { "type": "shape", "order": "V0000", "box": [0, 0, 10, 10.123],
                "form": "star", "fill": "plaid", "glow": { "size": 3 }, "stroke-width": 2 },
            "odd-id": { "type": "shape" },
            "00000000000000ac": 7
        }
    });
    let file = json!({ "title": "T", "blocks": [{ "type": "whiteboard", "data": data }] }).to_string();
    let mut doc = from_json(&file).unwrap();
    let read = |doc: &notes_model::Doc| -> Value {
        let page: Value = serde_json::from_str(&to_json(doc)).unwrap();
        page["blocks"].as_array().unwrap().last().unwrap()["data"].clone()
    };
    assert_eq!(read(&doc), data);
    // Only what the user changes is changed.
    doc.board.modify(Id(0xab), |item| item.rect.x = 5.0);
    doc.board.modify(Id(0xaa), |item| item.rect.x = 6.0);
    let now = read(&doc);
    assert_eq!(now["items"]["00000000000000ab"]["form"], "star");
    assert_eq!(now["items"]["00000000000000ab"]["glow"]["size"], 3);
    assert_eq!(now["items"]["00000000000000ab"]["box"][0], 5);
    assert_eq!(now["items"]["00000000000000aa"]["depth"], 9);
    assert_eq!(now["items"]["00000000000000aa"]["type"], "hologram");
    assert_eq!(now["items"]["00000000000000aa"]["box"][0], 6);
    assert_eq!(now["grid"], "dots");
}

#[test]
fn the_last_item_can_be_deleted() {
    let mut canvas = Canvas::default();
    let id = put(&mut canvas, 0.0, 0.0);
    edit::delete(&mut canvas, &[id]);
    assert!(canvas.is_empty());
    assert!(canvas.undo().is_some());
    assert_eq!(canvas.len(), 1);
}

#[test]
fn undo_takes_a_drag_back_in_one_step() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let id = put(&mut canvas, 100.0, 100.0);
    drag(&mut board, &mut canvas, (150.0, 150.0), (250.0, 180.0), CONTROL);
    assert_eq!(rect(&canvas, id), Rect::new(200.0, 130.0, 100.0, 100.0));
    board.undo(&mut canvas);
    assert_eq!(rect(&canvas, id).x, 100.0);
    board.redo(&mut canvas);
    assert_eq!(rect(&canvas, id).x, 200.0);
    board.undo(&mut canvas);
    board.undo(&mut canvas);
    assert!(canvas.is_empty() && board.selected.is_empty());
}

#[test]
fn escape_takes_a_drag_back_without_a_step() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let id = put(&mut canvas, 100.0, 100.0);
    board.press(&mut canvas, pt(150.0, 150.0), NO);
    board.moved(&mut canvas, pt(300.0, 300.0), NO);
    assert!(board.moving().is_some());
    assert!(board.key(&mut canvas, "escape", NO));
    board.release(&mut canvas);
    assert_eq!(rect(&canvas, id).x, 100.0);
    canvas.undo();
    assert!(canvas.is_empty());
}

#[test]
fn things_snap_to_each_other() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    put(&mut canvas, 100.0, 100.0);
    let id = put(&mut canvas, 400.0, 400.0);
    board.press(&mut canvas, pt(450.0, 450.0), NO);
    board.moved(&mut canvas, pt(154.0, 450.0), NO);
    assert_eq!(rect(&canvas, id).x, 100.0);
    assert!(!board.overlay(&canvas).is_empty());
    board.release(&mut canvas);
    assert!(board.overlay(&canvas).is_empty());
}

#[test]
fn a_click_makes_a_shape_and_a_drag_makes_one_of_that_size() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    board.key(&mut canvas, "s", NO);
    assert_eq!(board.tool, Tool::Shape(Form::Rect));
    drag(&mut board, &mut canvas, (10.0, 10.0), (60.0, 40.0), NO);
    assert_eq!(rect(&canvas, board.selected[0]), Rect::new(10.0, 10.0, 50.0, 30.0));
    assert_eq!(board.tool, Tool::Select);
    board.set_tool(&mut canvas, Tool::Shape(Form::Ellipse));
    board.press(&mut canvas, pt(300.0, 300.0), NO);
    board.release(&mut canvas);
    assert_eq!(rect(&canvas, board.selected[0]), Rect::new(300.0, 300.0, 100.0, 100.0));
}

#[test]
fn corners_and_sides_resize() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let id = put(&mut canvas, 100.0, 100.0);
    board.select(vec![id]);
    drag(&mut board, &mut canvas, (200.0, 200.0), (260.0, 230.0), NO);
    assert_eq!(rect(&canvas, id), Rect::new(100.0, 100.0, 160.0, 130.0));
    drag(&mut board, &mut canvas, (100.0, 130.0), (80.0, 150.0), NO);
    assert_eq!(rect(&canvas, id), Rect::new(80.0, 100.0, 180.0, 130.0));
    // Over to the other side.
    drag(&mut board, &mut canvas, (80.0, 130.0), (300.0, 130.0), NO);
    assert_eq!(rect(&canvas, id), Rect::new(260.0, 100.0, 40.0, 130.0));
    drag(&mut board, &mut canvas, (300.0, 230.0), (320.0, 230.0), SHIFT);
    let now = rect(&canvas, id);
    assert!((now.w / now.h - 40.0 / 130.0).abs() < 0.001);
}

#[test]
fn a_turned_shape_keeps_its_far_corner() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let id = put(&mut canvas, 100.0, 100.0);
    canvas.modify(id, |item| item.turn = 30.0);
    board.select(vec![id]);
    let far = |canvas: &Canvas| {
        let item = canvas.get(id).unwrap();
        pt(item.rect.x, item.rect.y).turned(item.rect.center(), item.turn)
    };
    let before = far(&canvas);
    let corner = pt(200.0, 200.0).turned(pt(150.0, 150.0), 30.0);
    drag(&mut board, &mut canvas, (corner.x, corner.y), (corner.x + 50.0, corner.y + 90.0), NO);
    assert!((far(&canvas) - before).len() < 0.01);
    assert!(rect(&canvas, id).w > 120.0);
}

#[test]
fn turning_stops_at_right_angles() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let id = put(&mut canvas, 100.0, 100.0);
    board.select(vec![id]);
    drag(&mut board, &mut canvas, (150.0, 100.0 - TURN_KNOB), (230.0, 151.0), NO);
    assert_eq!(canvas.get(id).unwrap().turn, 90.0);
}

#[test]
fn groups_move_and_go_together() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let a = put(&mut canvas, 0.0, 0.0);
    let other = put(&mut canvas, 0.0, 300.0);
    let b = put(&mut canvas, 200.0, 0.0);
    board.select(vec![a, b]);
    assert!(board.key(&mut canvas, "g", CONTROL));
    let group = board.selected[0];
    assert_eq!(rect(&canvas, group), canvas.get(a).unwrap().bounds().union(canvas.get(b).unwrap().bounds()));
    assert_eq!(order(&canvas)[0], other);

    drag(&mut board, &mut canvas, (50.0, 50.0), (60.0, 90.0), CONTROL);
    assert_eq!((rect(&canvas, a).x, rect(&canvas, b).x), (10.0, 210.0));
    assert_eq!(rect(&canvas, group).y, canvas.get(a).unwrap().bounds().y);

    // A double click goes into the group.
    board.double_press(&mut canvas, pt(50.0, 90.0));
    assert_eq!(board.selected, vec![a]);
    board.key(&mut canvas, "escape", NO);
    assert_eq!(board.selected, vec![group]);

    let copy = board.copy(&canvas).unwrap();
    board.paste(&mut canvas, &copy);
    assert_eq!(canvas.len(), 7);
    let pasted = board.selected[0];
    assert_ne!(pasted, group);
    assert_eq!(canvas.children(pasted).count(), 2);

    board.select(vec![group]);
    board.delete(&mut canvas);
    assert_eq!(canvas.len(), 4);
    board.undo(&mut canvas);
    assert_eq!(canvas.len(), 7);
    board.select(vec![group]);
    board.command(&mut canvas, "ungroup");
    assert!(canvas.get(group).is_none() && canvas.get(a).unwrap().parent.is_none());
}

#[test]
fn an_emptied_group_goes_away() {
    let mut canvas = Canvas::default();
    let (a, b) = (put(&mut canvas, 0.0, 0.0), put(&mut canvas, 200.0, 0.0));
    let group = edit::group(&mut canvas, &[a, b]).unwrap();
    edit::delete(&mut canvas, &[a, b]);
    assert!(canvas.get(group).is_none());
    canvas.undo();
    assert_eq!(canvas.len(), 3);
}

#[test]
fn layers() {
    let mut canvas = Canvas::default();
    let ids: Vec<Id> = (0..4).map(|i| put(&mut canvas, i as f32, 0.0)).collect();
    let [a, b, c, d] = ids[..] else { unreachable!() };
    edit::layer(&mut canvas, &[a], Layer::Forward);
    assert_eq!(order(&canvas), [b, a, c, d]);
    edit::layer(&mut canvas, &[a, b], Layer::Front);
    assert_eq!(order(&canvas), [c, d, b, a]);
    edit::layer(&mut canvas, &[a], Layer::Backward);
    assert_eq!(order(&canvas), [c, d, a, b]);
    edit::layer(&mut canvas, &[b, d], Layer::Back);
    assert_eq!(order(&canvas), [d, b, c, a]);
}

#[test]
fn align_and_distribute() {
    let mut canvas = Canvas::default();
    let a = put(&mut canvas, 0.0, 0.0);
    let b = put(&mut canvas, 130.0, 50.0);
    let c = put(&mut canvas, 400.0, 90.0);
    edit::distribute(&mut canvas, &[a, b, c], false);
    assert_eq!(rect(&canvas, b).x, 200.0);
    edit::align(&mut canvas, &[a, b, c], Side::Top);
    assert_eq!((rect(&canvas, b).y, rect(&canvas, c).y), (0.0, 0.0));
    canvas.undo();
    assert_eq!((rect(&canvas, b).y, rect(&canvas, c).y), (50.0, 90.0));
}

#[test]
fn locked_things_stay() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let id = put(&mut canvas, 100.0, 100.0);
    edit::lock(&mut canvas, &[id], true);
    drag(&mut board, &mut canvas, (150.0, 150.0), (300.0, 300.0), NO);
    assert_eq!(rect(&canvas, id).x, 100.0);
    board.delete(&mut canvas);
    assert_eq!(canvas.len(), 1);
}

#[test]
fn the_box_selects_and_empty_shapes_let_clicks_through() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    let a = put(&mut canvas, 100.0, 100.0);
    let b = put(&mut canvas, 300.0, 100.0);
    drag(&mut board, &mut canvas, (50.0, 50.0), (350.0, 150.0), NO);
    assert_eq!(board.selected, vec![a, b]);
    let hollow = Item::new(Rect::new(0.0, 0.0, 600.0, 600.0), Body::Shape(Shape::default()));
    let c = hollow.id;
    canvas.put(hollow);
    assert_eq!(board.item_at(&canvas, pt(150.0, 150.0)), Some(a));
    assert_eq!(board.item_at(&canvas, pt(500.0, 500.0)), Some(c));
}

#[test]
fn pen_and_eraser() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    board.set_tool(&mut canvas, Tool::Pen);
    drag(&mut board, &mut canvas, (10.0, 10.0), (110.0, 10.0), NO);
    assert_eq!(board.tool, Tool::Pen);
    let id = order(&canvas)[0];
    let Body::Pen(pen) = &canvas.get(id).unwrap().body else { panic!() };
    assert_eq!(pen.dots.len(), 2); // The dot in the middle says nothing.
    board.set_tool(&mut canvas, Tool::Eraser);
    drag(&mut board, &mut canvas, (60.0, 100.0), (60.0, 10.0), NO);
    assert!(canvas.is_empty());
    board.undo(&mut canvas);
    assert_eq!(canvas.len(), 1);
}

#[test]
fn writing_is_one_step() {
    let (mut canvas, mut board) = (Canvas::default(), board());
    board.double_press(&mut canvas, pt(100.0, 100.0));
    assert!(board.editing.is_some());
    board.typed(&mut canvas, "H");
    board.typed(&mut canvas, "Hello");
    assert_eq!(board.edited_text(&canvas).unwrap(), "Hello");
    board.press(&mut canvas, pt(900.0, 700.0), NO);
    board.release(&mut canvas);
    assert!(board.editing.is_none());
    assert_eq!(canvas.len(), 1);
    board.undo(&mut canvas);
    assert!(canvas.is_empty());
    // An empty text leaves nothing behind.
    board.double_press(&mut canvas, pt(100.0, 100.0));
    board.finish_text(&mut canvas);
    assert!(canvas.is_empty() && canvas.undo().is_none());
}

#[test]
fn typing_keeps_formatting() {
    let mut text = Text::new("one ", 0);
    text.push("two", notes_model::BOLD);
    edit::retype(&mut text, "one more two");
    assert_eq!(text.as_str(), "one more two");
    assert!(text.all_have(9..12, notes_model::BOLD));
}

#[test]
fn a_note_keeps_the_blocks_around_a_change() {
    let mut blocks = vec![
        Block::new(Kind::H1, Text::new("Title", notes_model::BOLD)),
        Block::with_data(Kind::Image, json!({ "file": "a.png" })),
        Block::new(Kind::Todo, Text::new("milk", 0)),
        Block::new(Kind::Code, Text::new("a\nb", 0)),
    ];
    blocks[2].done = true;
    assert_eq!(edit::note_text(&blocks), "Title\nmilk\na\nb");
    edit::retype_note(&mut blocks, "Title\nmilk\neggs\na\nb");
    let kinds: Vec<Kind> = blocks.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [Kind::H1, Kind::Image, Kind::Todo, Kind::Todo, Kind::Code]);
    assert!(blocks[2].done);
    assert_eq!(edit::note_text(&blocks), "Title\nmilk\neggs\na\nb");
    assert!(blocks[0].text.all_have(0..5, notes_model::BOLD));
    edit::retype_note(&mut blocks, "");
    assert_eq!(edit::note_text(&blocks), "");
    assert!(blocks.iter().any(|b| b.kind == Kind::Image));
    edit::retype_note(&mut blocks, "# Hi\n- one");
    edit::note_marks(&mut blocks);
    assert_eq!(edit::note_text(&blocks), "Hi\none");
}

#[test]
fn zooming_keeps_the_point_under_the_mouse() {
    let mut board = board();
    let before = board.view.to_board(pt(300.0, 200.0));
    board.zoom_at(2.5, pt(300.0, 200.0));
    assert!((board.view.to_board(pt(300.0, 200.0)) - before).len() < 0.001);
    board.zoom_at(100.0, pt(0.0, 0.0));
    assert_eq!(board.view.zoom, MAX_ZOOM);
}
