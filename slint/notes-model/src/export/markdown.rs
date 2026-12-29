//! Pages as Markdown, the way GitHub and Obsidian read it.

use super::{Around, grid, nested, props};
use crate::table::Table;
use crate::{
    BOLD, Block, CODE, Doc, ITALIC, Kind, NOTE, STRIKE, Style, Text, UNDERLINE, mark_of, note_of,
};

pub fn page(doc: &Doc, around: &mut Around) -> String {
    let mut out = String::new();
    let (tags, props) = (doc.tags(), props(doc));
    if !tags.is_empty() || !props.is_empty() {
        out.push_str("---\n");
        if !tags.is_empty() {
            let tags: Vec<String> = tags.iter().map(|tag| quoted(tag)).collect();
            out.push_str(&format!("tags: [{}]\n", tags.join(", ")));
        }
        for (name, value) in props {
            out.push_str(&format!("{}: {}\n", quoted(&name), quoted(&value)));
        }
        out.push_str("---\n\n");
    }
    out.push_str(&format!("# {}\n", escape(&doc.title.replace('\n', " "))));
    let mut writer = Writer { doc, around };
    if let Some(cover) = doc.meta()["cover"]["file"].as_str() {
        let path = writer.around.file(cover, doc.meta()["cover"]["name"].as_str().unwrap_or_default());
        out.push_str(&format!("\n![Cover]({path})\n"));
    }
    let lines = writer.blocks(0, doc.blocks().len());
    if !lines.is_empty() {
        out.push('\n');
        out.push_str(&lines.join("\n"));
        out.push('\n');
    }
    for (i, note) in doc.notes().iter().enumerate() {
        out.push_str(&format!("\n[^{}]: {}\n", i + 1, escape(&note.text.replace('\n', " "))));
    }
    out
}

/// A value for the lines at the top, in quotes where it could mean something else.
fn quoted(text: &str) -> String {
    let text = text.replace('\n', " ");
    let plain = text.chars().all(|c| c.is_alphanumeric() || " -_/.".contains(c))
        && text.trim() == text
        && !text.starts_with('-');
    if plain { text } else { format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")) }
}

struct Writer<'a, 'b> {
    doc: &'a Doc,
    around: &'a mut Around<'b>,
}

impl Writer<'_, '_> {
    fn blocks(&mut self, from: usize, to: usize) -> Vec<String> {
        let doc = self.doc;
        let blocks = doc.blocks();
        let mut out: Vec<String> = Vec::new();
        let mut last: Option<&Block> = None;
        let mut number = 0;
        let mut at = from;
        while at < to {
            let block = &blocks[at];
            let inside = nested(blocks, at, to);
            let near = last.is_some_and(|last| last.kind.is_list() && block.kind == last.kind && block.kind != Kind::Toggle);
            number = if block.kind == Kind::Numbered && near { number + 1 } else { 1 };
            if last.is_some() && !near {
                out.push(String::new());
            }
            // Two lists of one kind that only differ in depth are one list for Markdown.
            out.extend(self.block(at, inside.clone(), number));
            last = Some(block);
            at = inside.end;
        }
        out
    }

    fn block(&mut self, at: usize, inside: std::ops::Range<usize>, number: usize) -> Vec<String> {
        let doc = self.doc;
        let block = &doc.blocks()[at];
        let text = |writer: &Self| writer.text(&block.text);
        let heading = |level: usize, writer: &Self| vec![format!("{} {}", "#".repeat(level), text(writer))];
        let mut lines = match block.kind {
            Kind::H1 => heading(1, self),
            Kind::H2 => heading(2, self),
            Kind::H3 => heading(3, self),
            Kind::H4 => heading(4, self),
            Kind::H5 => heading(5, self),
            Kind::H6 => heading(6, self),
            Kind::Bullet | Kind::Numbered | Kind::Todo => {
                let marker = match block.kind {
                    Kind::Numbered => format!("{number}. "),
                    Kind::Todo if block.done => "- [x] ".into(),
                    Kind::Todo => "- [ ] ".into(),
                    _ => "- ".into(),
                };
                let mut lines = vec![format!("{marker}{}", text(self))];
                let indent = if block.kind == Kind::Numbered { marker.len() } else { 2 };
                if !inside.is_empty() {
                    if !doc.blocks()[inside.start].kind.is_list() {
                        lines.push(String::new());
                    }
                    lines.extend(self.blocks(inside.start, inside.end));
                }
                return indented(lines, &" ".repeat(indent));
            }
            Kind::Toggle => {
                let title = super::html::escape(&block.text.as_str().replace('\n', " "));
                let mut lines = vec!["<details>".to_string(), format!("<summary>{title}</summary>"), String::new()];
                lines.extend(self.blocks(inside.start, inside.end));
                lines.extend([String::new(), "</details>".into()]);
                return lines;
            }
            Kind::Quote | Kind::Callout => {
                let mut lines: Vec<String> = text(self).split('\n').map(str::to_string).collect();
                // Only two spaces keep a line's end.
                let count = lines.len();
                lines.iter_mut().take(count - 1).for_each(|line| line.push_str("  "));
                if block.kind == Kind::Callout {
                    let kind = match block.data_str("icon") {
                        "lightbulb" => "TIP",
                        "warning" => "WARNING",
                        "check" => "SUCCESS",
                        _ => "NOTE",
                    };
                    lines.insert(0, format!("[!{kind}]"));
                }
                if !inside.is_empty() {
                    lines.push(String::new());
                    lines.extend(self.blocks(inside.start, inside.end));
                }
                return lines.iter().map(|line| format!("> {line}").trim_end_matches("> ").to_string())
                    .map(|line| if line.is_empty() { ">".into() } else { line })
                    .collect();
            }
            Kind::Code => {
                let language = Some(block.data_str("lang")).filter(|lang| *lang != "plain");
                fenced(language.unwrap_or_default(), block.text.as_str())
            }
            Kind::Divider => vec!["---".into()],
            // Only the app can draw it.
            Kind::Image if block.is_board() => Vec::new(),
            Kind::Image => {
                let caption = escape(&block.data_str("caption").replace('\n', " "));
                let path = self.around.file(block.data_str("file"), block.data_str("name"));
                vec![format!("![{caption}]({path})")]
            }
            Kind::File => {
                let path = self.around.file(block.data_str("file"), block.data_str("name"));
                vec![format!("[{}]({path})", escape(block.data_str("name")))]
            }
            Kind::Bookmark => {
                let url = block.data_str("url");
                let title = Some(block.data_str("title")).filter(|title| !title.is_empty()).unwrap_or(url);
                let mut lines = vec![format!("[{}]({})", escape(title), address(url))];
                let about = block.data_str("description");
                if !about.is_empty() {
                    lines.extend([String::new(), escape(&about.replace('\n', " "))]);
                }
                lines
            }
            Kind::Page => match self.around.page(block.data_str("page")) {
                (Some(path), title) => vec![format!("[{}]({path})", escape(&title))],
                (None, _) => vec!["(A page that was not exported)".into()],
            },
            Kind::Table => {
                let table = Table::read(&block.data);
                let rows: Vec<Vec<String>> =
                    table.rows.iter().map(|row| row.cells.iter().map(|cell| escape(cell)).collect()).collect();
                pipes(&rows, table.header)
            }
            Kind::Database => {
                let (name, mut rows, pages) = grid(&block.data);
                rows.iter_mut().flatten().for_each(|cell| *cell = escape(cell));
                for (row, page) in rows.iter_mut().skip(1).zip(&pages) {
                    let link = page.as_ref().and_then(|uid| self.around.page(uid).0);
                    if let (Some(link), Some(title)) = (link, row.first_mut()) {
                        *title = format!("[{title}]({link})");
                    }
                }
                let mut lines = pipes(&rows, true);
                if !name.is_empty() {
                    lines.splice(0..0, [format!("**{}**", escape(&name)), String::new()]);
                }
                lines
            }
            // Nothing else can read this, but it is not lost.
            Kind::Unknown => fenced("json", &serde_json::to_string_pretty(&*block.data).unwrap_or_default()),
            _ => text(self).split('\n').map(|line| start_escaped(line)).collect(),
        };
        if !inside.is_empty() {
            // Markdown has no paragraphs inside paragraphs.
            lines.push(String::new());
            lines.extend(self.blocks(inside.start, inside.end));
        }
        lines
    }

    fn text(&self, text: &Text) -> String {
        let runs: Vec<(&str, Style)> =
            text.runs().into_iter().map(|(range, style)| (&text.as_str()[range], style)).collect();
        self.marked(&runs, 0)
    }

    /// Puts one kind of mark around each stretch that has it, and the next kinds inside.
    fn marked(&self, runs: &[(&str, Style)], level: usize) -> String {
        const FLAGS: [(Style, &str, &str); 4] =
            [(BOLD, "**", "**"), (ITALIC, "*", "*"), (STRIKE, "~~", "~~"), (UNDERLINE, "<u>", "</u>")];
        let mut out = String::new();
        let mut at = 0;
        while at < runs.len() {
            // What the marks of this level depend on.
            let key = |style: Style| match level {
                0 => self.around.link(style),
                1..=4 => (style & FLAGS[level - 1].0 != 0).then(String::new),
                5 => (mark_of(style) != 0).then(String::new),
                _ => (style & CODE != 0).then(String::new),
            };
            let own = key(runs[at].1);
            let count = runs[at..].iter().take_while(|(_, style)| key(*style) == own).count();
            let group = &runs[at..at + count];
            at += count;
            let Some(link) = own else {
                if level < 6 {
                    out.push_str(&self.marked(group, level + 1));
                } else {
                    group.iter().for_each(|(text, style)| out.push_str(&self.plain(text, *style)));
                }
                continue;
            };
            let (start, end) = match level {
                0 => ("[".to_string(), format!("]({})", address(&link))),
                1..=4 => (FLAGS[level - 1].1.to_string(), FLAGS[level - 1].2.to_string()),
                _ => ("==".to_string(), "==".to_string()),
            };
            if level >= 6 {
                let text: String = group.iter().map(|(text, _)| *text).collect();
                out.push_str(&code(&text));
                continue;
            }
            let inner = self.marked(group, level + 1);
            // Marks must touch a letter.
            let body = inner.trim();
            if body.is_empty() {
                out.push_str(&inner);
                continue;
            }
            let from = inner.len() - inner.trim_start().len();
            out.push_str(&inner[..from]);
            out.push_str(&format!("{start}{body}{end}"));
            out.push_str(&inner[from + body.len()..]);
        }
        out
    }

    fn plain(&self, text: &str, style: Style) -> String {
        if style & NOTE != 0
            && let Some(id) = note_of(style)
            && let Some(at) = self.doc.notes().iter().position(|note| *note.id == *id)
        {
            return format!("[^{}]", at + 1);
        }
        escape(text)
    }
}

fn indented(lines: Vec<String>, indent: &str) -> Vec<String> {
    let line = |(i, line): (usize, String)| {
        if i == 0 || line.is_empty() { line } else { format!("{indent}{line}") }
    };
    lines.into_iter().enumerate().map(line).collect()
}

/// More marks than any stretch of them inside.
fn ticks(text: &str) -> usize {
    let mut most = 0;
    let mut now = 0;
    for c in text.chars() {
        now = if c == '`' { now + 1 } else { 0 };
        most = most.max(now);
    }
    most
}

fn code(text: &str) -> String {
    let marks = "`".repeat(ticks(text) + 1);
    let space = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{marks}{space}{text}{space}{marks}")
}

fn fenced(language: &str, text: &str) -> Vec<String> {
    let marks = "`".repeat((ticks(text) + 1).max(3));
    let mut lines = vec![format!("{marks}{language}")];
    lines.extend(text.split('\n').map(str::to_string));
    lines.push(marks);
    lines
}

fn address(url: &str) -> String {
    url.replace(' ', "%20").replace('(', "%28").replace(')', "%29")
}

/// Text in which no letter means anything to Markdown.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = ' ';
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied().unwrap_or(' ');
        let special = match c {
            '\\' | '`' | '*' | '[' | ']' => true,
            '_' => !(last.is_alphanumeric() && next.is_alphanumeric()),
            '~' | '=' => next == c || last == c,
            '<' => next.is_ascii_alphabetic() || matches!(next, '/' | '!'),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
        last = c;
    }
    out
}

/// What means something only at the start of a line.
fn start_escaped(line: &str) -> String {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    if line.starts_with(['#', '>', '+', '-', '|']) {
        return format!("\\{line}");
    }
    line.to_string()
}

fn pipes(rows: &[Vec<String>], header: bool) -> Vec<String> {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let line = |row: &Vec<String>| {
        let cells: Vec<String> = row.iter().map(|cell| cell.replace('|', "\\|").replace('\n', "<br>")).collect();
        format!("| {} |", cells.join(" | "))
    };
    // Markdown has no tables without a head.
    let empty = vec![String::new(); width];
    let (head, body) = if header { rows.split_first().unwrap_or((&empty, &[])) } else { (&empty, rows) };
    let mut out = vec![line(head), format!("|{}", " --- |".repeat(width))];
    out.extend(body.iter().map(line));
    out
}
