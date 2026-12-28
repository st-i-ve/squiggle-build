//! Notion's Markdown, which also serves other Markdown files.

use super::grid::{Cell, Hint};
use super::page::{Line, Look, Maker, push};
use super::{Kind, Prop, Target, Thing};
use super::{html, plain};
use std::collections::HashSet;

#[derive(Default)]
pub struct Looked {
    pub title: String,
    pub props: Vec<Prop>,
    pub empty: bool,
    /// The addresses of links that are alone in their line.
    pub links: Vec<String>,
    /// Where its text starts.
    pub start: usize,
}

/// The title of a page, and what comes after it.
fn split_title(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    match first.strip_prefix("# ") {
        Some(title) => (title.trim(), rest),
        None if first.trim() == "#" => ("", rest),
        None => ("", text),
    }
}

/// `Name: value` for one of the database's columns.
fn property<'a>(line: &'a str, columns: &[String]) -> Option<(String, &'a str)> {
    let fits = |name: &&String| {
        !name.is_empty()
            && line.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with(':'))
    };
    // "Date" must not take "Date: end" from a column of that name.
    let name = columns.iter().filter(fits).max_by_key(|name| name.len())?;
    Some((name.clone(), line[name.len() + 1..].trim()))
}

/// Where the text starts after the properties, and those.
fn split_props<'a>(text: &'a str, columns: &[String]) -> (Vec<(String, String)>, &'a str) {
    let mut props: Vec<(String, String)> = Vec::new();
    let mut rest = text.trim_start_matches('\n');
    while let Some((name, value)) = property(rest.split('\n').next().unwrap_or_default(), columns) {
        props.push((name, value.to_string()));
        rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
        // A value can go on in the next lines, up to an empty one.
        while let Some(line) = rest.split('\n').next().filter(|line| !line.trim().is_empty())
            && property(line, columns).is_none()
        {
            if let Some((_, value)) = props.last_mut() {
                value.push('\n');
                value.push_str(line);
            }
            rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
        }
    }
    (props, rest)
}

/// How much of the text after a title still belongs to it. Notion writes the other lines of a title
/// below the first one. `tall`: the names of several lines in the database, by `plain`.
fn more_title(title: &str, rest: &str, tall: &HashSet<String>) -> usize {
    if tall.is_empty() {
        return 0;
    }
    let mut whole = plain(title);
    let mut used = 0;
    for line in rest.split_inclusive('\n').take(MOST_TITLE_LINES) {
        used += line.len();
        if !line.trim().is_empty() {
            whole.push_str(&plain(line));
            if tall.contains(&whole) {
                return used;
            }
        }
    }
    0
}

const MOST_TITLE_LINES: usize = 80;

pub fn look(text: &str, columns: &[String], tall: &HashSet<String>) -> Looked {
    let (title, rest) = split_title(text);
    let more = more_title(title, rest, tall);
    let title = format!("{title} {}", &rest[..more]);
    let title = title.trim();
    let (props, rest) = split_props(&rest[more..], columns);
    let mut links = Vec::new();
    for line in rest.lines() {
        if let Some((_, address, end)) = link_at(line.trim())
            && end == line.trim().len()
        {
            links.push(address.to_string());
        }
    }
    let props = props
        .into_iter()
        .map(|(name, value)| Prop { name, hint: Hint::Unknown, other: None, cell: Cell::listed(&value) })
        .collect();
    let start = text.len() - rest.len();
    Looked { title: unescape(title), props, empty: rest.trim().is_empty(), links, start }
}

/// Where the `**` of a line are that turn bold on or off: not in code, not escaped, and not the
/// ones that stand for nothing.
fn bold_marks(line: &str) -> usize {
    let bytes = line.as_bytes();
    let (mut at, mut code, mut count) = (0, false, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'`' => code = !code,
            b'*' if !code => {
                let stars = bytes[at..].iter().take_while(|b| **b == b'*').count();
                count += usize::from(matches!(stars, 2 | 3));
                at += stars - 1;
            }
            _ => {}
        }
        at += 1;
    }
    count
}

/// Notion writes text of several lines as several lines, also where bold text or the cell of a
/// table goes on in the next one. This gives every line its own marks, and a row one line.
fn mend(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut code = false;
    let mut all = text.lines();
    while let Some(line) = all.next() {
        let content = line.trim();
        code ^= content.starts_with("```");
        let row = !code && content.starts_with("| ") && !content.ends_with('|');
        if row {
            let mut whole = line.trim_end().to_string();
            let mut ahead = all.clone();
            let mut parts = 0;
            while let Some(more) = ahead.next().map(str::trim) {
                if more.starts_with(['|', '#']) || more.starts_with("```") || parts > 40 {
                    break;
                }
                parts += 1;
                if !more.is_empty() {
                    whole.push_str("<br>");
                    whole.push_str(more);
                }
                if more.ends_with('|') {
                    all = ahead;
                    lines.push(std::mem::take(&mut whole));
                    break;
                }
            }
            if whole.is_empty() {
                continue;
            }
        }
        lines.push(line.to_string());
    }

    let mut code = false;
    let mut open: Option<usize> = None;
    for at in 0..lines.len() {
        let content = lines[at].trim();
        if content.starts_with("```") {
            code = !code;
            open = None;
        }
        // Bold text never reaches over these.
        if code || content.starts_with(['|', '#']) || content.contains("aside>") || is_line(content) {
            open = None;
            continue;
        }
        if bold_marks(content) % 2 == 0 {
            continue;
        }
        let Some(start) = open.filter(|start| at - start <= 40) else {
            open = Some(at);
            continue;
        };
        for (i, line) in lines[start..=at].iter_mut().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if i > 0 {
                let content = line.trim_start();
                let mark = if is_item(content) { content.find(' ').map_or(0, |at| at + 1) } else { 0 };
                line.insert_str(line.len() - content.len() + mark, "**");
            }
            if start + i < at {
                let end = line.trim_end();
                let end = end.strip_suffix("</u>").unwrap_or(end).trim_end().len();
                line.insert_str(end, "**");
            }
        }
        open = None;
    }
    lines.join("\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '\\' && next.is_ascii_punctuation() => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

/// `[text](address)` at the start: both parts and where it ends.
fn link_at(text: &str) -> Option<(&str, &str, usize)> {
    let close = matching(text, b'[', b']')?;
    let rest = &text[close + 1..];
    let end = matching(rest, b'(', b')')?;
    let mut address = rest[1..end].trim();
    if let Some(inner) = address.strip_prefix('<') {
        address = inner.split('>').next().unwrap_or_default();
    } else if let Some((before, title)) = address.split_once(' ')
        && title.starts_with(['"', '\''])
    {
        address = before;
    }
    Some((&text[1..close], address, close + 1 + end + 1))
}

/// Where the bracket that starts the text is closed.
fn matching(text: &str, open: u8, close: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&open) {
        return None;
    }
    let mut depth = 0;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'\n' if open == b'(' => return None,
            b if b == open => depth += 1,
            b if b == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// "12. " is a numbered item. Returns what follows.
fn numbered(text: &str) -> Option<&str> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=9).contains(&digits) {
        return None;
    }
    let rest = text[digits..].strip_prefix(['.', ')'])?;
    rest.strip_prefix(' ').or(rest.is_empty().then_some(rest))
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut out = vec![String::new()];
    let mut escaped = false;
    for c in line.chars() {
        match c {
            '|' if !escaped => out.push(String::new()),
            c => {
                if let Some(last) = out.last_mut() {
                    if escaped && c == '|' {
                        last.pop();
                    }
                    last.push(c);
                }
            }
        }
        escaped = c == '\\' && !escaped;
    }
    if line.ends_with('|') && !line.ends_with("\\|") {
        out.pop();
    }
    out.iter().map(|cell| cell.trim().replace("<br>", "\n").replace("<br/>", "\n")).collect()
}

fn is_rule(line: &str) -> bool {
    let cells = cells(line);
    !cells.is_empty()
        && cells.iter().all(|cell| cell.contains('-') && cell.chars().all(|c| matches!(c, '-' | ':' | ' ')))
}

/// The title of a page that is not from Notion: its first line, if that is a large heading.
pub fn title(text: &str) -> String {
    let first = text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
    first.strip_prefix("# ").map(|title| unescape(title.trim().trim_end_matches(" #"))).unwrap_or_default()
}

fn is_item(line: &str) -> bool {
    ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
        || matches!(line, "-" | "*" | "+")
        || numbered(line).is_some()
}

fn is_line(line: &str) -> bool {
    let mut marks = line.chars().filter(|c| *c != ' ');
    let first = marks.next().unwrap_or(' ');
    matches!(first, '-' | '*' | '_') && marks.clone().count() >= 2 && marks.all(|c| c == first)
}

fn is_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&hashes) && (line.len() == hashes || line[hashes..].starts_with(' '))
}

const HTML_BLOCKS: [&str; 26] = [
    "address", "article", "blockquote", "center", "div", "dl", "figure", "footer", "h1", "h2", "h3",
    "h4", "h5", "h6", "header", "hr", "iframe", "img", "ol", "p", "picture", "pre", "section",
    "table", "ul", "video",
];

/// Whether a line of plain text is meant as Markdown.
pub fn is_marked(line: &str) -> bool {
    let links = line.contains("](") || line.matches("**").count() > 1;
    is_heading(line) || links || is_item(line) || line.starts_with("> ") || (line.starts_with('|') && is_rule(line))
}

/// The name of the element that a block of HTML starts with.
fn html_block(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('<')?;
    let end = rest.find(|c: char| !c.is_ascii_alphanumeric())?;
    let low = rest[..end].to_ascii_lowercase();
    HTML_BLOCKS.contains(&low.as_str()).then_some(&rest[..end])
}

/// Whether a line cannot be the rest of the paragraph before it.
fn starts_block(line: &str) -> bool {
    is_item(line)
        || is_line(line)
        || is_heading(line)
        || line.starts_with(['>', '|'])
        || ["```", "~~~", "$$", "![", "<!--", "<details", "</details", "<aside"].iter().any(|s| line.starts_with(s))
        || html_block(line).is_some()
}

/// `[name]: address`, which other links use.
fn reference(line: &str) -> Option<(String, String)> {
    let rest = line.trim_start().strip_prefix('[')?;
    let (name, address) = rest.split_once("]:")?;
    let address = address.split_whitespace().next()?.trim_matches(['<', '>']);
    (!name.is_empty() && !name.starts_with('^')).then(|| (name.to_lowercase(), address.to_string()))
}

/// An address that is written as it is. Points after it belong to the sentence.
fn web_address(text: &str) -> Option<&str> {
    let start = ["https://", "http://"].iter().find(|start| text.starts_with(**start))?;
    let end = text.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '|'));
    let mut address = &text[..end.unwrap_or(text.len())];
    loop {
        let extra = address.ends_with(['.', ',', ';', ':', '!', '?', '\'', '*', '_', '~', ']'])
            || (address.ends_with(')') && address.matches(')').count() > address.matches('(').count());
        if !extra {
            break;
        }
        address = &address[..address.len() - 1];
    }
    (address.len() > start.len()).then_some(address)
}

/// The words of Obsidian's boxes, as this app's icons.
fn callout_emoji(kind: &str) -> &'static str {
    match kind.to_lowercase().as_str() {
        "tip" | "hint" => "💡",
        "warning" | "caution" | "attention" | "important" | "danger" | "error" | "bug" | "failure"
        | "fail" | "missing" => "⚠",
        "success" | "check" | "done" | "todo" => "✅",
        _ => "ℹ",
    }
}

impl Maker<'_> {
    pub fn markdown(&mut self, text: &str) {
        if self.index.kind == Kind::Notion {
            return self.notion_markdown(&mend(text), 0);
        }
        let mut fence = false;
        for line in text.lines() {
            fence ^= line.trim_start().starts_with("```");
            if !fence && let Some((name, address)) = reference(line) {
                self.refs.entry(name).or_insert(address);
            }
        }
        self.loose_markdown(text, 0);
    }

    /// Any Markdown. Notion's own has fixed levels and one line for each paragraph.
    fn loose_markdown(&mut self, text: &str, start: usize) {
        let lines: Vec<&str> = text.lines().collect();
        let width = |line: &str| -> usize {
            let end = line.len() - line.trim_start().len();
            line[..end].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
        };
        // Only plain Markdown joins the lines of a paragraph. The others show them as they are.
        let joins = !matches!(self.index.kind, Kind::Obsidian | Kind::Bear);
        let mut base = start; // Deeper inside <details>.
        let mut open: Vec<usize> = Vec::new(); // How far the list items above are moved in.
        let mut after_blank = true;
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at];
            at += 1;
            let content = line.trim();
            if content.is_empty() {
                after_blank = true;
                continue;
            }
            let space = width(line);
            let fresh = std::mem::replace(&mut after_blank, false);
            let item = is_item(content) && !is_line(content);
            // One more space than the item above is still the same level.
            while open.last().is_some_and(|last| if item { last + 1 >= space } else { *last >= space }) {
                open.pop();
            }
            let depth = base + open.len();
            if open.is_empty() && fresh && space >= 4 && !item {
                let mut code = vec![line];
                while let Some(more) = lines.get(at).filter(|l| l.trim().is_empty() || width(l) >= 4) {
                    code.push(more);
                    at += 1;
                }
                let code: Vec<&str> = code
                    .iter()
                    .map(|l| l.strip_prefix('\t').or(l.strip_prefix("    ")).unwrap_or(l.trim_start()))
                    .collect();
                self.put_code(depth, code.join("\n").trim_end(), "");
                continue;
            }
            if item {
                open.push(space);
            }
            // The lines up to one that ends the block, without their share of the indent.
            let block = |from: usize, is_end: &dyn Fn(&str) -> bool| {
                let end = lines[from..].iter().position(|line| is_end(line.trim()));
                let end = end.map_or(lines.len(), |end| from + end);
                let own = line.len() - line.trim_start().len();
                let cut = |line: &&str| {
                    let blank = line.len() - line.trim_start().len();
                    line[blank.min(own)..].to_string()
                };
                (lines[from..end].iter().map(cut).collect::<Vec<_>>().join("\n"), end + 1)
            };

            let fence = ['`', '~'].into_iter().find(|c| content.chars().take_while(|d| d == c).count() >= 3);
            if let Some(mark) = fence.filter(|mark| !content.trim_start_matches(*mark).contains(*mark)) {
                let count = content.chars().take_while(|c| *c == mark).count();
                let (code, next) = block(at, &|line| line.len() >= count && line.chars().all(|c| c == mark));
                at = next;
                let about = content.trim_start_matches(mark).trim();
                self.put_code(depth, &code, about.split([' ', ',', '{']).next().unwrap_or_default());
            } else if content == "$$" {
                let (latex, next) = block(at, &|line| line == "$$");
                at = next;
                self.put_equation(depth, &latex);
            } else if let Some(latex) = content.strip_prefix("$$").and_then(|c| c.strip_suffix("$$")) {
                self.put_equation(depth, latex);
            } else if content.starts_with("<!--") {
                let (rest, next) = block(at - 1, &|line| line.contains("-->"));
                let last = lines.get(next - 1).copied().unwrap_or_default();
                at = next;
                self.note("Comments that the text does not show: left out", &format!("{rest} {last}"));
                if let Some((_, after)) = last.split_once("-->").filter(|(_, after)| !after.trim().is_empty()) {
                    self.loose_markdown(after.trim(), depth);
                }
            } else if content == "<aside>" {
                let (inside, next) = block(at, &|line| line == "</aside>");
                at = next;
                self.aside(&inside, depth);
            } else if content.starts_with("<details") {
                // The title is behind it or in the next line.
                let inside = content.split_once('>').map_or("", |(_, rest)| rest).trim();
                let mut summary = inside;
                if inside.is_empty() && lines.get(at).is_some_and(|line| line.trim().starts_with("<summary>")) {
                    summary = lines[at].trim();
                    at += 1;
                }
                let title = summary.trim_start_matches("<summary>").split("</summary>").next().unwrap_or_default();
                let line = self.line(title);
                self.put("toggle", depth, line, false, false);
                base += 1;
            } else if content == "</details>" {
                base = base.saturating_sub(1).max(start);
            } else if let Some(tag) = html_block(content) {
                // Up to an empty line, but not in the middle of a table or list.
                let end = format!("</{}", tag.to_ascii_lowercase());
                let from = at - 1;
                let whole = matches!(tag.to_ascii_lowercase().as_str(), "table" | "ul" | "ol" | "pre")
                    && lines[from..].iter().any(|line| line.to_ascii_lowercase().contains(&end));
                while at < lines.len() {
                    let done = lines[at - 1].to_ascii_lowercase().contains(&end);
                    if if whole { done } else { lines[at].trim().is_empty() } {
                        break;
                    }
                    at += 1;
                }
                let tree = html::parse_loose(&lines[from..at].join("\n"));
                self.flow(&tree.children, depth, &Look::default());
            } else if is_line(content) {
                self.put_data("divider", depth, serde_json::Value::Null);
            } else if content.contains('|') && lines.get(at).is_some_and(|next| next.contains('|') && is_rule(next)) {
                let mut rows = vec![cells(content)];
                at += 1;
                while let Some(line) = lines.get(at).filter(|line| line.contains('|')) {
                    rows.push(cells(line));
                    at += 1;
                }
                self.put_marked_table(depth, &rows);
            } else if content.starts_with('>') {
                let mut quote = Vec::new();
                at -= 1;
                while let Some(more) = lines.get(at).and_then(|line| line.trim_start().strip_prefix('>')) {
                    quote.push(more.strip_prefix(' ').unwrap_or(more));
                    at += 1;
                }
                self.loose_quote(&quote, depth);
            } else if reference(content).is_some() {
                // Its address is in the links that use it.
                let name = reference(content).map(|(name, _)| name).unwrap_or_default();
                let low = text.to_lowercase();
                if low.matches(&format!("[{name}]")).count() < 2 {
                    let line = self.line(content);
                    self.put("p", depth, line, false, false);
                }
            } else if is_heading(content) {
                self.markdown_line(content.trim_end_matches('#').trim_end(), depth);
            } else {
                let mut whole = String::new();
                let mut raw = line;
                loop {
                    let hard = raw.ends_with("  ") || raw.ends_with('\\');
                    let part = raw.trim();
                    whole.push_str(if hard { part.trim_end_matches('\\') } else { part });
                    let Some(next) = lines.get(at).filter(|l| !l.trim().is_empty() && joins) else { break };
                    let trimmed = next.trim();
                    let under = |c: char| trimmed.len() > 1 && trimmed.chars().all(|d| d == c);
                    if !item && (under('=') || under('-')) {
                        at += 1;
                        whole.insert_str(0, if under('=') { "# " } else { "## " });
                        break;
                    }
                    if starts_block(trimmed) || content.starts_with("![") {
                        break;
                    }
                    whole.push(if hard { '\n' } else { ' ' });
                    raw = next;
                    at += 1;
                }
                self.markdown_line(&whole, depth);
            }
        }
    }

    /// The first paragraph is the text of a quote, and the rest is nested in it.
    fn loose_quote(&mut self, lines: &[&str], depth: usize) {
        let first = lines.first().map_or("", |line| line.trim());
        if let Some((kind, title)) = first.strip_prefix("[!").and_then(|rest| rest.split_once(']')) {
            let title = title.trim_start_matches(['-', '+']).trim();
            let mut name = kind.split('|').next().unwrap_or_default().to_lowercase();
            if let Some(letter) = name.get_mut(..1) {
                letter.make_ascii_uppercase();
            }
            // Without a title the first paragraph is the text of the box.
            let mut from = 1;
            let mut text = title.to_string();
            while title.is_empty()
                && let Some(line) = lines.get(from).map(|line| line.trim())
                && !line.is_empty()
                && !starts_block(line)
            {
                text.push_str(if text.is_empty() { "" } else { "\n" });
                text.push_str(line);
                from += 1;
            }
            let line = self.line(if text.is_empty() { &name } else { &text });
            self.put_callout(depth, callout_emoji(kind), line);
            return self.loose_markdown(&lines[from..].join("\n"), depth + 1);
        }
        let end = lines.iter().position(|line| line.trim().is_empty() || starts_block(line.trim()));
        let end = end.unwrap_or(lines.len());
        // A quote can hold several lines here, so they stay as they are.
        let text: Vec<&str> = lines[..end].iter().map(|line| line.trim().trim_end_matches('\\')).collect();
        let line = self.line(&text.join("\n"));
        self.put("quote", depth, line, false, false);
        self.loose_markdown(&lines[end..].join("\n"), depth + 1);
    }

    /// `[[Name#Place|Text]]` or `![[picture.png|300]]`, without the brackets.
    fn wiki<'t>(&mut self, inner: &'t str, look: &mut Look) -> &'t str {
        let (link, shown) = inner.split_once('|').unwrap_or((inner, inner));
        let name = link.split(['#', '^']).next().unwrap_or_default();
        if name.trim().is_empty() {
            self.note("Links to a place in the same page: now plain text", link);
            return shown.trim_start_matches(['#', '^']);
        }
        match self.index.find_name(self.from, link).map(|thing| (thing, self.index.shown(thing))) {
            Some((Thing::File(entry), _)) => {
                self.waiting.push((entry, super::last_part(name).to_string()));
                return if shown.chars().all(|c| c.is_ascii_digit() || c == 'x') { name } else { shown };
            }
            Some((_, Target::Page(uid))) => look.link = format!("page:{uid}"),
            _ => self.note("Links to something that is not in the export", link),
        }
        shown
    }

    fn notion_markdown(&mut self, text: &str, start: usize) {
        let lines: Vec<&str> = text.lines().collect();
        let mut base = start; // Deeper inside <details>.
        let mut deepest = 0; // How deep the next block may be.
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at].trim_end();
            at += 1;
            let content = line.trim_start();
            if content.is_empty() {
                continue;
            }
            let space: usize =
                line[..line.len() - content.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
            // Notion uses 4 spaces for each level, others also 2.
            let level = if space == 2 || space == 3 { 1 } else { space / 4 };
            let depth = base + level.min(deepest);
            // A list item or paragraph can have the next line nested in it.
            deepest = depth - base + 1;
            // The lines up to one that ends the block, without their share of the indent.
            let block = |from: usize, is_end: &dyn Fn(&str) -> bool| {
                let end = lines[from..].iter().position(|line| is_end(line.trim()));
                let end = end.map_or(lines.len(), |end| from + end);
                let text: Vec<&str> = lines[from..end]
                    .iter()
                    .map(|line| {
                        let own = line.len() - line.trim_start().len();
                        &line[own.min(space)..]
                    })
                    .collect();
                (text.join("\n"), end + 1)
            };

            if let Some(language) = content.strip_prefix("```") {
                let ticks: String = content.chars().take_while(|c| *c == '`').collect();
                let (code, next) = block(at, &|line| line.starts_with(&ticks) && line.trim_matches('`').is_empty());
                at = next;
                self.put_code(depth, &code, language.trim_matches(['`', ' ']));
            } else if content == "$$" {
                let (latex, next) = block(at, &|line| line == "$$");
                at = next;
                self.put_equation(depth, &latex);
            } else if content == "<aside>" {
                let (inside, next) = block(at, &|line| line == "</aside>");
                at = next;
                self.aside(&inside, depth);
            } else if content == "<details>" {
                // The next line is its title.
                let summary = lines.get(at).map_or("", |line| line.trim());
                if let Some(title) = summary.strip_prefix("<summary>") {
                    at += 1;
                    let title = title.trim_end_matches("</summary>");
                    let line = self.line(title);
                    self.put("toggle", depth, line, false, false);
                    base += 1;
                }
            } else if content == "</details>" {
                base = usize::saturating_sub(base, 1).max(start);
            } else if matches!(content, "---" | "***" | "___") {
                self.put_data("divider", depth, serde_json::Value::Null);
            } else if content.starts_with('|') && lines.get(at).is_some_and(|next| is_rule(next)) {
                let mut rows = vec![cells(content)];
                at += 1;
                while let Some(line) = lines.get(at).filter(|line| line.trim_start().starts_with('|')) {
                    rows.push(cells(line));
                    at += 1;
                }
                self.put_marked_table(depth, &rows);
            } else if let Some(first) = content.strip_prefix('>') {
                let mut quote = vec![first.strip_prefix(' ').unwrap_or(first)];
                while let Some(more) = lines.get(at).and_then(|line| line.trim_start().strip_prefix('>')) {
                    quote.push(more.strip_prefix(' ').unwrap_or(more));
                    at += 1;
                }
                let line = self.line(&quote.join("\n"));
                self.put("quote", depth, line, false, false);
            } else {
                self.markdown_line(content, depth);
            }
        }
    }

    fn markdown_line(&mut self, content: &str, depth: usize) {
        let hashes = content.bytes().take_while(|b| *b == b'#').count();
        let heads = ["h1", "h2", "h3", "h4", "h5", "h6"];
        if let Some(kind) = hashes.checked_sub(1).and_then(|at| heads.get(at))
            && content[hashes..].starts_with(' ')
        {
            let line = self.line(content[hashes..].trim());
            return self.put(kind, depth, line, false, false);
        }
        let item = ["- ", "* ", "+ "].iter().find_map(|mark| content.strip_prefix(mark));
        let item = item.or(matches!(content, "-" | "*").then_some(""));
        if let Some(item) = item {
            let item = item.trim_start();
            for (mark, done) in [("[ ]", false), ("[x]", true), ("[X]", true)] {
                // "[x](address)" is a link.
                if let Some(text) = item.strip_prefix(mark).filter(|rest| !rest.starts_with('(')) {
                    let line = self.line(text.trim());
                    return self.put("todo", depth, line, done, false);
                }
            }
            let line = self.line(item);
            return self.put("bullet", depth, line, false, false);
        }
        if let Some(item) = numbered(content) {
            let line = self.line(item.trim());
            return self.put("numbered", depth, line, false, false);
        }
        let loose = self.index.kind != Kind::Notion;
        if loose
            && let Some(inner) = content.strip_prefix("![[").and_then(|rest| rest.strip_suffix("]]"))
            && !inner.contains("]]")
        {
            let link = inner.split('|').next().unwrap_or_default();
            match self.index.find_name(self.from, link).map(|thing| (thing, self.index.shown(thing))) {
                Some((Thing::File(entry), _)) => {
                    let name = super::last_part(link).to_string();
                    return self.put_file(depth, entry, &name);
                }
                Some((_, Target::Page(uid))) => {
                    self.note("Pages shown inside another page: now links to them", link);
                    return self.put_page(depth, &uid);
                }
                _ => {}
            }
        }
        // Bear writes the width of a picture behind it.
        let content = match content.split_once("<!--") {
            Some((before, _)) if loose && content.starts_with('!') => before.trim_end(),
            _ => content,
        };
        if let Some(rest) = content.strip_prefix('!')
            && let Some((name, address, end)) = link_at(rest)
            && end == rest.len()
        {
            let address = if loose { address.to_string() } else { unescape(address) };
            return self.put_image(depth, &address, &unescape(name));
        }
        if let Some((name, address, end)) = link_at(content)
            && end == content.len()
        {
            let address = unescape(address);
            // A link to a page is a block if it only says the name of that page.
            let inside = loose
                && match self.index.target(self.from, &address) {
                    Target::File(_) => false,
                    Target::Page(uid) => !self.index.docs.iter().any(|doc| {
                        doc.uid == uid && doc.title.to_lowercase() == unescape(name).to_lowercase()
                    }),
                    _ => true,
                };
            if !inside && !address.contains("://") && !address.starts_with(['#']) && !address.starts_with("mailto:") {
                return self.put_target(depth, &address, &unescape(name));
            }
        }
        let line = self.line(content);
        self.put("p", depth, line, false, false);
    }

    /// Notion writes callouts as `<aside>`, with the emoji in the first line.
    fn aside(&mut self, text: &str, depth: usize) {
        let text = text.trim();
        let (first, rest) = text.split_once([' ', '\n']).unwrap_or((text, ""));
        let emoji = !first.is_empty()
            && first.chars().count() <= 8
            && first.chars().all(|c| !c.is_alphanumeric() && !c.is_ascii());
        let (icon, text) = if emoji { (first, rest.trim()) } else { ("", text) };
        if self.index.kind != Kind::Notion {
            let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
            let line = self.line(&lines.join("\n"));
            return self.put_callout(depth, icon, line);
        }
        // The first paragraphs are its text, and lists and the like are nested in it. A heading at
        // the start is its text too.
        let (head, text) = match text.split_once('\n').unwrap_or((text, "")) {
            (first, rest) if is_heading(first.trim()) => (Some(first.trim().trim_start_matches('#').trim()), rest),
            _ => (None, text),
        };
        let lines: Vec<&str> = text.lines().collect();
        let end = lines.iter().position(|line| starts_block(line.trim())).unwrap_or(lines.len());
        let mut line = Line::new();
        if let Some(head) = head {
            self.marks(head, &Look { bold: true, ..Look::default() }, &mut line);
        }
        let own: Vec<&str> = lines[..end].iter().copied().filter(|line| !line.trim().is_empty()).collect();
        if !own.is_empty() {
            push(&mut line, if head.is_some() { "\n" } else { "" }, &Look::default());
            self.marks(&own.join("\n"), &Look::default(), &mut line);
        }
        self.put_callout(depth, icon, line);
        self.notion_markdown(&lines[end..].join("\n"), depth + 1);
    }

    pub fn line(&mut self, text: &str) -> Line {
        let mut line = Line::new();
        self.marks(text, &Look::default(), &mut line);
        line
    }

    /// Text with `**bold**` and the like.
    fn marks(&mut self, text: &str, look: &Look, line: &mut Line) {
        let mut plain = 0; // Where the text that is not yet in the line starts.
        let mut at = 0;
        while at < text.len() {
            let rest = &text[at..];
            let step = self.mark_at(rest, text[..at].chars().next_back(), look);
            match step {
                Some((inner, mut inside, used)) => {
                    push(line, &text[plain..at], look);
                    match inner {
                        Inner::Wiki(inner) => {
                            let shown = self.wiki(inner, &mut inside);
                            push(line, shown, &inside);
                        }
                        Inner::Marked(inner) => self.marks(inner, &inside, line),
                        Inner::Plain(inner) => push(line, inner, &inside),
                        Inner::Link(inner, address) => {
                            let after = self.link(&unescape(address), inner, &mut inside);
                            self.marks(inner, &inside, line);
                            push(line, &after, look);
                        }
                        Inner::Named(inner, address) => {
                            let after = self.link(&address, inner, &mut inside);
                            self.marks(inner, &inside, line);
                            push(line, &after, look);
                        }
                    }
                    at += used;
                    plain = at;
                }
                None => at += rest.chars().next().map_or(1, char::len_utf8),
            }
        }
        push(line, &text[plain..], look);
    }

    /// What only other Markdown than Notion's has.
    fn loose_mark<'t>(&self, text: &'t str, before: Option<char>, look: &Look) -> Option<(Inner<'t>, Look, usize)> {
        let mut inside = look.clone();
        let wiki = text.strip_prefix("[[").or(text.strip_prefix("![["));
        if let Some(rest) = wiki {
            let end = rest.find("]]").filter(|end| *end > 0 && !rest[..*end].contains('\n'))?;
            return Some((Inner::Wiki(&rest[..end]), inside, text.len() - rest.len() + end + 2));
        }
        if text.starts_with('h') && look.link.is_empty() && !before.is_some_and(char::is_alphanumeric) {
            let address = web_address(text)?;
            inside.link = crate::address(address)?;
            return Some((Inner::Plain(address), inside, address.len()));
        }
        if text.starts_with('[') && link_at(text).is_none() {
            let close = matching(text, b'[', b']')?;
            let shown = &text[1..close];
            let after = &text[close + 1..];
            let second = after.strip_prefix('[').and_then(|rest| rest.split_once(']')).map(|(name, _)| name);
            let name = second.filter(|name| !name.is_empty()).unwrap_or(shown);
            // The index has no such thing: the address goes the way of all links.
            let address = self.refs.get(&name.to_lowercase())?;
            let used = close + 1 + second.map_or(0, |name| name.len() + 2);
            return Some((Inner::Named(shown, address.clone()), inside, used));
        }
        let rest = text.strip_prefix('<')?;
        if let Some(rest) = rest.strip_prefix("!--") {
            let end = rest.find("-->")?;
            return Some((Inner::Plain(""), inside, end + 7));
        }
        let end = rest.find('>')?;
        let tag = &rest[..end];
        if tag.contains("://") || tag.starts_with("mailto:") || (tag.contains('@') && !tag.contains(' ')) {
            let full = if tag.contains(':') { tag.to_string() } else { format!("mailto:{tag}") };
            inside.link = crate::address(&full)?;
            return Some((Inner::Plain(tag), inside, end + 2));
        }
        tagged(text, look)
    }

    fn mark_at<'t>(&self, text: &'t str, before: Option<char>, look: &Look) -> Option<(Inner<'t>, Look, usize)> {
        let mut inside = look.clone();
        let first = text.chars().next()?;
        if self.index.kind != Kind::Notion
            && matches!(first, '[' | '!' | '<' | 'h')
            && let Some(found) = self.loose_mark(text, before, look)
        {
            return Some(found);
        }
        match first {
            '\\' => {
                let next = text[1..].chars().next().filter(char::is_ascii_punctuation)?;
                Some((Inner::Plain(&text[1..1 + next.len_utf8()]), inside, 1 + next.len_utf8()))
            }
            '`' => {
                let count = text.bytes().take_while(|b| *b == b'`').count();
                let end = text[count..].find(&text[..count])?;
                inside.code = true;
                Some((Inner::Plain(&text[count..count + end]), inside, end + 2 * count))
            }
            '<' => match ["<br>", "<br/>", "<br />"].iter().find(|tag| text.starts_with(**tag)) {
                Some(tag) => Some((Inner::Plain("\n"), inside, tag.len())),
                None => tagged(text, look),
            },
            '!' | '[' => {
                let skip = usize::from(first == '!');
                let (name, address, end) = link_at(&text[skip..])?;
                // A link whose text is only marks shows its address.
                let bare = !name.is_empty() && name.chars().all(|c| matches!(c, '*' | '_' | ' '));
                let name = if bare && address.contains("://") { address } else { name };
                Some((Inner::Link(name, address), inside, skip + end))
            }
            '*' if self.index.kind == Kind::Notion && empty_bold(text, before) => {
                let stars = text.bytes().take_while(|b| *b == b'*').count();
                Some((Inner::Plain(""), inside, stars))
            }
            '*' | '_' | '~' | '=' => {
                let marks: [(&str, fn(&mut Look)); 7] = [
                    ("***", |look| (look.bold, look.italic) = (true, true)),
                    ("**", |look| look.bold = true),
                    ("__", |look| look.bold = true),
                    ("~~", |look| look.strike = true),
                    ("==", |look| look.mark = 4),
                    ("*", |look| look.italic = true),
                    ("_", |look| look.italic = true),
                ];
                let (mark, set) = marks.iter().find(|(mark, _)| text.starts_with(mark))?;
                // A `_` inside a word is only a character.
                if first == '_' && before.is_some_and(char::is_alphanumeric) {
                    return None;
                }
                let inner = &text[mark.len()..];
                // Notion also makes the spaces round a word bold.
                let loose = self.index.kind == Kind::Notion && matches!(*mark, "**" | "***");
                if inner.starts_with(char::is_whitespace) && !loose {
                    return None;
                }
                let end = closing(inner, mark, loose)?;
                set(&mut inside);
                Some((Inner::Marked(&inner[..end]), inside, end + 2 * mark.len()))
            }
            _ => None,
        }
    }
}

/// `<u>text</u>` and the like at the start of the text.
fn tagged<'t>(text: &'t str, look: &Look) -> Option<(Inner<'t>, Look, usize)> {
    let mut inside = look.clone();
    let rest = text.strip_prefix('<')?;
    let end = rest.find('>')?;
    let name = rest[..end].split(' ').next()?;
    match name {
        "u" | "ins" => inside.underline = true,
        "b" | "strong" => inside.bold = true,
        "i" | "em" => inside.italic = true,
        "s" | "del" => inside.strike = true,
        "mark" => inside.mark = 4,
        "kbd" | "code" => inside.code = true,
        "sub" | "sup" | "small" | "span" | "font" => {}
        _ => return None,
    }
    let inner = &rest[end + 1..];
    let finish = format!("</{name}>");
    let close = inner.find(&finish)?;
    Some((Inner::Marked(&inner[..close]), inside, 1 + end + 1 + close + finish.len()))
}

/// Stars around nothing, as Notion writes a bold line without text: "****", or "**" alone.
fn empty_bold(text: &str, before: Option<char>) -> bool {
    let stars = text.bytes().take_while(|b| *b == b'*').count();
    let after = text[stars..].chars().next();
    match stars {
        2 => before.is_none() && after.is_none(),
        4..=6 => before.is_none_or(char::is_whitespace) && after.is_none_or(char::is_whitespace),
        _ => false,
    }
}

enum Inner<'a> {
    Marked(&'a str),
    Plain(&'a str),
    Link(&'a str, &'a str),
    /// `[[…]]`
    Wiki(&'a str),
    /// `[text][name]` with the address of that name.
    Named(&'a str, String),
}

/// Where the mark comes again, not in code, not escaped, and not as part of a longer one.
/// `loose`: also after a space, and of four the first two.
fn closing(text: &str, mark: &str, loose: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let letter = mark.as_bytes()[0];
    let mut code = false;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'`' => code = !code,
            b if b == letter && !code => {
                let count = bytes[at..].iter().take_while(|b| **b == letter).count();
                let space = at == 0 || (bytes[at - 1].is_ascii_whitespace() && !loose);
                if loose && at > 0 && count == 2 * mark.len() {
                    return Some(at); // The next bold text follows at once.
                }
                let word = letter == b'_'
                    && text[at + count..].chars().next().is_some_and(char::is_alphanumeric);
                if !space && !word && (count == mark.len() || count == 3 && mark.len() < 3) {
                    // Of "***", the inner mark closes first.
                    return Some(at + count - mark.len());
                }
                if !space && count > 3 {
                    return Some(at + count - mark.len());
                }
                at += count - 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}
