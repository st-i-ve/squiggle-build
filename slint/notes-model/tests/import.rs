//! Small made-up exports in Notion's layout, and two real public ones.

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use notes_model::Kind;
use notes_model::import::{Export, Kind as From, Plan, Stored, blocks_from_markdown};
use serde_json::Value;

const ID: [&str; 6] = [
    "1580080aa5a380d1b0c7c2f979343d01",
    "1580080aa5a380d1b0c7c2f979343d02",
    "1580080aa5a380d1b0c7c2f979343d03",
    "1580080aa5a380d1b0c7c2f979343d04",
    "1580080aa5a380d1b0c7c2f979343d05",
    "1580080aa5a380d1b0c7c2f979343d06",
];

fn crc(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

fn zip(files: &[(&str, &[u8])], pack: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut list = Vec::new();
    for (name, bytes) in files {
        let offset = out.len() as u32;
        let body = if pack {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(bytes).unwrap();
            encoder.finish().unwrap()
        } else {
            bytes.to_vec()
        };
        let mut head = Vec::new();
        head.extend(20u16.to_le_bytes());
        head.extend(0u16.to_le_bytes());
        head.extend(if pack { 8u16 } else { 0 }.to_le_bytes());
        head.extend([0; 4]);
        head.extend(crc(bytes).to_le_bytes());
        head.extend((body.len() as u32).to_le_bytes());
        head.extend((bytes.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(&body);
        list.extend(b"PK\x01\x02");
        list.extend(20u16.to_le_bytes());
        list.extend(&head);
        list.extend([0; 10]);
        list.extend(offset.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0; 2]);
    out
}

fn open(bytes: Vec<u8>) -> (Export, Plan) {
    let mut export = Export::open(Box::new(Cursor::new(bytes))).unwrap();
    let mut count = 0;
    let mut uid = || {
        count += 1;
        format!("{count:032x}")
    };
    let plan = export.plan(&mut uid, &mut |_, _| true).unwrap();
    (export, plan)
}

fn plan(files: &[(&str, &str)]) -> Plan {
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, text)| (*name, text.as_bytes())).collect();
    open(zip(&files, true)).1
}

fn page(id: &str, title: &str, header: &str, body: &str) -> String {
    format!(
        "<html><head><title>{title}</title><style>p {{ color: red }}</style></head><body>\
         <article id=\"{id}\" class=\"page sans\"><header><h1 class=\"page-title\">{title}</h1>\
         <p class=\"page-description\"></p>{header}</header><div class=\"page-body\">{body}</div>\
         </article></body></html>"
    )
}

/// The page file as JSON, with every file stored as "n.png".
fn json(plan: &Plan, title: &str) -> Value {
    let at = plan.pages.iter().position(|page| page.title == title).expect(title);
    let stored: HashMap<usize, Stored> = (0..plan.files.len())
        .map(|i| {
            let picture = plan.files[i].picture.then_some((4, 3));
            (i, Stored { file: format!("{i}.bin"), size: 7, picture })
        })
        .collect();
    let text = plan.page_json(at, &stored, &[], &mut || "f".repeat(32));
    let doc = notes_model::from_json(&text).unwrap();
    assert!(doc.blocks().iter().all(|block| block.kind != Kind::Unknown), "{text}");
    serde_json::from_str(&text).unwrap()
}

/// One line for each block: depth, type and text.
fn lines(page: &Value) -> Vec<String> {
    page["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| {
            let spans = block["text"].as_array().cloned().unwrap_or_default();
            let text: String = spans.iter().map(|span| span["t"].as_str().unwrap()).collect();
            let depth = block["depth"].as_u64().unwrap_or(0);
            format!("{depth} {} {text}", block["type"].as_str().unwrap()).trim_end().to_string()
        })
        .collect()
}

fn one_page(body: &str) -> (Plan, Value) {
    let name = format!("Export-0123456789-0123456789-0123456789/Page {}.html", ID[0]);
    let plan = plan(&[(&name, &page(ID[0], "Page", "", body))]);
    let value = json(&plan, "Page");
    (plan, value)
}

#[test]
fn blocks_of_a_page() {
    let (_, page) = one_page(
        "<h1 id=\"a\">One</h1><h2>Two</h2><h3>Three</h3>\
         <p>Outer<div class=\"indented\"><p>Inner<br/>second</p></div></p><p></p>\
         <ul class=\"bulleted-list\"><li>A<ul class=\"bulleted-list\"><li>B</li></ul></li></ul>\
         <ol class=\"numbered-list\"><li>C</li></ol>\
         <ul class=\"to-do-list\"><li><div class=\"checkbox checkbox-on\"></div> \
         <span class=\"to-do-children-checked\">Done</span><div class=\"indented\"><p>more</p></div></li></ul>\
         <ul class=\"toggle\"><li><details><summary>T</summary><p>in it</p></details></li></ul>\
         <blockquote>Quote<p>goes on</p><ul class=\"bulleted-list\"><li>point</li></ul></blockquote>\
         <figure class=\"block-color-gray_background callout\"><div><span class=\"icon\">💡</span></div>\
         <div style=\"width:100%\"><p>Idea</p><p>more</p></div></figure>\
         <pre class=\"code\"><code class=\"language-Rust\">fn a() {\n    b &lt; c\n}</code></pre><hr/>",
    );
    assert_eq!(
        lines(&page),
        [
            "0 h1 One", "0 h2 Two", "0 h3 Three", "0 p Outer", "1 p Inner", "1 p second", "0 p",
            "0 bullet A", "1 bullet B", "0 numbered C", "0 todo Done", "1 p more", "0 toggle T",
            "1 p in it", "0 quote Quote\ngoes on", "1 bullet point", "0 callout Idea\nmore",
            "0 code fn a() {\n    b < c\n}", "0 divider",
        ]
    );
    let blocks = &page["blocks"];
    assert_eq!(blocks[10]["done"], true);
    assert_eq!(blocks[12]["closed"], true);
    assert_eq!(blocks[16]["data"]["icon"], "lightbulb");
    assert_eq!(blocks[17]["data"]["lang"], "rust");
}

#[test]
fn looks_and_links() {
    let (plan, page) = one_page(
        "<p class=\"block-color-red\">a<strong>b<em>c</em></strong><del>d</del><code>e</code>\
         <span style=\"border-bottom:0.05em solid\">f</span>\
         <mark class=\"highlight-teal_background\">g</mark><a href=\"https://example.com/x\">h</a>\
         <br/><strong>i</strong> <a href=\"gone.html\">j</a></p>",
    );
    let spans = page["blocks"][0]["text"].as_array().unwrap();
    let find = |text: &str| spans.iter().find(|span| span["t"] == text).expect(text);
    assert_eq!((&find("a")["ink"], &find("c")["i"], &find("c")["b"]), (&"red".into(), &true.into(), &true.into()));
    assert_eq!((&find("d")["s"], &find("e")["code"], &find("f")["u"]), (&true.into(), &true.into(), &true.into()));
    assert_eq!(find("g")["mark"], "green");
    assert_eq!(find("h")["link"], "https://example.com/x");
    // Notion's extra line break is gone, and a dead link stays readable.
    assert_eq!(lines(&page), ["0 p abcdefghi j (gone.html)"]);
    assert_eq!(plan.counts.changed, 1);
}

#[test]
fn what_has_no_block_stays_as_text_and_is_counted() {
    let (plan, page) = one_page(
        "<figure class=\"equation\"><style>x</style><span class=\"katex\"><math><annotation>a^2</annotation></math>\
         <span class=\"katex-html\">a2</span></span></figure>\
         <div class=\"column-list\"><div class=\"column\"><p>left</p></div><div class=\"column\"><p>right</p></div></div>\
         <futuristic class=\"new-block\"><p>From next year</p></futuristic>\
         <figure class=\"image\"><img src=\"https://example.com/a.png\"/><figcaption>Cat</figcaption></figure>\
         <table class=\"simple-table\"><tbody><tr><th>H</th><th>I</th></tr><tr><td>1</td><td><strong>2</strong></td></tr></tbody></table>",
    );
    assert_eq!(
        lines(&page),
        ["0 code a^2", "0 p left", "0 p right", "0 p From next year", "0 bookmark", "0 p Cat", "0 table"]
    );
    assert_eq!(page["blocks"][6]["data"]["rows"][1]["cells"][1], "2");
    assert_eq!(page["blocks"][6]["data"]["header"], true);
    assert_eq!(plan.counts.changed, 4);
    let col = |i: usize| (page["blocks"][i]["col"]["row"].clone(), page["blocks"][i]["col"]["at"].as_u64());
    assert_eq!((col(1).0 == col(2).0, col(1).1, col(2).1, col(3).1), (true, Some(0), Some(1), None));
    let report = lines(&json(&plan, "Import report")).join("\n");
    for word in ["Equations", "futuristic new-block", "example.com/a.png", "simple tables"] {
        assert!(report.contains(word), "{word}: {report}");
    }
}

#[test]
fn nested_pages_files_and_links_between_them() {
    let folder = format!("Home {}", ID[0]);
    // The second level has a folder without the id.
    let home = page(
        ID[0],
        "Home with a very long title that Notion cuts in the file name",
        "<div class=\"page-header-icon\"><span class=\"icon\">🚀</span></div>",
        &format!(
            "<figure class=\"link-to-page\"><a href=\"Home%20{0}/Sub%20{1}.html\"><span class=\"icon\">🏠</span>Sub</a></figure>\
             <p>See <a href=\"Home%20{0}/Sub%20{1}.html\">that</a> and \
             <a href=\"https://www.notion.so/Sub-{1}?pvs=4\">this</a></p>\
             <figure class=\"image\"><img src=\"Home%20{0}/cat%20one.png\"/></figure>\
             <figure><div class=\"source\"><a href=\"Home%20{0}/paper.pdf\">paper.pdf</a></div></figure>",
            ID[0], ID[1]
        ),
    );
    let files = [
        (format!("{folder}.html"), home),
        (format!("{folder}/Sub {}.html", ID[1]), page(ID[1], "Sub", "", "<p>x</p>")),
        (format!("{folder}/Sub/Deep {}.html", ID[2]), page(ID[2], "Deep", "", "<p>y</p>")),
        (format!("{folder}/cat one.png"), "png".to_string()),
        (format!("{folder}/paper.pdf"), "pdf".to_string()),
        (format!("{folder}/lost.txt"), "nobody links here".to_string()),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let plan = plan(&files);
    let titles: Vec<&str> = plan.pages.iter().map(|page| page.title.as_str()).collect();
    let long = "Home with a very long title that Notion cuts in the file name";
    assert_eq!(titles, ["Imported from Notion", "Import report", long, "Sub", "Deep"]);
    let parents: Vec<Option<&str>> = plan
        .pages
        .iter()
        .map(|page| {
            let parent = page.parent.as_ref()?;
            plan.pages.iter().find(|p| p.uid == *parent).map(|p| p.title.as_str())
        })
        .collect();
    let root = Some("Imported from Notion");
    assert_eq!(parents, [None, root, root, Some(long), Some("Sub")]);
    assert_eq!(plan.pages[2].icon.as_deref(), Some("🚀"));

    let page = json(&plan, long);
    let sub = &plan.pages[3].uid;
    assert_eq!(lines(&page), ["0 page", "0 p See that and this", "0 image", "0 file"]);
    assert_eq!(page["blocks"][0]["data"]["page"], **sub);
    assert_eq!(page["blocks"][1]["text"][1]["link"], format!("page:{sub}"));
    assert_eq!(page["blocks"][1]["text"][3]["link"], format!("page:{sub}"));
    assert_eq!(page["blocks"][2]["data"]["name"], "cat one.png");
    assert_eq!(page["blocks"][2]["data"]["w"], 4);
    assert_eq!(page["blocks"][3]["data"]["size"], 7);
    assert_eq!(plan.counts.files, 3);
    let report = json(&plan, "Import report");
    assert_eq!(report["blocks"].as_array().unwrap().last().unwrap()["data"]["name"], "lost.txt");
}

fn props(tag: &str, more: &str) -> String {
    format!(
        "<table class=\"properties\"><tbody>\
         <tr class=\"property-row property-row-multi_select\"><th>Tags</th><td><span class=\"selected-value select-value-color-pink\">{tag}</span></td></tr>\
         <tr class=\"property-row property-row-number\"><th>Price</th><td>$1,234.56</td></tr>\
         <tr class=\"property-row property-row-date\"><th>Due</th><td><time>@March 1, 2024 9:30 AM</time></td></tr>\
         <tr class=\"property-row property-row-created_time\"><th>Made</th><td><time>@January 2, 1970 12:01 AM</time></td></tr>\
         <tr class=\"property-row property-row-url\"><th>Web</th><td><a href=\"https://example.com\">https://example.com</a></td></tr>\
         {more}</tbody></table>"
    )
}

fn table_page() -> Vec<(String, String)> {
    let folder = format!("Tasks {}", ID[0]);
    let table = format!(
        "<div class=\"collection-content\"><h4 class=\"collection-title\">Tasks</h4><table class=\"collection-content\">\
         <thead><tr><th><span class=\"icon property-icon\"><svg class=\"typesTitle\"></svg></span>Name</th>\
         <th><svg class=\"typesStatus\"></svg>State</th><th><svg class=\"typesCheckbox\"></svg>Ok</th></tr></thead><tbody>\
         <tr><td class=\"cell-title\"><a href=\"Tasks%20{0}/First%20{1}.html\">First</a></td>\
         <td><span class=\"status-value select-value-color-green\"><div class=\"status-dot\"></div>Open</span></td>\
         <td><div class=\"checkbox checkbox-on\"></div></td></tr>\
         <tr><td class=\"cell-title\"><a href=\"Tasks%20{0}/Second%20{2}.html\">Second</a></td><td></td>\
         <td><div class=\"checkbox checkbox-off\"></div></td></tr></tbody></table></div>",
        ID[0], ID[1], ID[2]
    );
    let relation = format!(
        "<tr class=\"property-row property-row-relation\"><th>After</th><td><a href=\"First%20{}.html\">First</a></td></tr>",
        ID[1]
    );
    vec![
        (format!("{folder}.html"), page(ID[0], "Tasks", "", &table)),
        (format!("{folder}/First {}.html", ID[1]), page(ID[1], "First", &props("red", ""), "<p>Text</p>")),
        (format!("{folder}/Second {}.html", ID[2]), page(ID[2], "Second", &props("blue", &relation), "")),
        // The view hides this one.
        (format!("{folder}/Third {}.html", ID[3]), page(ID[3], "Third", &props("red", ""), "")),
    ]
}

fn cell<'a>(data: &'a Value, row: usize, name: &str) -> &'a Value {
    let columns = data["properties"].as_array().unwrap();
    let column = columns.iter().find(|column| column["name"] == name).expect(name);
    &data["rows"][row]["cells"][column["id"].to_string()]
}

fn kind<'a>(data: &'a Value, name: &str) -> &'a str {
    let columns = data["properties"].as_array().unwrap();
    columns.iter().find(|column| column["name"] == name).expect(name)["type"].as_str().unwrap()
}

#[test]
fn database_as_html() {
    let files = table_page();
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let plan = plan(&files);
    assert_eq!((plan.counts.pages, plan.counts.databases, plan.counts.plain_rows), (2, 1, 2));
    let page = json(&plan, "Tasks");
    assert_eq!(lines(&page), ["0 database"]);
    let data = &page["blocks"][0]["data"];
    let rows = data["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(cell(data, 2, "Name"), "Third");
    assert_eq!(cell(data, 0, "Ok"), true);
    assert_eq!((kind(data, "State"), kind(data, "Tags"), kind(data, "Web")), ("status", "multi-select", "link"));
    assert_eq!(cell(data, 1, "Price ($)"), 1234.56);
    assert_eq!(cell(data, 1, "Due"), "2024-03-01");
    assert_eq!(cell(data, 1, "Due (full)"), "March 1, 2024 9:30 AM");
    assert_eq!(kind(data, "Made"), "created-time");
    assert_eq!(rows[0]["created"], (24 * 60 + 1) * 60_000);
    let first = &plan.pages.iter().find(|page| page.title == "First").unwrap().uid;
    assert_eq!(rows[0]["page"], **first);
    assert!(rows[1]["page"].is_null());
    assert_eq!(kind(data, "After"), "page");
    assert_eq!(cell(data, 1, "After")[0], **first);
    assert_eq!(lines(&json(&plan, "First")), ["0 p Text"]);
}

#[test]
fn database_as_csv() {
    let files = [
        (format!("Home {}.md", ID[0]), format!("# Home\n\nBefore\n\n[Tasks](Home%20{0}/Tasks%20{1}.csv)\n\nAfter", ID[0], ID[1])),
        (format!("Home {}/Tasks {}.csv", ID[0], ID[1]), "\u{feff}Name,Done\nFirst,Yes\nSecond,No\n".into()),
        (
            format!("Home {}/Tasks {}_all.csv", ID[0], ID[1]),
            "\u{feff}Name,Done,Kind,Note\nFirst,Yes,a,\"x, y\nz\"\nSecond,No,b,\nThird,No,a,\nFourth,No,b,hm\n".into(),
        ),
        (
            format!("Home {}/Tasks {}/First {}.md", ID[0], ID[1], ID[2]),
            "# First\n\nDone: Yes\nKind: a\nNote: x, y\nz\n\nIts own text\n".into(),
        ),
        (format!("Home {}/Tasks {}/Second {}.md", ID[0], ID[1], ID[3]), "# Second\n\nDone: No\nKind: b\n".into()),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let plan = plan(&files);
    assert_eq!((plan.counts.pages, plan.counts.databases, plan.counts.plain_rows), (2, 1, 1));
    let page = json(&plan, "Home");
    assert_eq!(lines(&page), ["0 p Before", "0 database", "0 p After"]);
    let data = &page["blocks"][1]["data"];
    assert_eq!((kind(data, "Done"), kind(data, "Kind"), kind(data, "Note")), ("checkbox", "select", "text"));
    assert_eq!(cell(data, 0, "Note"), "x, y\nz");
    assert_eq!(data["rows"].as_array().unwrap().len(), 4);
    assert!(data["rows"][0]["page"].is_string());
    assert_eq!(lines(&json(&plan, "First")), ["0 p Its own text"]);
}

#[test]
fn markdown() {
    let text = "Text **bold** and *it* `co*de` ~~no~~ [web](https://example.com) a\\*b snake_case_name\n\n\
        # Head\n- a\n    - b\n        1. c\n- [x]  done\n- [ ]  open\n> q\n> r\n\n---\n```rust\nlet a = 1;\n\n  b\n```\n\
        <aside>\n💡 Idea\n\nmore\n</aside>\n\n| A | B |\n| --- | --- |\n| 1 | x\\|y |\n\n$$\na^2\n$$\n***both***";
    let mut count = 0;
    let blocks = blocks_from_markdown(text, &mut || {
        count += 1;
        count.to_string()
    });
    let page = serde_json::json!({ "title": "", "blocks": blocks });
    assert_eq!(
        lines(&page),
        [
            "0 p Text bold and it co*de no web a*b snake_case_name", "0 h1 Head", "0 bullet a", "1 bullet b",
            "2 numbered c", "0 todo done", "0 todo open", "0 quote q\nr", "0 divider",
            "0 code let a = 1;\n\n  b", "0 callout Idea\nmore", "0 table", "0 code a^2", "0 p both",
        ]
    );
    let spans = &blocks[0]["text"];
    assert_eq!((&spans[1]["b"], &spans[3]["i"], &spans[5]["code"]), (&true.into(), &true.into(), &true.into()));
    assert_eq!(blocks[11]["data"]["rows"][1]["cells"][1], "x|y");
    assert_eq!((&blocks[13]["text"][0]["b"], &blocks[13]["text"][0]["i"]), (&true.into(), &true.into()));
}

/// A page and a database of one name share a folder, as in Notion's own "Tasks" template.
#[test]
fn rows_beside_a_page_of_the_same_name() {
    let long = "Add a simple encryption\n\nto the app";
    let files = [
        (format!("Tasks {}.md", ID[0]), format!("# Tasks\n\n[Tasks](Tasks%20{}.csv)\n\nfilters:", ID[1])),
        (
            format!("Tasks {}_all.csv", ID[1]),
            format!(
                "\u{feff}Task name,Status,Due\nCall  them,Done,\"January 5, 2025\"\n\"{long}\",In progress,\n\
                 https://example.com/a,Done,\"January 7, 2025\"\n,In progress,\n"
            ),
        ),
        (format!("Tasks {}.csv", ID[1]), "\u{feff}Task name,Status\nCall  them,Done\n".into()),
        (format!("Tasks/Call them {}.md", ID[2]), "# Call them\n\nStatus: Done\nDue: January 5, 2025\n\nText\n".into()),
        (format!("Tasks/Add a {}.md", ID[3]), format!("# {long}\n\nStatus: In progress\n\nMore\n")),
        (
            format!("Tasks/A page {}.md", ID[4]),
            "# A page about it\n\nStatus: Done\nDue: January 7, 2025\n\nWeb\n".into(),
        ),
        (format!("Tasks/Notes {}.md", ID[5]), "# Notes\n\nNot a task\n".into()),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let plan = plan(&files);
    let page = json(&plan, "Tasks");
    assert_eq!(lines(&page), ["0 database", "0 p filters:"]);
    let data = &page["blocks"][0]["data"];
    assert_eq!(data["rows"].as_array().unwrap().len(), 4);
    for (row, text) in ["Text", "More", "Web"].iter().enumerate() {
        let uid = data["rows"][row]["page"].as_str().unwrap();
        let page = plan.pages.iter().find(|page| page.uid == uid).unwrap();
        assert_eq!(lines(&json(&plan, &page.title)), [format!("0 p {text}")]);
    }
    assert!(data["rows"][3]["page"].is_null());
    assert!(plan.pages.iter().any(|page| page.title == "Add a simple encryption to the app"));
    // A page that is no task stays with the page.
    let at = |title: &str| plan.pages.iter().find(|page| page.title == title).unwrap();
    assert_eq!(at("Notes").parent.as_ref(), Some(&at("Tasks").uid));
    let views: Vec<&str> =
        data["views"].as_array().unwrap().iter().map(|view| view["type"].as_str().unwrap()).collect();
    assert_eq!(views, ["table", "board", "list", "calendar"]);
    assert_eq!(kind(data, "Status"), "status");
}

#[test]
fn what_notion_writes_over_several_lines() {
    let text = "- **One\n    \n    two:** three\n\n**a****b** ** c**\n\n****\n\n<u>**Q</u>\n\nr** s\n\n\
        | A | B |\n| --- | --- |\n| **1** | x,\n\ny |\n| [w](https://example.com) | <u>z</u> |\n\n\
        <aside>\n💡 Idea\n\n- **in**\n- it\n\n</aside>\n\n<aside>\n## Head\nkey\n</aside>\n\n[****](https://example.com)\n\n2 ** 3";
    let (name, text) = (format!("Page {}.md", ID[0]), format!("# Page\n\n{text}\n"));
    let page = json(&plan(&[(&name, &text)]), "Page");
    let blocks = &page["blocks"];
    assert_eq!(
        lines(&page),
        [
            "0 bullet One", "1 p two: three", "0 p ab  c", "0 p", "0 p Q", "0 p r s", "0 table",
            "0 callout Idea", "1 bullet in", "1 bullet it", "0 callout Head\nkey", "0 p https://example.com", "0 p 2 ** 3",
        ]
    );
    let on = |block: usize, span: usize, look: &str| blocks[block]["text"][span][look] == true;
    assert!(on(0, 0, "b") && on(1, 0, "b") && !on(1, 1, "b") && on(4, 0, "b") && on(4, 0, "u"));
    let rows = &blocks[6]["data"]["rows"];
    assert_eq!((&rows[1]["cells"][0], &rows[1]["cells"][1]), (&"1".into(), &"x,\ny".into()));
    assert_eq!((&rows[2]["cells"][0], &rows[2]["cells"][1]), (&"w (https://example.com)".into(), &"z".into()));
}

#[test]
fn own_pictures_as_icons() {
    let icon = |src: &str| format!("<div class=\"page-header-icon\"><img class=\"icon\" src=\"{src}\"/></div>");
    let one = page(ID[0], "One", &icon(&format!("One%20{}/logo.png", ID[0])), "<p>a</p>");
    let two = page(ID[1], "Two", &icon("https://www.notion.so/icons/rocket_blue.svg"), "<p>b</p>");
    let files = [
        (format!("One {}.html", ID[0]), one),
        (format!("One {}/logo.png", ID[0]), "not looked at here".into()),
        (format!("Two {}.html", ID[1]), two),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut plan = plan(&files);
    let icon = |plan: &Plan, title: &str| plan.pages.iter().find(|p| p.title == title).unwrap().icon.clone();
    let at = plan.files.iter().position(|file| file.name == "logo.png" && file.picture).unwrap();
    assert_eq!(plan.files.len(), 1);
    let kept = Stored { file: "ab12.png".into(), size: 1, picture: Some((8, 8)) };
    plan.settle_icons(&HashMap::from([(at, kept)]));
    assert_eq!(icon(&plan, "One").as_deref(), Some("picture:ab12.png"));
    assert_eq!(icon(&plan, "Two").as_deref(), Some("rocket#blue"));
    plan.settle_icons(&HashMap::new());
    assert_eq!(icon(&plan, "One").as_deref(), Some("picture:ab12.png"));
}

#[test]
fn zips_in_zips() {
    let name = format!("Export-0123456789-0123456789-0123456789/Page {}.html", ID[0]);
    let html = page(ID[0], "Page", "", "<p>hello</p>");
    for packed in [false, true] {
        let inner = zip(&[(&name, html.as_bytes())], !packed);
        let (_, plan) = open(zip(&[("Export-1-Part-1.zip", &inner)], packed));
        assert_eq!(lines(&json(&plan, "Page")), ["0 p hello"]);
    }
}

#[test]
fn bad_zips() {
    let open = |bytes: Vec<u8>| Export::open(Box::new(Cursor::new(bytes)));
    assert!(open(Vec::new()).is_err());
    assert!(open(b"not a zip at all, only some text".to_vec()).is_err());
    assert!(open(zip(&[("picture.png", b"x")], true)).is_err());
    let name = format!("Page {}.md", ID[0]);
    let good = zip(&[(&name, b"# Page\n\nhello")], true);
    // However it is cut off, it gives an error or a plan, and never a crash.
    for end in 0..good.len() {
        if let Ok(mut export) = open(good[..end].to_vec()) {
            let _ = export.plan(&mut || "0".repeat(32), &mut |_, _| true);
        }
    }
    for at in 0..good.len() {
        let mut bytes = good.clone();
        bytes[at] ^= 0xff;
        if let Ok(mut export) = open(bytes) {
            let _ = export.plan(&mut || "0".repeat(32), &mut |_, _| true);
        }
    }
}

#[test]
fn paths_outside_are_refused_and_named() {
    let name = format!("Page {}.md", ID[0]);
    let files: [(&str, &[u8]); 4] =
        [(&name, b"# Page"), ("../evil.txt", b"x"), ("/etc/evil", b"x"), ("C:\\evil.exe", b"x")];
    let (_, plan) = open(zip(&files, false));
    assert_eq!(plan.counts.files, 0);
    assert_eq!(plan.notes[0].count, 3);
}

#[test]
fn stops_when_asked() {
    let name = format!("Page {}.md", ID[0]);
    let mut export = Export::open(Box::new(Cursor::new(zip(&[(&name, b"# Page")], true)))).unwrap();
    assert!(export.plan(&mut || "0".repeat(32), &mut |_, _| false).is_err());
}

#[test]
fn real_html_export() {
    let (mut export, plan) = open(include_bytes!("data/notion-html.zip").to_vec());
    assert_eq!((plan.counts.pages, plan.counts.files), (4, 5));
    for page in &plan.pages {
        json(&plan, &page.title);
    }
    for (i, file) in plan.files.iter().enumerate() {
        let mut bytes = Vec::new();
        export.file(file.entry).unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len() as u64, plan.files[i].size);
    }
    // All five were found through their links, also those with odd names.
    let attachments = lines(&json(&plan, "Attachment Tests"));
    assert_eq!(attachments.iter().filter(|line| *line == "0 image").count(), 5, "{attachments:?}");
    let blocks = lines(&json(&plan, "Block Reference"));
    for line in [
        "0 h1 A Toggle Heading 1", "3 p With a hidden text block.", "0 todo This is a todo-list item.",
        "0 toggle This is a toggle-list item…", "1 p …with hidden content!", "2 bullet bullet icon levels.",
        "2 numbered ordinal levels.", "0 quote This is a quote block.",
        "0 callout This is a callout block with an emoji icon…\nwith a nested text block.", "0 bookmark",
    ] {
        assert!(blocks.iter().any(|block| block == line), "{line}: {blocks:#?}");
    }
}

#[test]
fn real_markdown_export() {
    let (_, plan) = open(include_bytes!("data/notion-markdown.zip").to_vec());
    let habit = json(&plan, "Habit Tracker");
    let data = &habit["blocks"][0]["data"];
    assert_eq!((kind(data, "Ran today"), kind(data, "Date")), ("checkbox", "title"));
    let rows = data["rows"].as_array().unwrap();
    assert!(rows.len() >= 268, "{}", rows.len());
    assert_eq!(plan.counts.databases, 1);
    assert_eq!(plan.counts.pages + plan.counts.plain_rows, 278 + 1, "{:?}", plan.counts);
    assert!(lines(&json(&plan, "Project Planner")).contains(&"0 todo Prepare a submission or publish the book".into()));
}

// ---- other apps ----

/// Writes the files into a folder of its own, reads them as `kind` and removes them again.
fn from_disk(name: &str, kind: From, files: &[(&str, &[u8])], packed: Option<&str>) -> (Plan, Vec<String>) {
    let folder = std::env::temp_dir().join(format!("notes-import-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut path = folder.clone();
    if let Some(file) = packed {
        path = folder.join(file);
        std::fs::write(&path, zip(files, true)).unwrap();
    } else {
        for (file, bytes) in files {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    }
    let mut export = Export::open_path(kind, &path).unwrap();
    let mut count = 0;
    let mut uid = || {
        count += 1;
        format!("{count:032x}")
    };
    let plan = export.plan(&mut uid, &mut |_, _| true).unwrap();
    // Every file can be read.
    let sizes = plan.files.iter().map(|file| {
        let size = std::io::copy(&mut export.file(file.entry).unwrap(), &mut std::io::sink()).unwrap();
        assert_eq!(size, file.size);
        file.name.clone()
    });
    let names = sizes.collect();
    std::fs::remove_dir_all(&folder).unwrap();
    (plan, names)
}

#[test]
fn obsidian_vault() {
    let (plan, files) = from_disk(
        "obsidian",
        From::Obsidian,
        &[
            (".obsidian/app.json", b"{}"),
            ("Home.md", b"---\ntags: [start]\nyear: 2024\n---\n# Home\nSee [[Plan|the plan]] and [[Missing]] #work\n\n![[pic.png|200]]\n\n> [!tip] Good\n> - one\n>   - two\n\n[[Notes/Plan#Part]]"),
            ("Notes/Plan.md", b"- a\n\t- b\n\t\t- c\n- d\n\n==marked== text\nnext line"),
            ("Notes/files/pic.png", b"not a real picture"),
        ],
        None,
    );
    assert_eq!(files, ["pic.png"]);
    let home = json(&plan, "Home");
    assert_eq!(
        lines(&home),
        ["0 p See the plan and Missing #work", "0 image",
         "0 callout Good", "1 bullet one", "2 bullet two", "0 p Notes/Plan#Part"]
    );
    assert_eq!(home["tags"], serde_json::json!(["start", "work"]));
    assert_eq!(home["props"][0]["value"], "2024");
    let plan_uid = &plan.pages.iter().find(|page| page.title == "Plan").unwrap().uid;
    assert_eq!(home["blocks"][0]["text"][1]["link"], format!("page:{plan_uid}"));
    assert_eq!(
        lines(&json(&plan, "Plan")),
        ["0 bullet a", "1 bullet b", "2 bullet c", "0 bullet d", "0 p marked text", "0 p next line"]
    );
    // The folder became a page that holds the note.
    let group = plan.pages.iter().find(|page| page.title == "Notes").unwrap();
    assert_eq!(plan.pages.iter().find(|page| page.title == "Plan").unwrap().parent.as_ref(), Some(&group.uid));
}

#[test]
fn any_markdown() {
    let text = "Title\n===\n\nOne line\ngoes on  \nand breaks\n\n1. a\n   more\n   - b\n2. c\n\n    code\n\n~~~rust\nfn a() {}\n~~~\n\n[x][home] <https://a.example> https://b.example/c.\n\n[home]: https://home.example\n\n> quote\n> goes on\n\n<p align=\"center\"><b>bold</b> <img src=\"a.png\"></p>\n\nA <u>line</u>\n\n* * *\nx | y\n--|--\n1 | 2\n";
    let (plan, files) = from_disk("markdown", From::Markdown, &[("a.md", text.as_bytes()), ("a.png", b"x")], None);
    assert_eq!(files, ["a.png"]);
    let page = json(&plan, "a");
    assert_eq!(
        lines(&page)[..11],
        ["0 h1 Title", "0 p One line goes on", "0 p and breaks", "0 numbered a more", "1 bullet b",
         "0 numbered c", "1 p code", "0 code fn a() {}", "0 p x https://a.example https://b.example/c.",
         "0 quote quote\ngoes on", "0 p bold"]
    );
    let text = page.to_string();
    for part in ["https://home.example", "\"link\":\"https://b.example/c\"", "\"table\"", "\"divider\"", "\"u\":true"] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[test]
fn any_html() {
    let html = "<!DOCTYPE html><html><head><title>My page</title><style>x{}</style></head><body><header><h1>My page</h1></header>\n<p>One\n  <b>two </b> three<p>four <a href=\"b.html\">other</a>\n<ul><li>x<li>y<ul><li>z</ul></ul><img src=\"data:image/png;base64,aGVsbG8=\"><table><tr><th>A<th>B<tr><td>1<td>2</table>&eacute;</body></html>";
    let (plan, files) =
        from_disk("html", From::Html, &[("a.html", html.as_bytes()), ("b.html", b"<p>Hi")], Some("site.zip"));
    assert_eq!(files, ["Picture.png"]);
    let page = json(&plan, "My page");
    assert_eq!(
        lines(&page)[..6],
        ["0 p One two three", "0 p four other", "0 bullet x", "0 bullet y", "1 bullet z",
         "0 image"]
    );
    assert!(page.to_string().contains("page:"));
}

#[test]
fn bear_backup() {
    let (plan, files) = from_disk(
        "bear",
        From::Bear,
        &[
            ("Backup/Trip.textbundle/text.md", b"# Trip to Rome\n#travel/italy\n![](assets/a%20b.png)<!-- {\"width\":300} -->"),
            ("Backup/Trip.textbundle/info.json", b"{}"),
            ("Backup/Trip.textbundle/assets/a b.png", b"x"),
        ],
        Some("Backup.bear2bk"),
    );
    assert_eq!(files, ["a b.png"]);
    let page = json(&plan, "Trip to Rome");
    assert_eq!(lines(&page), ["0 p #travel/italy", "0 image"]);
    assert_eq!(page["tags"][0], "travel/italy");
    assert_eq!(plan.counts.pages, 1);
}

#[test]
fn word_file() {
    let document = r#"<w:document><w:body>
        <w:p><w:pPr><w:pStyle w:val="U1"/></w:pPr><w:r><w:t>Head</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">Some </w:t></w:r><w:r><w:rPr><w:b/><w:i w:val="0"/></w:rPr><w:t>bold</w:t></w:r>
          <w:hyperlink r:id="r1"><w:r><w:t>link</w:t></w:r></w:hyperlink><w:r><w:footnoteReference w:id="2"/></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>
        <w:p><w:r><w:drawing><a:blip r:embed="r2"/></w:drawing></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl>
        <w:sectPr/></w:body></w:document>"#;
    let docx = zip(
        &[
            ("word/document.xml", document.as_bytes()),
            ("word/styles.xml", br#"<w:styles><w:style w:styleId="U1"><w:name w:val="heading 2"/></w:style></w:styles>"#),
            ("word/numbering.xml", br#"<w:numbering><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="1"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="5"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#),
            ("word/_rels/document.xml.rels", br#"<Relationships><Relationship Id="r1" Target="https://a.example/"/><Relationship Id="r2" Target="media/image1.png"/></Relationships>"#),
            ("word/footnotes.xml", br#"<w:footnotes><w:footnote w:id="2"><w:p><w:r><w:t>Below</w:t></w:r></w:p></w:footnote></w:footnotes>"#),
            ("word/media/image1.png", b"x"),
        ],
        true,
    );
    let (plan, files) = from_disk("word", From::Word, &[("Letter.docx", &docx)], None);
    assert_eq!(files, ["image1.png"]);
    let page = json(&plan, "Letter");
    let found = lines(&page);
    assert_eq!(found[..4], ["0 h2 Head", "0 p Some boldlink[1]", "1 numbered item", "0 image"]);
    assert_eq!(found.last().unwrap(), "0 p [1] Below");
    let text = page.to_string();
    assert!(text.contains("https://a.example/") && text.contains("\"table\""), "{text}");
}

#[test]
fn a_dropped_file_tells_what_it_is() {
    use notes_model::import::{Kind, guess, guess_from};
    let of = |names: &[&str]| guess_from(names.iter().copied());
    let id = "0123456789abcdef0123456789abcdef";
    let (page, table) = (format!("Export/Trip {id}.md"), format!("Costs {id}_all.csv"));
    assert_eq!(of(&[&page]), Some(Kind::Notion));
    assert_eq!(of(&[&table, "a.html"]), Some(Kind::Notion));
    assert_eq!(of(&["Export-1f-Part-1.zip"]), Some(Kind::Notion));
    assert_eq!(of(&["a.md", "b.md", "c.html", "d.png"]), Some(Kind::Markdown));
    assert_eq!(of(&["a.html", "style.css"]), Some(Kind::Html));
    assert_eq!(of(&["a.md", ".obsidian/app.json"]), Some(Kind::Obsidian));
    assert_eq!(of(&["Trip.textbundle/text.md"]), Some(Kind::Bear));
    assert_eq!(of(&["report.docx"]), Some(Kind::Word));
    assert_eq!(of(&["photo.png"]), None);
    assert_eq!(guess(std::path::Path::new("Notes.MD")), Some(Kind::Markdown));
    assert_eq!(guess(std::path::Path::new("setup.exe")), None);
}

/// The form Notion writes since 2026: a database is a link to its CSV with the first rows below,
/// a callout is an `aside`, and an emoji is an attribute.
#[test]
fn databases_that_only_show_their_first_rows() {
    let first_rows = "<br/><div style=\"font-size:0.7em\"><b>Preview</b><br/>1 of 3<table><tbody style=\"font-size:0.7em\">\
        <tr><th>Name</th><th>Status</th></tr><tr><td>First</td><td>Done</td></tr></tbody></table><br/></div>";
    let view = |address: &str| {
        format!(
            "<div id=\"x\" class=\"collection-content\"><h4 class=\"collection-title\">Tasks</h4>\
             <a href=\"{address}\"><code>Tasks</code></a>{first_rows}</div>"
        )
    };
    let props = |status: &str, color: &str| {
        format!(
            "<table class=\"properties\"><tbody><tr class=\"property-row property-row-status\"><th>Status</th><td>\
             <span class=\"status-value select-value-color-{color}\"><div class=\"status-dot\"></div>{status}</span></td></tr>\
             <tr class=\"property-row property-row-checkbox\"><th>Ok</th><td><input class=\"checkbox checkbox-on\"/></td></tr>\
             </tbody></table>"
        )
    };
    let icon = "<div class=\"page-header-icon undefined\"><span class=\"icon\" data-emoji=\"🎓\"></span></div>";
    let callout = "<aside class=\"block-color-gray_background callout\" data-notion-callout=\"\"><div style=\"font-size:1.5em\">\
        <span class=\"icon\" data-emoji=\"💡\"></span></div><div style=\"width:100%\"><p>One<br/>two</p><ul><li>in</li></ul></div></aside>";
    let csv = "\u{feff}Name,Status,Ok\nFirst,Done,Yes\nSecond,Open,Yes\nThird,Open,No\n";
    let files = [
        // A database with a page of its own, whose rows are in a folder without the id.
        (
            format!("Tasks {}.html", ID[0]),
            page(ID[0], "Tasks", "", &format!("<a href=\"Tasks%20{}_all.csv\"><code>Tasks</code></a>{first_rows}", ID[0])),
        ),
        (format!("Tasks {}_all.csv", ID[0]), csv.into()),
        (
            format!("Tasks/First {}.html", ID[1]),
            page(ID[1], "First", &(icon.to_string() + &props("Done", "green")), &view(&format!("../Tasks%20{}.html", ID[0]))),
        ),
        (format!("Tasks/Second {}.html", ID[2]), page(ID[2], "Second", &props("Open", "red"), "")),
        // One inside another page.
        (
            format!("Home {}.html", ID[3]),
            page(ID[3], "Home", "", &format!("<p>Before</p>{}{callout}", view(&format!("Home/Plans%20{}_all.csv", ID[4])))),
        ),
        (format!("Home/Plans {}_all.csv", ID[4]), "\u{feff}Name,Status\nTrip,Open\n".into()),
        (
            format!("Home/Plans/Trip {}.html", ID[5]),
            page(ID[5], "Trip", "<table class=\"properties\"><tbody></tbody></table>", "<p>Far</p>"),
        ),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let plan = plan(&files);
    assert_eq!((plan.counts.databases, plan.counts.plain_rows), (2, 1));
    let tasks = json(&plan, "Tasks");
    assert_eq!(lines(&tasks), ["0 database"]);
    let data = &tasks["blocks"][0]["data"];
    assert_eq!(data["rows"].as_array().unwrap().len(), 3);
    assert_eq!((kind(data, "Status"), kind(data, "Ok")), ("status", "checkbox"));
    assert_eq!((cell(data, 0, "Ok"), cell(data, 2, "Name")), (&true.into(), &"Third".into()));
    let at = |title: &str| plan.pages.iter().find(|page| page.title == title).unwrap();
    assert_eq!(data["rows"][0]["page"], *at("First").uid);
    assert!(data["rows"][1]["page"].is_null());
    assert_eq!(at("First").parent.as_ref(), Some(&at("Tasks").uid));
    assert_eq!(at("First").icon.as_deref(), Some("🎓"));
    // A view of a database that is elsewhere leads there.
    let first = json(&plan, "First");
    assert_eq!(lines(&first), ["0 page"]);
    assert_eq!(first["blocks"][0]["data"]["page"], *at("Tasks").uid);
    let home = json(&plan, "Home");
    assert_eq!(lines(&home), ["0 p Before", "0 database", "0 callout One\ntwo", "1 bullet in"]);
    assert_eq!(home["blocks"][2]["data"]["icon"], "lightbulb");
    assert_eq!(home["blocks"][1]["data"]["rows"][0]["page"], *at("Trip").uid);
    assert_eq!(at("Trip").parent.as_ref(), Some(&at("Home").uid));
}
