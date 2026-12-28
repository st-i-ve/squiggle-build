//! Merges two versions of a page, or of its record in the list, that came from one version.
//!
//! It works on plain JSON. Lists whose entries have an "id" are merged entry by entry, objects
//! key by key and texts word by word, so data that this version does not know is merged as well.
//! What truly collides is kept twice: the local value in its place and the other one next to it,
//! in a block that people can see. See the table in DESIGN.md.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::keyed::{from_table, is_empty, to_table};
use crate::proto::Kind;
use crate::text::{self, Rich};
use crate::{is_uid, order, random_number};

/// Looks and places: if two sides change these differently, the local one is taken silently.
/// None of them is something a person wrote.
const LOOKS: [&str; 54] = [
    "active", "align", "angle", "any", "background", "border", "bounds", "box", "closed", "color",
    "colour", "cover", "created", "depth", "edited", "fill", "folded", "font", "group", "h",
    "header", "height", "hidden", "icon", "index", "ink", "lang", "layer", "locked", "mark", "mode", "next", "open", "order", "parent", "place", "points",
    "rotate", "rotation", "rules", "scale", "shown", "size", "sorts", "stroke", "style", "tint", "turn",
    "views", "w", "width", "x", "xywh", "y",
];

/// Keys whose strings are written by people and can be merged word by word.
const TEXTS: [&str; 10] = [
    "body", "caption", "comment", "content", "description", "formula", "label", "name", "text",
    "title",
];

const NOTE_COPY: &str = "Edited in two places at once. One version is above this note, the other \
                         one is below it.";
const NOTE_LIST: &str = "Edited in two places at once. This is what the other place had:";

struct Conflict {
    path: Vec<String>,
    other: Value,
}

struct Merger<'a> {
    new_id: &'a mut dyn FnMut() -> String,
    conflicts: Vec<Conflict>,
    /// Which cells of the current table or database hold plain text. `None`: all of them.
    text_cells: Option<HashSet<String>>,
    /// Inside a table or database: collisions are listed below it instead of copying entries.
    in_grid: bool,
}

/// `base` is the version both came from, or `None` if that is not known; then nothing counts as
/// deleted. All ids have to be there: see `fill_ids`.
pub fn merge(
    kind: Kind,
    base: Option<&Value>,
    local: &Value,
    remote: &Value,
    new_id: &mut dyn FnMut() -> String,
) -> Value {
    if local == remote || base == Some(remote) {
        return local.clone();
    }
    if base == Some(local) {
        return remote.clone();
    }
    let mut merger =
        Merger { new_id, conflicts: Vec::new(), text_cells: None, in_grid: false };
    match kind {
        Kind::Page => merger.page(base, local, remote),
        Kind::Meta => merger.meta(base, local, remote),
    }
}

/// For the app, when a merge arrives while there are newer changes in memory: `was` became
/// `now`, and meanwhile the app has `mine`. `None`: it has to wait, because `was` has no ids yet.
pub fn rebase(kind: Kind, was: Option<&Value>, mine: &Value, now: &Value) -> Option<Value> {
    if was == Some(mine) {
        return Some(now.clone());
    }
    let mut copies = [was.cloned().unwrap_or(Value::Null), mine.clone()];
    if copies.iter_mut().any(|copy| fill_ids(copy, &mut crate::new_uid)) {
        return None;
    }
    Some(merge(kind, was, mine, now, &mut crate::new_uid))
}

impl Merger<'_> {
    fn page(&mut self, base: Option<&Value>, local: &Value, remote: &Value) -> Value {
        let merged = self.value(&mut Vec::new(), base, Some(local), Some(remote));
        let mut merged = merged.unwrap_or_else(|| local.clone());
        // What collided outside of the blocks, such as a page property.
        if !self.conflicts.is_empty() {
            let lines = std::mem::take(&mut self.conflicts);
            let lines = lines.iter().map(|c| format!("{}: {}", c.path.join(", "), show(&c.other)));
            let note = self.note(0, &listed(lines));
            if let Some(blocks) = merged.get_mut("blocks").and_then(Value::as_array_mut) {
                blocks.push(note);
            }
        }
        merged
    }

    fn meta(&mut self, base: Option<&Value>, local: &Value, remote: &Value) -> Value {
        let merged = self.value(&mut Vec::new(), base, Some(local), Some(remote));
        let mut merged = merged.unwrap_or_else(|| local.clone());
        for conflict in std::mem::take(&mut self.conflicts) {
            if conflict.path == ["title"] {
                let both = format!("{} / {}", show(&merged["title"]), show(&conflict.other));
                merged["title"] = both.into();
            }
        }
        if base.is_none() {
            // Without a common version, a page that one side still shows is not in the Trash.
            let both = local["trashed"] == true && remote["trashed"] == true;
            merged["trashed"] = both.into();
        }
        merged
    }

    /// `None`: it is not there, or was deleted.
    fn value(
        &mut self,
        path: &mut Vec<String>,
        base: Option<&Value>,
        local: Option<&Value>,
        remote: Option<&Value>,
    ) -> Option<Value> {
        if local == remote || base == remote {
            return local.cloned();
        }
        if base == local {
            return remote.cloned();
        }
        let (local, remote) = match (local, remote) {
            (Some(local), Some(remote)) => (local, remote),
            // One deleted it. If the other one worked on it, it stays.
            (Some(one), None) | (None, Some(one)) => {
                // On a whiteboard, moving something is work, too.
                let drawn = path.iter().rev().nth(1).is_some_and(|key| key == "items");
                let same = !drawn && base.is_some_and(|base| same_work(base, one));
                return (!same).then(|| one.clone());
            }
            (None, None) => return None,
        };
        let last = path.last().map_or("", String::as_str);
        let merged = match (local, remote) {
            (Value::Object(l), Value::Object(r)) if two_choices(last, base, l, r) => None,
            (Value::Object(l), Value::Object(r)) => {
                let base = base.and_then(Value::as_object);
                Some(Value::Object(self.object(path, base, l, r)))
            }
            (Value::Array(l), Value::Array(r)) => {
                let base = base.and_then(Value::as_array).map(Vec::as_slice);
                if last == "blocks" && keyed(l, "id") && keyed(r, "id") {
                    Some(Value::Array(self.blocks(base.unwrap_or_default(), l, r)))
                } else if spans(l) && spans(r) {
                    let base = base.map(|b| Rich::read(&Value::Array(b.to_vec())));
                    merge_text(base, Rich::read(local), Rich::read(remote)).map(|t| t.to_value())
                } else if let Some(key) =
                    ["id", "file", list_key(last)].into_iter().find(|k| keyed(l, k) && keyed(r, k))
                {
                    let base = base.filter(|base| keyed(base, key)).unwrap_or_default();
                    Some(Value::Array(self.list(path, key, base, l, r)))
                } else if l.iter().chain(r).all(Value::is_string)
                    || in_cells(path)
                    || path.iter().any(|key| key == "views")
                {
                    Some(Value::Array(merge_set(base.unwrap_or_default(), l, r)))
                } else {
                    None
                }
            }
            (Value::String(l), Value::String(r)) if self.is_text(path) => {
                let base = base.and_then(Value::as_str).map(Rich::plain);
                merge_text(base, Rich::plain(l), Rich::plain(r)).map(|t| t.text().into())
            }
            // "star:red": another icon here and another colour there are both kept.
            (Value::String(l), Value::String(r)) if last == "icon" => {
                let base = base.and_then(Value::as_str).unwrap_or_default();
                merge_icon(base, l, r).map(Value::from)
            }
            // Times of a database row.
            (Value::Number(l), Value::Number(r)) if last == "created" || last == "edited" => {
                let l_first = l.as_f64() < r.as_f64();
                Some(if l_first == (last == "created") { local.clone() } else { remote.clone() })
            }
            _ => None,
        };
        merged.or_else(|| {
            if !is_look(path) {
                self.conflicts.push(Conflict { path: path.clone(), other: remote.clone() });
            }
            Some(local.clone())
        })
    }

    fn is_text(&self, path: &[String]) -> bool {
        if in_cells(path) {
            let column = &path[path.len() - 1];
            return self.text_cells.as_ref().is_none_or(|cells| cells.contains(column));
        }
        let footnote = path.len() == 2 && path[0] == "footnotes";
        footnote || path.last().is_some_and(|key| TEXTS.contains(&key.as_str()))
    }

    fn object(
        &mut self,
        path: &mut Vec<String>,
        base: Option<&Map<String, Value>>,
        local: &Map<String, Value>,
        remote: &Map<String, Value>,
    ) -> Map<String, Value> {
        let mut out = Map::new();
        let keys = local.keys().chain(remote.keys().filter(|key| !local.contains_key(*key)));
        for key in keys {
            let drawn = path.last().is_some_and(|key| key == "items");
            let before = self.conflicts.len();
            path.push(key.clone());
            let old = base.and_then(|base| base.get(key));
            if let Some(value) = self.value(path, old, local.get(key), remote.get(key)) {
                out.insert(key.clone(), value);
            }
            path.pop();
            if drawn && self.conflicts.len() > before {
                // A shape on a whiteboard whose text was changed on both sides: keep both.
                self.conflicts.truncate(before);
                if let Some(mut other) = remote.get(key).cloned() {
                    for place in other
                        .get_mut("box")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                        .take(2)
                    {
                        *place = json!(place.as_f64().unwrap_or(0.0) + 24.0);
                    }
                    // As long as its neighbours' ids, unless those are so short that they run out.
                    let taken = |id: &str, out: &Map<String, Value>| {
                        local.contains_key(id) || remote.contains_key(id) || out.contains_key(id)
                    };
                    let mut id = (self.new_id)();
                    for _ in 0..8 {
                        let short = id.get(..key.len()).unwrap_or(&id);
                        if !taken(short, &out) {
                            id.truncate(short.len());
                            break;
                        }
                        id = (self.new_id)();
                    }
                    out.insert(id, other);
                }
            }
        }
        out
    }

    /// A list of things with ids.
    fn list(
        &mut self,
        path: &mut Vec<String>,
        key: &str,
        base: &[Value],
        local: &[Value],
        remote: &[Value],
    ) -> Vec<Value> {
        let (b, l, r) = (index(base, key), index(local, key), index(remote, key));
        let mut merged: HashMap<String, Vec<Value>> = HashMap::new();
        let mut done = HashSet::new();
        for id in l.order.iter().chain(&r.order).filter(|id| done.insert((*id).clone())) {
            path.push(id.clone());
            let before = self.conflicts.len();
            let value = self.value(path, b.get(id), l.get(id), r.get(id));
            path.pop();
            let Some(value) = value else { continue };
            let mut values = vec![value];
            if self.conflicts.len() > before && !self.in_grid && key == "id" {
                // Something like a shape whose text was changed on both sides: keep both.
                self.conflicts.truncate(before);
                if let Some(other) = r.get(id) {
                    values.push(self.copy(other));
                }
            }
            merged.insert(id.clone(), values);
        }
        let keep = |id: &str| merged.contains_key(id);
        let ids = order::merge(&b.ids(), &l.ids(), &r.ids(), keep);
        ids.iter().filter_map(|id| merged.remove(id)).flatten().collect()
    }

    /// The same thing under a new id, moved a little if it has a place on a whiteboard.
    fn copy(&mut self, value: &Value) -> Value {
        let mut out = value.clone();
        out["id"] = if value["id"].is_number() {
            random_number().into()
        } else {
            (self.new_id)().into()
        };
        for key in ["x", "y"] {
            if let Some(place) = out.get(key).and_then(Value::as_f64) {
                out[key] = json!(place + 24.0);
            }
        }
        out
    }

    // ---- blocks ----

    fn blocks(&mut self, base: &[Value], local: &[Value], remote: &[Value]) -> Vec<Value> {
        let (b, l, r) = (index(base, "id"), index(local, "id"), index(remote, "id"));
        let mut merged: HashMap<String, (Value, Vec<Value>)> = HashMap::new();
        let mut done = HashSet::new();
        for id in l.order.iter().chain(&r.order).filter(|id| done.insert((*id).clone())) {
            let new = match (l.get(id), r.get(id)) {
                (Some(local), Some(remote)) => Some(self.block(b.get(id), local, remote)),
                (local, remote) => self
                    .value(&mut Vec::new(), b.get(id), local, remote)
                    .map(|block| (block, Vec::new())),
            };
            if let Some(new) = new {
                merged.insert(id.clone(), new);
            }
        }
        let keep = |id: &str| merged.contains_key(id);
        let ids = order::merge(&b.ids(), &l.ids(), &r.ids(), keep);

        // Notes go below everything that is nested in their block.
        let mut out = Vec::new();
        let mut waiting: Vec<(u64, Vec<Value>)> = Vec::new();
        for (block, notes) in ids.iter().filter_map(|id| merged.remove(id)) {
            let depth = depth(&block);
            while waiting.last().is_some_and(|(above, _)| *above >= depth) {
                out.extend(waiting.pop().into_iter().flat_map(|(_, notes)| notes));
            }
            out.push(block);
            if !notes.is_empty() {
                waiting.push((depth, notes));
            }
        }
        while let Some((_, notes)) = waiting.pop() {
            out.extend(notes);
        }
        out
    }

    /// The merged block, and what goes below it if something collided.
    fn block(
        &mut self,
        base: Option<&Value>,
        local: &Value,
        remote: &Value,
    ) -> (Value, Vec<Value>) {
        if local == remote || base == Some(remote) {
            return (local.clone(), Vec::new());
        }
        if base == Some(local) {
            return (remote.clone(), Vec::new());
        }
        let outer = std::mem::take(&mut self.conflicts);
        let outer_grid = std::mem::replace(&mut self.in_grid, false);
        let grid = ["table", "database"]
            .into_iter()
            .find(|kind| local["type"] == *kind && remote["type"] == *kind);
        let result = match grid {
            Some(kind) => self.grid(kind, base, local, remote),
            None => self.plain_block(base, local, remote),
        };
        self.conflicts = outer;
        self.in_grid = outer_grid;
        result
    }

    fn plain_block(
        &mut self,
        base: Option<&Value>,
        local: &Value,
        remote: &Value,
    ) -> (Value, Vec<Value>) {
        let merged = self.value(&mut Vec::new(), base, Some(local), Some(remote));
        let mut merged = merged.unwrap_or_else(|| local.clone());
        // Two different kinds: `data` belongs to the kind that was chosen, so it is not mixed.
        if local["type"] != remote["type"] {
            self.conflicts.retain(|conflict| conflict.path == ["text"]);
            let (winner, loser) =
                if merged["type"] == local["type"] { (local, remote) } else { (remote, local) };
            let old = base.map_or(&Value::Null, |base| &base["data"]);
            let has_text = |block: &Value| block.get("text").is_some();
            if !same_work(old, &loser["data"]) || has_text(loser) != has_text(winner) {
                self.conflicts.push(Conflict { path: vec!["data".into()], other: Value::Null });
            }
            merged = winner.clone();
            if let (Some(l), Some(r)) = (local.get("text"), remote.get("text")) {
                let read = |value: &Value| Rich::read(value);
                let old = base.and_then(|base| base.get("text")).map(read);
                match merge_text(old, read(l), read(r)) {
                    Some(text) => merged["text"] = text.to_value(),
                    None => merged = local.clone(),
                }
            }
        }
        if self.conflicts.is_empty() {
            return (merged, Vec::new());
        }
        let copy = self.copy(remote);
        let note = self.note(depth(&merged), NOTE_COPY);
        // Of two different kinds, both are shown exactly as they were.
        let first = if local["type"] == remote["type"] { merged } else { local.clone() };
        (first, vec![note, copy])
    }

    fn note(&mut self, depth: u64, text: &str) -> Value {
        let id = (self.new_id)();
        let mut note = json!({ "id": id, "type": "callout", "text": [{ "t": text }] });
        if depth > 0 {
            note["depth"] = depth.into();
        }
        note
    }

    // ---- tables and databases ----

    fn grid(
        &mut self,
        kind: &str,
        base: Option<&Value>,
        local: &Value,
        remote: &Value,
    ) -> (Value, Vec<Value>) {
        let table = kind == "table";
        let base = base.filter(|base| base["type"] == kind);
        let data = |block: &Value| {
            if table { from_table(&block["data"]) } else { block["data"].clone() }
        };
        let old = base.map(data);
        let (mut l, mut r) = (data(local), data(remote));
        self.in_grid = true;
        self.text_cells = None;
        if !table {
            if let Some(old) = &old {
                renumber(old, &mut l, &r);
            }
            self.changed_types(old.as_ref(), &mut l, &mut r);
            let is_text = |p: &Value| matches!(p["type"].as_str(), Some("title" | "text") | None);
            let texts = items(&l, "properties").chain(items(&r, "properties"));
            self.text_cells = Some(texts.filter(|p| is_text(p)).filter_map(|p| id(p, "id")).collect());
        }

        // The rest of the block, such as its depth, goes the general way.
        let bare = |block: &Value| {
            let mut block = block.clone();
            block["data"] = Value::Null;
            block
        };
        let (bare_l, bare_r) = (bare(local), bare(remote));
        let block = self.value(&mut Vec::new(), base.map(bare).as_ref(), Some(&bare_l), Some(&bare_r));
        let mut block = block.unwrap_or(bare_l);
        let merged = self.value(&mut Vec::new(), old.as_ref(), Some(&l), Some(&r));
        let mut merged = merged.unwrap_or_else(|| l.clone());
        let columns = if table { "columns" } else { "properties" };
        restore(&mut merged, old.as_ref(), columns, &l, &r);

        let conflicts = std::mem::take(&mut self.conflicts);
        let lines: Vec<String> =
            conflicts.iter().map(|c| describe(c, &merged, columns, &r)).collect();
        block["data"] = if table { to_table(merged) } else { merged };
        self.text_cells = None;
        if lines.is_empty() {
            return (block, Vec::new());
        }
        let note = self.note(depth(&block), &listed(lines.into_iter()));
        (block, vec![note])
    }

    /// One side gave a column another type, which rewrote all of its cells. What the other side
    /// typed there meanwhile does not fit the new type, so it goes into the note.
    fn changed_types(&mut self, old: Option<&Value>, l: &mut Value, r: &mut Value) {
        let of = |data: &Value, column: &str| -> Option<Value> {
            find(data, "properties", column).map(|p| p["type"].clone())
        };
        let columns: Vec<String> = items(l, "properties").filter_map(|p| id(p, "id")).collect();
        for column in columns {
            let (Some(a), Some(b)) = (of(l, &column), of(r, &column)) else { continue };
            if a == b {
                continue;
            }
            let remote_wins = old.and_then(|old| of(old, &column)) == Some(a);
            let (winner, loser) = if remote_wins { (&*r, &mut *l) } else { (&*l, &mut *r) };
            let shown = loser.clone();
            for row in loser["rows"].as_array_mut().into_iter().flatten() {
                let Some(row_id) = id(row, "id") else { continue };
                let cell = |data: &Value| -> Value {
                    find(data, "rows", &row_id).map_or(Value::Null, |r| r["cells"][&column].clone())
                };
                let was = old.map_or(Value::Null, cell);
                let mine = row["cells"][&column].clone();
                if mine != was && !is_empty(&mine) {
                    let path = ["rows", &row_id, "cells", &column].map(String::from).to_vec();
                    let other = show_cell(&shown, "properties", &column, &mine).into();
                    self.conflicts.push(Conflict { path, other });
                }
                let new = cell(winner);
                if let Some(cells) = row["cells"].as_object_mut() {
                    if is_empty(&new) {
                        cells.remove(&column);
                    } else {
                        cells.insert(column.clone(), new);
                    }
                }
            }
        }
    }
}

/// Two devices gave a new row the same number: the local one gets another.
fn renumber(old: &Value, local: &mut Value, remote: &Value) {
    let clashes: Vec<String> = items(local, "rows")
        .filter_map(|row| {
            let id = id(row, "id")?;
            let other = find(remote, "rows", &id)?;
            (find(old, "rows", &id).is_none() && other != row).then_some(id)
        })
        .collect();
    for row in local["rows"].as_array_mut().into_iter().flatten() {
        if id(row, "id").is_some_and(|id| clashes.contains(&id)) {
            row["id"] = random_number().into();
        }
    }
}

/// Brings back columns and options that one side deleted while the other one used them.
fn restore(merged: &mut Value, old: Option<&Value>, columns: &str, l: &Value, r: &Value) {
    let mut missing: Vec<Value> = Vec::new();
    let mut options: Vec<(String, Value)> = Vec::new();
    for row in items(merged, "rows") {
        let before = id(row, "id").and_then(|id| find(old?, "rows", &id));
        let cells = row["cells"].as_object();
        for (column, cell) in cells.into_iter().flatten() {
            if before.is_some_and(|row| row["cells"].get(column) == Some(cell)) {
                continue; // Nobody touched it.
            }
            let known = find(merged, columns, column);
            let either = || find(l, columns, column).or_else(|| find(r, columns, column));
            if known.is_none() {
                if let Some(old) = either()
                    && !missing.contains(old)
                {
                    missing.push(old.clone());
                }
                continue;
            }
            let chosen = cell.as_array().map_or(std::slice::from_ref(cell), Vec::as_slice);
            for option in chosen.iter().filter(|option| option.is_number()) {
                let has = |column: &Value| {
                    items(column, "options").find(|known| known["id"] == *option).cloned()
                };
                if known.and_then(has).is_none()
                    && let Some(old) = [l, r]
                        .into_iter()
                        .find_map(|side| find(side, columns, column).and_then(has))
                {
                    let new = (column.clone(), old);
                    if !options.contains(&new) {
                        options.push(new);
                    }
                }
            }
        }
    }
    let Some(list) = merged.get_mut(columns).and_then(Value::as_array_mut) else { return };
    for (column, option) in options {
        let at = list.iter_mut().find(|value| id(value, "id").as_ref() == Some(&column));
        if let Some(column) = at.and_then(Value::as_object_mut) {
            let known = column.entry("options").or_insert_with(|| json!([]));
            if let Some(known) = known.as_array_mut() {
                known.push(option);
            }
        }
    }
    list.append(&mut missing);
}

/// One line of the note below a table.
fn describe(conflict: &Conflict, merged: &Value, columns: &str, remote: &Value) -> String {
    let path: Vec<&str> = conflict.path.iter().map(String::as_str).collect();
    let name = |column: &str| {
        let place = items(merged, columns).position(|c| id(c, "id").as_deref() == Some(column));
        let named = find(merged, columns, column).and_then(|c| c["name"].as_str());
        named.map_or(format!("column {}", place.map_or(0, |i| i + 1)), str::to_string)
    };
    match path.as_slice() {
        ["rows", row, "cells", column] => {
            let place = items(merged, "rows").position(|r| id(r, "id").as_deref() == Some(*row));
            let place = place.map_or(0, |i| i + 1);
            let title = items(merged, "properties")
                .find(|p| p["type"] == "title")
                .and_then(|p| Some(show(&find(merged, "rows", row)?["cells"][id(p, "id")?])))
                .filter(|title| !title.is_empty() && *title != "null");
            let row = title.map_or(format!("row {place}"), |title| format!("\"{title}\""));
            let value = show_cell(remote, columns, column, &conflict.other);
            format!("{row}, {}: {value}", name(column))
        }
        [list, entry, rest @ ..] if *list == columns => {
            format!("{} of {}: {}", rest.join(" "), name(entry), show(&conflict.other))
        }
        _ => format!("{}: {}", path.join(" "), show(&conflict.other)),
    }
}

/// A cell the way a person reads it: options by name.
fn show_cell(data: &Value, columns: &str, column: &str, cell: &Value) -> String {
    let options = find(data, columns, column).map_or(&Value::Null, |c| &c["options"]);
    let one = |value: &Value| {
        let option = options.as_array().into_iter().flatten().find(|o| o["id"] == *value);
        option.and_then(|o| o["name"].as_str()).map_or_else(|| show(value), str::to_string)
    };
    match cell {
        Value::Array(list) if !spans(list) => list.iter().map(one).collect::<Vec<_>>().join(", "),
        cell => one(cell),
    }
}

fn show(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(list) if spans(list) => Rich::read(value).text(),
        other => other.to_string(),
    }
}

fn listed(lines: impl Iterator<Item = String>) -> String {
    let mut out = NOTE_LIST.to_string();
    lines.for_each(|line| {
        out.push('\n');
        out.push_str(&line);
    });
    out
}

// ---- small things ----

/// A cover or an icon is one of several things: a picture, a colour, an emoji. If both sides chose
/// another thing, mixing them would show neither. Numbers, such as how far a cover is moved up,
/// are settings of it and do not count.
fn two_choices(
    last: &str,
    base: Option<&Value>,
    l: &Map<String, Value>,
    r: &Map<String, Value>,
) -> bool {
    let chosen = |map: &Map<String, Value>| -> Map<String, Value> {
        let kept = map.iter().filter(|(_, value)| !value.is_number());
        kept.map(|(key, value)| (key.clone(), value.clone())).collect()
    };
    let same_kind = l.len() == r.len() && l.keys().all(|key| r.contains_key(key));
    if !["cover", "icon"].contains(&last) || (same_kind && !l.contains_key("file")) {
        return false;
    }
    let old = base.and_then(Value::as_object).map(chosen);
    let (l, r) = (chosen(l), chosen(r));
    l != r && old.as_ref() != Some(&l) && old.as_ref() != Some(&r)
}

fn merge_icon(base: &str, l: &str, r: &str) -> Option<String> {
    // A picture has no colour that could go to another icon.
    if [base, l, r].iter().any(|icon| icon.starts_with(crate::files::PICTURE_ICON)) {
        return Some(if l == base { r } else { l }.to_string());
    }
    let parts = |icon: &str| {
        let (name, color) = icon.split_once(':').unwrap_or((icon, ""));
        (name.to_string(), color.to_string())
    };
    let (b, l, r) = (parts(base), parts(l), parts(r));
    let pick = |b: String, l: String, r: String| if l == b { r } else { l };
    let (name, color) = (pick(b.0, l.0, r.0), pick(b.1, l.1, r.1));
    Some(if color.is_empty() { name } else { format!("{name}:{color}") })
}

fn merge_text(base: Option<Rich>, local: Rich, remote: Rich) -> Option<Rich> {
    match base {
        Some(base) => text::merge(&base, &local, &remote),
        // Nothing to compare with: only take one if it has all of the other.
        None => match text::wider(&local.text(), &remote.text())? {
            true => Some(local),
            false => Some(remote),
        },
    }
}

/// Lists of plain values, such as tags: what one side added is added, what it took out is out.
fn merge_set(base: &[Value], local: &[Value], remote: &[Value]) -> Vec<Value> {
    let stays = |v: &&Value| remote.contains(v) || !base.contains(v);
    let mut out: Vec<Value> = local.iter().filter(stays).cloned().collect();
    let new = remote.iter().filter(|v| !base.contains(v) && !local.contains(v));
    out.extend(new.cloned());
    out
}

struct Index<'a> {
    order: Vec<String>,
    values: HashMap<String, &'a Value>,
}

impl<'a> Index<'a> {
    fn get(&self, id: &str) -> Option<&'a Value> {
        self.values.get(id).copied()
    }

    fn ids(&self) -> Vec<&str> {
        self.order.iter().map(String::as_str).collect()
    }
}

fn index<'a>(list: &'a [Value], key: &str) -> Index<'a> {
    let mut out = Index { order: Vec::new(), values: HashMap::new() };
    for value in list {
        if let Some(id) = id(value, key)
            && out.values.insert(id.clone(), value).is_none()
        {
            out.order.push(id);
        }
    }
    out
}

/// What tells the entries of a list apart if they have no id.
fn list_key(list: &str) -> &'static str {
    match list {
        "views" => "view",
        "props" => "name",
        "replies" => "at",
        "sorts" | "rules" => "property",
        _ => "id",
    }
}

/// Views of older files have no id, but there was only one of each type.
fn id(value: &Value, key: &str) -> Option<String> {
    if key == "view" {
        return id(value, "id").or_else(|| id(value, "type"));
    }
    match value.get(key)? {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

fn items<'a>(data: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    data.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn find<'a>(data: &'a Value, key: &str, wanted: &str) -> Option<&'a Value> {
    items(data, key).find(|value| id(value, "id").as_deref() == Some(wanted))
}

/// Whether every entry has an id and no two are the same.
fn keyed(list: &[Value], key: &str) -> bool {
    let mut seen = HashSet::new();
    list.iter().all(|value| id(value, key).is_some_and(|id| seen.insert(id)))
}

/// Whether this is formatted text.
fn spans(list: &[Value]) -> bool {
    list.iter().all(|span| span["t"].is_string() && span.get("id").is_none())
}

fn depth(block: &Value) -> u64 {
    block.get("depth").and_then(Value::as_u64).unwrap_or(0)
}

fn in_cells(path: &[String]) -> bool {
    path.len() >= 2 && ["cells", "kept"].contains(&path[path.len() - 2].as_str())
}

fn is_look(path: &[String]) -> bool {
    if path.first().is_some_and(|key| key == "views") && path.last().is_some_and(|key| key == "name") {
        return false; // The name somebody gave a view.
    }
    // Behind these come names that people chose, or ids.
    let named = |i: usize| i > 0 && ["cells", "properties", "columns"].contains(&path[i - 1].as_str());
    (0..path.len()).any(|i| !named(i) && LOOKS.contains(&path[i].as_str()))
}

/// Whether two versions differ in nothing that a person wrote.
fn same_work(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let keys = a.keys().chain(b.keys()).filter(|key| !LOOKS.contains(&key.as_str()));
            let mut keys = keys;
            let null = &Value::Null;
            keys.all(|key| same_work(a.get(key).unwrap_or(null), b.get(key).unwrap_or(null)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_work(a, b))
        }
        _ => a == b,
    }
}

/// Gives every block, table row and table column that has no id a random one, and all but the
/// first of those that share one. Returns whether anything changed.
pub fn fill_ids(value: &mut Value, new_id: &mut dyn FnMut() -> String) -> bool {
    let mut changed = false;
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if key == "blocks" {
                    changed |= fill_list(value, new_id);
                }
                changed |= fill_ids(value, new_id);
            }
        }
        Value::Array(list) => {
            for value in list {
                if value["type"] == "table"
                    && let Some(data) = value.get_mut("data").and_then(Value::as_object_mut)
                {
                    changed |= fill_table(data, new_id);
                }
                changed |= fill_ids(value, new_id);
            }
        }
        _ => {}
    }
    changed
}

fn fill_list(list: &mut Value, new_id: &mut dyn FnMut() -> String) -> bool {
    let mut changed = false;
    let mut seen = HashSet::new();
    for entry in list.as_array_mut().into_iter().flatten() {
        let good = entry["id"].as_str().is_some_and(|id| is_uid(id) && seen.insert(id.to_string()));
        if let Some(entry) = entry.as_object_mut()
            && !good
        {
            let id = new_id();
            seen.insert(id.clone());
            entry.insert("id".into(), id.into());
            changed = true;
        }
    }
    changed
}

fn fill_table(data: &mut Map<String, Value>, new_id: &mut dyn FnMut() -> String) -> bool {
    let mut changed = false;
    // As many columns as the longest row has cells, or the last ones would have no name.
    let rows = data.get("rows").and_then(Value::as_array);
    let cells = |row: &Value| row["cells"].as_array().map_or(0, Vec::len);
    let widest = rows.into_iter().flatten().map(cells).max().unwrap_or(0);
    let columns = data.entry("columns").or_insert_with(|| json!([]));
    if let Some(columns) = columns.as_array_mut() {
        while columns.len() < widest {
            columns.push(json!({}));
            changed = true;
        }
    }
    changed |= fill_list(columns, new_id);
    if let Some(rows) = data.get_mut("rows") {
        changed |= fill_list(rows, new_id);
    }
    changed
}

/// Whether a record of a page says that the page was deleted for good.
pub fn is_gone(meta: &Value) -> bool {
    meta.get("gone").is_some()
}
