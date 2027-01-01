//! What Markdown files say about themselves: the lines between two `---` at the top, and the
//! #tags in the text.

use serde_json::{Map, Value, json};

use super::Prop;
use super::grid::{self, DayFirst};

/// Names with their values, in order, and the text that follows them.
pub fn split(text: &str) -> (Vec<(String, Vec<String>)>, &str) {
    let none = (Vec::new(), text);
    let Some(rest) = text.strip_prefix("---\n") else { return none };
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        at += line.len();
        let line = line.trim_end();
        if line == "---" || line == "..." {
            return (found, &rest[at..]);
        }
        let inner = line.trim_start();
        if inner.is_empty() || inner.starts_with('#') {
            continue;
        }
        let item = inner.strip_prefix("- ").or((inner == "-").then_some(""));
        if let Some((_, values)) = found.last_mut()
            && (item.is_some() || inner.len() < line.len())
        {
            let value = unquote(item.unwrap_or(inner));
            if !value.is_empty() {
                values.push(value);
            }
            continue;
        }
        // Anything that is not such a list is text that starts with a line.
        let Some((name, value)) = line.split_once(':') else { return none };
        if !value.is_empty() && !value.starts_with(' ') {
            return none;
        }
        let value = value.trim();
        let values = match value.strip_prefix('[').and_then(|value| value.strip_suffix(']')) {
            // [[Name]] is a link.
            Some(list) if !list.starts_with('[') => parts(list),
            _ if matches!(value, "" | "|" | ">" | "|-" | ">-") => Vec::new(),
            _ => vec![unquote(value)],
        };
        found.push((unquote(name), values));
    }
    none
}

fn parts(list: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quote = None;
    for c in list.chars() {
        match c {
            ',' if quote.is_none() => out.push(String::new()),
            c => {
                if quote == Some(c) {
                    quote = None;
                } else if quote.is_none() && matches!(c, '"' | '\'') {
                    quote = Some(c);
                }
                if let Some(last) = out.last_mut() {
                    last.push(c);
                }
            }
        }
    }
    out.iter().map(|part| unquote(part)).filter(|part| !part.is_empty()).collect()
}

fn unquote(text: &str) -> String {
    let text = text.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = text.strip_prefix(quote).and_then(|text| text.strip_suffix(quote)) {
            return inner.replace("\\\"", "\"");
        }
    }
    text.to_string()
}

/// Puts them into the fields of a page. Returns the title, if there is one.
pub fn fields(front: &[(String, Vec<String>)], out: &mut Map<String, Value>) -> Option<String> {
    let mut title = None;
    let mut props = Vec::new();
    for (name, values) in front {
        match name.to_lowercase().as_str() {
            "title" if !values.is_empty() => title = Some(values.join(" ")),
            "tags" | "tag" => {
                for value in values {
                    value.split([',', ' ']).for_each(|tag| add_tag(out, tag));
                }
            }
            _ => props.push(prop(name, &values.join(", "), None)),
        }
    }
    if !props.is_empty() {
        out.insert("props".into(), props.into());
    }
    title
}

/// The properties of a page of Notion that is in no database.
pub fn from_props(props: &[Prop], first: DayFirst) -> Map<String, Value> {
    let one = |p: &Prop| match p.cell.check {
        Some(on) => json!({ "name": p.name, "type": "checkbox", "value": if on { "yes" } else { "" } }),
        None => prop(&p.name, &p.cell.shown(), first),
    };
    let list: Vec<Value> = props.iter().map(one).collect();
    Map::from_iter([("props".to_string(), list.into())])
}

fn prop(name: &str, value: &str, first: DayFirst) -> Value {
    let plain = value.trim();
    let digits = plain.trim_start_matches('-');
    // "007" and "1e5" are names, not numbers.
    let number = digits.starts_with(|c: char| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && (digits.len() < 2 || !digits.starts_with('0') || digits.starts_with("0."))
        && digits.len() < 16
        && plain.parse::<f64>().is_ok();
    let (kind, value) = match grid::day(plain, first) {
        Some((day, true)) => ("date", day),
        _ if plain == "true" => ("checkbox", "yes".into()),
        _ if plain == "false" => ("checkbox", String::new()),
        _ if number => ("number", plain.into()),
        _ => ("text", value.to_string()),
    };
    json!({ "name": name, "type": kind, "value": value })
}

fn add_tag(out: &mut Map<String, Value>, tag: &str) {
    let tag: String = tag.trim().trim_matches('#').chars().take(60).collect();
    let list = out.entry("tags").or_insert_with(|| json!([]));
    let Some(list) = list.as_array_mut().filter(|_| !tag.is_empty()) else { return };
    let known = |old: &Value| old.as_str().is_some_and(|old| old.to_lowercase() == tag.to_lowercase());
    if !list.iter().any(known) {
        list.push(tag.into());
    }
}

/// `#tag` and `#tag/below` in the text, which also stay where they are.
pub fn hashtags(text: &str, out: &mut Map<String, Value>) {
    let mut fence = false;
    for line in text.lines() {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            fence = !fence;
        }
        if fence {
            continue;
        }
        // Every second part is code.
        for part in line.split('`').step_by(2) {
            for word in part.split_whitespace().filter_map(|word| word.strip_prefix('#')) {
                let end = word.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/')));
                let tag = &word[..end.unwrap_or(word.len())];
                let rest = &word[tag.len()..];
                // "#1" is a number, and "#a(b)" something else.
                if tag.chars().any(char::is_alphabetic) && !rest.starts_with(['(', '[', '=', '"']) {
                    add_tag(out, tag.trim_end_matches('/'));
                }
            }
        }
    }
    if out.get("tags").and_then(Value::as_array).is_some_and(Vec::is_empty) {
        out.remove("tags");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter() {
        let text = "---\ntitle: \"A: b\"\ntags: [one, 'two']\nday: 2024-03-01\nlist:\n  - x\n  - y\ndone: true\nn: 4.5\nid: 007\n---\n# Text";
        let (front, rest) = split(text);
        assert_eq!(rest, "# Text");
        let mut out = Map::new();
        assert_eq!(fields(&front, &mut out).as_deref(), Some("A: b"));
        assert_eq!(out["tags"], json!(["one", "two"]));
        let props: Vec<String> = (out["props"].as_array().unwrap().iter())
            .map(|p| format!("{} {} {}", p["name"], p["type"], p["value"]).replace('"', ""))
            .collect();
        assert_eq!(props, ["day date 2024-03-01", "list text x, y", "done checkbox yes", "n number 4.5", "id text 007"]);
    }

    #[test]
    fn a_line_at_the_top_is_not_always_front_matter() {
        for text in ["---\nHello\n---\n", "---\nkey: value\n", "text", "---\nhttp://a.b\n---\n"] {
            assert_eq!(split(text), (Vec::new(), text));
        }
    }

    #[test]
    fn tags_in_the_text() {
        let mut out = Map::new();
        hashtags("# Title\n#work and #work/deep, `#code` #1\n```\n#no\n```\nx#y #Work", &mut out);
        assert_eq!(out["tags"], json!(["work", "work/deep"]));
    }
}
