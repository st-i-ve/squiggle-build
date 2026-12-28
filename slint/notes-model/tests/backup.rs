//! Backups: the .zip, and what comes back from it.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use notes_model::backup::*;
use notes_model::library::{Library, NewPage};
use notes_model::import::zip::Archive;

fn uid(letter: char) -> String {
    letter.to_string().repeat(32)
}

fn library(pages: &[(char, Option<char>, &str)]) -> Library {
    let mut library = Library::default();
    let page = |(name, parent, title): &(char, Option<char>, &str)| NewPage {
        uid: uid(*name),
        parent: parent.map(uid),
        title: title.to_string(),
        icon: None,
    };
    library.add_all(pages.iter().map(page).collect());
    library
}

fn backup(library: &Library, more: &[(&str, &[u8])]) -> Backup {
    let mut zip = Writer::new(Cursor::new(Vec::new()));
    zip.add("library.json", &mut library.to_json().as_bytes(), true).unwrap();
    for page in library.pages() {
        let json = format!(r#"{{"title":"{}","blocks":[]}}"#, page.title);
        zip.add(&format!("pages/{}.json", page.uid), &mut json.as_bytes(), true).unwrap();
    }
    for (name, bytes) in more {
        zip.add(name, &mut &bytes[..], false).unwrap();
    }
    let mut out = zip.finish().unwrap();
    out.set_position(0);
    Backup::open(Archive::open(Box::new(out)).unwrap()).unwrap()
}

#[test]
fn what_goes_in_comes_out() {
    let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let mut b = backup(&library(&[('a', None, "Über alles")]), &[("files/p.png", &bytes)]);
    b.check(|_| {}).unwrap();
    assert!(b.page(&uid('a')).unwrap().contains("Über alles"));
    assert_eq!(b.library().pages()[0].title, "Über alles");
    let mut out = Vec::new();
    b.file("p.png").unwrap().unwrap().read_to_end(&mut out).unwrap();
    assert_eq!(out, bytes);
    assert!(b.file("gone.png").is_none());
}

#[test]
fn more_files_than_a_plain_zip_can_count() {
    let mut zip = Writer::new(Cursor::new(Vec::new()));
    zip.add("library.json", &mut Library::default().to_json().as_bytes(), true).unwrap();
    for i in 0..66_000 {
        zip.add(&format!("files/{i}.txt"), &mut &b"x"[..], false).unwrap();
    }
    let mut out = zip.finish().unwrap();
    out.set_position(0);
    let archive = Archive::open(Box::new(out)).unwrap();
    assert_eq!(archive.entries().len(), 66_001);
}

#[test]
fn another_zip_is_refused_and_damage_is_found() {
    let mut zip = Writer::new(Cursor::new(Vec::new()));
    zip.add("readme.txt", &mut &b"hello"[..], false).unwrap();
    let mut out = zip.finish().unwrap();
    out.set_position(0);
    assert!(Backup::open(Archive::open(Box::new(out)).unwrap()).is_err());

    let mut zip = Writer::new(Cursor::new(Vec::new()));
    zip.add("library.json", &mut Library::default().to_json().as_bytes(), false).unwrap();
    zip.add("files/a.txt", &mut &b"hello"[..], false).unwrap();
    let mut bytes = zip.finish().unwrap().into_inner();
    let at = bytes.windows(5).position(|part| part == b"hello").unwrap();
    bytes[at] = b'j';
    let mut b = Backup::open(Archive::open(Box::new(Cursor::new(bytes))).unwrap()).unwrap();
    assert!(b.check(|_| {}).is_err());
}

#[test]
fn nothing_that_is_here_is_replaced() {
    let b = backup(&library(&[('a', None, "A"), ('b', Some('a'), "B"), ('c', None, "C")]), &[]);
    let here = library(&[('a', None, "A, newer")]);
    let chosen = b.pages();
    assert_eq!(chosen[2], uid('b'), "children come after their parents");
    let names = b.names(&chosen, &here, || uid('f'));
    assert_eq!(names[&uid('a')], uid('f'));
    assert_eq!(names[&uid('c')], uid('c'));
    let pages = b.new_pages(&chosen, &names, &here, Some("beside"));
    let of = |name: char| pages.iter().find(|page| page.uid == uid(name)).unwrap();
    assert_eq!(of('f').parent.as_deref(), Some("beside"));
    assert_eq!(of('b').parent, Some(uid('f')));
    assert_eq!(of('c').parent, None);
}

#[test]
fn a_missing_page_goes_back_to_its_place() {
    let b = backup(&library(&[('a', None, "A"), ('b', Some('a'), "B")]), &[]);
    let here = library(&[('a', None, "A")]);
    let chosen = [uid('b')];
    let names = b.names(&chosen, &here, || unreachable!());
    assert_eq!(b.new_pages(&chosen, &names, &here, None)[0].parent, Some(uid('a')));
}

#[test]
fn links_follow_the_new_names() {
    let pages = HashMap::from([(uid('a'), uid('b'))]);
    let files = HashMap::from([("x.png".to_string(), "y.png".to_string())]);
    let json = format!(
        r#"{{"text":"see page:{0} and {0}0","file":"x.png","{0}":1,"other":"{1}"}}"#,
        uid('a'),
        uid('c')
    );
    let out: serde_json::Value = serde_json::from_str(&rename(&json, &pages, &files).unwrap()).unwrap();
    assert_eq!(out["text"], format!("see page:{} and {}0", uid('b'), uid('a')));
    assert_eq!(out["file"], "y.png");
    assert_eq!(out[uid('b')], 1);
    assert_eq!(out["other"], uid('c'));
}

#[test]
fn compares_without_the_time() {
    let old = r#"{"title":"T","edited":1}"#;
    assert_eq!(compare(old, None), State::Missing);
    assert_eq!(compare(old, Some(r#"{"edited":2,"title":"T"}"#)), State::Same);
    assert_eq!(compare(old, Some(r#"{"title":"U"}"#)), State::Different);
}
