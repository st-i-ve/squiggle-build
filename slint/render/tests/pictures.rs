//! Draws real examples. With `RENDER_OUT` set to a folder, the pictures are kept there.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use notes_render::pdf::{News, Reader};
use notes_render::{Order, Picture, Studio, What, draw, mermaid};

fn fonts() {
    mermaid::use_fonts(&[
        include_bytes!("../../ui/fonts/Inter-Regular.ttf"),
        include_bytes!("../../ui/fonts/Inter-Bold.ttf"),
    ]);
}

fn order(what: What, source: &str) -> Order {
    let size = if what == What::Mermaid { 1400 } else { 1800 };
    Order { what, source: source.into(), size, scale: 150, dark: true }
}

fn keep(name: &str, picture: &Picture) {
    assert_eq!(picture.rgba.len(), (picture.w * picture.h * 4) as usize);
    assert!(picture.rgba.chunks(4).any(|p| p[3] > 0), "{name} is empty");
    let Ok(folder) = std::env::var("RENDER_OUT") else { return };
    let _ = std::fs::create_dir_all(&folder);
    let file = std::fs::File::create(format!("{folder}/{name}.png")).unwrap();
    let mut out = png::Encoder::new(file, picture.w, picture.h);
    out.set_color(png::ColorType::Rgb);
    // On the page's own colour. The colours are multiplied already.
    let rgb: Vec<u8> = picture.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    out.write_header().unwrap().write_image_data(&rgb).unwrap();
}

const EQUATIONS: &[(&str, &str)] = &[
    ("quadratic", r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"),
    ("sum", r"\sum_{n=1}^{\infty} \frac{1}{n^2} = \frac{\pi^2}{6}"),
    ("integral", r"\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}"),
    ("matrix", r"A = \begin{pmatrix} a_{11} & \cdots & a_{1n} \\ \vdots & \ddots & \vdots \\ a_{m1} & \cdots & a_{mn} \end{pmatrix}"),
    ("cases", r"f(x) = \begin{cases} x^2 & \text{if } x \ge 0 \\ -x & \text{otherwise} \end{cases}"),
    ("align", r"\begin{aligned} \nabla \cdot \mathbf{E} &= \frac{\rho}{\varepsilon_0} \\ \nabla \times \mathbf{B} &= \mu_0 \mathbf{J} + \mu_0\varepsilon_0 \frac{\partial \mathbf{E}}{\partial t} \end{aligned}"),
    ("delims", r"\left[ \left( \frac{\frac{a}{b}}{\frac{c}{d}} \right)^{2} \middle| \mathcal{L}\{f\} \in \mathbb{R} \right]"),
    ("accents", r"\hat{x} + \vec{v} + \overline{AB} + \underbrace{a+b+c}_{\text{three}} + \widehat{xyz}"),
    ("colour", r"\textcolor{red}{E} = m\color{blue}{c^2}"),
];

#[test]
fn equations() {
    for (name, source) in EQUATIONS {
        let start = Instant::now();
        let picture = draw(&order(What::Equation, source)).unwrap_or_else(|e| panic!("{name}: {e}"));
        println!("TIME equation {name} {:?} {}x{}", start.elapsed(), picture.w, picture.h);
        assert!(picture.baseline > 0.0 && picture.baseline < picture.high, "{name}");
        keep(&format!("tex-{name}"), &picture);
    }
    let inline = draw(&order(What::Inline, r"\frac{a}{b}")).unwrap();
    let block = draw(&order(What::Equation, r"\frac{a}{b}")).unwrap();
    assert!(inline.high < block.high);
}

#[test]
fn broken_equations_say_so() {
    for source in ["", "   ", r"\frac{a}{", r"\nosuchcommand x", "{{{", r"\begin{matrix} a"] {
        let error = draw(&order(What::Equation, source)).unwrap_err();
        println!("ERROR {source:?}: {error}");
        assert!(!error.is_empty());
    }
}

#[test]
fn hostile_equations_end() {
    let deep = |open: &str, close: &str| format!("{}x{}", open.repeat(900), close.repeat(900));
    let sources = [
        deep("{", "}"),
        deep(r"\sqrt{", "}"),
        deep(r"\frac{1}{", "}"),
        r"\def\a{\b\b}\def\b{\a\a}\a".to_string(),
        r"\rule{100000em}{100000em}".to_string(),
        "x".repeat(200_000),
        r"\kern{1e30em}x".to_string(),
    ];
    let (send, receive) = channel();
    let studio = Studio::new(move |order, result| send.send((order, result)).unwrap());
    for source in &sources {
        studio.ask(0, order(What::Equation, source));
        let start = Instant::now();
        let (_, result) = receive.recv_timeout(Duration::from_secs(15)).expect("an answer");
        let said = result.map(|p| (p.w, p.h));
        println!("HOSTILE {}: {said:?} {:?}", &source[..30.min(source.len())], start.elapsed());
    }
}

const DIAGRAMS: &[(&str, &str)] = &[
    ("flow", "flowchart LR\n  A[Start] --> B{Is it ready?}\n  B -->|Yes| C[Ship the release]\n  B -->|No| D[Fix it] --> B\n  subgraph Later\n    C --> E[(Archive)]\n  end"),
    ("sequence", "sequenceDiagram\n  participant A as Alice\n  participant B as Bob\n  A->>B: Hello Bob\n  activate B\n  B-->>A: Hi Alice\n  deactivate B\n  Note over A,B: They talk\n  loop Every day\n    A->>B: Good morning\n  end"),
    ("class", "classDiagram\n  Animal <|-- Duck\n  Animal : +int age\n  Animal : +isMammal()\n  class Duck{\n    +String beakColor\n    +swim()\n  }"),
    ("state", "stateDiagram-v2\n  [*] --> Still\n  Still --> Moving\n  Moving --> Crash\n  Crash --> [*]"),
    ("er", "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  ORDER ||--|{ LINE-ITEM : contains"),
    ("pie", "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85\n  \"Rats\" : 15"),
    ("gantt", "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section Build\n  Editor :a1, 2026-01-01, 30d\n  Files  :after a1, 20d"),
    ("mind", "mindmap\n  root((Notes))\n    Text\n      Headings\n      Lists\n    Tables\n    Files"),
    ("git", "gitGraph\n  commit\n  branch develop\n  commit\n  checkout main\n  merge develop"),
];

#[test]
fn diagrams() {
    fonts();
    for (name, source) in DIAGRAMS {
        let start = Instant::now();
        let picture = draw(&order(What::Mermaid, source)).unwrap_or_else(|e| panic!("{name}: {e}"));
        println!("TIME diagram {name} {:?} {}x{}", start.elapsed(), picture.w, picture.h);
        keep(&format!("mermaid-{name}"), &picture);
    }
    let light = Order { dark: false, ..order(What::Mermaid, DIAGRAMS[0].1) };
    assert_ne!(draw(&light).unwrap().rgba, draw(&order(What::Mermaid, DIAGRAMS[0].1)).unwrap().rgba);
}

#[test]
fn broken_diagrams_say_so() {
    fonts();
    let many: String =
        (0..500).map(|i| format!("  n{i} --> n{}\n  n{i} --> n{}\n", (i * 7) % 500, (i * 13) % 500)).collect();
    let sources = [
        String::new(),
        "this is no diagram".into(),
        "flowchart LR\n  A[\"open".into(),
        format!("flowchart TD\n{many}"),
        format!("flowchart TD\n{}", "subgraph a\n".repeat(500)),
    ];
    let (send, receive) = channel();
    let studio = Studio::new(move |order, result| send.send((order, result)).unwrap());
    for source in &sources {
        studio.ask(0, order(What::Mermaid, source));
        let start = Instant::now();
        let (_, result) = receive.recv_timeout(Duration::from_secs(15)).expect("an answer");
        let said = result.map(|p| (p.w, p.h));
        println!("HOSTILE {:?}: {said:?} {:?}", source.lines().take(2).collect::<Vec<_>>(), start.elapsed());
    }
}

/// A small PDF with as many pages as asked for.
fn sample(pages: usize) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut places = Vec::new();
    let mut object = |out: &mut Vec<u8>, body: String| {
        places.push(out.len());
        let number = places.len();
        out.extend(format!("{number} 0 obj\n{body}\nendobj\n").into_bytes());
    };
    object(&mut out, "<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 4 + i * 2)).collect();
    object(&mut out, format!("<< /Type /Pages /Count {pages} /Kids [{}] >>", kids.join(" ")));
    object(&mut out, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    for i in 0..pages {
        object(&mut out, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + i * 2));
        let text = format!("0.2 0.4 0.9 rg 60 600 200 120 re f 0 g BT /F1 32 Tf 60 760 Td (Page {} of the sample) Tj ET", i + 1);
        object(&mut out, format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()));
    }
    let start = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1).into_bytes());
    for place in &places {
        out.extend(format!("{place:010} 00000 n \n").into_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF", places.len() + 1).into_bytes());
    out
}

fn open(name: &str, bytes: &[u8]) -> (Reader, std::sync::mpsc::Receiver<News>) {
    let path = std::env::temp_dir().join(format!("notes-render-{}-{name}.pdf", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let (send, receive) = channel();
    let reader = Reader::open(path, move |news| {
        let _ = send.send(news);
    });
    (reader, receive)
}

const WAIT: Duration = Duration::from_secs(25);

#[test]
fn pdf_pages() {
    let (reader, news) = open("good", &sample(3));
    let Ok(News::Open(sizes)) = news.recv_timeout(WAIT) else { panic!("does not open") };
    assert_eq!(sizes, vec![(595.0, 842.0); 3]);
    reader.want(vec![(1, 1500), (2, 500)]);
    let start = Instant::now();
    let Ok(News::Page(page, Ok(picture))) = news.recv_timeout(WAIT) else { panic!("no page") };
    println!("TIME pdf page {:?} {}x{}", start.elapsed(), picture.w, picture.h);
    assert_eq!((page, picture.w, picture.h), ((1, 1500), 892, 1263));
    keep("pdf-page", &picture);
    let Ok(News::Page(page, Ok(_))) = news.recv_timeout(WAIT) else { panic!("no second page") };
    assert_eq!(page, (2, 500));
    // Far too large: drawn smaller instead.
    reader.want(vec![(0, 90_000)]);
    let Ok(News::Page(_, Ok(huge))) = news.recv_timeout(WAIT) else { panic!("no huge page") };
    assert!(huge.w <= 8192 && huge.w * huge.h <= 16_100_000);
}

#[test]
fn broken_pdfs_say_so() {
    let good = sample(2);
    let mut holes = good.clone();
    holes.iter_mut().skip(40).step_by(37).for_each(|byte| *byte = b'<');
    for (name, bytes) in
        [("empty", &b""[..]), ("text", b"no pdf at all"), ("half", &good[..good.len() / 2]), ("holes", &holes)]
    {
        let (reader, news) = open(name, bytes);
        match news.recv_timeout(WAIT).expect("an answer") {
            News::Failed(error) => println!("ERROR pdf {name}: {error}"),
            News::Open(sizes) => {
                reader.want(vec![(0, 1000)]);
                let page = news.recv_timeout(WAIT).expect("an answer for the page");
                assert!(matches!(page, News::Page(..) | News::Failed(_)));
                println!("ERROR pdf {name}: opens with {} pages", sizes.len());
            }
            News::Page(..) => panic!("a page nobody asked for"),
        }
    }
    let gone = std::env::temp_dir().join("notes-render-no-such-file.pdf");
    let (send, news) = channel();
    let _reader = Reader::open(gone, move |n| {
        let _ = send.send(n);
    });
    assert!(matches!(news.recv_timeout(WAIT), Ok(News::Failed(_))));
}
