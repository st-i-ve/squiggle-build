//! What holds items together: connectors that follow their shapes, mind maps that place their
//! nodes, frames that take in what lies on them.
//!
//! The board calls `follow` (through hooks.rs) after it moved, changed or removed items, inside
//! its own step of undo.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::connector::{Body as Held, Hold, Path, Pt, route};
use super::mindmap::{Arranged, Colors, Layout, Node, NodeLook, STYLES, Tree, style_from_name};
use super::{
    Align, Body, Canvas, Color, Connector, Dash, End, Form, Frame, Id, Item, Line, Look, MindMap,
    Point, Rect, Shape, nodes, order, pt,
};
use crate::text::BOLD;
use crate::{Block, Kind, Text};

/// How near a line with corners has to be to something moving to look for a new way.
const NEAR: f32 = 160.0;

fn pair(p: Point) -> Pt {
    (p.x, p.y)
}

// ---- connectors ----

fn held(item: &Item) -> Held {
    let form = match &item.body {
        Body::Shape(shape) => shape.form,
        _ => Form::Rect,
    };
    Held { area: item.rect, angle: item.turn, form }
}

/// Whether a line can be attached to it.
pub fn can_hold(item: &Item) -> bool {
    !matches!(item.body, Body::Connector(_) | Body::Pen(_) | Body::MindMap(_)) && !item.hidden()
}

fn hold(canvas: &Canvas, end: &End, last: Option<&Point>) -> Hold {
    match end.item.map(|id| canvas.get(id)) {
        None => Hold::Free((end.x, end.y)),
        Some(Some(item)) => {
            let at = match &item.body {
                Body::Node(node) => nodes::port_part(node, end.port, item.rect),
                _ => None,
            };
            Hold::On { body: held(item), at: at.or((!end.auto).then_some((end.x, end.y))) }
        }
        // The shape was removed by another computer: the line stays where it was.
        Some(None) => Hold::Free(last.copied().map(pair).unwrap_or_default()),
    }
}

/// The way of a connector as it is stored. `label_at` and hits are asked of it.
pub fn path_of(line: &Connector) -> Path {
    Path {
        points: line.path.iter().copied().map(pair).collect(),
        curved: line.route == super::Route::Curve && line.path.len() == 4,
    }
}

/// Works out the way of one connector from where its shapes are now.
pub fn find_way(canvas: &Canvas, line: &Connector) -> Path {
    let from = hold(canvas, &line.from, line.path.first());
    let to = hold(canvas, &line.to, line.path.last());
    let mut walls = Vec::new();
    if line.route == super::Route::Elbow {
        let ends = [&line.from, &line.to].map(|end| end.item);
        let mut around: Option<Rect> = None;
        for end in [&from, &to] {
            let area = match end {
                Hold::Free(p) => Rect::new(p.0, p.1, 0.0, 0.0),
                Hold::On { body, .. } => body.bounds(),
            };
            around = Some(around.map_or(area, |all| all.union(area)));
        }
        let around = around.unwrap_or_default().grown(NEAR);
        for item in canvas.items() {
            let solid = matches!(
                item.body,
                Body::Shape(_)
                    | Body::Note(_)
                    | Body::Picture(_)
                    | Body::Text(_)
                    | Body::Link(_)
                    | Body::Node(_)
            );
            if solid && !item.hidden() && !ends.contains(&Some(item.id)) {
                let bounds = item.rect.turned(item.turn);
                if around.touches(&bounds) {
                    walls.push(bounds);
                }
            }
        }
    }
    route(line.route, &from, &to, &walls)
}

/// Gives a connector its way, and its box with it.
fn reroute(canvas: &mut Canvas, id: Id) {
    let Some(item) = canvas.get(id).cloned() else { return };
    let Body::Connector(line) = &item.body else { return };
    let path = find_way(canvas, line);
    let mut new = (*item).clone();
    new.rect = path.bounds();
    if let Body::Connector(line) = &mut new.body {
        line.path = path.points.iter().map(|p| pt(p.0, p.1)).collect();
    }
    if new != *item {
        canvas.put(new);
    }
}

/// A connector between two ends, routed and ready for `put`.
pub fn new_connector(canvas: &Canvas, line: Connector) -> Item {
    let path = find_way(canvas, &line);
    let points = path.points.iter().map(|p| pt(p.0, p.1)).collect();
    Item::new(path.bounds(), Body::Connector(Connector { path: points, ..line }))
}

/// The end for a line let go at `p`: on the topmost thing there, or free.
pub fn catch(canvas: &Canvas, p: Point, near: f32, not: Option<Id>) -> End {
    for item in canvas.items().rev() {
        // Nodes are only held by their sockets: see `catch_port`.
        if Some(item.id) == not || !can_hold(item) || matches!(item.body, Body::Node(_)) {
            continue;
        }
        if !item.rect.grown(near).turned(item.turn).contains(p) {
            continue;
        }
        let Some(at) = held(item).catch(pair(p), near) else { continue };
        // The inside of a frame is board: only its edge holds.
        if at.is_none() && matches!(item.body, Body::Frame(_)) {
            continue;
        }
        return match at {
            Some(at) => End { item: Some(item.id), x: at.0, y: at.1, auto: false, port: 0 },
            None => End { item: Some(item.id), x: 0.5, y: 0.5, auto: true, port: 0 },
        };
    }
    End { item: None, x: p.x, y: p.y, auto: false, port: 0 }
}

/// The socket for a line let go at `p`: the one that is near, or the nearest of the node that is
/// there. `out`: one that gives. `not`: the node at the other end.
pub fn catch_port(canvas: &Canvas, p: Point, near: f32, out: bool, not: Option<Id>) -> Option<End> {
    let nodes = || {
        canvas.items().rev().filter(|item| matches!(item.body, Body::Node(_)) && Some(item.id) != not)
    };
    let at = |reach: f32, inside: bool| {
        nodes().filter(|item| !inside || item.rect.contains(p)).find_map(|item| {
            nodes::port_near(item, p, reach, Some(out)).map(|port| end_at(item, port))
        })
    };
    at(nodes::SOCKET + near, false).or_else(|| at(f32::INFINITY, true))
}

/// The end of a line at a socket.
pub fn end_at(item: &Item, port: u8) -> End {
    let part = match &item.body {
        Body::Node(node) => nodes::port_part(node, port, item.rect),
        _ => None,
    };
    let (x, y) = part.unwrap_or((0.5, 0.5));
    // Older versions know no sockets, but they know this place.
    End { item: Some(item.id), x, y, auto: false, port }
}

/// The lines at a socket, or at any socket of a node.
pub fn lines_at(canvas: &Canvas, id: Id, port: Option<u8>) -> Vec<Id> {
    let on = |end: &End| end.item == Some(id) && end.port != 0 && port.is_none_or(|port| end.port == port);
    let found = canvas.items().filter(|item| match &item.body {
        Body::Connector(line) => on(&line.from) || on(&line.to),
        _ => false,
    });
    found.map(|item| item.id).collect()
}

/// The lines that a cut along these points goes through.
pub fn cut_by(canvas: &Canvas, cut: &[Point]) -> Vec<Id> {
    let Some(area) = Rect::around(cut.iter().copied()).map(|area| area.grown(1.0)) else { return Vec::new() };
    let hit = |item: &&std::rc::Rc<Item>| {
        let Body::Connector(line) = &item.body else { return false };
        if item.locked || !area.touches(&item.rect.grown(1.0)) {
            return false;
        }
        let way = path_of(line).flat();
        way.windows(2).any(|a| {
            cut.windows(2).any(|b| cross((a[0], a[1]), (pair(b[0]), pair(b[1]))).is_some())
        })
    };
    canvas.items().filter(hit).map(|item| item.id).collect()
}

/// The place on the outline of one item that a line at `p` holds on to, if it is near.
pub fn edge_of(item: &Item, p: Point, near: f32) -> Option<End> {
    let at = held(item).catch(pair(p), near)??;
    Some(End { item: Some(item.id), x: at.0, y: at.1, auto: false, port: 0 })
}

/// Where lines cross.
#[derive(Clone, Debug, PartialEq)]
pub struct Crossing {
    pub at: Point,
    pub lines: Vec<Id>,
}

/// So near to the end of a line nothing counts as a crossing: lines often meet at their shape.
const END_ROOM: f32 = 24.0;
/// Crossings that are nearer to each other than this are one.
const SAME: f32 = 16.0;
/// On a board with more lines the search would take too long.
const MOST_LINES: usize = 1500;

fn cross(a: (Pt, Pt), b: (Pt, Pt)) -> Option<Pt> {
    let (r, s) = ((a.1.0 - a.0.0, a.1.1 - a.0.1), (b.1.0 - b.0.0, b.1.1 - b.0.1));
    let across = r.0 * s.1 - r.1 * s.0;
    if across.abs() < 1e-3 {
        return None; // Side by side.
    }
    let d = (b.0.0 - a.0.0, b.0.1 - a.0.1);
    let (t, u) = ((d.0 * s.1 - d.1 * s.0) / across, (d.0 * r.1 - d.1 * r.0) / across);
    let on = 0.0..=1.0;
    (on.contains(&t) && on.contains(&u)).then(|| (a.0.0 + r.0 * t, a.0.1 + r.1 * t))
}

/// The places where two or more connectors cross, away from their ends and not under a shape.
pub fn crossings(canvas: &Canvas) -> Vec<Crossing> {
    let mut lines: Vec<(Id, Vec<Pt>, Rect)> = Vec::new();
    for item in canvas.items().filter(|item| !item.locked && !item.hidden()) {
        if let Body::Connector(line) = &item.body {
            let path = path_of(line);
            lines.push((item.id, path.flat(), path.bounds()));
        }
    }
    let mut out: Vec<Crossing> = Vec::new();
    if lines.len() < 2 || lines.len() > MOST_LINES {
        return out;
    }
    let far = |a: Pt, b: Pt| (a.0 - b.0).hypot(a.1 - b.1);
    let at_end = |line: &[Pt], p: Pt| {
        line.first().is_none_or(|end| far(*end, p) < END_ROOM)
            || line.last().is_none_or(|end| far(*end, p) < END_ROOM)
    };
    for (i, a) in lines.iter().enumerate() {
        for b in &lines[i + 1..] {
            if !a.2.touches(&b.2) {
                continue;
            }
            for one in a.1.windows(2) {
                for two in b.1.windows(2) {
                    let Some(p) = cross((one[0], one[1]), (two[0], two[1])) else { continue };
                    if at_end(&a.1, p) || at_end(&b.1, p) {
                        continue;
                    }
                    let same = out.iter().position(|other| far(pair(other.at), p) < SAME);
                    let place = same.unwrap_or(out.len());
                    if same.is_none() {
                        out.push(Crossing { at: pt(p.0, p.1), lines: Vec::new() });
                    }
                    let place = &mut out[place];
                    for id in [a.0, b.0] {
                        if !place.lines.contains(&id) {
                            place.lines.push(id);
                        }
                    }
                }
            }
        }
    }
    out.retain(|place| {
        canvas.items().all(|item| {
            let open = matches!(
                item.body,
                Body::Connector(_) | Body::Pen(_) | Body::Frame(_) | Body::Group(_) | Body::MindMap(_)
            );
            open || item.hidden() || !item.rect.turned(item.turn).contains(place.at)
        })
    });
    out
}

/// The four places in the middle of the sides, on the board.
pub fn anchors(item: &Item) -> [Point; 4] {
    let body = held(item);
    body.anchors().map(|at| {
        let p = body.place(at);
        pt(p.0, p.1)
    })
}

/// Lines that stay keep the place where they ended. Those in a socket go with the node.
pub fn let_go(canvas: &mut Canvas, gone: &HashSet<Id>) {
    let on = |end: &End| end.item.is_some_and(|id| gone.contains(&id));
    let mut lines = Vec::new();
    let mut lost = Vec::new();
    for item in canvas.items() {
        if let Body::Connector(line) = &item.body
            && !gone.contains(&item.id)
            && (on(&line.from) || on(&line.to))
        {
            let plugged = |end: &End| on(end) && end.port != 0;
            let list = if plugged(&line.from) || plugged(&line.to) { &mut lost } else { &mut lines };
            list.push(item.id);
        }
    }
    for id in lost {
        canvas.remove(id);
    }
    for id in lines {
        canvas.modify(id, |item| {
            let Body::Connector(line) = &mut item.body else { return };
            let ends = (line.path.first().copied(), line.path.last().copied());
            for (end, last) in [(&mut line.from, ends.0), (&mut line.to, ends.1)] {
                if on(end) {
                    let p = last.unwrap_or_default();
                    *end = End { item: None, x: p.x, y: p.y, auto: false, port: 0 };
                }
            }
        });
    }
}

/// After pasting or duplicating: copies of lines hold on to the copies of their shapes, and
/// copies of nodes hang below the copies of their parents.
pub fn repoint(items: &mut [Item], new_ids: &HashMap<Id, Id>) {
    for item in items {
        if let Body::Connector(line) = &mut item.body {
            for end in [&mut line.from, &mut line.to] {
                if let Some(id) = end.item
                    && let Some(new) = new_ids.get(&id)
                {
                    end.item = Some(*new);
                }
            }
        }
        let up = item.node.get("up").and_then(Value::as_str).and_then(Id::parse);
        if let Some(new) = up.and_then(|up| new_ids.get(&up)) {
            item.node["up"] = new.to_string().into();
        }
    }
}

// ---- following ----

/// The box around everything a connector draws, its label too.
pub fn line_bounds(line: &Connector, rect: Rect) -> Rect {
    let all = rect.grown(8.0 + line.line.width * 3.0);
    if line.label.is_empty() { all } else { all.union(label_box(line)) }
}

/// Where the label goes, a little larger than its text. The size is a guess on the safe side.
pub fn label_box(line: &Connector) -> Rect {
    let p = path_of(line).at(line.label_at);
    let text = line.label.as_str();
    let longest = text.lines().map(|line| line.chars().count()).max().unwrap_or(0).max(4);
    let w = longest as f32 * line.look.size * 0.62 + 16.0;
    let h = text.lines().count().max(1) as f32 * line.look.size * 1.4 + 8.0;
    Rect::new(p.0 - w / 2.0, p.1 - h / 2.0, w, h)
}

pub fn route_named(name: &str) -> super::Route {
    super::Route::read_name(name)
}

pub fn tip_named(name: &str) -> super::Tip {
    super::Tip::read_name(name)
}

/// Call after items were moved, resized or changed: lays out their mind maps and leads the
/// connectors. `moved` may hold ids that are gone.
pub fn follow(canvas: &mut Canvas, moved: &[Id]) {
    let mut gone: HashSet<Id> =
        moved.iter().copied().filter(|id| canvas.get(*id).is_none()).collect();
    if !gone.is_empty() {
        clear_away(canvas, &mut gone);
        let_go(canvas, &gone);
    }
    let mut moved: HashSet<Id> = canvas.with_children(moved.iter().copied());
    let mut maps = HashSet::new();
    for id in &moved {
        if let Some(item) = canvas.get(*id) {
            if matches!(item.body, Body::MindMap(_)) {
                maps.insert(*id);
            } else if let Some(map) = item.parent.filter(|_| !item.node.is_null()) {
                maps.insert(map);
            }
        }
    }
    for map in maps {
        lay_out(canvas, map);
        moved.extend(canvas.with_children([map]));
    }
    let mut boxes = Vec::new();
    for id in &moved {
        if let Some(item) = canvas.get(*id)
            && !matches!(item.body, Body::Connector(_) | Body::Pen(_))
        {
            boxes.push(item.rect.turned(item.turn).grown(NEAR));
        }
    }
    let mut lines = Vec::new();
    for item in canvas.items() {
        let Body::Connector(line) = &item.body else { continue };
        let ends = [line.from.item, line.to.item];
        let held = ends.iter().flatten().any(|id| moved.contains(id));
        let near = || {
            line.route == super::Route::Elbow && boxes.iter().any(|area| area.touches(&item.rect))
        };
        if held || moved.contains(&item.id) || near() {
            lines.push(item.id);
        }
    }
    for id in lines {
        reroute(canvas, id);
    }
    nodes::refresh(canvas);
}

/// Takes what hung below removed nodes away too, and maps with nothing left in them.
fn clear_away(canvas: &mut Canvas, gone: &mut HashSet<Id>) {
    loop {
        let mut more = Vec::new();
        for item in canvas.items() {
            let up = item.node.get("up").and_then(Value::as_str).and_then(Id::parse);
            let empty = matches!(item.body, Body::MindMap(_))
                && canvas.children(item.id).next().is_none();
            if empty || up.is_some_and(|up| gone.contains(&up)) {
                more.push(item.id);
            }
        }
        if more.is_empty() {
            return;
        }
        for id in more {
            canvas.remove(id);
            gone.insert(id);
        }
    }
}

/// Moving a line itself moves its free ends. A line that hangs on something stays.
/// True if anything moved.
pub fn move_line(line: &mut Connector, by: Point) -> bool {
    let mut any = false;
    for end in [&mut line.from, &mut line.to] {
        if end.item.is_none() {
            end.x += by.x;
            end.y += by.y;
            any = true;
        }
    }
    any
}

// ---- frames ----

/// The frame an item at this place belongs to: the smallest one that has its middle.
pub fn frame_at(canvas: &Canvas, area: &Rect, not: Id) -> Option<Id> {
    let mut best: Option<(f32, Id)> = None;
    for item in canvas.items() {
        if item.id == not || !matches!(item.body, Body::Frame(_)) {
            continue;
        }
        let size = item.rect.w * item.rect.h;
        if item.rect.contains(area.center())
            && size > area.w * area.h
            && best.is_none_or(|(least, _)| size < least)
        {
            best = Some((size, item.id));
        }
    }
    best.map(|(_, id)| id)
}

/// Call when a drag or resize ends, or something new was put down: things go into the frame
/// they lie on now, or out of the one they left.
pub fn adopt(canvas: &mut Canvas, moved: &[Id]) {
    let mut check: HashSet<Id> = moved.iter().copied().collect();
    let is_frame = |canvas: &Canvas, id: Id| {
        canvas.get(id).is_some_and(|item| matches!(item.body, Body::Frame(_)))
    };
    // A frame that changed may have come under other things.
    for id in moved {
        if is_frame(canvas, *id) {
            let others: Vec<Id> = canvas
                .items()
                .filter(|item| item.parent.is_none_or(|parent| parent == *id))
                .map(|item| item.id)
                .collect();
            check.extend(others);
        }
    }
    for id in check {
        let Some(item) = canvas.get(id) else { continue };
        // What is in a group or a mind map goes where that goes.
        if item.parent.is_some_and(|parent| canvas.get(parent).is_some() && !is_frame(canvas, parent)) {
            continue;
        }
        if matches!(item.body, Body::Frame(_)) {
            continue;
        }
        let frame = frame_at(canvas, &item.rect, id);
        if frame != item.parent {
            canvas.modify(id, |item| item.parent = frame);
        }
    }
}

/// All frames in the order they are presented in.
pub fn slides(canvas: &Canvas) -> Vec<Id> {
    let mut frames: Vec<(String, Id)> = canvas
        .items()
        .filter(|item| matches!(item.body, Body::Frame(_)))
        .map(|item| {
            let key = item.node.get("slide").and_then(Value::as_str);
            (key.unwrap_or(&item.order).to_string(), item.id)
        })
        .collect();
    frames.sort();
    frames.into_iter().map(|(_, id)| id).collect()
}

/// Puts a frame at another place in the presentation.
pub fn move_slide(canvas: &mut Canvas, id: Id, to: usize) {
    let mut all = slides(canvas);
    all.retain(|other| *other != id);
    all.insert(to.min(all.len()), id);
    let alone = !canvas.is_open();
    canvas.begin();
    let mut last: Option<String> = None;
    for id in all {
        let key = order::between(last.as_deref(), None);
        canvas.modify(id, |item| {
            if !item.node.is_object() {
                item.node = json!({});
            }
            item.node["slide"] = key.clone().into();
        });
        last = Some(key);
    }
    if alone {
        canvas.commit();
    }
}

pub fn new_frame(canvas: &Canvas, rect: Rect) -> Item {
    let count = slides(canvas).len() + 1;
    let frame = Frame { title: format!("Frame {count}"), fill: Color::NONE };
    let mut item = Item::new(rect, Body::Frame(frame));
    // Frames lie below what is on them.
    item.order = canvas.bottom();
    let last = slides(canvas).last().and_then(|id| canvas.get(*id)).map(|last| {
        let key = last.node.get("slide").and_then(Value::as_str);
        key.unwrap_or(&last.order).to_string()
    });
    item.node = json!({ "slide": order::between(last.as_deref(), None) });
    item
}

// ---- mind maps ----

/// The map a node belongs to.
pub fn map_of(canvas: &Canvas, id: Id) -> Option<Id> {
    let item = canvas.get(id)?;
    if matches!(item.body, Body::MindMap(_)) {
        return Some(id);
    }
    let parent = canvas.get(item.parent?)?;
    matches!(parent.body, Body::MindMap(_)).then_some(parent.id)
}

/// The tree that the nodes of a map form. Nodes whose parent is gone, or that hang in a
/// circle, are put below the middle.
pub fn tree(canvas: &Canvas, map: Id) -> Option<Tree> {
    let Body::MindMap(body) = &canvas.get(map)?.body else { return None };
    let mut below: HashMap<Option<Id>, Vec<Node>> = HashMap::new();
    let mut known = Vec::new();
    for item in canvas.children(map) {
        let text = |key: &str| item.node.get(key).and_then(Value::as_str).unwrap_or("");
        let on = |key: &str| item.node.get(key).and_then(Value::as_bool).unwrap_or(false);
        let node = Node {
            id: item.id,
            text: item.text().map_or(String::new(), |text| text.as_str().to_string()),
            closed: on("closed"),
            left: on("left"),
            key: text("at").to_string(),
            by: {
                let part = |i: usize| item.node.get("by").and_then(|by| by.get(i)).and_then(Value::as_f64);
                let part = |i: usize| part(i).filter(|n| n.is_finite()).map_or(0.0, |n| n as f32);
                (part(0), part(1))
            },
            kids: Vec::new(),
        };
        let up = Id::parse(text("up"));
        known.push(item.id);
        below.entry(up).or_default().push(node);
    }
    for kids in below.values_mut() {
        kids.sort_by(|a, b| (&a.key, a.id).cmp(&(&b.key, b.id)));
    }
    let tops = below.remove(&None).unwrap_or_default();
    let mut tops = tops.into_iter();
    let root = match tops.next() {
        Some(root) => root,
        // Only circles or strays: begin anywhere.
        None => {
            let first = *known.first()?;
            let lists = below.values_mut();
            lists.into_iter().find_map(|kids| {
                let at = kids.iter().position(|node| node.id == first)?;
                Some(kids.remove(at))
            })?
        }
    };
    fn fill(node: &mut Node, below: &mut HashMap<Option<Id>, Vec<Node>>) {
        node.kids.extend(below.remove(&Some(node.id)).unwrap_or_default());
        node.kids.iter_mut().for_each(|kid| fill(kid, below));
    }
    let mut root = root;
    fill(&mut root, &mut below);
    let mut strays: Vec<Node> = tops.collect();
    while !strays.is_empty() || !below.is_empty() {
        for mut stray in std::mem::take(&mut strays) {
            fill(&mut stray, &mut below);
            root.kids.push(stray);
        }
        let next = below.keys().flatten().min().copied();
        if let Some(next) = next {
            strays = below.remove(&Some(next)).unwrap_or_default();
        } else {
            break;
        }
    }
    root.closed = false;
    Some(Tree {
        layout: Layout::from_name(&body.layout),
        style: style_from_name(&body.style),
        colors: Colors::from_name(&body.colors),
        root,
    })
}

/// How large the box around a text has to be. The interface knows better; this is for maps made
/// from a list and for tests.
pub fn guess_size(text: &str, look: &NodeLook) -> (f32, f32) {
    let longest = text.lines().map(|line| line.chars().count()).max().unwrap_or(0);
    let lines = text.lines().count().max(1);
    let wide = (longest.max(3) as f32 * look.size * if look.bold { 0.6 } else { 0.56 }).ceil();
    super::mindmap::box_for(look.form, wide, (lines as f32 * look.size * 1.4).ceil(), look.size)
}

fn dress(item: &mut Item, look: &NodeLook) {
    if let Body::Shape(shape) = &mut item.body {
        shape.form = look.form;
        shape.fill = look.fill;
        shape.line = Line {
            color: if look.edge == Color::NONE { Color::INK } else { look.edge },
            width: look.edge_width,
            dash: if look.edge == Color::NONE { Dash::None } else { Dash::Solid },
        };
        shape.look = Look { size: look.size, color: look.text, align: Align::Center };
    }
}

/// Writes a changed tree back: makes items for new nodes, removes those that are gone and
/// changes only what differs. `restyle` also gives every node the look of the map's style;
/// new nodes and those on another level get it anyway. Then lays it all out.
/// `size` measures the text of an item.
pub fn save_tree(
    canvas: &mut Canvas,
    map: Id,
    tree: &Tree,
    restyle: bool,
    size: &dyn Fn(&Item) -> (f32, f32),
) {
    let alone = !canvas.is_open();
    canvas.begin();
    let levels = |tree: &Tree| {
        let mut out = HashMap::new();
        fn add(node: &Node, level: u8, branch: usize, out: &mut HashMap<Id, (u8, usize)>) {
            out.insert(node.id, (level, branch));
            for (at, kid) in node.kids.iter().enumerate() {
                add(kid, level.saturating_add(1), if level == 0 { at } else { branch }, out);
            }
        }
        add(&tree.root, 0, 0, &mut out);
        out
    };
    let before = self::tree(canvas, map).map(|tree| levels(&tree)).unwrap_or_default();
    let now = levels(tree);
    let gone: HashSet<Id> = before.keys().filter(|id| !now.contains_key(id)).copied().collect();
    let_go(canvas, &gone);
    for id in &gone {
        canvas.remove(*id);
    }
    canvas.modify(map, |item| {
        if let Body::MindMap(body) = &mut item.body {
            body.layout = tree.layout.name().into();
            body.style = STYLES[tree.style as usize % STYLES.len()].into();
            body.colors = tree.colors.name();
        }
    });

    // Each node with its parent and its key.
    let mut todo: Vec<(&Node, Option<Id>, String)> = vec![(&tree.root, None, String::new())];
    while let Some((node, up, key)) = todo.pop() {
        let place = now.get(&node.id).copied().unwrap_or_default();
        let look = NodeLook::of(tree.style, tree.colors, place.0, place.1);
        let old = canvas.get(node.id).map(|item| (**item).clone());
        let is_new = old.is_none();
        let mut item = old.clone().unwrap_or_else(|| {
            let style = if look.bold { BOLD } else { 0 };
            let text = Text::new(&node.text, style);
            let shape = Shape { text, ..Shape::default() };
            // Starts where its parent is, so that it does not come flying from far away.
            let at = up.and_then(|up| canvas.get(up)).map(|up| up.rect.center());
            let at = at.or_else(|| canvas.get(map).map(|map| map.rect.center()));
            let at = at.unwrap_or_default();
            let mut item = Item::new(Rect::new(at.x, at.y, 0.0, 0.0), Body::Shape(shape));
            item.id = node.id;
            item.parent = Some(map);
            item
        });
        // A new branch in the middle shifts the colours of those after it only on `restyle`.
        let moved = before.get(&node.id).is_none_or(|old| old.0 != place.0);
        if restyle || is_new || moved {
            dress(&mut item, &look);
            let (w, h) = size(&item);
            let center = item.rect.center();
            item.rect = Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h);
        }
        if !item.node.is_object() {
            item.node = json!({});
        }
        let mut set = |name: &str, value: Value| {
            if let Some(map) = item.node.as_object_mut() {
                if value.is_null() {
                    map.remove(name);
                } else {
                    map.insert(name.into(), value);
                }
            }
        };
        let flag = |on: bool| if on { Value::Bool(true) } else { Value::Null };
        set("up", up.map_or(Value::Null, |up| up.to_string().into()));
        set("at", if key.is_empty() { Value::Null } else { key.into() });
        let still = node.by == (0.0, 0.0) || up.is_none();
        set("by", if still { Value::Null } else { json!([node.by.0, node.by.1]) });
        set("closed", flag(node.closed));
        set("left", flag(node.left));
        if old.as_ref() != Some(&item) {
            canvas.put(item);
        }
        for (kid, key) in node.kids.iter().zip(keys(&node.kids)) {
            todo.push((kid, Some(node.id), key));
        }
    }
    follow(canvas, &[map]);
    if alone {
        canvas.commit();
    }
}

/// Keys that keep the order, changing as few as possible.
fn keys(kids: &[Node]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (at, kid) in kids.iter().enumerate() {
        let last = out.last().map(String::as_str);
        let above = |key: &str| !key.is_empty() && last.is_none_or(|last| key > last);
        let next = kids[at + 1..].iter().map(|kid| kid.key.as_str()).find(|key| above(key));
        let fits = above(&kid.key) && next.is_none_or(|next| kid.key.as_str() < next);
        out.push(if fits { kid.key.clone() } else { order::between(last, next) });
    }
    out
}

/// Where everything in a map is now, for drawing its lines and for hits.
pub fn arranged(canvas: &Canvas, map: Id) -> Option<(Tree, Arranged)> {
    let tree = tree(canvas, map)?;
    let center = canvas.get(tree.root.id)?.rect.center();
    let size = |id: Id| canvas.get(id).map_or((0.0, 0.0), |item| (item.rect.w, item.rect.h));
    let arranged = tree.arrange(pair(center), &size);
    Some((tree, arranged))
}

/// Puts the nodes of a map in their places. The middle stays where it is.
fn lay_out(canvas: &mut Canvas, map: Id) {
    let Some((tree, arranged)) = arranged(canvas, map) else { return };
    let mut seen = HashSet::new();
    for node in &arranged.nodes {
        seen.insert(node.id);
        place(canvas, node.id, Some(node.area));
    }
    // What is folded away waits behind the node that hides it.
    fn hide(canvas: &mut Canvas, node: &Node, behind: Option<Rect>, seen: &HashSet<Id>) {
        for kid in &node.kids {
            let area = if seen.contains(&node.id) {
                canvas.get(node.id).map(|item| item.rect)
            } else {
                behind
            };
            if !seen.contains(&kid.id) {
                place(canvas, kid.id, None);
                if let Some(area) = area {
                    canvas.modify(kid.id, |item| {
                        let center = area.center();
                        item.rect.x = center.x - item.rect.w / 2.0;
                        item.rect.y = center.y - item.rect.h / 2.0;
                    });
                }
            }
            hide(canvas, kid, area, seen);
        }
    }
    hide(canvas, &tree.root, None, &seen);
    let bounds = arranged.bounds();
    if canvas.get(map).is_some_and(|item| item.rect != bounds) {
        canvas.modify(map, |item| item.rect = bounds);
    }
}

/// `None` hides the node.
fn place(canvas: &mut Canvas, id: Id, area: Option<Rect>) {
    let Some(item) = canvas.get(id) else { return };
    if area.is_some_and(|area| area == item.rect) && !item.hidden() {
        return;
    }
    canvas.modify(id, |item| {
        if !item.node.is_object() {
            item.node = json!({});
        }
        let Some(node) = item.node.as_object_mut() else { return };
        match area {
            Some(area) => {
                node.remove("hidden");
                item.rect = area;
                item.turn = 0.0;
            }
            None => {
                node.insert("hidden".into(), true.into());
            }
        }
    });
}

/// Puts a new map on the board with its middle at `at`. Gives the ids of the map and its middle.
pub fn new_map(
    canvas: &mut Canvas,
    at: Point,
    tree: &Tree,
    size: &dyn Fn(&Item) -> (f32, f32),
) -> (Id, Id) {
    let alone = !canvas.is_open();
    canvas.begin();
    let item = Item::new(Rect::new(at.x, at.y, 0.0, 0.0), Body::MindMap(MindMap::default()));
    let map = item.id;
    canvas.put(item);
    save_tree(canvas, map, tree, true, size);
    if alone {
        canvas.commit();
    }
    (map, tree.root.id)
}

/// The lists in some blocks as lines for `Tree::from_list`, with the first other text as title.
pub fn list_of(blocks: &[Block]) -> (String, Vec<(u8, String)>) {
    let mut title = String::new();
    let mut lines = Vec::new();
    for block in blocks {
        if block.kind.is_list() {
            lines.push((block.depth, block.text.as_str().to_string()));
        } else if title.is_empty() && lines.is_empty() && block.kind.has_text() {
            title = block.text.as_str().to_string();
        }
    }
    (title, lines)
}

/// A map as a bulleted list, with the formatting of its texts.
pub fn list_blocks(canvas: &Canvas, map: Id) -> Vec<Block> {
    fn add(canvas: &Canvas, node: &Node, depth: u8, out: &mut Vec<Block>) {
        let text = canvas.get(node.id).and_then(|item| item.text().cloned()).unwrap_or_default();
        let mut block = Block::new(Kind::Bullet, text);
        block.depth = depth.min(crate::MAX_DEPTH);
        out.push(block);
        node.kids.iter().for_each(|kid| add(canvas, kid, depth.saturating_add(1), out));
    }
    let mut out = Vec::new();
    if let Some(tree) = tree(canvas, map) {
        add(canvas, &tree.root, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(x: f32, y: f32) -> Item {
        Item::new(Rect::new(x, y, 100.0, 50.0), Body::Shape(Shape::default()))
    }

    fn on(id: Id) -> End {
        End { item: Some(id), x: 0.5, y: 0.5, auto: true, port: 0 }
    }

    fn size(item: &Item) -> (f32, f32) {
        let text = item.text().map_or("", |text| text.as_str());
        guess_size(text, &NodeLook::of(0, Colors::Many, 1, 0))
    }

    fn line_of(canvas: &Canvas, id: Id) -> Connector {
        match &canvas.get(id).unwrap().body {
            Body::Connector(line) => line.clone(),
            _ => panic!("not a connector"),
        }
    }

    fn two_and_a_line() -> (Canvas, Id, Id, Id) {
        let mut canvas = Canvas::default();
        let (a, b) = (shape(0.0, 0.0), shape(300.0, 0.0));
        let (ida, idb) = (a.id, b.id);
        canvas.put(a);
        canvas.put(b);
        let line = Connector {
            from: on(ida),
            to: on(idb),
            route: crate::canvas::Route::Straight,
            ..Connector::default()
        };
        let line = new_connector(&canvas, line);
        let id = line.id;
        canvas.put(line);
        (canvas, ida, idb, id)
    }

    #[test]
    fn a_connector_follows_and_undo_brings_it_back() {
        let (mut canvas, _, b, line) = two_and_a_line();
        assert_eq!(line_of(&canvas, line).path, vec![pt(100.0, 25.0), pt(300.0, 25.0)]);
        canvas.begin();
        canvas.modify(b, |item| item.rect.x = 500.0);
        follow(&mut canvas, &[b]);
        canvas.commit();
        assert_eq!(line_of(&canvas, line).path[1], pt(500.0, 25.0));
        assert_eq!(canvas.get(line).unwrap().rect, Rect::new(100.0, 25.0, 400.0, 0.0));
        canvas.undo();
        assert_eq!(line_of(&canvas, line).path[1], pt(300.0, 25.0));
    }

    #[test]
    fn a_line_stays_when_its_shape_goes() {
        let (mut canvas, a, _, line) = two_and_a_line();
        canvas.remove(a);
        follow(&mut canvas, &[a]);
        let line = line_of(&canvas, line);
        assert_eq!(line.from.item, None);
        assert_eq!(line.path, vec![pt(100.0, 25.0), pt(300.0, 25.0)]);
    }

    #[test]
    fn catching() {
        let (canvas, a, _, _) = two_and_a_line();
        assert!(catch(&canvas, pt(50.0, 25.0), 8.0, None).auto);
        let end = catch(&canvas, pt(98.0, 24.0), 8.0, None);
        assert_eq!((end.item, end.x, end.y), (Some(a), 1.0, 0.5));
        assert_eq!(catch(&canvas, pt(200.0, 200.0), 8.0, None).item, None);
        assert_eq!(catch(&canvas, pt(50.0, 25.0), 8.0, Some(a)).item, None);
    }

    fn sample() -> (Canvas, Id, Tree) {
        let mut canvas = Canvas::default();
        let lines = [(0, "Trip"), (1, "Pack"), (2, "Socks"), (2, "Tent"), (1, "Route")];
        let lines: Vec<(u8, String)> = lines.iter().map(|(d, t)| (*d, t.to_string())).collect();
        let (map, _) = new_map(&mut canvas, pt(0.0, 0.0), &Tree::from_list("", &lines), &size);
        let tree = tree(&canvas, map).unwrap();
        (canvas, map, tree)
    }

    #[test]
    fn a_map_is_made_of_items() {
        let (mut canvas, map, tree) = sample();
        assert_eq!(canvas.len(), 6);
        assert_eq!(tree.root.text, "Trip");
        assert_eq!(tree.root.kids[0].kids.len(), 2);
        let texts: Vec<_> = list_blocks(&canvas, map)
            .iter()
            .map(|block| (block.depth, block.text.as_str().to_string()))
            .collect();
        assert_eq!(texts, tree.to_list());
        // It is one step of undo, and the file keeps it.
        let again = Canvas::from_value(&canvas.to_value());
        assert_eq!(super::tree(&again, map).unwrap().to_list(), tree.to_list());
        canvas.undo();
        assert!(canvas.is_empty());
    }

    #[test]
    fn moving_the_middle_moves_the_map() {
        let (mut canvas, _, tree) = sample();
        let kid = tree.root.kids[0].id;
        let before = canvas.get(kid).unwrap().rect;
        canvas.modify(tree.root.id, |item| item.rect.x += 70.0);
        follow(&mut canvas, &[tree.root.id]);
        assert!((canvas.get(kid).unwrap().rect.x - before.x - 70.0).abs() < 0.01);
    }

    #[test]
    fn closing_hides_items() {
        let (mut canvas, map, mut tree) = sample();
        let pack = tree.root.kids[0].id;
        tree.toggle(pack);
        save_tree(&mut canvas, map, &tree, false, &size);
        let socks = tree.root.kids[0].kids[0].id;
        assert!(canvas.get(socks).unwrap().hidden());
        tree.toggle(pack);
        save_tree(&mut canvas, map, &tree, false, &size);
        assert!(!canvas.get(socks).unwrap().hidden());
    }

    #[test]
    fn a_new_sibling_changes_nothing_else() {
        let (mut canvas, map, mut tree) = sample();
        let (first, second) = (tree.root.kids[0].id, tree.root.kids[1].id);
        let keys = |canvas: &Canvas| {
            [first, second].map(|id| canvas.get(id).unwrap().node["at"].clone())
        };
        let before = keys(&canvas);
        let new = tree.add_sibling(first, "New").unwrap();
        save_tree(&mut canvas, map, &tree, false, &size);
        assert_eq!(keys(&canvas), before);
        assert_eq!(super::tree(&canvas, map).unwrap().place(new), Some((tree.root.id, 1)));
    }

    #[test]
    fn nodes_without_a_parent_are_not_lost() {
        let (mut canvas, map, tree) = sample();
        let (pack, socks) = (tree.root.kids[0].id, tree.root.kids[0].kids[0].id);
        canvas.remove(pack);
        assert_eq!(super::tree(&canvas, map).unwrap().root.count(), 4);
        // In a circle.
        let tent = tree.root.kids[0].kids[1].id;
        canvas.modify(socks, |item| item.node["up"] = tent.to_string().into());
        canvas.modify(tent, |item| item.node["up"] = socks.to_string().into());
        assert_eq!(super::tree(&canvas, map).unwrap().root.count(), 4);
    }

    #[test]
    fn removing_a_node_takes_what_is_below() {
        let (mut canvas, map, tree) = sample();
        let pack = tree.root.kids[0].id;
        canvas.begin();
        canvas.remove(pack);
        follow(&mut canvas, &[pack]);
        canvas.commit();
        assert_eq!(super::tree(&canvas, map).unwrap().root.count(), 2);
        canvas.begin();
        canvas.remove(tree.root.id);
        follow(&mut canvas, &[tree.root.id]);
        canvas.commit();
        assert!(canvas.is_empty());
        canvas.undo();
        canvas.undo();
        assert_eq!(super::tree(&canvas, map).unwrap().root.count(), 5);
    }

    #[test]
    fn frames_take_in_and_let_out() {
        let mut canvas = Canvas::default();
        let frame = new_frame(&canvas, Rect::new(0.0, 0.0, 400.0, 300.0));
        let inside = shape(20.0, 20.0);
        let (fid, sid) = (frame.id, inside.id);
        canvas.put(inside);
        canvas.put(frame);
        adopt(&mut canvas, &[fid]);
        assert_eq!(canvas.get(sid).unwrap().parent, Some(fid));
        canvas.modify(sid, |item| item.rect.x = 900.0);
        adopt(&mut canvas, &[sid]);
        assert_eq!(canvas.get(sid).unwrap().parent, None);
    }

    #[test]
    fn slides_can_be_put_in_order() {
        let mut canvas = Canvas::default();
        let mut ids = Vec::new();
        for i in 0..3 {
            let frame = new_frame(&canvas, Rect::new(i as f32 * 500.0, 0.0, 400.0, 300.0));
            ids.push(frame.id);
            canvas.put(frame);
        }
        assert_eq!(slides(&canvas), ids);
        move_slide(&mut canvas, ids[2], 0);
        assert_eq!(slides(&canvas), vec![ids[2], ids[0], ids[1]]);
    }

    #[test]
    fn copies_hold_on_to_copies() {
        let (canvas, a, b, line) = two_and_a_line();
        let mut copies: Vec<Item> =
            [a, b, line].iter().map(|id| canvas.get(*id).unwrap().duplicate()).collect();
        let ids: HashMap<Id, Id> =
            [a, b, line].into_iter().zip(copies.iter().map(|item| item.id)).collect();
        repoint(&mut copies, &ids);
        let Body::Connector(new) = &copies[2].body else { panic!() };
        assert_eq!((new.from.item, new.to.item), (Some(ids[&a]), Some(ids[&b])));
    }
}
