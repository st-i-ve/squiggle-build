//! Finds misspelled words. A browser does that for its own text fields only, so the app brings a
//! list of words, from where the page itself comes from. No text leaves the browser.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use spellbook::Dictionary;
use wasm_bindgen::JsValue;

use crate::io;
use crate::os::{app_data, fs};
use crate::workspace::settings;

/// Texts that are remembered. A page has a few hundred.
const MOST: usize = 3000;
/// Longer than this is not something that somebody typed.
const LONGEST: usize = 20_000;

type Wrong = Rc<Vec<Range<usize>>>;

thread_local! {
    static KNOWN: RefCell<HashMap<String, Wrong>> = RefCell::new(HashMap::new());
    /// The own language first. A word is right if one of them knows it: many people read and write both.
    static WORDS: RefCell<Vec<Dictionary>> = const { RefCell::new(Vec::new()) };
    /// The words that the user taught it.
    static OWN: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

pub fn is_on() -> bool {
    settings::get(|s| s.on("spelling", true))
}

fn own_file() -> Option<PathBuf> {
    Some(app_data().ok()?.join("own-words.txt"))
}

/// American comes first for those who set their browser to it. British for everyone else.
fn languages() -> [&'static str; 2] {
    let navigator = js_sys::Reflect::get(&js_sys::global(), &JsValue::from("navigator"));
    let language = navigator.and_then(|it| js_sys::Reflect::get(&it, &JsValue::from("language")));
    if language.is_ok_and(|it| it.as_string().as_deref() == Some("en-US")) { ["us", "gb"] } else { ["gb", "us"] }
}

async fn text(name: &str) -> Option<String> {
    let (status, bytes) = io::fetch(name, &[]).await?;
    (status == 200).then(|| String::from_utf8(bytes).ok()).flatten()
}

/// Brings the list, once. The app starts without waiting for it.
fn bring() {
    if ASKED.replace(true) {
        return;
    }
    wasm_bindgen_futures::spawn_local(async {
        let mut lists = Vec::new();
        for language in languages() {
            let Some(rules) = text(&format!("words-{language}-rules.txt")).await else { continue };
            let Some(words) = text(&format!("words-{language}.txt")).await else { continue };
            lists.extend(Dictionary::new(&rules, &words).ok());
        }
        if let Some(own) = own_file().and_then(|path| fs::read_to_string(path).ok()) {
            OWN.set(own.lines().map(str::to_lowercase).collect());
        }
        WORDS.set(lists);
        crate::with_shell(|shell| shell.editor.spelled());
    });
}

/// The wrong words of a text, in bytes. `None`: the list is not here yet.
pub fn wrong(text: &str) -> Option<Wrong> {
    if text.len() < 2 || text.len() > LONGEST {
        return Some(Wrong::default());
    }
    WORDS.with_borrow(|lists| {
        if lists.is_empty() {
            bring();
            return None;
        }
        KNOWN.with_borrow_mut(|known| {
            if let Some(found) = known.get(text) {
                return Some(found.clone());
            }
            if known.len() >= MOST {
                known.clear();
            }
            let found = OWN.with_borrow(|own| {
                words(text).into_iter().filter(|range| !is_right(lists, own, &text[range.clone()])).collect()
            });
            let found = Rc::new(found);
            known.insert(text.to_string(), Rc::clone(&found));
            Some(found)
        })
    })
}

fn is_right(lists: &[Dictionary], own: &HashSet<String>, word: &str) -> bool {
    let word = word.replace('’', "'");
    lists.iter().any(|list| list.check(&word)) || own.contains(&word.to_lowercase())
}

/// Where the words are. Names of files, codes, addresses and other scripts are not for the list.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for piece in text.split(char::is_whitespace) {
        let start = at;
        at += piece.len();
        at += text[at..].chars().next().map_or(0, char::len_utf8);
        let inside = piece.trim_matches(|c: char| !c.is_alphanumeric());
        if inside.contains(|c: char| c.is_numeric() || "/\\@_.:#=<>{}[]".contains(c)) {
            continue;
        }
        let mut from = None;
        for (i, c) in piece.char_indices().chain([(piece.len(), ' ')]) {
            if c.is_alphabetic() || matches!(c, '\'' | '’') {
                from.get_or_insert(i);
            } else if let Some(from) = from.take() {
                let part = &piece[from..i];
                let word = part.trim_matches(['\'', '’']);
                if is_a_word(word) {
                    let from = start + from + part.find(word).unwrap_or(0);
                    out.push(from..from + word.len());
                }
            }
        }
    }
    out
}

fn is_a_word(word: &str) -> bool {
    word.chars().count() > 1
        && word.chars().all(|c| c < '\u{250}' || c == '’')
        && !word.chars().skip(1).any(char::is_uppercase)
}

/// Better words, the likely ones first.
pub fn suggest(word: &str) -> Vec<String> {
    let mut out = Vec::new();
    WORDS.with_borrow(|lists| {
        if let Some(list) = lists.first() {
            list.suggest(&word.replace('’', "'"), &mut out);
        }
    });
    out.truncate(7);
    out
}

/// Into the user's own list, which stays in this browser.
pub fn learn(word: &str) {
    OWN.with_borrow_mut(|own| {
        own.insert(word.replace('’', "'").to_lowercase());
        let mut all: Vec<&str> = own.iter().map(String::as_str).collect();
        all.sort_unstable();
        if let Some(path) = own_file() {
            let _ = fs::write(path, all.join("\n"));
        }
    });
    KNOWN.with_borrow_mut(HashMap::clear);
}
