//! Changes to many items at once. Each function is one step of undo, or part of the open one.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::{Align, Body, Canvas, Color, Dash, Form, Group, Id, Item, Point, Rect, links, order, pt};
use crate::{BOLD, Block, Kind, Text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Front,
    Forward,
    Backward,
    Back,
}

/// Runs `f` as one step, with everything that has to follow it.
pub fn step<R>(canvas: &mut Canvas, f: impl FnOnce(&mut Canvas) -> R) -> R {
    let alone = !canvas.is_open();
    canvas.begin();
    let result = f(canvas);
    settle(canvas);
    if alone {
        canvas.commit();
    }
    result
}

/// Fits groups around their members, drops empty ones and lets connectors follow.
pub fn settle(canvas: &mut Canvas) {
    let mut touched = canvas.touched();
    if touched.is_empty() {
        return;
    }
    let ids: Vec<Id> = touched.iter().copied().collect();
    links::follow(canvas, &ids);
    touched.extend(canvas.touched());
    // Members of groups that are gone belong to nothing.
    let gone: HashSet<Id> = touched.iter().copied().filter(|id| canvas.get(*id).is_none()).collect();
    if !gone.is_empty() {
        let lost = |item: &&std::rc::Rc<Item>| item.parent.is_some_and(|p| gone.contains(&p));
        let lost: Vec<Id> = canvas.items().filter(lost).map(|item| item.id).collect();
        for id in lost {
            canvas.modify(id, |item| item.parent = None);
        }
    }
    let mut groups: Vec<(usize, Id)> = canvas
        .items()
        .filter(|item| matches!(item.body, Body::Group(_)))
        .map(|item| (depth(canvas, item.id), item.id))
        .collect();
    groups.sort_unstable_by(|a, b| b.cmp(a)); // The innermost first.
    for (_, id) in groups {
        match canvas.children(id).map(|item| item.bounds()).reduce(Rect::union) {
            None => canvas.remove(id),
            Some(rect) if canvas.get(id).is_some_and(|group| group.rect != rect) => {
                canvas.modify(id, |group| group.rect = rect);
            }
            Some(_) => {}
        }
    }
}

/// How many groups an item is in. A loop, which only a merge could make, ends at 64.
fn depth(canvas: &Canvas, id: Id) -> usize {
    let mut at = canvas.get(id).and_then(|item| item.parent);
    let mut depth = 0;
    while let Some(id) = at.filter(|_| depth < 64) {
        depth += 1;
        at = canvas.get(id).and_then(|item| item.parent);
    }
    depth
}

/// The outermost group an item is in, or the item itself. Stops below `inside`.
pub fn outermost(canvas: &Canvas, id: Id, inside: Option<Id>) -> Id {
    let mut at = id;
    for _ in 0..64 {
        let parent = canvas.get(at).and_then(|item| item.parent).filter(|p| Some(*p) != inside);
        let group = parent.and_then(|p| canvas.get(p));
        match group {
            Some(group) if matches!(group.body, Body::Group(_)) => at = group.id,
            _ => break,
        }
    }
    at
}

pub fn bounds(canvas: &Canvas, ids: &[Id]) -> Option<Rect> {
    ids.iter().filter_map(|id| canvas.get(*id)).map(|item| item.rect.turned(item.turn)).reduce(Rect::union)
}

fn free(canvas: &Canvas, id: Id) -> bool {
    canvas.get(id).is_some_and(|item| !item.locked)
}

pub fn delete(canvas: &mut Canvas, ids: &[Id]) {
    let ids: Vec<Id> = ids.iter().copied().filter(|id| free(canvas, *id)).collect();
    step(canvas, |canvas| {
        let gone = canvas.with_children(ids);
        links::let_go(canvas, &gone);
        for id in gone {
            canvas.remove(id);
        }
    });
}

pub fn shift(canvas: &mut Canvas, ids: &[Id], by: Point) {
    let ids: Vec<Id> = ids.iter().copied().filter(|id| free(canvas, *id)).collect();
    step(canvas, |canvas| {
        for id in canvas.with_children(ids) {
            canvas.modify(id, |item| shift_item(item, by));
        }
    });
}

/// A connector only moves with the ends that hang on nothing.
pub fn shift_item(item: &mut Item, by: Point) {
    if let Body::Connector(line) = &mut item.body {
        links::move_line(line, by);
    } else {
        item.rect = item.rect.moved(by);
    }
}

pub fn align(canvas: &mut Canvas, ids: &[Id], side: Side) {
    let Some(all) = bounds(canvas, ids) else { return };
    step(canvas, |canvas| {
        for id in ids {
            let Some(one) = bounds(canvas, &[*id]) else { continue };
            let by = match side {
                Side::Left => pt(all.x - one.x, 0.0),
                Side::Center => pt(all.center().x - one.center().x, 0.0),
                Side::Right => pt(all.right() - one.right(), 0.0),
                Side::Top => pt(0.0, all.y - one.y),
                Side::Middle => pt(0.0, all.center().y - one.center().y),
                Side::Bottom => pt(0.0, all.bottom() - one.bottom()),
            };
            shift(canvas, &[*id], by);
        }
    });
}

/// The same space between all of them. The two outer ones stay where they are.
pub fn distribute(canvas: &mut Canvas, ids: &[Id], down: bool) {
    let start = |r: &Rect| if down { r.y } else { r.x };
    let size = |r: &Rect| if down { r.h } else { r.w };
    let mut all: Vec<(Id, Rect)> =
        ids.iter().filter_map(|id| Some((*id, bounds(canvas, &[*id])?))).collect();
    if all.len() < 3 {
        return;
    }
    all.sort_by(|a, b| start(&a.1).total_cmp(&start(&b.1)));
    let from = start(&all[0].1);
    let end = all.iter().map(|(_, r)| start(r) + size(r)).fold(from, f32::max);
    let used: f32 = all.iter().map(|(_, r)| size(r)).sum();
    let space = (end - from - used) / (all.len() - 1) as f32;
    step(canvas, |canvas| {
        let mut at = from;
        for (id, rect) in &all {
            let by = at - start(rect);
            shift(canvas, &[*id], if down { pt(0.0, by) } else { pt(by, 0.0) });
            at += size(rect) + space;
        }
    });
}

/// Moves items over or under others. They keep their order among themselves.
pub fn layer(canvas: &mut Canvas, ids: &[Id], to: Layer) {
    let moving = canvas.with_children(ids.iter().copied());
    let sorted: Vec<(Id, String)> =
        canvas.items().map(|item| (item.id, item.order.clone())).collect();
    let mine: Vec<usize> = (0..sorted.len()).filter(|i| moving.contains(&sorted[*i].0)).collect();
    let (Some(first), Some(last)) = (mine.first(), mine.last()) else { return };
    let others: Vec<usize> = (0..sorted.len()).filter(|i| !moving.contains(&sorted[*i].0)).collect();
    // How many of the others will lie below.
    let below = match to {
        Layer::Front => others.len(),
        Layer::Back => 0,
        Layer::Forward => (others.partition_point(|i| i < last) + 1).min(others.len()),
        Layer::Backward => others.partition_point(|i| i < first).saturating_sub(1),
    };
    let mut low = below.checked_sub(1).map(|i| sorted[others[i]].1.clone());
    let high = others.get(below).map(|i| sorted[*i].1.clone());
    if low.is_none() && high.is_none() {
        return; // Nothing to be above or below.
    }
    step(canvas, |canvas| {
        if low.is_none() {
            // Going down, each key is made below the one before it.
            let mut high = high.clone();
            for i in mine.iter().rev() {
                let key = order::between(None, high.as_deref());
                canvas.modify(sorted[*i].0, |item| item.order = key.clone());
                high = Some(key);
            }
            return;
        }
        for i in &mine {
            let key = order::between(low.as_deref(), high.as_deref());
            canvas.modify(sorted[*i].0, |item| item.order = key.clone());
            low = Some(key);
        }
    });
}

/// The new group. It takes the place of its topmost member.
pub fn group(canvas: &mut Canvas, ids: &[Id]) -> Option<Id> {
    if ids.len() < 2 {
        return None;
    }
    let parent = canvas.get(ids[0])?.parent;
    let same = ids.iter().all(|id| canvas.get(*id).is_some_and(|item| item.parent == parent));
    let rect = bounds(canvas, ids)?;
    Some(step(canvas, |canvas| {
        let mut group = Item::new(rect, Body::Group(Group::default()));
        group.parent = parent.filter(|_| same);
        let id = group.id;
        canvas.put(group);
        for member in ids {
            canvas.modify(*member, |item| item.parent = Some(id));
        }
        // Together, so that nothing else lies between the members.
        let all = canvas.with_children([id]);
        let top = canvas.items().rev().find(|item| all.contains(&item.id) && item.id != id);
        let mut low = top.map(|item| item.order.clone());
        let top_key = low.clone().unwrap_or_default();
        let high = canvas
            .items()
            .find(|item| item.order > top_key && !all.contains(&item.id))
            .map(|item| item.order.clone());
        let members: Vec<Id> =
            canvas.items().filter(|item| all.contains(&item.id)).map(|item| item.id).collect();
        for member in members {
            let key = order::between(low.as_deref(), high.as_deref());
            canvas.modify(member, |item| item.order = key.clone());
            low = Some(key);
        }
        id
    }))
}

/// The items that were in the groups among `ids`, plus those of `ids` that are no groups.
pub fn ungroup(canvas: &mut Canvas, ids: &[Id]) -> Vec<Id> {
    step(canvas, |canvas| {
        let mut out = Vec::new();
        for id in ids {
            let Some(item) = canvas.get(*id).cloned() else { continue };
            if !matches!(item.body, Body::Group(_)) || item.locked {
                out.push(*id);
                continue;
            }
            let members: Vec<Id> = canvas.children(*id).map(|item| item.id).collect();
            for member in &members {
                canvas.modify(*member, |member| member.parent = item.parent);
            }
            canvas.remove(*id);
            out.extend(members);
        }
        out
    })
}

pub fn lock(canvas: &mut Canvas, ids: &[Id], on: bool) {
    step(canvas, |canvas| {
        for id in ids {
            canvas.modify(*id, |item| item.locked = on);
        }
    });
}

// ---- looks ----

/// Fields that the tools beside the selection change. `value` is as in the page file.
/// Returns false if this kind of item has no such field.
pub fn set_look(item: &mut Item, name: &str, value: &str) -> bool {
    let color = Color::from_name(value);
    let number = value.parse::<f32>().ok().filter(|n| n.is_finite());
    let dash = match value {
        "dashed" => Dash::Dashed,
        "none" => Dash::None,
        _ => Dash::Solid,
    };
    if name == "bold"
        && let Some(text) = item.text_mut()
    {
        let on = !text.all_have(0..text.len(), BOLD);
        text.set_style(0..text.len(), BOLD, on);
        return true;
    }
    let look = match &mut item.body {
        Body::Shape(shape) => Some(&mut shape.look),
        Body::Text(free) => Some(&mut free.look),
        Body::Connector(line) => Some(&mut line.look),
        _ => None,
    };
    if let Some(look) = look {
        match (name, color, number) {
            ("color", Some(color), _) => look.color = color,
            ("font-size", _, Some(size)) => look.size = size.clamp(4.0, 400.0),
            ("align", ..) => {
                look.align = match value {
                    "left" => Align::Left,
                    "right" => Align::Right,
                    _ => Align::Center,
                };
            }
            _ => {}
        }
        if matches!(name, "color" | "font-size" | "align") {
            return true;
        }
    }
    let line = match &mut item.body {
        Body::Shape(shape) => Some(&mut shape.line),
        Body::Connector(line) => Some(&mut line.line),
        _ => None,
    };
    if let Some(line) = line {
        match (name, color, number) {
            ("stroke", Some(color), _) => line.color = color,
            ("stroke-width", _, Some(width)) => line.width = width.clamp(0.5, 100.0),
            ("dash", ..) => line.dash = dash,
            _ => {}
        }
        if matches!(name, "stroke" | "stroke-width" | "dash") {
            return true;
        }
    }
    match (&mut item.body, name) {
        (Body::Shape(shape), "fill") => shape.fill = color.unwrap_or(shape.fill),
        (Body::Shape(shape), "form") => {
            shape.form = match value {
                "rounded" => Form::Rounded,
                "ellipse" => Form::Ellipse,
                "diamond" => Form::Diamond,
                "triangle" => Form::Triangle,
                _ => Form::Rect,
            };
        }
        (Body::Node(node), "fill") => {
            node.color = color.filter(|color| *color != Color::NONE).unwrap_or(node.color);
        }
        (Body::Note(note), "fill") => note.fill = color.unwrap_or(note.fill),
        (Body::Frame(frame), "fill") => frame.fill = color.unwrap_or(frame.fill),
        (Body::Pen(pen), "stroke") => pen.color = color.unwrap_or(pen.color),
        (Body::Pen(pen), "stroke-width") => {
            pen.width = number.map_or(pen.width, |n| n.clamp(0.5, 200.0));
        }
        _ => return false,
    }
    true
}

/// Gives the item a new box and stretches what is in it. `scale_text`: free text grows too.
pub fn stretch(item: &mut Item, rect: Rect, scale_text: bool) {
    let (sx, sy) = (rect.w / item.rect.w.max(0.01), rect.h / item.rect.h.max(0.01));
    match &mut item.body {
        Body::Pen(pen) => {
            for dot in &mut pen.dots {
                dot.x *= sx;
                dot.y *= sy;
            }
        }
        Body::Text(free) if scale_text => {
            free.look.size = (free.look.size * sy).clamp(4.0, 400.0);
        }
        Body::Text(free) => free.wraps = true,
        Body::Connector(line) => {
            for end in [&mut line.from, &mut line.to].into_iter().filter(|end| end.item.is_none()) {
                end.x = rect.x + (end.x - item.rect.x) * sx;
                end.y = rect.y + (end.y - item.rect.y) * sy;
            }
        }
        _ => {}
    }
    item.rect = rect;
}

// ---- text ----

/// Makes `text` say `new`. The formatting of what stays the same is kept.
pub fn retype(text: &mut Text, new: &str) {
    let old = text.as_str();
    let (start, end) = difference(old, new);
    if old.len() == start && new.len() == start {
        return;
    }
    let style = text.style_at(start);
    let added = new[start..new.len() - end].to_string();
    text.remove(start..text.len() - end);
    text.insert(start, &added, style);
}

/// How many bytes are the same at the start and at the end.
fn difference(old: &str, new: &str) -> (usize, usize) {
    let start: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let end = old[start..]
        .chars()
        .rev()
        .zip(new[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    (start, end)
}

/// The text of a note, as the field for editing it shows it: one line for each block.
pub fn note_text(blocks: &[Block]) -> String {
    let texts: Vec<&str> =
        blocks.iter().filter(|b| b.kind.has_text()).map(|b| b.text.as_str()).collect();
    texts.join("\n")
}

/// Makes the text of a note say `new`. Blocks that the change does not touch stay as they are,
/// and blocks without text always do.
pub fn retype_note(blocks: &mut Vec<Block>, new: &str) {
    let old = note_text(blocks);
    if old == new && blocks.iter().any(|b| b.kind.has_text()) {
        return;
    }
    let (mut start, end) = difference(&old, new);
    let mut end = old.len() - end;
    // A new line between two blocks continues the one above, as Enter at its end does.
    let added = &new[start..new.len() - (old.len() - end)];
    if start == end && added.ends_with('\n') && old[..start].ends_with('\n') {
        start -= 1;
        end -= 1;
    }
    // The blocks with text that the change touches, and where the first of them starts.
    let mut at = 0;
    let mut first = None;
    let mut touched = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        if !block.kind.has_text() {
            continue;
        }
        let range = at..at + block.text.len();
        if range.end >= start && range.start <= end {
            first.get_or_insert(range.start);
            touched.push(i);
        }
        at = range.end + 1;
    }
    let Some(offset) = first else {
        blocks.extend(new.split('\n').map(|line| Block::new(Kind::P, Text::new(line, 0))));
        return;
    };
    let model = blocks[touched[0]].clone();
    let mut text = Text::default();
    for (n, i) in touched.iter().enumerate() {
        if n > 0 {
            text.push("\n", 0);
        }
        text.append(&blocks[*i].text);
    }
    let rest = old.len() - offset - text.len();
    retype(&mut text, &new[offset..new.len() - rest]);
    let mut made = Vec::new();
    if model.kind.keeps_newlines() {
        made.push(Block { text, ..model });
    } else {
        let mut from = 0;
        for line in text.as_str().split('\n') {
            let mut block = model.clone();
            block.text = text.slice(from..from + line.len());
            if !made.is_empty() {
                if !block.kind.is_list() {
                    block.kind = Kind::P;
                    block.data = Default::default();
                }
                block.done = false;
            }
            made.push(block);
            from += line.len() + 1;
        }
    }
    // An emptied note starts again as plain text.
    if new.is_empty() {
        made = vec![Block::new(Kind::P, Text::default())];
    }
    for i in touched.iter().rev() {
        blocks.remove(*i);
    }
    let place = touched[0];
    blocks.splice(place..place, made);
}

/// Every block has a name of its own, as in a page.
pub fn name_blocks(blocks: &mut [Block]) {
    let mut seen = HashSet::new();
    for block in blocks {
        if !crate::library::is_uid(&block.uid) || !seen.insert(block.uid.clone()) {
            block.uid = crate::library::new_uid().into();
            seen.insert(block.uid.clone());
        }
    }
}

/// The Markdown marks that start a line, turned into kinds of blocks.
pub fn note_marks(blocks: &mut [Block]) {
    const MARKS: [(&str, Kind); 9] = [
        ("### ", Kind::H3),
        ("## ", Kind::H2),
        ("# ", Kind::H1),
        ("- ", Kind::Bullet),
        ("* ", Kind::Bullet),
        ("[] ", Kind::Todo),
        ("[ ] ", Kind::Todo),
        ("1. ", Kind::Numbered),
        ("> ", Kind::Quote),
    ];
    for block in blocks.iter_mut().filter(|block| block.kind == Kind::P) {
        let mark = MARKS.iter().find(|(mark, _)| block.text.as_str().starts_with(mark));
        if let Some((mark, kind)) = mark {
            block.text.remove(0..mark.len());
            block.kind = *kind;
        }
    }
}

// ---- copy and paste ----

/// These items and the lines that lead from one of them to another.
pub fn with_lines(canvas: &Canvas, ids: &[Id]) -> Vec<Id> {
    let all = canvas.with_children(ids.iter().copied());
    let mut out = ids.to_vec();
    for item in canvas.items().filter(|item| !all.contains(&item.id)) {
        if let Body::Connector(line) = &item.body
            && line.from.item.is_some_and(|id| all.contains(&id))
            && line.to.item.is_some_and(|id| all.contains(&id))
        {
            out.push(item.id);
        }
    }
    out
}

/// Everything needed to paste these items elsewhere, as text for the clipboard.
pub fn copy(canvas: &Canvas, ids: &[Id]) -> String {
    let all = canvas.with_children(ids.iter().copied());
    let items: Map<String, Value> = canvas
        .items()
        .filter(|item| all.contains(&item.id))
        .map(|item| (item.id.to_string(), item.to_value()))
        .collect();
    json!({ "whiteboard": { "items": items } }).to_string()
}

/// The items in a copied text, with ids of their own, lying as they were on each other.
pub fn copied(text: &str) -> Option<Vec<Item>> {
    if !text.starts_with("{\"whiteboard\"") {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    let board = Canvas::from_value(value.get("whiteboard")?);
    let new: HashMap<Id, Id> = board.items().map(|item| (item.id, Id::random())).collect();
    let mut items: Vec<Item> = board.items().map(|item| (**item).clone()).collect();
    for item in &mut items {
        item.id = new[&item.id];
        item.order = String::new();
        item.parent = item.parent.and_then(|id| new.get(&id).copied());
    }
    links::repoint(&mut items, &new);
    Some(items)
}

/// Puts copies on top. Returns the outermost ones, for the selection.
pub fn paste(canvas: &mut Canvas, items: Vec<Item>, by: Point) -> Vec<Id> {
    step(canvas, |canvas| {
        let ids: HashSet<Id> = items.iter().map(|item| item.id).collect();
        let mut out = Vec::new();
        for mut item in items {
            shift_item(&mut item, by);
            if item.parent.is_none_or(|parent| !ids.contains(&parent)) {
                out.push(item.id);
            }
            canvas.put(item);
        }
        out
    })
}
