//! Pages as HTML that looks the same without the app and needs no other file for that.

use super::{Around, grid, nested, props};
use crate::table::Table;
use crate::{
    BOLD, Block, CODE, COLORS, Doc, ITALIC, Kind, NOTE, STRIKE, Style, Text, UNDERLINE, ink_of,
    mark_of, note_of,
};

const STYLE: &str = "\
body{margin:0 auto;max-width:46rem;padding:3rem 1.5rem;font:16px/1.6 Inter,'Segoe UI',system-ui,sans-serif;color:#1a1a1a;background:#fff}
h1,h2,h3,h4,h5,h6{line-height:1.3;margin:1.6em 0 .5em}h1.title{font-size:2.2rem;margin-top:0}
p{margin:.5em 0}ul,ol{margin:.4em 0;padding-left:1.6em}li{margin:.2em 0}.in{margin-left:1.6em}
ul.todo{list-style:none;padding-left:.2em}ul.todo ul.todo{padding-left:1.6em}
blockquote{margin:.8em 0;padding-left:1em;border-left:3px solid #ccc}
.callout{margin:.8em 0;padding:.7em 1em;border:1px solid #ddd;border-radius:8px;background:#f7f7f7}
pre{padding:1em;border-radius:8px;background:#f5f5f5;overflow:auto;white-space:pre-wrap}
code{font:.9em 'JetBrains Mono',Consolas,monospace}:not(pre)>code{padding:.1em .3em;border-radius:4px;background:#f0f0f0}
img{max-width:100%;border-radius:6px}figure{margin:1em 0}figcaption{color:#666;font-size:.9em}
table{border-collapse:collapse;margin:1em 0}td,th{border:1px solid #ddd;padding:.35em .6em;text-align:left;vertical-align:top}th{background:#f7f7f7}
hr{border:0;border-top:1px solid #ddd;margin:1.6em 0}a{color:#1f6feb}
.columns{display:flex;gap:1.5rem}.columns>div{min-width:0}.props{color:#666}
@media print{body{padding:0;max-width:none}pre,figure,tr{break-inside:avoid}h1,h2,h3{break-after:avoid}}";

/// Readable on white, one for each of `COLORS`: for text, and for what is behind it.
const INKS: [&str; 8] =
    ["#6b6b6b", "#c4302b", "#b85c00", "#8a6d00", "#1a7f37", "#0b7a75", "#1f5fc4", "#7a3fc0"];
const MARKS: [&str; 8] =
    ["#e8e8e8", "#fbd9d7", "#fde3c8", "#fdf0b8", "#d3f0da", "#cdeeec", "#d6e6fb", "#e8dbf8"];

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn with_breaks(text: &str) -> String {
    escape(text).replace('\n', "<br>")
}

pub fn page(doc: &Doc, around: &mut Around) -> String {
    let title = escape(&doc.title);
    let mut out = format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n\
         <title>{title}</title>\n<style>\n{STYLE}\n</style>\n</head>\n<body>\n"
    );
    let cover = &doc.meta()["cover"];
    if let Some(file) = cover["file"].as_str() {
        let source = picture(around, file, cover["name"].as_str().unwrap_or_default());
        out.push_str(&format!("<img src=\"{source}\" alt=\"\">\n"));
    }
    out.push_str(&format!("<h1 class=\"title\">{title}</h1>\n"));
    let mut about = props(doc);
    let tags = doc.tags();
    if !tags.is_empty() {
        about.insert(0, ("Tags".into(), tags.join(", ")));
    }
    if !about.is_empty() {
        out.push_str("<table class=\"props\">\n");
        for (name, value) in about {
            out.push_str(&format!("<tr><th>{}</th><td>{}</td></tr>\n", escape(&name), with_breaks(&value)));
        }
        out.push_str("</table>\n");
    }
    out.push_str(&body(doc, around));
    out.push_str("</body>\n</html>\n");
    out
}

/// Only the blocks and the footnotes.
pub fn body(doc: &Doc, around: &mut Around) -> String {
    let mut writer = Writer { doc, around, out: String::new() };
    let rows = doc.column_rows();
    let mut at = 0;
    for row in rows {
        let (Some(first), Some(last)) = (row.first(), row.last()) else { continue };
        let end = last.blocks.end;
        writer.blocks(at, first.blocks.start);
        writer.out.push_str("<div class=\"columns\">\n");
        for column in &row {
            writer.out.push_str(&format!("<div style=\"flex:{:.3}\">\n", column.share));
            writer.blocks(column.blocks.start, column.blocks.end);
            writer.out.push_str("</div>\n");
        }
        writer.out.push_str("</div>\n");
        at = end;
    }
    writer.blocks(at, doc.blocks().len());
    let notes = doc.notes();
    if !notes.is_empty() {
        writer.out.push_str("<hr>\n<ol>\n");
        for note in notes {
            writer.out.push_str(&format!("<li>{}</li>\n", with_breaks(&note.text)));
        }
        writer.out.push_str("</ol>\n");
    }
    writer.out
}

fn picture(around: &mut Around, file: &str, name: &str) -> String {
    let bytes = around.picture.as_mut().and_then(|read| read(file));
    let Some(bytes) = bytes else { return escape(&around.file(file, name)) };
    let kind = match file.rsplit('.').next().unwrap_or_default() {
        "jpg" | "jpeg" => "jpeg",
        "gif" => "gif",
        "webp" => "webp",
        "bmp" => "bmp",
        _ => "png",
    };
    format!("data:image/{kind};base64,{}", base64(&bytes))
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let all = part.iter().fold(0u32, |all, byte| all << 8 | u32::from(*byte)) << (8 * (3 - part.len()));
        for i in 0..4 {
            let letter = LETTERS[(all >> (18 - 6 * i)) as usize & 63];
            out.push(if i <= part.len() { char::from(letter) } else { '=' });
        }
    }
    out
}

/// The list that an item belongs to, as start and end tag.
fn list(kind: Kind) -> Option<(&'static str, &'static str)> {
    match kind {
        Kind::Bullet => Some(("<ul>", "</ul>")),
        Kind::Numbered => Some(("<ol>", "</ol>")),
        Kind::Todo => Some(("<ul class=\"todo\">", "</ul>")),
        _ => None,
    }
}

struct Writer<'a, 'b> {
    doc: &'a Doc,
    around: &'a mut Around<'b>,
    out: String,
}

impl Writer<'_, '_> {
    fn blocks(&mut self, from: usize, to: usize) {
        let doc = self.doc;
        let blocks = doc.blocks();
        let mut open: Option<(&str, &str)> = None;
        let mut at = from;
        while at < to {
            let inside = nested(blocks, at, to);
            let own = list(blocks[at].kind);
            if own != open {
                if let Some((_, end)) = open {
                    self.out.push_str(&format!("{end}\n"));
                }
                if let Some((start, _)) = own {
                    self.out.push_str(&format!("{start}\n"));
                }
                open = own;
            }
            self.block(&blocks[at], inside.clone());
            at = inside.end;
        }
        if let Some((_, end)) = open {
            self.out.push_str(&format!("{end}\n"));
        }
    }

    fn block(&mut self, block: &Block, inside: std::ops::Range<usize>) {
        let text = self.text(&block.text);
        // Elements that hold what is nested in the block, and those that stand before it.
        let (start, end) = match block.kind {
            _ if block.folds() && block.kind != Kind::Toggle => {
                let open = if block.closed { "" } else { " open" };
                (format!("<details{open}><summary><b>{text}</b></summary>"), "</details>")
            }
            Kind::H1 => (format!("<h1>{text}</h1>"), ""),
            Kind::H2 => (format!("<h2>{text}</h2>"), ""),
            Kind::H3 => (format!("<h3>{text}</h3>"), ""),
            Kind::H4 => (format!("<h4>{text}</h4>"), ""),
            Kind::H5 => (format!("<h5>{text}</h5>"), ""),
            Kind::H6 => (format!("<h6>{text}</h6>"), ""),
            Kind::Bullet | Kind::Numbered => (format!("<li>{text}"), "</li>"),
            Kind::Todo => {
                let done = if block.done { " checked" } else { "" };
                (format!("<li><input type=\"checkbox\" disabled{done}> {text}"), "</li>")
            }
            Kind::Contents => {
                let line = |h: &crate::outline::Heading| {
                    format!("<li style=\"margin-left:{}em\">{}</li>", h.level - 1, escape(&h.text))
                };
                let lines: String = self.doc.outline().iter().map(line).collect();
                (format!("<ul style=\"list-style:none;padding:0\">{lines}</ul>"), "")
            }
            Kind::Crumbs => (String::new(), ""),
            Kind::Toggle => {
                let open = if block.closed { "" } else { " open" };
                (format!("<details{open}><summary>{text}</summary>"), "</details>")
            }
            Kind::Quote => (format!("<blockquote>{text}"), "</blockquote>"),
            Kind::Callout => {
                let icon = match block.data_str("icon") {
                    "lightbulb" => "💡",
                    "warning" => "⚠️",
                    "check" => "✅",
                    _ => "ℹ️",
                };
                (format!("<div class=\"callout\">{icon} {text}"), "</div>")
            }
            Kind::Code => {
                let language = escape(block.data_str("lang"));
                let code = escape(block.text.as_str());
                (format!("<pre><code class=\"language-{language}\">{code}</code></pre>"), "")
            }
            Kind::Divider => ("<hr>".into(), ""),
            // Only the app can draw it.
            Kind::Image if block.is_board() => (String::new(), ""),
            Kind::Image => {
                let caption = escape(block.data_str("caption"));
                let source = picture(self.around, block.data_str("file"), block.data_str("name"));
                let width = block.data["width"].as_u64().map_or(String::new(), |w| format!(" width=\"{w}\""));
                let below = if caption.is_empty() { String::new() } else { format!("<figcaption>{caption}</figcaption>") };
                let part = block.crop().map_or(String::new(), |[x, y, w, h]| {
                    let sides = [y, 1.0 - x - w, 1.0 - y - h, x].map(|side| format!("{:.2}%", side.max(0.0) * 100.0));
                    format!(" style=\"object-view-box:inset({})\"", sides.join(" "))
                });
                (format!("<figure><img src=\"{source}\" alt=\"{caption}\"{width}{part}>{below}</figure>"), "")
            }
            Kind::File => {
                let name = block.data_str("name");
                if self.around.picture.is_some() {
                    (format!("<p>{}</p>", escape(name)), "")
                } else {
                    let path = self.around.file(block.data_str("file"), name);
                    (format!("<p><a href=\"{}\">{}</a></p>", escape(&path), escape(name)), "")
                }
            }
            Kind::Bookmark => {
                let url = block.data_str("url");
                let title = Some(block.data_str("title")).filter(|title| !title.is_empty()).unwrap_or(url);
                let about = block.data_str("description");
                let about = if about.is_empty() { String::new() } else { format!("<br>{}", with_breaks(about)) };
                (format!("<p><a href=\"{}\">{}</a>{about}</p>", escape(url), escape(title)), "")
            }
            Kind::Page => match self.around.page(block.data_str("page")) {
                (Some(path), title) => (format!("<p><a href=\"{path}\">{}</a></p>", escape(&title)), ""),
                (None, _) => ("<p>(A page that was not exported)</p>".into(), ""),
            },
            Kind::Table => {
                let table = Table::read(&block.data);
                let rows: Vec<Vec<String>> =
                    table.rows.iter().map(|row| row.cells.iter().map(|cell| with_breaks(cell)).collect()).collect();
                (cells(&rows, table.header), "")
            }
            Kind::Database => {
                let (name, mut rows, pages) = grid(&block.data);
                rows.iter_mut().flatten().for_each(|cell| *cell = with_breaks(cell));
                for (row, page) in rows.iter_mut().skip(1).zip(&pages) {
                    let link = page.as_ref().and_then(|uid| self.around.page(uid).0);
                    if let (Some(link), Some(title)) = (link, row.first_mut()) {
                        *title = format!("<a href=\"{link}\">{title}</a>");
                    }
                }
                let name = if name.is_empty() { name } else { format!("<h4>{}</h4>\n", escape(&name)) };
                (format!("{name}{}", cells(&rows, true)), "")
            }
            Kind::Unknown => {
                let raw = serde_json::to_string_pretty(&*block.data).unwrap_or_default();
                (format!("<pre><code>{}</code></pre>", escape(&raw)), "")
            }
            _ => (format!("<p>{text}</p>"), ""),
        };
        self.out.push_str(&start);
        if !inside.is_empty() {
            // Blocks that cannot hold others are followed by them, moved in.
            let beside = end.is_empty();
            self.out.push_str(if beside { "\n<div class=\"in\">\n" } else { "\n" });
            self.blocks(inside.start, inside.end);
            self.out.push_str(if beside { "</div>" } else { "" });
        }
        self.out.push_str(end);
        self.out.push('\n');
    }

    fn text(&self, text: &Text) -> String {
        let mut out = String::new();
        for (range, style) in text.runs() {
            out.push_str(&self.run(&text.as_str()[range], style));
        }
        out
    }

    fn run(&self, text: &str, style: Style) -> String {
        if style & NOTE != 0
            && let Some(id) = note_of(style)
            && let Some(at) = self.doc.notes().iter().position(|note| *note.id == *id)
        {
            return format!("<sup>{}</sup>", at + 1);
        }
        let mut out = with_breaks(text);
        for (flag, tag) in [(CODE, "code"), (BOLD, "strong"), (ITALIC, "em"), (UNDERLINE, "u"), (STRIKE, "s")] {
            if style & flag != 0 {
                out = format!("<{tag}>{out}</{tag}>");
            }
        }
        let color = |list: &[&'static str; COLORS.len()], n: u32| {
            (n as usize).checked_sub(1).and_then(|n| list.get(n)).copied()
        };
        if let Some(ink) = color(&INKS, ink_of(style)) {
            out = format!("<span style=\"color:{ink}\">{out}</span>");
        }
        if let Some(mark) = color(&MARKS, mark_of(style)) {
            out = format!("<mark style=\"background:{mark}\">{out}</mark>");
        }
        if let Some(link) = self.around.link(style) {
            out = format!("<a href=\"{}\">{out}</a>", escape(&link));
        }
        out
    }
}

fn cells(rows: &[Vec<String>], header: bool) -> String {
    let mut out = String::from("<table>\n");
    for (i, row) in rows.iter().enumerate() {
        let tag = if header && i == 0 { "th" } else { "td" };
        let line: String = row.iter().map(|cell| format!("<{tag}>{cell}</{tag}>")).collect();
        out.push_str(&format!("<tr>{line}</tr>\n"));
    }
    out.push_str("</table>");
    out
}
