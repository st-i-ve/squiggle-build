//! What a page has beside its title and blocks: properties, tags, cover, times, comments and
//! footnotes. It is one JSON object, so fields from newer versions survive. Changes can be undone
//! like any other edit; only times are written without a step of their own.

use std::rc::Rc;

use serde_json::{Value, json};

use crate::canvas::Canvas;
use crate::{COMMENT, Change, Doc, Tag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropKind {
    Text,
    Number,
    /// `2026-12-26`
    Date,
    Checkbox,
}

const PROP_KINDS: [(PropKind, &str); 4] = [
    (PropKind::Text, "text"),
    (PropKind::Number, "number"),
    (PropKind::Date, "date"),
    (PropKind::Checkbox, "checkbox"),
];

impl PropKind {
    pub fn from_name(name: &str) -> Self {
        PROP_KINDS.iter().find(|(_, known)| *known == name).map_or(PropKind::Text, |(kind, _)| *kind)
    }

    pub fn name(self) -> &'static str {
        PROP_KINDS.iter().find(|(kind, _)| *kind == self).map_or("text", |(_, name)| name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub name: String,
    pub kind: PropKind,
    /// As it is typed and shown. A checkbox has "yes" or "".
    pub value: String,
}

/// The value as it belongs in a property of this kind, or `None` if it does not fit.
pub fn clean_value(kind: PropKind, typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Some(String::new());
    }
    match kind {
        PropKind::Text => Some(typed.into()),
        PropKind::Checkbox => Some(if typed == "yes" { "yes" } else { "" }.into()),
        PropKind::Number => {
            let plain = if typed.contains('.') { typed.replace(',', "") } else { typed.replace(',', ".") };
            let number: f64 = plain.replace(' ', "").parse().ok()?;
            number.is_finite().then(|| number.to_string())
        }
        PropKind::Date => date(typed),
    }
}

/// Reads `2026-12-26` or `26.12.2026` or `26/12/2026` and writes the first form.
fn date(typed: &str) -> Option<String> {
    let parts: Vec<u32> =
        typed.split(['-', '.', '/']).map(|part| part.trim().parse().ok()).collect::<Option<_>>()?;
    let [a, b, c] = parts[..] else { return None };
    let (year, month, day) = if a > 31 { (a, b, c) } else { (c, b, a) };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    ((1000..=9999).contains(&year) && (1..=days).contains(&day))
        .then(|| format!("{year:04}-{month:02}-{day:02}"))
}

/// A tag as it is stored: no spaces around it, no "#" in front, not too long.
pub fn clean_tag(typed: &str) -> String {
    let words: Vec<&str> = typed.trim().trim_start_matches('#').split_whitespace().collect();
    words.join(" ").chars().take(60).collect()
}

/// The tags in the JSON of a page.
pub fn tags_in(meta: &Value) -> Vec<String> {
    let tags = meta.get("tags").and_then(Value::as_array);
    tags.into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

impl Doc {
    /// Without a step to undo. `Null` removes the field.
    pub(crate) fn put_field(&mut self, key: &str, value: Value) {
        let map = Rc::make_mut(&mut self.meta);
        let Some(map) = map.as_object_mut() else { return };
        if value.is_null() {
            map.remove(key);
        } else {
            map.insert(key.into(), value);
        }
        self.version += 1;
    }

    pub fn set_time(&mut self, key: &str, milliseconds: u64) {
        self.put_field(key, milliseconds.into());
    }

    /// When the page was "created" or "edited", in milliseconds since 1970.
    pub fn time(&self, key: &str) -> Option<u64> {
        self.meta.get(key).and_then(Value::as_u64)
    }

    /// Changes one field as a step to undo. `Null` removes it.
    pub fn set_field(&mut self, key: &str, value: Value) -> Change {
        let at = self.sel.focus.block;
        let change = self.apply(at..at, Vec::new(), self.sel, Tag::Other);
        self.join_field(key, value);
        change
    }

    /// Makes a change of a field part of the edit that was just made.
    pub(crate) fn join_field(&mut self, key: &str, value: Value) {
        let before = self.meta.get(key).cloned().unwrap_or_default();
        self.put_field(key, value.clone());
        if let Some(edit) = self.undo.last_mut() {
            edit.meta.push((key.into(), before, value));
        }
    }

    // ---- properties ----

    pub fn props(&self) -> Vec<Prop> {
        let list = self.meta.get("props").and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .map(|prop| {
                let part = |key: &str| prop.get(key).and_then(Value::as_str).unwrap_or("");
                Prop {
                    name: part("name").into(),
                    kind: PropKind::from_name(part("type")),
                    value: part("value").into(),
                }
            })
            .collect()
    }

    /// Changes the list in place, so that fields we do not know stay with their property.
    fn edit_props(&mut self, f: impl FnOnce(&mut Vec<Value>)) -> Change {
        let list = self.meta.get("props").and_then(Value::as_array);
        let mut list = list.cloned().unwrap_or_default();
        f(&mut list);
        let value = if list.is_empty() { Value::Null } else { Value::Array(list) };
        self.set_field("props", value)
    }

    pub fn add_prop(&mut self, name: &str, kind: PropKind) -> Change {
        let name = self.free_name(name);
        self.edit_props(|list| {
            list.push(json!({ "name": name, "type": kind.name(), "value": "" }));
        })
    }

    fn free_name(&self, name: &str) -> String {
        let taken = self.props();
        let mut out = name.to_string();
        let mut number = 2;
        while taken.iter().any(|prop| prop.name == out) {
            out = format!("{name} {number}");
            number += 1;
        }
        out
    }

    /// `None` if there is no such property or the value does not fit it.
    pub fn set_prop(&mut self, at: usize, typed: &str) -> Option<Change> {
        let prop = self.props().into_iter().nth(at)?;
        let value = clean_value(prop.kind, typed)?;
        (value != prop.value).then(|| self.edit_props(|list| list[at]["value"] = value.into()))
    }

    pub fn rename_prop(&mut self, at: usize, name: &str) -> Option<Change> {
        let name = name.trim();
        let prop = self.props().into_iter().nth(at)?;
        if name.is_empty() || name == prop.name {
            return None;
        }
        let name = self.free_name(name);
        Some(self.edit_props(|list| list[at]["name"] = name.into()))
    }

    pub fn remove_prop(&mut self, at: usize) -> Option<Change> {
        (at < self.props().len()).then(|| self.edit_props(|list| drop(list.remove(at))))
    }

    // ---- tags ----

    pub fn tags(&self) -> Vec<String> {
        tags_in(&self.meta)
    }

    fn set_tags(&mut self, tags: Vec<String>) -> Change {
        self.set_field("tags", if tags.is_empty() { Value::Null } else { tags.into() })
    }

    pub fn add_tag(&mut self, typed: &str) -> Option<Change> {
        let tag = clean_tag(typed);
        let mut tags = self.tags();
        if tag.is_empty() || tags.iter().any(|known| known.to_lowercase() == tag.to_lowercase()) {
            return None;
        }
        tags.push(tag);
        Some(self.set_tags(tags))
    }

    /// Takes a tag away, or gives it another name.
    pub fn change_tag(&mut self, tag: &str, new: Option<&str>) -> Option<Change> {
        let old = self.tags();
        let mut tags: Vec<String> = Vec::new();
        for known in &old {
            let name = if known == tag { new } else { Some(known.as_str()) };
            if let Some(name) = name.filter(|name| !tags.iter().any(|t| t == name)) {
                tags.push(name.into());
            }
        }
        (tags != old).then(|| self.set_tags(tags))
    }

    // ---- templates ----

    pub fn is_template(&self) -> bool {
        self.meta.get("template").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn set_template(&mut self, on: bool) -> Change {
        self.set_field("template", if on { true.into() } else { Value::Null })
    }

    /// A new page with this one's content. Comments and times stay behind.
    pub fn from_template(&self) -> Doc {
        let mut blocks = self.blocks.clone();
        for block in &mut blocks {
            block.id = 0;
            block.uid = Rc::default();
            block.text.set_bits(0..block.text.len(), COMMENT, 0);
            if block.kind == crate::Kind::Database {
                // Two rows must not share one page: deleting either would take it away.
                let mut data = (*block.data).clone();
                for row in data.get_mut("rows").and_then(Value::as_array_mut).into_iter().flatten() {
                    row.as_object_mut().map(|row| row.remove("page"));
                }
                block.data = Rc::new(data);
            }
        }
        let mut doc = Doc::new(self.title.clone(), blocks);
        doc.board = Canvas::from_value(&self.board.to_value());
        doc.set_meta((*self.meta).clone());
        for key in ["template", "comments", "created", "edited", "id", "lock"] {
            doc.put_field(key, Value::Null);
        }
        doc
    }

    /// Nothing was written here yet.
    pub fn is_blank(&self) -> bool {
        matches!(&self.blocks[..], [only] if only.kind == crate::Kind::P && only.text.is_empty())
    }

    /// Puts a template's content into this empty page, as a step to undo.
    pub fn use_template(&mut self, template: &Doc) -> Option<Change> {
        if !self.is_blank() {
            return None;
        }
        let mut new = template.from_template();
        // Numbers of blocks belong to one page each.
        new.blocks.iter_mut().for_each(|block| block.id = 0);
        let first = new.sel;
        let change = self.apply(0..1, new.blocks, first, Tag::Other);
        // What the page already has wins.
        for (key, value) in new.meta.as_object().into_iter().flatten() {
            if self.meta.get(key).is_none() {
                self.join_field(key, value.clone());
            }
        }
        Some(change)
    }
}
