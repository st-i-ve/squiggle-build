//! Plain tests of the block rules. Run with `cargo test -p notes-model`.

use notes_model::{BOLD, Block, CODE, Doc, ITALIC, Kind, Pos, Sel, Text, from_json, to_json};

fn doc(blocks: &[(Kind, &str)]) -> Doc {
    let blocks = blocks.iter().map(|(kind, s)| Block::new(*kind, Text::new(s, 0))).collect();
    Doc::new("Test".into(), blocks)
}

fn caret(doc: &mut Doc, block: usize, off: usize) {
    doc.set_sel(Sel::caret(Pos::new(block, off)));
}

fn select(doc: &mut Doc, from: (usize, usize), to: (usize, usize)) {
    doc.set_sel(Sel { anchor: Pos::new(from.0, from.1), focus: Pos::new(to.0, to.1) });
}

fn show(doc: &Doc) -> Vec<(Kind, &str)> {
    doc.blocks().iter().map(|b| (b.kind, b.text.as_str())).collect()
}

fn at(doc: &Doc) -> (usize, usize) {
    assert!(doc.sel().is_caret());
    (doc.sel().focus.block, doc.sel().focus.off)
}

use Kind::*;

// ---- text runs ----

#[test]
fn runs_merge_and_cover_the_text() {
    let mut text = Text::new("one two three", 0);
    text.set_style(4..7, BOLD, true);
    assert_eq!(text.runs(), vec![(0..4, 0), (4..7, BOLD), (7..13, 0)]);
    text.set_style(0..13, BOLD, true);
    assert_eq!(text.runs(), vec![(0..13, BOLD)]);
    text.set_style(0..13, BOLD, false);
    assert_eq!(text.runs(), vec![(0..13, 0)]);
}

#[test]
fn styles_combine() {
    let mut text = Text::new("abcdef", 0);
    text.set_style(0..4, BOLD, true);
    text.set_style(2..6, ITALIC, true);
    assert_eq!(text.runs(), vec![(0..2, BOLD), (2..4, BOLD | ITALIC), (4..6, ITALIC)]);
    assert!(text.all_have(0..4, BOLD));
    assert!(!text.all_have(0..5, BOLD));
}

#[test]
fn typed_text_takes_the_style_before_it() {
    let mut text = Text::new("bold", BOLD);
    text.push(" plain", 0);
    assert_eq!(text.style_at(0), BOLD);
    assert_eq!(text.style_at(4), BOLD);
    assert_eq!(text.style_at(5), 0);
    assert_eq!(Text::default().style_at(0), 0);
}

#[test]
fn insert_and_remove_keep_styles() {
    let mut text = Text::new("ab", BOLD);
    text.insert(1, "X", 0);
    assert_eq!(text.as_str(), "aXb");
    assert_eq!(text.runs(), vec![(0..1, BOLD), (1..2, 0), (2..3, BOLD)]);
    text.remove(1..2);
    assert_eq!(text.runs(), vec![(0..2, BOLD)]);
}

// ---- typing ----

#[test]
fn typing_moves_the_caret_by_bytes() {
    let mut d = doc(&[(P, "ab")]);
    caret(&mut d, 0, 1);
    d.insert_text("é");
    assert_eq!(show(&d), vec![(P, "aéb")]);
    assert_eq!(at(&d), (0, 3));
}

#[test]
fn typing_replaces_a_selection_across_blocks() {
    let mut d = doc(&[(H1, "Hello"), (P, "gone"), (P, "world")]);
    select(&mut d, (2, 2), (0, 2));
    d.insert_text("X");
    assert_eq!(show(&d), vec![(H1, "HeXrld")]);
    assert_eq!(at(&d), (0, 3));
    d.undo();
    assert_eq!(show(&d), vec![(H1, "Hello"), (P, "gone"), (P, "world")]);
    assert_eq!(d.sel().start(), Pos::new(0, 2));
}

#[test]
fn pasted_lines_become_blocks() {
    let mut d = doc(&[(P, "ab")]);
    caret(&mut d, 0, 1);
    d.insert_text("1\r\n2\n3");
    assert_eq!(show(&d), vec![(P, "a1"), (P, "2"), (P, "3b")]);
    assert_eq!(at(&d), (2, 1));
}

#[test]
fn pasted_lines_stay_inside_code() {
    let mut d = doc(&[(Code, "ab")]);
    caret(&mut d, 0, 1);
    d.insert_text("1\n2");
    assert_eq!(show(&d), vec![(Code, "a1\n2b")]);
}

// ---- Enter ----

#[test]
fn enter_splits_and_keeps_styles() {
    let mut text = Text::new("one ", 0);
    text.push("two", BOLD);
    let mut d = Doc::new("t".into(), vec![Block::new(P, text)]);
    let id = d.blocks()[0].id;
    caret(&mut d, 0, 5);
    d.split();
    assert_eq!(show(&d), vec![(P, "one t"), (P, "wo")]);
    assert_eq!(d.blocks()[1].text.runs(), vec![(0..2, BOLD)]);
    assert_eq!(at(&d), (1, 0));
    assert_eq!(d.blocks()[0].id, id);
    assert_ne!(d.blocks()[1].id, id);
}

#[test]
fn enter_after_a_heading_gives_a_paragraph() {
    let mut d = doc(&[(H2, "Title")]);
    caret(&mut d, 0, 5);
    d.split();
    assert_eq!(show(&d), vec![(H2, "Title"), (P, "")]);
}

#[test]
fn enter_inside_a_heading_gives_two_headings() {
    let mut d = doc(&[(H2, "Title")]);
    caret(&mut d, 0, 2);
    d.split();
    assert_eq!(show(&d), vec![(H2, "Ti"), (H2, "tle")]);
}

#[test]
fn enter_continues_a_todo_list_unticked() {
    let mut d = doc(&[(Todo, "milk")]);
    d.toggle_done(0);
    caret(&mut d, 0, 4);
    d.split();
    assert_eq!(show(&d), vec![(Todo, "milk"), (Todo, "")]);
    assert!(d.blocks()[0].done);
    assert!(!d.blocks()[1].done);
}

#[test]
fn enter_on_an_empty_list_item_leaves_the_list() {
    let mut d = doc(&[(Bullet, "a"), (Bullet, "")]);
    caret(&mut d, 1, 0);
    d.split();
    assert_eq!(show(&d), vec![(Bullet, "a"), (P, "")]);
}

#[test]
fn enter_in_code_adds_a_line() {
    let mut d = doc(&[(Code, "ab")]);
    caret(&mut d, 0, 1);
    d.split();
    assert_eq!(show(&d), vec![(Code, "a\nb")]);
    assert_eq!(at(&d), (0, 2));
    d.new_paragraph_below();
    assert_eq!(show(&d), vec![(Code, "a\nb"), (P, "")]);
    assert_eq!(at(&d), (1, 0));
}

#[test]
fn enter_twice_leaves_a_quote() {
    let mut d = doc(&[(Quote, "said")]);
    caret(&mut d, 0, 4);
    d.split();
    assert_eq!(show(&d), vec![(Quote, "said\n")]);
    d.split();
    assert_eq!(show(&d), vec![(Quote, "said"), (P, "")]);
    assert_eq!(at(&d), (1, 0));
}

#[test]
fn enter_replaces_a_selection() {
    let mut d = doc(&[(P, "abcd"), (P, "efgh")]);
    select(&mut d, (0, 2), (1, 2));
    d.split();
    assert_eq!(show(&d), vec![(P, "ab"), (P, "gh")]);
    d.undo();
    assert_eq!(show(&d), vec![(P, "abcd"), (P, "efgh")]);
}

// ---- Backspace and Delete ----

#[test]
fn backspace_first_removes_the_kind_then_merges() {
    let mut d = doc(&[(P, "one"), (H1, "two")]);
    caret(&mut d, 1, 0);
    d.backspace_at_start();
    assert_eq!(show(&d), vec![(P, "one"), (P, "two")]);
    d.backspace_at_start();
    assert_eq!(show(&d), vec![(P, "onetwo")]);
    assert_eq!(at(&d), (0, 3));
}

#[test]
fn backspace_undoes_a_split() {
    let mut d = doc(&[(P, "hello world")]);
    caret(&mut d, 0, 5);
    d.split();
    d.backspace_at_start();
    assert_eq!(show(&d), vec![(P, "hello world")]);
    assert_eq!(at(&d), (0, 5));
}

#[test]
fn backspace_merges_into_a_list_item() {
    let mut d = doc(&[(Bullet, "one"), (P, "two")]);
    caret(&mut d, 1, 0);
    d.backspace_at_start();
    assert_eq!(show(&d), vec![(Bullet, "onetwo")]);
}

#[test]
fn backspace_removes_a_divider_above() {
    let mut d = doc(&[(P, "a"), (Divider, ""), (P, "b")]);
    caret(&mut d, 2, 0);
    d.backspace_at_start();
    assert_eq!(show(&d), vec![(P, "a"), (P, "b")]);
    assert_eq!(at(&d), (1, 0));
}

#[test]
fn backspace_never_merges_into_code() {
    let mut d = doc(&[(Code, "x"), (P, "b")]);
    caret(&mut d, 1, 0);
    assert!(d.backspace_at_start().is_none());
    assert_eq!(show(&d), vec![(Code, "x"), (P, "b")]);
    assert_eq!(at(&d), (0, 1));

    let mut d = doc(&[(Code, "x"), (P, "")]);
    caret(&mut d, 1, 0);
    d.backspace_at_start();
    assert_eq!(show(&d), vec![(Code, "x")]);
}

#[test]
fn backspace_at_the_top_does_nothing() {
    let mut d = doc(&[(P, "a")]);
    assert!(d.backspace_at_start().is_none());
}

#[test]
fn delete_at_the_end_pulls_the_next_block_up() {
    let mut d = doc(&[(P, "a"), (Divider, ""), (Bullet, "b")]);
    caret(&mut d, 0, 1);
    d.delete_at_end();
    assert_eq!(show(&d), vec![(P, "a"), (Bullet, "b")]);
    d.delete_at_end();
    assert_eq!(show(&d), vec![(P, "ab")]);
    assert!(d.delete_at_end().is_none());
}

#[test]
fn deleting_everything_leaves_one_block() {
    let mut d = doc(&[(Divider, ""), (P, "a"), (Divider, "")]);
    d.select_all();
    d.delete_selection();
    assert_eq!(show(&d), vec![(P, "")]);
    assert_eq!(at(&d), (0, 0));
}

// ---- converting ----

#[test]
fn slash_menu_is_one_undo_step() {
    let mut d = doc(&[(P, "")]);
    for c in ["/", "h", "1"] {
        d.insert_text(c);
    }
    d.apply_slash(0..3, H1);
    assert_eq!(show(&d), vec![(H1, "")]);
    d.undo();
    assert_eq!(show(&d), vec![(P, "/h1")]);
    assert_eq!(at(&d), (0, 3));
}

#[test]
fn slash_divider_replaces_an_empty_block_only() {
    let mut d = doc(&[(P, "/")]);
    caret(&mut d, 0, 1);
    d.apply_slash(0..1, Divider);
    assert_eq!(show(&d), vec![(Divider, ""), (P, "")]);
    assert_eq!(at(&d), (1, 0));

    let mut d = doc(&[(P, "text /")]);
    caret(&mut d, 0, 6);
    d.apply_slash(5..6, Divider);
    assert_eq!(show(&d), vec![(P, "text "), (Divider, ""), (P, "")]);
}

#[test]
fn code_blocks_hold_plain_text() {
    let mut d = Doc::new("t".into(), vec![Block::new(P, Text::new("x", BOLD))]);
    d.set_kind(Code);
    assert_eq!(d.blocks()[0].text.runs(), vec![(0..1, 0)]);
    d.select_all();
    d.toggle_style(BOLD);
    assert_eq!(d.blocks()[0].text.runs(), vec![(0..1, 0)]);
}

#[test]
fn converting_a_selection_skips_dividers() {
    let mut d = doc(&[(P, "a"), (Divider, ""), (H1, "b")]);
    d.select_all();
    d.set_kind(Bullet);
    assert_eq!(show(&d), vec![(Bullet, "a"), (Divider, ""), (Bullet, "b")]);
}

// ---- styles ----

#[test]
fn style_toggles_across_blocks() {
    let mut d = doc(&[(P, "abcd"), (P, "efgh")]);
    select(&mut d, (0, 2), (1, 2));
    d.toggle_style(BOLD);
    assert_eq!(d.blocks()[0].text.runs(), vec![(0..2, 0), (2..4, BOLD)]);
    assert_eq!(d.blocks()[1].text.runs(), vec![(0..2, BOLD), (2..4, 0)]);
    d.toggle_style(BOLD);
    assert_eq!(d.blocks()[0].text.runs(), vec![(0..4, 0)]);
}

#[test]
fn style_without_selection_waits_for_typing() {
    let mut d = doc(&[(P, "ab")]);
    caret(&mut d, 0, 2);
    assert!(d.toggle_style(CODE).is_none());
    d.insert_text("x");
    d.insert_text("y");
    d.toggle_style(CODE);
    d.insert_text("z");
    assert_eq!(d.blocks()[0].text.runs(), vec![(0..2, 0), (2..4, CODE), (4..5, 0)]);
}

// ---- undo ----

#[test]
fn undo_takes_back_one_word_at_a_time() {
    let mut d = doc(&[(P, "")]);
    for c in "two words".chars() {
        d.insert_text(&c.to_string());
    }
    d.undo();
    assert_eq!(show(&d), vec![(P, "two ")]);
    d.undo();
    assert_eq!(show(&d), vec![(P, "")]);
    assert!(d.undo().is_none());
    d.redo();
    d.redo();
    assert_eq!(show(&d), vec![(P, "two words")]);
    assert_eq!(at(&d), (0, 9));
}

#[test]
fn moving_the_caret_starts_a_new_undo_step() {
    let mut d = doc(&[(P, "")]);
    d.insert_text("a");
    caret(&mut d, 0, 0);
    caret(&mut d, 0, 1);
    d.insert_text("b");
    d.undo();
    assert_eq!(show(&d), vec![(P, "a")]);
}

#[test]
fn typing_clears_redo() {
    let mut d = doc(&[(P, "")]);
    d.insert_text("a");
    d.undo();
    d.insert_text("b");
    assert!(d.redo().is_none());
    assert_eq!(show(&d), vec![(P, "b")]);
}

/// A long run of mixed edits must undo to exactly the start and redo to exactly the end.
#[test]
fn undo_and_redo_are_exact() {
    let start = [(H1, "Head"), (P, "first line"), (Bullet, "item"), (Divider, ""), (Quote, "q")];
    let mut d = doc(&start);
    let mut seed: usize = 7;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % 2_147_483_648;
        (seed >> 8) % n
    };
    for _ in 0..400 {
        let block = next(d.blocks().len());
        let block = if d.blocks()[block].kind == Divider { 0 } else { block };
        let block = if d.blocks()[block].kind == Divider {
            d.next_text_block(block).unwrap()
        } else {
            block
        };
        let off = next(d.blocks()[block].text.len() + 1);
        caret(&mut d, block, off);
        match next(8) {
            0 | 1 => { d.insert_text("ab"); },
            2 => { d.split(); },
            3 => {
                caret(&mut d, block, 0);
                d.backspace_at_start();
            }
            4 => {
                let end = d.blocks()[block].text.len();
                caret(&mut d, block, end);
                d.delete_at_end();
            }
            5 => { d.set_kind([P, H2, Todo, Code, Divider][next(5)]); },
            6 => {
                select(&mut d, (0, 0), (block, off));
                d.toggle_style(BOLD);
            }
            _ => { d.insert_text("x\ny"); },
        }
        assert!(d.blocks().iter().any(|b| b.kind.has_text()));
        let focus = d.sel().focus;
        assert!(focus.off <= d.blocks()[focus.block].text.len());
    }
    let end: Vec<(Kind, String)> =
        d.blocks().iter().map(|b| (b.kind, b.text.as_str().to_string())).collect();
    while d.undo().is_some() {}
    assert_eq!(show(&d), start.to_vec());
    while d.redo().is_some() {}
    let again: Vec<(Kind, String)> =
        d.blocks().iter().map(|b| (b.kind, b.text.as_str().to_string())).collect();
    assert_eq!(again, end);
}

// ---- files ----

#[test]
fn the_shared_page_loads_and_saves_unchanged() {
    let json = include_str!("../../../shared/doc.json");
    let d = from_json(json).unwrap();
    assert_eq!(d.blocks().len(), 2000);
    let again = from_json(&to_json(&d)).unwrap();
    assert_eq!(again.title, d.title);
    for (a, b) in d.blocks().iter().zip(again.blocks()) {
        assert_eq!((a.kind, a.done, &a.text), (b.kind, b.done, &b.text));
    }
    assert_eq!(again.blocks().len(), 2000);
}

#[test]
fn an_empty_or_broken_page_is_handled() {
    assert_eq!(show(&from_json(r#"{"title":"t","blocks":[]}"#).unwrap()), vec![(P, "")]);
    assert!(from_json("{").is_err());
}
