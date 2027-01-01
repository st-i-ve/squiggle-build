//! Formatted text in a cell: spans in the same form as the text of a block in the page file.

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub link: String,
}

fn spans(value: &Value) -> Vec<Map<String, Value>> {
    match value {
        Value::Array(items) => items.iter().filter_map(Value::as_object).cloned().collect(),
        Value::String(text) => json!({ "t": text }).as_object().cloned().into_iter().collect(),
        _ => Vec::new(),
    }
}

fn text_of(span: &Map<String, Value>) -> &str {
    span.get("t").and_then(Value::as_str).unwrap_or_default()
}

pub fn runs(value: &Value) -> Vec<Run> {
    let on = |span: &Map<String, Value>, key: &str| span.get(key) == Some(&Value::Bool(true));
    let run = |span: &Map<String, Value>| Run {
        text: text_of(span).to_string(),
        bold: on(span, "b"),
        italic: on(span, "i"),
        underline: on(span, "u"),
        strike: on(span, "s"),
        code: on(span, "code"),
        link: span.get("link").and_then(Value::as_str).unwrap_or_default().to_string(),
    };
    spans(value).iter().filter(|span| !text_of(span).is_empty()).map(run).collect()
}

/// Each character with the format it has.
type Letters = Vec<(char, Map<String, Value>)>;

fn letters(value: &Value) -> Letters {
    let mut all = Vec::new();
    for mut span in spans(value) {
        let text = text_of(&span).to_string();
        span.remove("t");
        all.extend(text.chars().map(|c| (c, span.clone())));
    }
    all
}

fn join(letters: Letters) -> Value {
    let mut spans: Vec<(String, Map<String, Value>)> = Vec::new();
    for (letter, format) in letters {
        match spans.last_mut() {
            Some((text, last)) if *last == format => text.push(letter),
            _ => spans.push((letter.to_string(), format)),
        }
    }
    let span = |(text, mut format): (String, Map<String, Value>)| {
        format.insert("t".into(), json!(text));
        Value::Object(format)
    };
    Value::Array(spans.into_iter().map(span).collect())
}

/// The cell after typing: what stayed at both ends keeps its format, and what is new takes the
/// format of the character before it.
pub fn retype(value: &Value, text: &str) -> Value {
    let old = letters(value);
    let new: Vec<char> = text.chars().collect();
    let start = old.iter().zip(&new).take_while(|((a, _), b)| a == *b).count();
    let most = old.len().min(new.len()) - start;
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(most)
        .take_while(|((a, _), b)| a == *b)
        .count();
    let format = match start.checked_sub(1) {
        Some(before) => old[before].1.clone(),
        None => old.first().map(|first| first.1.clone()).unwrap_or_default(),
    };
    let mut all: Letters = old[..start].to_vec();
    all.extend(new[start..new.len() - end].iter().map(|c| (*c, format.clone())));
    all.extend_from_slice(&old[old.len() - end..]);
    join(all)
}

/// Switches bold and the like for some characters: off only if all of them have it.
pub fn format(value: &Value, key: &str, from: usize, to: usize) -> Option<Value> {
    if !["b", "i", "u", "s", "code"].contains(&key) {
        return None;
    }
    let mut all = letters(value);
    let part = all.get_mut(from..to.max(from))?;
    if part.is_empty() {
        return None;
    }
    let on = !part.iter().all(|(_, format)| format.get(key) == Some(&Value::Bool(true)));
    for (_, format) in part {
        if on {
            format.insert(key.into(), json!(true));
        } else {
            format.remove(key);
        }
    }
    Some(join(all))
}
