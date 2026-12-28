//! Pages out and in again.

use std::io::{Cursor, Read};

use notes_model::export::{Entry, Format, clean_name, page, write_zip};
use notes_model::import::{Export, Kind as From};
use notes_model::{Doc, Kind, from_json, to_json};

fn all_blocks() -> Doc {
    from_json(
        r#"{"title":"A *page*","tags":["one"],"props":[{"name":"Due","type":"date","value":"2026-01-02"}],
        "blocks":[
        {"type":"h2","text":[{"t":"Head"}]},
        {"type":"p","text":[{"t":"plain "},{"t":"bold ","b":true},{"t":"both","b":true,"i":true},{"t":" 2*3 "},{"t":"a`b","code":true},{"t":" "},{"t":"link","link":"https://a.example/(x)"}]},
        {"type":"p","text":[{"t":"1. not a list"}]},
        {"type":"bullet","text":[{"t":"a"}]},
        {"type":"bullet","depth":1,"text":[{"t":"b"}]},
        {"type":"numbered","depth":2,"text":[{"t":"c"}]},
        {"type":"todo","done":true,"text":[{"t":"d"}]},
        {"type":"quote","text":[{"t":"q\nr"}]},
        {"type":"callout","data":{"icon":"warning"},"text":[{"t":"careful"}]},
        {"type":"code","data":{"lang":"rust"},"text":[{"t":"fn a() {\n    ```\n}"}]},
        {"type":"divider"},
        {"type":"toggle","text":[{"t":"more"}]},
        {"type":"p","depth":1,"text":[{"t":"inside"}]},
        {"type":"table","data":{"header":true,"columns":[{"width":100},{"width":100}],"rows":[{"cells":["A|","B"]},{"cells":["1\n2","3"]}]}},
        {"type":"bookmark","data":{"url":"https://b.example/","title":"B"}}
        ]}"#,
    )
    .unwrap()
}

fn lines(doc: &Doc) -> Vec<String> {
    doc.blocks().iter().map(|b| format!("{} {:?} {}", b.depth, b.kind, b.text.as_str())).collect()
}

/// What an importer makes of a file with this text.
fn back(kind: From, name: &str, text: &str) -> Doc {
    let path = std::env::temp_dir().join(format!("{}-{name}", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let mut export = Export::open_path(kind, &path).unwrap();
    let mut count = 0;
    let mut uid = || {
        count += 1;
        format!("{count:032x}")
    };
    let plan = export.plan(&mut uid, &mut |_, _| true).unwrap();
    std::fs::remove_file(&path).unwrap();
    from_json(&plan.page_json(2, &Default::default(), &[], &mut uid)).unwrap()
}

#[test]
fn markdown_and_back() {
    let doc = all_blocks();
    let text = page(&doc, Format::Markdown, &mut |_| None);
    assert!(text.starts_with("---\ntags: [one]\nDue: 2026-01-02\n---\n\n# A \\*page\\*\n\n## Head\n"), "{text}");
    assert!(text.contains("plain **bold *both*** 2\\*3 ``a`b`` [link](https://a.example/%28x%29)"), "{text}");
    let new = back(From::Markdown, "a.md", &text);
    assert_eq!(new.title, "A *page*");
    assert_eq!(new.tags(), ["one"]);
    assert_eq!(new.props(), doc.props());
    let mut old = lines(&doc);
    // Markdown has no cards, so it is a link in the text.
    *old.last_mut().unwrap() = "0 P B".into();
    assert_eq!(lines(&new), old, "{text}");
    assert!(new.blocks()[6].done);
    assert_eq!(new.blocks()[8].data_str("icon"), "warning");
    let runs = |doc: &Doc| {
        doc.blocks()[1].text.runs().into_iter().map(|(range, style)| (range, style & 0xffff)).collect::<Vec<_>>()
    };
    // The space moved out of the bold part.
    assert_eq!(runs(&new).len(), runs(&doc).len(), "{text}");
}

#[test]
fn html_and_back() {
    let doc = all_blocks();
    let text = page(&doc, Format::Html, &mut |_| None);
    let new = back(From::Html, "a.html", &text);
    assert_eq!(new.title, "A *page*");
    let (new, mut old) = (lines(&new), lines(&doc));
    old.insert(0, "0 Table ".into()); // Tags and properties.
    assert_eq!(new[..5], old[..5], "{text}");
    for line in ["1 Bullet b", "2 Numbered c", "0 Quote q\nr", "0 Divider ", "1 P inside"] {
        assert!(new.iter().any(|l| l == line), "{line}: {new:?}");
    }
}

#[test]
fn a_zip_with_nested_pages_and_files() {
    let uid = |n: u32| format!("{n:032x}");
    let entry = |n: u32, parent: Option<u32>, title: &str| Entry {
        uid: uid(n),
        parent: parent.map(uid),
        title: title.into(),
    };
    let pages = [entry(1, None, "Home: a/b"), entry(2, Some(1), "Sub"), entry(3, Some(1), "sub"), entry(4, None, "Gone")];
    let mut read = |name: &str| -> Result<Doc, String> {
        let json = match u32::from_str_radix(name, 16).unwrap() {
            1 => format!(r#"{{"title":"Home: a/b","blocks":[{{"type":"page","data":{{"page":"{}"}}}}]}}"#, uid(3)),
            4 => return Err("no such file".into()),
            _ => format!(r#"{{"title":"Sub","blocks":[{{"type":"image","data":{{"file":"abc.png","name":"My cat.png","caption":"Cat"}}}},{{"type":"p","text":[{{"t":"up","link":"page:{}"}}]}}]}}"#, uid(1)),
        };
        Ok(from_json(&json).unwrap())
    };
    let mut open = |file: &str| -> std::io::Result<Box<dyn Read>> {
        assert_eq!(file, "abc.png");
        Ok(Box::new(Cursor::new(b"picture".to_vec())))
    };
    let mut out = Cursor::new(Vec::new());
    let missing = write_zip(&mut out, &pages, Format::Markdown, &mut read, &mut open, &mut |_| true).unwrap();
    assert_eq!(missing.len(), 1);

    // Our own importer reads it.
    let path = std::env::temp_dir().join(format!("{}-out.zip", std::process::id()));
    std::fs::write(&path, out.into_inner()).unwrap();
    let mut export = Export::open_path(From::Markdown, &path).unwrap();
    let mut count = 100;
    let mut new_uid = || {
        count += 1;
        format!("{count:032x}")
    };
    let plan = export.plan(&mut new_uid, &mut |_, _| true).unwrap();
    std::fs::remove_file(&path).unwrap();
    let titles: Vec<&str> = plan.pages.iter().map(|page| page.title.as_str()).collect();
    assert_eq!(titles, ["Imported from Markdown", "Import report", "Home: a/b", "Sub", "Sub"]);
    assert_eq!(plan.pages[3].parent.as_ref(), Some(&plan.pages[2].uid));
    let home = from_json(&plan.page_json(2, &Default::default(), &[], &mut new_uid)).unwrap();
    assert_eq!(home.blocks()[0].kind, Kind::Page);
    assert_eq!(home.blocks()[0].data_str("page"), plan.pages[4].uid);
    let names: Vec<&str> = plan.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["My cat.png", "My cat.png", "Missing.txt"]);
    let sub = to_json(&from_json(&plan.page_json(3, &Default::default(), &[], &mut new_uid)).unwrap());
    assert!(sub.contains(&format!("page:{}", plan.pages[2].uid)), "{sub}");
}

#[test]
fn names_of_files() {
    assert_eq!(clean_name("a/b: c?"), "a b c");
    assert_eq!(clean_name("..."), "Untitled");
    assert_eq!(clean_name("con"), "con_");
    assert_eq!(clean_name("Übung 1."), "Übung 1");
}
