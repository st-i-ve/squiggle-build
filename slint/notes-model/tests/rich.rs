use notes_model::cards::{FileKind, Service, card, file_kind};
use notes_model::{ATOM, Block, Doc, Kind, LINK, Pos, Sel, Text, from_json, link, math_of, to_json};

fn doc(kind: Kind, text: &str) -> Doc {
    Doc::new("t".into(), vec![Block::new(kind, Text::new(text, 0))])
}

fn type_in(doc: &mut Doc, text: &str) {
    for c in text.chars() {
        doc.insert_text(&c.to_string());
        doc.markdown();
    }
}

#[test]
fn typed_equation_in_a_line() {
    let mut d = doc(Kind::P, "");
    type_in(&mut d, "so $x^2$ is");
    let text = &d.blocks()[0].text;
    assert_eq!(text.as_str(), format!("so {ATOM} is"));
    assert_eq!(text.plain(0..text.len()), "so $x^2$ is");
    assert_eq!(d.math_near(0, 3), Some((3, "x^2".into())));
    assert_eq!(d.math_near(0, 6), Some((3, "x^2".into())));
    assert_eq!(d.math_near(0, 1), None);
    // What is typed behind it is plain.
    assert!(text.runs().iter().all(|(r, s)| math_of(*s).is_none() || r.len() == 3));
}

#[test]
fn money_is_no_equation() {
    for text in ["$5 and $6 now", "5$ and 6$ now", "a $ b $ c", "$ "] {
        let mut d = doc(Kind::P, "");
        type_in(&mut d, text);
        assert_eq!(d.blocks()[0].text.as_str(), text);
        assert_eq!(d.blocks()[0].kind, Kind::P);
    }
}

#[test]
fn typed_equation_block() {
    let mut d = doc(Kind::P, "");
    type_in(&mut d, "$$ E = mc^2");
    assert_eq!(d.blocks()[0].kind, Kind::Equation);
    assert_eq!(d.blocks()[0].text.as_str(), "E = mc^2");
    // Undo gives back what was typed.
    d.split();
    assert_eq!(d.blocks()[1].kind, Kind::P);
    let mut d = doc(Kind::P, "");
    type_in(&mut d, "$$a+b$$ ");
    assert_eq!(d.blocks()[0].kind, Kind::Equation);
    assert_eq!(d.blocks()[0].text.as_str(), "a+b");
    d.undo();
    assert_eq!(d.blocks()[0].text.as_str(), "$$a+b$$ ");
}

#[test]
fn equations_survive_saving() {
    let mut d = doc(Kind::P, "ab");
    d.set_sel(Sel::caret(Pos::new(0, 1)));
    d.insert_math(r"\frac{1}{2}").unwrap();
    d.insert_math(r"\frac{1}{2}").unwrap();
    let json = to_json(&d);
    // Older versions show the source.
    assert!(json.contains(r#""t":"$\\frac{1}{2}$""#), "{json}");
    let back = from_json(&json).unwrap();
    assert_eq!(back.blocks()[0].text, d.blocks()[0].text);
    assert_eq!(back.blocks()[0].text.as_str(), format!("a{ATOM}{ATOM}b"));

    let mut e = doc(Kind::Equation, "x\ny");
    e.insert_text("z");
    let back = from_json(&to_json(&e)).unwrap();
    assert_eq!((back.blocks()[0].kind, back.blocks()[0].text.as_str()), (Kind::Equation, "zx\ny"));
}

#[test]
fn equations_change_and_go() {
    let mut d = doc(Kind::P, "ab");
    d.set_sel(Sel { anchor: Pos::new(0, 0), focus: Pos::new(0, 1) });
    d.insert_math("x").unwrap();
    assert_eq!(d.blocks()[0].text.plain(0..4), "$x$b");
    assert!(d.set_math(0, 0, "x").is_none());
    d.set_math(0, 0, "y").unwrap();
    assert_eq!(d.blocks()[0].text.plain(0..4), "$y$b");
    // A link over it leaves the equation alone.
    d.select_all();
    d.style_selection(LINK, link("https://a.example"));
    assert_eq!(d.blocks()[0].text.plain(0..4), "$y$b");
    d.set_math(0, 0, " ").unwrap();
    assert_eq!(d.blocks()[0].text.as_str(), "b");
    d.undo();
    d.set_sel(Sel::caret(Pos::new(0, 0)));
    d.set_kind(Kind::Code);
    assert_eq!(d.blocks()[0].text.as_str(), "$y$b");
}

#[test]
fn cards_by_address() {
    let is = |url: &str, service, title: &str, kind: &str| {
        let card = card(url).unwrap();
        assert_eq!((card.service, card.title.as_str(), card.kind.as_str()), (service, title, kind), "{url}");
    };
    use Service as S;
    is("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=95s", S::YouTube, "Video, from 1:35", "YouTube video");
    is("https://youtu.be/dQw4w9WgXcQ", S::YouTube, "Video", "YouTube video");
    is("https://github.com/slint-ui/slint", S::GitHub, "slint-ui/slint", "GitHub repository");
    is("https://github.com/slint-ui/slint/issues/12?x=1", S::GitHub, "slint-ui/slint #12", "GitHub issue");
    is("https://github.com/a/b/pull/3/files", S::GitHub, "a/b #3", "GitHub pull request");
    is("https://github.com/a/b/blob/main/src/lib.rs#L3", S::GitHub, "lib.rs in a/b", "GitHub file");
    is("https://www.figma.com/design/AbC/My-New-App?node-id=1", S::Figma, "My New App", "Figma design");
    is("https://www.loom.com/share/0123456789abcdef0123456789abcdef", S::Loom, "Loom recording", "Loom video");
    is("https://www.loom.com/share/How-it-works-0123456789abcdef0123456789abcdef", S::Loom, "How it works", "Loom video");
    is("https://docs.google.com/spreadsheets/d/xyz/edit", S::GoogleDrive, "Google spreadsheet", "Google Drive");
    is("https://drive.google.com/drive/folders/xyz", S::GoogleDrive, "Google Drive folder", "Google Drive");
    is("https://en.wikipedia.org/wiki/Alan_Turing", S::Wikipedia, "Alan Turing", "Wikipedia article");
    is("https://example.org/a/b", S::Web, "example.org", "Website");
    // Looks like another site, but is not it.
    is("https://youtube.com@evil.example/watch", S::Web, "evil.example", "Website");
    is("https://notgithub.com/a/b", S::Web, "notgithub.com", "Website");
    is("https://github.com.evil.example/a/b", S::Web, "github.com.evil.example", "Website");
    assert_eq!(card("mailto:a@b.example"), None);
    // Odd input does not panic.
    for odd in ["https://", "https:///", "https://?", "https://x.com/%", "https://figma.com/file/a/%e2%82", "https://github.com/a/b/commit/é"] {
        card(odd);
    }
}

#[test]
fn files_by_name() {
    assert_eq!(file_kind("a.PDF"), FileKind::Pdf);
    assert_eq!(file_kind("song.mp3"), FileKind::Audio);
    assert_eq!(file_kind("a.b.mkv"), FileKind::Video);
    assert_eq!(file_kind("pdf"), FileKind::Other);
}
