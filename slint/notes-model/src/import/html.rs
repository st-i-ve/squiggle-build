//! Reads the HTML that Notion writes into a tree.
//!
//! Notion nests blocks inside `<p>`, which a browser would pull apart. Here an element ends
//! where its end tag is, so the nesting stays as it was in Notion.

/// Elements deeper than this are read as if they were siblings.
const MAX_OPEN: usize = 200;
const EMPTY: [&str; 13] = [
    "br", "img", "hr", "meta", "link", "input", "col", "area", "base", "embed", "source", "track",
    "wbr",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text(String),
    Element(Element),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub tag: String,
    attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    pub fn has(&self, class: &str) -> bool {
        self.classes().any(|known| known == class)
    }

    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or_default().split_whitespace()
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(Node::element)
    }

    /// The first element inside this one that fits, in reading order.
    pub fn find(&self, fits: &dyn Fn(&Element) -> bool) -> Option<&Element> {
        self.elements().find_map(|e| if fits(e) { Some(e) } else { e.find(fits) })
    }

    pub fn find_all<'a>(&'a self, fits: &dyn Fn(&Element) -> bool, out: &mut Vec<&'a Element>) {
        for element in self.elements() {
            if fits(element) {
                out.push(element);
            } else {
                element.find_all(fits, out);
            }
        }
    }

    pub fn tag(&self, tag: &str) -> Option<&Element> {
        self.find(&|e| e.tag == tag)
    }

    pub fn class(&self, class: &str) -> Option<&Element> {
        self.find(&|e| e.has(class))
    }

    /// All text inside, as it is.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.push_text(&mut out);
        out
    }

    fn push_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                Node::Text(text) => out.push_str(text),
                Node::Element(e) if e.tag == "br" => out.push('\n'),
                Node::Element(e) => e.push_text(out),
            }
        }
    }
}

impl Node {
    pub fn element(&self) -> Option<&Element> {
        match self {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        }
    }

    pub fn is_blank(&self) -> bool {
        matches!(self, Node::Text(text) if text.trim().is_empty())
    }
}

pub fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let found = end.and_then(|end| Some((entity(&rest[1..end])?, end)));
        match found {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "bull" => '•',
        "middot" => '·',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "deg" => '°',
        "plusmn" => '±',
        "times" => '×',
        "divide" => '÷',
        "frac12" => '½',
        "frac14" => '¼',
        "rarr" => '→',
        "larr" => '←',
        "uarr" => '↑',
        "darr" => '↓',
        "ne" => '≠',
        "le" => '≤',
        "ge" => '≥',
        "infin" => '∞',
        "ensp" | "emsp" | "thinsp" => ' ',
        "shy" => '\u{ad}',
        "iexcl" => '¡',
        "iquest" => '¿',
        "szlig" => 'ß',
        "aelig" => 'æ',
        "AElig" => 'Æ',
        "oslash" => 'ø',
        "Oslash" => 'Ø',
        "aring" => 'å',
        "Aring" => 'Å',
        "ccedil" => 'ç',
        "Ccedil" => 'Ç',
        "ntilde" => 'ñ',
        "Ntilde" => 'Ñ',
        "auml" => 'ä',
        "Auml" => 'Ä',
        "ouml" => 'ö',
        "Ouml" => 'Ö',
        "uuml" => 'ü',
        "Uuml" => 'Ü',
        "euml" => 'ë',
        "iuml" => 'ï',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "agrave" => 'à',
        "egrave" => 'è',
        "ograve" => 'ò',
        "ugrave" => 'ù',
        "acirc" => 'â',
        "ecirc" => 'ê',
        "icirc" => 'î',
        "ocirc" => 'ô',
        "ucirc" => 'û',
        "Eacute" => 'É',
        "Agrave" => 'À',
        _ => return None,
    })
}

/// A start tag, from the character after `<`. Also returns where it ends and whether it is
/// closed by itself.
fn start_tag(html: &str, from: usize) -> (Element, usize, bool) {
    let bytes = html.as_bytes();
    let is_name = |b: u8| !b.is_ascii_whitespace() && !matches!(b, b'>' | b'/' | b'=');
    let mut at = from;
    while at < bytes.len() && is_name(bytes[at]) {
        at += 1;
    }
    let mut element = Element { tag: html[from..at].to_ascii_lowercase(), ..Element::default() };
    let mut closed = false;
    while at < bytes.len() && bytes[at] != b'>' {
        if !is_name(bytes[at]) {
            closed = bytes[at] == b'/';
            at += 1;
            continue;
        }
        closed = false;
        let name = at;
        while at < bytes.len() && is_name(bytes[at]) {
            at += 1;
        }
        let name = html[name..at].to_ascii_lowercase();
        let mut value = String::new();
        if bytes.get(at) == Some(&b'=') {
            at += 1;
            match bytes.get(at) {
                Some(quote @ (b'"' | b'\'')) => {
                    let start = at + 1;
                    let len = bytes[start..].iter().position(|b| b == quote);
                    let end = len.map_or(bytes.len(), |len| start + len);
                    value = decode(&html[start..end]);
                    at = (end + 1).min(bytes.len());
                }
                _ => {
                    let start = at;
                    while at < bytes.len() && !bytes[at].is_ascii_whitespace() && bytes[at] != b'>' {
                        at += 1;
                    }
                    value = decode(&html[start..at]);
                }
            }
        }
        element.attrs.push((name, value));
    }
    (element, (at + 1).min(bytes.len()), closed)
}

/// Where `what` starts at or after `from`, or the end.
fn next(html: &str, from: usize, what: &str) -> usize {
    html[from..].find(what).map_or(html.len(), |at| from + at)
}

/// Which open elements a new one ends, in pages where end tags are left out, and at which
/// element to stop looking.
fn ends(tag: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match tag {
        "li" => (&["li", "p"], &["ul", "ol", "menu"]),
        "tr" => (&["tr", "td", "th"], &["table"]),
        "td" | "th" => (&["td", "th"], &["table", "tr"]),
        "tbody" | "tfoot" | "thead" => (&["tr", "td", "th", "tbody", "thead"], &["table"]),
        "dt" | "dd" => (&["dt", "dd", "p"], &["dl"]),
        "p" | "div" | "ul" | "ol" | "dl" | "table" | "pre" | "blockquote" | "figure" | "hr" | "h1"
        | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article" | "form" | "header" | "footer"
        | "aside" | "main" | "nav" | "details" => (&["p"], &["div", "td", "th", "li", "blockquote", "section"]),
        _ => (&[], &[]),
    }
}

/// Notion's HTML, where every element has its end tag: see the top.
pub fn parse(html: &str) -> Element {
    read(html, false)
}

/// XML, such as in the files of Word. The names are in lower case.
pub fn parse_xml(xml: &str) -> Element {
    read(xml, false)
}

/// Any other HTML: end tags can be missing, and line ends in the source mean nothing.
pub fn parse_loose(html: &str) -> Element {
    let mut page = read(html, true);
    squeeze(&mut page);
    page
}

/// Elements that do not end the line they are in.
const IN_LINE: [&str; 31] = [
    "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "cite", "code", "data", "del", "dfn", "em",
    "font", "i", "ins", "kbd", "label", "mark", "q", "s", "samp", "small", "span", "strike",
    "strong", "sub", "sup", "time", "u", "var",
];

/// Makes one space of several, also where they are in different elements of a line.
fn squeeze(element: &mut Element) {
    squeeze_in(element, &mut true);
}

fn squeeze_in(element: &mut Element, after_space: &mut bool) {
    for node in &mut element.children {
        match node {
            Node::Text(text) => {
                let mut out = String::with_capacity(text.len());
                for c in text.chars() {
                    let space = matches!(c, ' ' | '\n' | '\t' | '\r' | '\u{c}');
                    if !space {
                        out.push(c);
                    } else if !*after_space {
                        out.push(' ');
                    }
                    *after_space = space;
                }
                *text = out;
            }
            Node::Element(inner) => {
                let tag = inner.tag.as_str();
                if matches!(tag, "pre" | "textarea") {
                    *after_space = true;
                } else if tag == "img" {
                    *after_space = false;
                } else if IN_LINE.contains(&tag) {
                    squeeze_in(inner, after_space);
                } else {
                    squeeze_in(inner, &mut true);
                    *after_space = true;
                }
            }
        }
    }
}

/// Never fails. The result is an element without a name that holds the whole page.
fn read(html: &str, loose: bool) -> Element {
    let bytes = html.as_bytes();
    let mut open = vec![Element::default()];
    let mut at = 0;
    while at < html.len() {
        let after = bytes.get(at + 1).copied().unwrap_or(b' ');
        if bytes[at] != b'<' || !(after.is_ascii_alphabetic() || matches!(after, b'/' | b'!' | b'?')) {
            // The first one can be a `<` that is only text.
            let from = at + usize::from(bytes[at] == b'<');
            let end = next(html, from, "<");
            push(&mut open, Node::Text(decode(&html[at..end])));
            at = end;
        } else if html[at..].starts_with("<!--") {
            at = (next(html, at + 4, "-->") + 3).min(html.len());
        } else if after == b'!' || after == b'?' {
            at = (next(html, at, ">") + 1).min(html.len());
        } else if after == b'/' {
            let end = next(html, at, ">");
            let name = html[at + 2..end].trim().to_ascii_lowercase();
            // The one at 0 is the page itself.
            let from = open.iter().rposition(|e| e.tag == name).filter(|from| *from > 0);
            if let Some(from) = from {
                while open.len() > from {
                    close(&mut open);
                }
            }
            at = (end + 1).min(html.len());
        } else {
            let (element, end, closed) = start_tag(html, at + 1);
            at = end;
            if loose {
                let (ended, stop) = ends(&element.tag);
                for from in (1..open.len()).rev() {
                    let tag = open[from].tag.as_str();
                    if ended.contains(&tag) {
                        while open.len() > from {
                            close(&mut open);
                        }
                    } else if stop.contains(&tag) {
                        break;
                    }
                }
            }
            if matches!(element.tag.as_str(), "script" | "style") {
                if !closed {
                    let finish = format!("</{}", element.tag);
                    at = (next(html, next(html, at, &finish), ">") + 1).min(html.len());
                }
            } else if closed || EMPTY.contains(&element.tag.as_str()) || open.len() > MAX_OPEN {
                push(&mut open, Node::Element(element));
            } else {
                open.push(element);
            }
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.pop().unwrap_or_default()
}

fn push(open: &mut [Element], node: Node) {
    if let Some(last) = open.last_mut() {
        last.children.push(node);
    }
}

fn close(open: &mut Vec<Element>) {
    if let Some(element) = open.pop() {
        push(open, Node::Element(element));
    }
}
