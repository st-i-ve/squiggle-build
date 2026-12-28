use notes_model::{Block, Doc, Kind, Pos, Sel, Text, Typed};

fn code(text: &str) -> Doc {
    let mut doc = Doc::new("t".into(), vec![Block::new(Kind::Code, Text::new("", 0))]);
    let at = text.find('|').unwrap();
    doc.insert_text(&text.replace('|', ""));
    doc.set_sel(Sel::caret(Pos::new(0, at)));
    doc
}

fn show(doc: &Doc) -> String {
    let mut text = doc.blocks()[0].text.as_str().to_string();
    text.insert(doc.sel().focus.off, '|');
    text
}

fn typed(from: &str, keys: &str) -> String {
    let mut doc = code(from);
    for key in keys.chars() {
        let key = key.to_string();
        if key == "\n" {
            assert!(doc.enter_in_code().is_some());
        } else if key == "<" && keys.len() == 1 {
            assert!(doc.erase_in_code().is_some());
        } else {
            match doc.type_in_code(&key) {
                Some(Typed::Moved | Typed::Change(_)) => {}
                None => drop(doc.insert_text(&key)),
            }
        }
    }
    show(&doc)
}

#[test]
fn brackets_close_themselves() {
    assert_eq!(typed("|", "f("), "f(|)");
    assert_eq!(typed("|", "f(a)"), "f(a)|", "the second one is stepped over");
    assert_eq!(typed("|", "a[b[1]]"), "a[b[1]]|");
    assert_eq!(typed("|x", "("), "(|x", "not in front of a word");
    assert_eq!(typed("a|", ")"), "a)|");
    assert_eq!(typed("|", "say(\"hi\")"), "say(\"hi\")|");
    assert_eq!(typed("|", "don't"), "don't|");
    assert_eq!(typed("|", "&'a str"), "&'a str|");
}

#[test]
fn around_a_selection() {
    let mut doc = code("ab|c");
    doc.set_sel(Sel { anchor: Pos::new(0, 1), focus: Pos::new(0, 3) });
    assert!(doc.type_in_code("{").is_some());
    assert_eq!(doc.blocks()[0].text.as_str(), "a{bc}");
    assert_eq!((doc.sel().anchor.off, doc.sel().focus.off), (2, 4));
}

#[test]
fn enter_keeps_the_indent() {
    assert_eq!(typed("fn a() {|}", "\n"), "fn a() {\n    |\n}");
    assert_eq!(typed("  x|", "\n"), "  x\n  |");
    assert_eq!(typed("if a:|", "\n"), "if a:\n    |");
    assert_eq!(typed("a {\n    b\n    |", "}"), "a {\n    b\n}|");
}

#[test]
fn erasing_takes_the_pair() {
    assert_eq!(typed("f(|)", "<"), "f|");
    assert_eq!(typed("\"|\"", "<"), "|");
    assert_eq!(typed("        |", "<"), "    |");
    assert_eq!(typed("      |", "<"), "    |");
    assert!(code("ab|").erase_in_code().is_none());
}

#[test]
fn words_that_go_on() {
    let words = |text: &str| code(text).code_words();
    assert_eq!(words("let counter = 1; cou|"), Some((17, vec!["counter".to_string()])));
    assert_eq!(words("c|"), None);
    assert_eq!(words("counter cou|nt"), None);
    assert_eq!(words("counter counter|"), None);
}

#[test]
fn only_in_code() {
    let mut doc = Doc::new("t".into(), vec![Block::new(Kind::P, Text::new("a", 0))]);
    assert!(doc.type_in_code("(").is_none());
    assert!(doc.enter_in_code().is_none());
}
