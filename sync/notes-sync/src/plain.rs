//! The words of a page, for searching.

use notes_model::{database, table};
use serde_json::Value;

use crate::text::Rich;

/// The text of every block that has any, with the block's id.
pub fn lines(page: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in page["blocks"].as_array().into_iter().flatten() {
        let data = &block["data"];
        let mut text = Rich::read(&block["text"]).text();
        match block["type"].as_str() {
            Some("table") => text = table::plain_text(data),
            Some("database") => text = database::plain_text(data),
            _ => words(data, &mut text),
        }
        if !text.trim().is_empty() {
            out.push((block["id"].as_str().unwrap_or_default().to_string(), text));
        }
    }
    // Comments, properties, whiteboards.
    let mut rest = page.clone();
    if let Some(rest) = rest.as_object_mut() {
        rest.remove("blocks");
    }
    let mut text = String::new();
    words(&rest, &mut text);
    if !text.is_empty() {
        out.push((String::new(), text));
    }
    out
}

/// Every string that is not a name for the program itself.
fn words(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if !["id", "file", "type", "lang", "icon", "order", "parent"].contains(&key.as_str()) {
                    words(value, out);
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|value| words(value, out)),
        Value::String(text) if !text.is_empty() => {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(text);
        }
        _ => {}
    }
}

/// The line that has one of the words, cut to a readable length.
pub fn excerpt(text: &str, words: &[String]) -> String {
    let has = |line: &&str| {
        let low = line.to_lowercase();
        words.iter().any(|word| low.contains(word))
    };
    let line = text.lines().find(has).or(text.lines().next()).unwrap_or_default();
    line.chars().take(200).collect()
}
