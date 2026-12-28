//! Tests of nesting, moving, toggles, markdown, colours, links and the page file.

use notes_model::highlight::{Language, Token, highlight};
use notes_model::library::{is_uid, new_uid};
use notes_model::{
    BOLD, Block, CODE, Doc, INK, ITALIC, Kind, LINK, Pos, STRIKE, Sel, Text, address, from_json,
    ink, link, link_of, to_json,
};
use serde_json::json;

use Kind::*;

fn doc(blocks: &[(Kind, u8, &str)]) -> Doc {
    let blocks = blocks.iter().map(|(kind, depth, s)| {
        let mut block = Block::new(*kind, Text::new(s, 0));
        block.depth = *depth;
        block
    });
    Doc::new("Test".into(), blocks.collect())
}

fn caret(doc: &mut Doc, block: usize, off: usize) {
    doc.set_sel(Sel::caret(Pos::new(block, off)));
}

fn show(doc: &Doc) -> Vec<(Kind, u8, &str)> {
    doc.blocks().iter().map(|b| (b.kind, b.depth, b.text.as_str())).collect()
}

/// Types one character after the other, the way the interface does.
fn type_in(doc: &mut Doc, s: &str) {
    for c in s.chars() {
        doc.insert_text(&c.to_string());
        doc.markdown();
    }
}

fn typed(s: &str) -> Doc {
    let mut d = doc(&[(P, 0, "")]);
    type_in(&mut d, s);
    d
}

// ---- nesting ----

#[test]
fn tab_nests_at_most_one_deeper_than_the_block_above() {
    let mut d = doc(&[(Bullet, 0, "a"), (Bullet, 0, "b"), (Bullet, 1, "c")]);
    caret(&mut d, 0, 0);
    assert!(d.indent().is_none());
    caret(&mut d, 1, 0);
    assert!(d.indent().is_some());
    assert_eq!(show(&d), vec![(Bullet, 0, "a"), (Bullet, 1, "b"), (Bullet, 2, "c")]);
    assert!(d.indent().is_none());
    assert!(d.outdent().is_some());
    assert_eq!(show(&d)[2], (Bullet, 1, "c"));
    assert!(d.outdent().is_none());
}

#[test]
fn enter_on_an_empty_nested_item_moves_it_out_first() {
    let mut d = doc(&[(Bullet, 0, "a"), (Bullet, 1, "")]);
    caret(&mut d, 1, 0);
    d.split();
    assert_eq!(show(&d)[1], (Bullet, 0, ""));
    d.split();
    assert_eq!(show(&d)[1], (P, 0, ""));
}

#[test]
fn numbers_restart_after_other_blocks_and_skip_nested_ones() {
    let d = doc(&[
        (Numbered, 0, "one"),
        (Numbered, 1, "one"),
        (Bullet, 1, "x"),
        (Numbered, 0, "two"),
        (P, 0, "text"),
        (Numbered, 0, "one"),
    ]);
    let numbers: Vec<usize> = [0, 1, 3, 5].iter().map(|i| d.number(*i)).collect();
    assert_eq!(numbers, vec![1, 1, 2, 1]);
}

// ---- toggles ----

#[test]
fn a_closed_toggle_hides_what_is_nested_in_it() {
    let mut d = doc(&[(Toggle, 0, "t"), (P, 1, "in"), (P, 2, "deep"), (P, 0, "out")]);
    caret(&mut d, 2, 1);
    d.set_closed(0, true);
    assert_eq!(d.hidden(), vec![false, true, true, false]);
    assert_eq!(d.sel().focus, Pos::new(0, 1)); // The caret came out.
    assert_eq!(d.next_text_block(0), Some(3));
    assert_eq!(d.prev_text_block(3), Some(0));
    assert_eq!(d.hider(2), Some(0));
    d.undo();
    assert_eq!(d.hidden(), vec![false; 4]);
}

#[test]
fn enter_in_a_toggle_depends_on_whether_it_is_open() {
    let mut d = doc(&[(Toggle, 0, "ab"), (P, 1, "in")]);
    caret(&mut d, 0, 2);
    d.split();
    assert_eq!(show(&d), vec![(Toggle, 0, "ab"), (P, 1, ""), (P, 1, "in")]);

    let mut d = doc(&[(Toggle, 0, "ab"), (P, 1, "in")]);
    d.set_closed(0, true);
    caret(&mut d, 0, 1);
    d.split();
    assert_eq!(show(&d), vec![(Toggle, 0, "a"), (P, 1, "in"), (Toggle, 0, "b")]);
    assert_eq!(d.sel().focus, Pos::new(2, 0));
}

#[test]
fn backspace_merges_into_a_closed_toggle_without_losing_what_it_hides() {
    let mut d = doc(&[(Toggle, 0, "a"), (P, 1, "in"), (P, 0, "b")]);
    d.set_closed(0, true);
    caret(&mut d, 2, 0);
    d.backspace_at_start();
    assert_eq!(show(&d), vec![(Toggle, 0, "ab"), (P, 1, "in")]);
}

// ---- whole blocks ----

#[test]
fn moving_blocks_takes_nested_ones_along() {
    let start = [(P, 0, "a"), (Bullet, 0, "b"), (Bullet, 1, "c"), (P, 0, "d")];
    let mut d = doc(&start);
    let range = 1..d.subtree_end(1);
    assert_eq!(range, 1..3);
    assert!(d.move_blocks(range.clone(), 2, 0).is_none()); // Into itself.
    assert!(d.move_blocks(range.clone(), 1, 0).is_none()); // Where it is.
    d.move_blocks(range, 0, 0).unwrap();
    assert_eq!(show(&d), vec![(Bullet, 0, "b"), (Bullet, 1, "c"), (P, 0, "a"), (P, 0, "d")]);
    d.move_blocks(0..2, 4, 1).unwrap();
    assert_eq!(show(&d), vec![(P, 0, "a"), (P, 0, "d"), (Bullet, 1, "b"), (Bullet, 2, "c")]);
    d.undo();
    d.undo();
    assert_eq!(show(&d), start.to_vec());
}

#[test]
fn a_drop_can_nest_only_where_a_parent_is() {
    let d = doc(&[(P, 0, "a"), (P, 0, "b"), (P, 1, "c")]);
    assert_eq!(d.drop_depth(&(1..3), 0, 3), 0);
    assert_eq!(d.drop_depth(&(0..1), 2, 0), 1); // Between b and its nested c.
    assert_eq!(d.drop_depth(&(0..1), 3, 9), 2);
}

#[test]
fn deleting_and_duplicating_blocks() {
    let mut d = doc(&[(P, 0, "a"), (Image, 0, ""), (P, 0, "b")]);
    d.duplicate_blocks(0..2);
    assert_eq!(d.blocks().len(), 5);
    let mut ids: Vec<u32> = d.blocks().iter().map(|b| b.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 5);
    d.delete_blocks(0..4);
    assert_eq!(show(&d), vec![(P, 0, "b")]);
    d.delete_blocks(0..1);
    assert_eq!(show(&d), vec![(P, 0, "")]); // Never without a place for the caret.
}

#[test]
fn data_edits_can_be_undone() {
    let mut d = Doc::new("t".into(), vec![Block::with_data(Table, json!({ "n": 1 }))]);
    d.set_data(0, json!({ "n": 2 }), true);
    d.set_data(0, json!({ "n": 3 }), true);
    d.set_data_key(0, "m", json!("x"));
    assert_eq!(*d.blocks()[0].data, json!({ "n": 3, "m": "x" }));
    d.undo();
    assert_eq!(*d.blocks()[0].data, json!({ "n": 3 }));
    d.undo(); // Both typed changes at once.
    assert_eq!(*d.blocks()[0].data, json!({ "n": 1 }));
}

// ---- markdown ----

#[test]
fn marks_at_the_start_of_a_line_turn_the_block() {
    let cases = [
        ("# x", H1), ("###### x", H6), ("- x", Bullet), ("1. x", Numbered), ("[] x", Todo),
        ("[x] x", Todo), ("> x", Quote),
    ];
    for (s, kind) in cases {
        assert_eq!(show(&typed(s)), vec![(kind, 0, "x")], "{s}");
    }
    assert!(typed("[x] x").blocks()[0].done);
    assert_eq!(show(&typed("a - x")), vec![(P, 0, "a - x")]);
    assert_eq!(show(&typed("---")), vec![(Divider, 0, ""), (P, 0, "")]);
    assert_eq!(show(&typed("```let")), vec![(Code, 0, "let")]);
}

#[test]
fn undo_after_markdown_gives_back_what_was_typed() {
    let mut d = typed("# ");
    assert_eq!(show(&d), vec![(H1, 0, "")]);
    d.undo();
    assert_eq!(show(&d), vec![(P, 0, "# ")]);
}

#[test]
fn a_fence_with_a_language_works_on_enter() {
    let mut d = doc(&[(P, 0, "```rs")]);
    caret(&mut d, 0, 5);
    d.fence_on_enter().unwrap();
    assert_eq!(show(&d), vec![(Code, 0, "")]);
    assert_eq!(d.blocks()[0].data_str("lang"), "rust");
}

#[test]
fn marks_around_words_become_styles() {
    let runs = |s: &str| {
        let d = typed(s);
        let text = &d.blocks()[0].text;
        let runs = text.runs().into_iter();
        runs.map(|(r, style)| (text.as_str()[r].to_string(), style)).collect::<Vec<_>>()
    };
    let run = |s: &str, style| (s.to_string(), style);
    assert_eq!(runs("a **b** c"), vec![run("a ", 0), run("b", BOLD), run(" c", 0)]);
    assert_eq!(runs("*b* c"), vec![run("b", ITALIC), run(" c", 0)]);
    assert_eq!(runs("~~b~~"), vec![run("b", STRIKE)]);
    // Marks inside a finished piece of code stay as they are.
    assert_eq!(runs("`x` *`y`*").len(), 4);
    assert_eq!(runs("2 * 3 * 4"), vec![run("2 * 3 * 4", 0)]);
    assert_eq!(runs("`x` y"), vec![run("x", CODE), run(" y", 0)]);
}

#[test]
fn a_typed_link_ends_where_it_ends() {
    let d = typed("see [this](example.com) now");
    let text = &d.blocks()[0].text;
    assert_eq!(text.as_str(), "see this now");
    let runs = text.runs();
    assert_eq!(runs[1].0, 4..8);
    assert_eq!(link_of(runs[1].1).as_deref(), Some("https://example.com"));
    assert_eq!(link_of(runs[2].1), None);
}

#[test]
fn only_web_and_mail_addresses_are_links() {
    assert_eq!(address("a@b.c").as_deref(), Some("mailto:a@b.c"));
    assert_eq!(address("HTTPS://x.y").as_deref(), Some("HTTPS://x.y"));
    assert_eq!(address("nas:3010/a:b").as_deref(), Some("https://nas:3010/a:b"));
    for bad in ["", "file:///c:/x.exe", "javascript:alert(1)", "ms-settings:x", "ms-settings://x", "C:\\x", "c:/x"] {
        assert_eq!(address(bad), None, "{bad}");
    }
    // A link to a page, by the page's lasting name and nothing else.
    let page = "page:0123456789abcdef0123456789abcdef";
    assert_eq!(address(page).as_deref(), Some(page));
    assert_eq!(address("page:../x"), None);
}

#[test]
fn colours_and_links_replace_each_other() {
    let mut d = doc(&[(P, 0, "abcd")]);
    d.set_sel(Sel { anchor: Pos::new(0, 1), focus: Pos::new(0, 3) });
    d.style_selection(INK, ink(2)).unwrap();
    d.style_selection(INK, ink(5)).unwrap();
    assert_eq!(d.selected_style(), ink(5));
    d.style_selection(LINK, link("https://a.b")).unwrap();
    d.style_selection(LINK, 0).unwrap();
    assert_eq!(d.blocks()[0].text.runs(), vec![(0..1, 0), (1..3, ink(5)), (3..4, 0)]);
}

// ---- the page file ----

#[test]
fn everything_survives_the_page_file() {
    let mut json = json!({ "title": "t", "sync": "not ours", "journal": "2026-12-26", "blocks": [
        { "type": "h5", "text": [{ "t": "x", "u": true, "s": true }] },
        { "type": "toggle", "closed": true, "text": [
            { "t": "a", "ink": "red", "mark": "yellow", "link": "https://a.b" }] },
        { "type": "numbered", "depth": 1, "text": [{ "t": "one" }] },
        { "type": "code", "text": [{ "t": "fn" }], "data": { "lang": "rust" } },
        { "type": "table", "data": { "rows": [[1, 2]] } },
        { "type": "hologram", "size": 3, "text": "not a list" },
        { "type": "page", "data": { "page": 7 } }
    ]});
    let d = from_json(&json.to_string()).unwrap();
    assert_eq!(d.blocks()[5].kind, Unknown);
    // Only the lasting names are new.
    for (block, d) in json["blocks"].as_array_mut().unwrap().iter_mut().zip(d.blocks()) {
        block["id"] = (&*d.uid).into();
    }
    assert_eq!(serde_json::from_str::<serde_json::Value>(&to_json(&d)).unwrap(), json);
}

// ---- lasting names ----

fn names(doc: &Doc) -> Vec<String> {
    doc.blocks().iter().map(|block| block.uid.to_string()).collect()
}

fn assert_all_differ(doc: &Doc) {
    let mut all = names(doc);
    assert!(all.iter().all(|name| is_uid(name)), "{all:?}");
    all.sort();
    all.dedup();
    assert_eq!(all.len(), doc.blocks().len());
}

#[test]
fn a_block_keeps_its_name_through_edits() {
    let mut d = doc(&[(P, 0, "abcd"), (P, 0, "x")]);
    let first = names(&d);
    caret(&mut d, 0, 2);
    d.split();
    assert_eq!((&names(&d)[0], &names(&d)[2]), (&first[0], &first[1]));
    assert_all_differ(&d);
    d.backspace_at_start();
    assert_eq!(names(&d), first);
    d.set_kind(H1);
    d.move_blocks(0..1, 2, 0);
    assert_eq!(names(&d), vec![first[1].clone(), first[0].clone()]);
    d.duplicate_blocks(0..2);
    assert_eq!(names(&d)[..2], [first[1].clone(), first[0].clone()]);
    assert_all_differ(&d);
    d.insert_text("one\ntwo\nthree");
    assert_all_differ(&d);
    while d.undo().is_some() {}
    assert_eq!(names(&d), first);
}

#[test]
fn missing_and_repeated_names_are_replaced_when_loading() {
    let a = new_uid();
    let json = json!({ "title": "", "blocks": [
        { "type": "p", "id": a }, { "type": "p", "id": a }, { "type": "p", "id": 7 },
        { "type": "p" }, { "type": "hologram", "id": a }, { "type": "hologram" }
    ]});
    let d = from_json(&json.to_string()).unwrap();
    assert_eq!(*d.blocks()[0].uid, a);
    assert_all_differ(&d);
    assert_eq!(names(&from_json(&to_json(&d)).unwrap()), names(&d));
}

#[test]
fn a_version_from_another_device_leaves_the_caret_where_it_was() {
    let mut d = doc(&[(P, 0, "one"), (P, 0, "two"), (P, 0, "three")]);
    let mut other = from_json(&to_json(&d)).unwrap();
    caret(&mut d, 1, 3);
    d.insert_text("!");
    d.undo();
    let before: Vec<(u32, u32)> = d.blocks().iter().map(|b| (b.id, b.rev)).collect();
    assert!(!d.replace_with(from_json(&to_json(&other)).unwrap()));
    assert!(d.redo().is_some() && d.undo().is_some());

    // The other device put a block on top and shortened ours.
    other.delete_in_block(1, 1..3);
    other.move_blocks(2..3, 0, 0);
    other.sync = "state".into();
    assert!(d.replace_with(from_json(&to_json(&other)).unwrap()));
    assert_eq!(show(&d), vec![(P, 0, "three"), (P, 0, "one"), (P, 0, "t")]);
    assert_eq!(d.sel().focus, Pos::new(2, 1));
    assert_eq!(d.sync, "state");
    assert!(d.undo().is_none());
    let after: Vec<(u32, u32)> = d.blocks().iter().map(|b| (b.id, b.rev)).collect();
    assert_eq!((after[0], after[1]), (before[2], before[0])); // Not even drawn again.
    assert_eq!(after[2].0, before[1].0);
    assert_ne!(after[2].1, before[1].1);

    // Its block is deleted there.
    other.delete_blocks(2..3);
    assert!(d.replace_with(from_json(&to_json(&other)).unwrap()));
    assert_eq!(d.sel().focus, Pos::new(1, 0));
}

#[test]
fn addresses_that_could_start_a_program_do_not_come_in_through_a_file() {
    let json = r#"{"title":"","blocks":[{"type":"p","text":[{"t":"a","link":"file:///c:/x.exe"}]}]}"#;
    assert_eq!(from_json(json).unwrap().blocks()[0].text.runs(), vec![(0..1, 0)]);
}

// ---- code colours ----

fn tokens(s: &str, language: &str) -> Vec<(String, Token)> {
    let found = highlight(s, Language::from_name(language));
    // In order, no overlaps, never empty.
    let mut at = 0;
    for (range, _) in &found {
        assert!(range.start >= at && range.end > range.start, "{s}: {found:?}");
        at = range.end;
    }
    found.into_iter().map(|(range, token)| (s[range].to_string(), token)).collect()
}

fn has(s: &str, language: &str, part: &str, token: Token) {
    let all = tokens(s, language);
    assert!(all.contains(&(part.to_string(), token)), "{language}: {part} in {all:?}");
}

#[test]
fn each_language_finds_its_words() {
    has("let x = 'a'; // hi", "rust", "let", Token::Keyword);
    has("let x = 'a'; // hi", "rust", "'a'", Token::Str);
    has("let x = 'a'; // hi", "rust", "// hi", Token::Comment);
    has("fn f<'a, 'b>(x: Vec<u8>)", "rust", "'a", Token::Keyword);
    has("fn f<'a, 'b>(x: Vec<u8>)", "rust", "Vec", Token::Type);
    has("const a = `x\ny`; f(1.5)", "js", "`x\ny`", Token::Str);
    has("const a = `x\ny`; f(1.5)", "js", "f", Token::Function);
    has("const a = `x\ny`; f(1.5)", "js", "1.5", Token::Number);
    has("interface A {}", "ts", "interface", Token::Keyword);
    has("def f(): return None # x", "python", "None", Token::Number);
    has("\"\"\"a\nb\"\"\"", "python", "\"\"\"a\nb\"\"\"", Token::Str);
    has("{\"a\" : \"b\"}", "json", "\"a\"", Token::Property);
    has("{\"a\" : \"b\"}", "json", "\"b\"", Token::Str);
    has("select * from t -- x", "sql", "select", Token::Keyword);
    has("echo \"$HOME\" # x", "bash", "# x", Token::Comment);
    has("<a href=\"x\">if</a>", "html", "<a", Token::Tag);
    has("<a href=\"x\">if</a>", "html", "href", Token::Property);
    has("<script>let a</script>", "html", "let", Token::Keyword);
    has("a:hover { color: #fff; }", "css", "color", Token::Property);
    has("a:hover { color: #fff; }", "css", "#fff", Token::Number);
    assert!(tokens("let x = 1", "plain").is_empty());
}

#[test]
fn half_typed_code_never_breaks_the_scanner() {
    let samples = ["\"é", "'", "/*", "/* é", "<", "</", "<é \"", "`", "\\", "a='\\", "$", "\"\"\"", "1.e+", "🙂'🙂"];
    for language in Language::all() {
        for s in samples {
            tokens(s, language.name());
        }
        assert_eq!(Language::from_name(language.name()), language);
    }
}

#[test]
fn a_heading_that_folds() {
    use notes_model::{Kind, from_json, to_json};
    let page = r#"{ "title": "t", "blocks": [
        { "type": "h2", "text": [{ "t": "One" }], "data": { "back": "blue" } },
        { "type": "p", "text": [{ "t": "a" }] },
        { "type": "h3", "text": [{ "t": "Small" }] },
        { "type": "p", "text": [{ "t": "b" }] },
        { "type": "h2", "text": [{ "t": "Two" }] },
        { "type": "contents" },
        { "type": "p", "text": [{ "t": "end" }] }] }"#;
    let mut doc = from_json(page).expect("a page");
    let depths = |doc: &notes_model::Doc| doc.blocks().iter().map(|b| b.depth).collect::<Vec<_>>();
    assert!(!doc.blocks()[0].folds());
    doc.set_folding(0, true);
    assert!(doc.blocks()[0].folds());
    assert_eq!(depths(&doc), [0, 1, 1, 1, 0, 0, 0]);
    assert_eq!(doc.blocks()[0].back(), 7);
    doc.set_closed(0, true);
    assert_eq!(doc.hidden(), [false, true, true, true, false, false, false]);

    // It is all there again after reading the file, and after undo.
    let again = from_json(&to_json(&doc)).expect("a page");
    assert!(again.blocks()[0].closed && again.blocks()[0].folds());
    assert_eq!(again.blocks()[5].kind, Kind::Contents);
    doc.set_folding(0, false);
    assert_eq!(depths(&doc), [0; 7]);
    assert!(!doc.blocks()[0].closed);
    while doc.undo().is_some() {}
    assert_eq!(depths(&doc), [0; 7]);
    assert!(!doc.blocks()[0].folds());
    assert_eq!(doc.outline().len(), 3);
}

#[test]
fn a_button_adds_what_is_in_it() {
    use notes_model::{from_json, to_json};
    let page = r#"{ "title": "t", "blocks": [
        { "type": "p", "text": [{ "t": "" }] },
        { "type": "p", "text": [{ "t": "end" }] }] }"#;
    let mut doc = from_json(page).expect("a page");
    doc.make_button(0);
    let lines = |doc: &notes_model::Doc| {
        doc.blocks().iter().map(|b| format!("{}{:?} {}", b.depth, b.kind, b.text.as_str())).collect::<Vec<_>>()
    };
    let start = ["0Toggle New to-do", "1Todo ", "0P end"];
    assert_eq!(lines(&doc), start);
    assert!(doc.blocks()[0].is_button() && doc.blocks()[0].closed);
    // What it adds stands after it, on its own level, and is not tied to what is inside.
    assert!(doc.press(0).is_some());
    assert!(doc.press(0).is_some());
    assert_eq!(lines(&doc), ["0Toggle New to-do", "1Todo ", "0Todo ", "0Todo ", "0P end"]);
    let names: std::collections::HashSet<_> = doc.blocks().iter().map(|b| b.uid.clone()).collect();
    assert_eq!(names.len(), 5);
    let again = from_json(&to_json(&doc)).expect("a page");
    assert!(again.blocks()[0].is_button());
    doc.undo();
    doc.undo();
    assert_eq!(lines(&doc), start);
    assert!(doc.press(2).is_none());
}

#[test]
fn a_synced_block_is_the_same_everywhere() {
    use notes_model::{Pos, Sel, from_json, synced, to_json};
    let page = r#"{ "title": "t", "blocks": [
        { "type": "p", "text": [{ "t": "one" }] },
        { "type": "todo", "text": [{ "t": "two" }] },
        { "type": "p", "text": [{ "t": "end" }] }] }"#;
    let mut here = from_json(page).expect("a page");
    here.make_synced(0..2).expect("room");
    let lines = |doc: &notes_model::Doc| {
        doc.blocks().iter().map(|b| format!("{}{:?} {}", b.depth, b.kind, b.text.as_str())).collect::<Vec<_>>()
    };
    assert_eq!(lines(&here), ["0Toggle Synced block", "1P one", "1Todo two", "0P end"]);
    let key = here.synced()[0].1.clone();

    // Copied into another page, the copy belongs to it.
    let mut there = from_json(page).expect("a page");
    there.insert_blocks(3, here.copy_blocks(0..3)).expect("a change");
    let (at, other) = there.synced()[0].clone();
    assert_eq!((at, &other), (3, &key));
    assert_eq!(there.shared(at).look, here.shared(0).look);
    assert!(there.take_shared(at, &here.shared(0), false).is_none());
    let file = serde_json::from_str(&to_json(&there)).expect("json");
    assert_eq!(synced::keys_in(&file), [key.clone()]);

    // An edit goes over, and what only changed keeps its name.
    here.set_sel(Sel::caret(Pos::new(1, 3)));
    here.insert_text("!");
    here.toggle_done(2);
    assert_ne!(there.shared(at).look, here.shared(0).look);
    let name = there.blocks()[at + 1].uid.clone();
    there.take_shared(at, &here.shared(0), false).expect("a change");
    assert_eq!(lines(&there)[at + 1], "1P one!");
    assert!(there.blocks()[at + 2].done);
    assert_eq!(there.blocks()[at + 1].uid, name);
    there.undo();
    assert_eq!(lines(&there)[at + 1], "1P one");

    // Twice in one page: undo takes back both at once, and the caret stays with its words.
    let copy = here.copy_blocks(0..3);
    here.insert_blocks(0, copy).expect("a change");
    let places = here.synced();
    assert_eq!(places.len(), 2);
    let before = to_json(&here);
    let (up, down) = (places[0].0, places[1].0);
    here.set_sel(Sel::caret(Pos::new(down + 2, 3)));
    let change = here.split();
    assert!(change.at >= down);
    let echo = here.echo_synced(change.at).expect("a change");
    assert_eq!((echo.at, echo.inserted), (up, 4));
    // Which moved the place of the edit itself. Now there is nothing left to do.
    assert!(here.echo_synced(change.at + 1).is_none());
    let places = here.synced();
    assert_eq!(here.shared(places[0].0).look, here.shared(places[1].0).look);
    assert_eq!(here.sel().focus.block, places[1].0 + 3);
    here.undo();
    assert_eq!(to_json(&here), before);
    here.redo();
    let places = here.synced();
    assert_eq!(here.shared(places[0].0).look, here.shared(places[1].0).look);

    // One on its own is an ordinary toggle.
    here.stop_syncing(0);
    assert!(here.blocks()[0].sync_key().is_none());
}
