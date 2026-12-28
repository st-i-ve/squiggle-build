//! The mouse, keys and commands for nodes: pulling lines from socket to socket, changing the
//! settings inside of a node, dropping one on a line, cutting lines, and the lists to choose from.
//! What a node is stands in ../nodes.rs.

use super::super::nodes::{self, Field, KINDS, Kind as NodeKind, NodeBox, Sort, Spot};
use super::super::{End, Tip};
use super::*;

/// Between a node and the next one.
const APART: f32 = 56.0;
/// How far the mouse goes, in pixels, for one step of a number.
const STEP: f32 = 6.0;

/// The loose line that the list for a new node was opened with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loose {
    /// The end that is held.
    pub end: End,
    /// That end is a socket that gives a value.
    pub gives: bool,
}

/// A list is open, and the board waits for a choice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// A new node here, and what it is to be joined to.
    Add { at: Point, wire: Option<Loose> },
    /// An option for a line of a node.
    Choice { id: Id, row: usize },
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// Goes back to `answer`.
    pub name: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub group: &'static str,
    pub color: Color,
    pub chosen: bool,
}

/// A number that is being pulled to the side.
pub(super) struct Pull {
    pub id: Id,
    pub row: usize,
    pub start: f64,
    pub decimals: usize,
}

fn node_of(canvas: &Canvas, id: Id) -> Option<&NodeBox> {
    match &canvas.get(id)?.body {
        Body::Node(node) => Some(node),
        _ => None,
    }
}

fn change(canvas: &mut Canvas, id: Id, f: impl FnOnce(&mut NodeBox)) {
    canvas.modify(id, |item| {
        if let Body::Node(node) = &mut item.body {
            f(node);
        }
    });
}

impl Board {
    /// The topmost node with something at this point, and what it is. Nothing if another item
    /// lies over it.
    fn node_at(&self, canvas: &Canvas, at: Point) -> Option<(Id, Spot)> {
        let slack = 4.0 / self.view.zoom;
        for item in canvas.items().rev().filter(|item| !item.hidden()) {
            if matches!(item.body, Body::Node(_)) {
                if let Some(spot) = nodes::spot_at(item, at, slack) {
                    return Some((item.id, spot));
                }
            } else if !matches!(item.body, Body::Connector(_) | Body::MindMap(_))
                && super::super::path::hit(item, at, 0.0) == Some(Hit::Full)
                && !matches!(item.body, Body::Frame(_))
            {
                return None;
            }
        }
        None
    }

    /// What the mouse is on, if it is a part of a node that does something.
    pub fn hot_spot(&self, canvas: &Canvas) -> Option<(Id, Spot)> {
        let quiet = matches!(self.gesture, Gesture::None | Gesture::Press { .. });
        if self.tool != Tool::Select || !quiet || self.space {
            return None;
        }
        let found = self.node_at(canvas, self.view.to_board(self.pointer))?;
        (!canvas.get(found.0)?.locked).then_some(found)
    }

    /// The name of the pointer's shape over a node.
    pub(super) fn node_cursor(&self, canvas: &Canvas) -> Option<&'static str> {
        if matches!(self.gesture, Gesture::Pull(_)) {
            return Some("ew");
        }
        if matches!(self.gesture, Gesture::Cut(_)) {
            return Some("cross");
        }
        let (id, spot) = self.hot_spot(canvas)?;
        match spot {
            Spot::Port(_) => Some("cross"),
            Spot::Fold => Some("hand"),
            Spot::Row(row) => Some(match node_of(canvas, id)?.rows()[row].field {
                Field::Number => "ew",
                Field::Tick | Field::Choice(_) => "hand",
                _ => "text",
            }),
            Spot::Title | Spot::Rest => None,
        }
    }

    // ---- mouse ----

    /// A press on a node. True if it was on something that needs no more.
    pub(super) fn press_node(&mut self, canvas: &mut Canvas, at: Point, keys: Keys) -> bool {
        self.spot = None;
        let Some((id, spot)) = self.node_at(canvas, at) else {
            if keys.alt && self.item_at(canvas, at).is_none() {
                self.selected.clear();
                self.gesture = Gesture::Cut(vec![at]);
                return true;
            }
            return false;
        };
        if keys.shift || keys.control || keys.alt || canvas.get(id).is_none_or(|item| item.locked) {
            return false;
        }
        match spot {
            Spot::Port(port) => {
                self.selected = vec![id];
                self.spot = Some((id, spot));
                // A line that goes in here is taken out again, unless there may be more of them.
                let node = node_of(canvas, id);
                let single = !nodes::is_out(port) && node.is_some_and(|node| !nodes::takes_many(node, port));
                let held = links::lines_at(canvas, id, Some(port)).into_iter().next().filter(|_| single);
                self.gesture = Gesture::Press { on: Some(id), add: false };
                if let Some(line) = held {
                    self.taken = Some(line);
                }
                true
            }
            Spot::Fold => {
                self.selected = vec![id];
                self.gesture = Gesture::None;
                self.flip(canvas, "fold");
                true
            }
            Spot::Row(_) => {
                // The node itself is selected and moved as anywhere else. A click changes the row.
                self.spot = Some((id, spot));
                false
            }
            Spot::Title | Spot::Rest => false,
        }
    }

    /// The mouse went far enough after a press on a part of a node. `None`: that means nothing.
    pub(super) fn drag_spot(&mut self, canvas: &mut Canvas, at: Point) -> Option<Gesture> {
        let (id, spot) = self.spot.take()?;
        match spot {
            Spot::Port(port) => {
                let held = links::end_at(canvas.get(id)?, port);
                canvas.begin();
                if let Some(line) = self.taken.take() {
                    self.selected = vec![line];
                    return Some(Gesture::Part(tools::Part::End { id: line, last: true, new: false }));
                }
                let free = End { item: None, x: at.x, y: at.y, auto: false, port: 0 };
                let gives = nodes::is_out(port);
                let (from, to) = if gives { (held, free) } else { (free, held) };
                let line = self.wire(canvas, from, to);
                let wire = line.id;
                canvas.put(line);
                self.selected = vec![wire];
                Some(Gesture::Part(tools::Part::End { id: wire, last: gives, new: true }))
            }
            Spot::Row(row) => {
                let node = node_of(canvas, id)?;
                let kind = node.rows().get(row)?;
                if kind.field != Field::Number {
                    return None;
                }
                let text = node.value(kind);
                let start = nodes::read_number(text).unwrap_or(0.0);
                let shown = nodes::write_number(start);
                let decimals = shown.split_once('.').map_or(0, |(_, rest)| rest.len().min(4));
                canvas.begin();
                Some(Gesture::Pull(Pull { id, row, start, decimals }))
            }
            _ => None,
        }
    }

    pub(super) fn pull_number(&mut self, canvas: &mut Canvas, pull: &Pull, by: f32, keys: Keys) {
        // Shift: finer. Ctrl: in steps of ten.
        let decimals = if keys.shift { pull.decimals + 1 } else { pull.decimals };
        let one = 10f64.powi(-(decimals as i32)) * if keys.control { 10.0 } else { 1.0 };
        let steps = f64::from((by / STEP).round());
        let mut value = pull.start + steps * one;
        if keys.control {
            value = (value / one).round() * one;
        }
        let text = nodes::write_number(value);
        change(canvas, pull.id, |node| {
            let row = &node.rows()[pull.row];
            node.set(row, &text);
        });
        edit::settle(canvas);
    }

    /// The mouse came up where it went down on a part of a node. True if that did something.
    pub(super) fn click_spot(&mut self, canvas: &mut Canvas) -> bool {
        self.taken = None;
        let Some((id, spot)) = self.spot.take() else { return false };
        self.selected = vec![id];
        match spot {
            Spot::Port(port) => {
                // As with the dots of a box: the next one, joined to it.
                let Some(item) = canvas.get(id) else { return false };
                let end = links::end_at(item, port);
                let gives = nodes::is_out(port);
                let y = item.rect.y + end.y * item.rect.h;
                let x = if gives { item.rect.right() + APART } else { item.rect.x - APART };
                self.ask = Some(Ask::Add { at: pt(x, y), wire: Some(Loose { end, gives }) });
                true
            }
            Spot::Row(row) => self.open_row(canvas, id, row),
            _ => false,
        }
    }

    /// Changes a line of a node, or opens what it is changed with.
    pub fn open_row(&mut self, canvas: &mut Canvas, id: Id, row: usize) -> bool {
        let Some(node) = node_of(canvas, id) else { return false };
        let Some(kind) = node.rows().get(row) else { return false };
        match kind.field {
            Field::Tick => {
                let new = if node.value(kind) == "yes" { "" } else { "yes" };
                edit::step(canvas, |canvas| change(canvas, id, |node| node.set(kind, new)));
            }
            Field::Choice(_) => self.ask = Some(Ask::Choice { id, row }),
            Field::Number | Field::Words | Field::Long | Field::Date => {
                self.edit_spot(canvas, id, Spot::Row(row));
            }
            Field::Head | Field::Socket | Field::Show => return false,
        }
        true
    }

    // ---- lines ----

    /// A new line between two ends, coloured like what goes through it.
    fn wire(&self, canvas: &Canvas, from: End, to: End) -> Item {
        let sort = |end: &End| {
            let node = end.item.and_then(|id| node_of(canvas, id))?;
            Some(nodes::sort_of(node, end.port)).filter(|sort| *sort != Sort::Any)
        };
        let color = sort(&from).or(sort(&to)).unwrap_or(Sort::Any).color();
        let line = Connector {
            from,
            to,
            route: super::super::Route::Curve,
            line: Line { color, width: 2.5, dash: Dash::Solid },
            start: Tip::None,
            // Into a box that is no node it is an arrow like any other.
            end: if to.port == 0 && to.item.is_some() { Tip::Arrow } else { Tip::None },
            ..self.defaults.connector.clone()
        };
        links::new_connector(canvas, line)
    }

    /// Which socket the held end of a line would go to. `None`: this line knows no sockets, or
    /// there is none here.
    pub(super) fn port_for(&self, canvas: &Canvas, line: &Connector, last: bool, at: Point) -> Option<End> {
        let other = if last { line.from.item } else { line.to.item };
        let near = 2.0 * NEAR / self.view.zoom;
        links::catch_port(canvas, at, near, !last, other.filter(|id| node_of(canvas, *id).is_some()))
    }

    /// Makes the line fit where it was let go. `new`: it was just pulled out. False if the line
    /// is gone, because one end of it hung in the air.
    pub(super) fn plug(&mut self, canvas: &mut Canvas, id: Id, last: bool, new: bool, at: Point) -> bool {
        let Some(Body::Connector(line)) = canvas.get(id).map(|item| item.body.clone()) else { return false };
        let (mine, other) = if last { (line.to, line.from) } else { (line.from, line.to) };
        if other.port != 0 && mine.item.is_none() {
            if new {
                // Not a step to undo: the list for a new node opens instead.
                canvas.cancel();
                let gives = nodes::is_out(other.port);
                self.ask = Some(Ask::Add { at, wire: Some(Loose { end: other, gives }) });
            } else {
                canvas.remove(id);
                edit::settle(canvas);
                canvas.commit();
            }
            self.selected = other.item.into_iter().collect();
            return false;
        }
        if mine.port != 0 || other.port != 0 {
            self.make_room(canvas, id, line.to);
            let fresh = self.wire(canvas, line.from, line.to);
            if let Body::Connector(fresh) = fresh.body {
                canvas.modify(id, |item| {
                    if let Body::Connector(line) = &mut item.body {
                        if new {
                            line.line.color = fresh.line.color;
                        }
                        if line.to.port != 0 {
                            line.end = Tip::None;
                        } else {
                            line.end = fresh.end;
                        }
                    }
                });
            }
        }
        true
    }

    /// A socket that takes one line lets go of the one it had. The same line twice is never kept.
    fn make_room(&self, canvas: &mut Canvas, keep: Id, to: End) {
        let Some(target) = to.item.filter(|_| to.port != 0) else { return };
        let many = node_of(canvas, target).is_some_and(|node| nodes::takes_many(node, to.port));
        let source = match canvas.get(keep).map(|item| &item.body) {
            Some(Body::Connector(line)) => (line.from.item, line.from.port),
            _ => return,
        };
        for other in links::lines_at(canvas, target, Some(to.port)) {
            let same = match canvas.get(other).map(|item| &item.body) {
                Some(Body::Connector(line)) => (line.from.item, line.from.port) == source,
                _ => false,
            };
            if other != keep && (!many || same) {
                canvas.remove(other);
            }
        }
    }

    /// Joins two ends, as part of the open step.
    fn join(&self, canvas: &mut Canvas, from: End, to: End) -> Id {
        let line = self.wire(canvas, from, to);
        let id = line.id;
        canvas.put(line);
        self.make_room(canvas, id, to);
        id
    }

    pub(super) fn cut(&mut self, canvas: &mut Canvas, points: &[Point]) {
        let lines = links::cut_by(canvas, points);
        if !lines.is_empty() {
            edit::step(canvas, |canvas| lines.iter().for_each(|id| canvas.remove(*id)));
        }
        self.check(canvas);
    }

    // ---- a node dropped on a line ----

    /// The line that the one node being moved would go into.
    pub(super) fn line_under(&self, canvas: &Canvas) -> Option<Id> {
        let id = self.only()?;
        let node = node_of(canvas, id)?;
        let kind = node.def()?;
        if !links::lines_at(canvas, id, None).is_empty() {
            return None;
        }
        nodes::best_port(kind, Sort::Any, false)?;
        nodes::best_port(kind, Sort::Any, true)?;
        let area = canvas.get(id)?.rect;
        let mut best: Option<(f32, Id)> = None;
        for item in canvas.items().filter(|item| !item.locked && item.rect.grown(1.0).touches(&area)) {
            let Body::Connector(line) = &item.body else { continue };
            if line.from.item.is_none() || line.to.item.is_none() {
                continue;
            }
            // The two boxes that it joins are no place to go into it.
            let under = |end: &End| {
                end.item.and_then(|id| canvas.get(id)).is_some_and(|item| item.rect.contains(area.center()))
            };
            if under(&line.from) || under(&line.to) {
                continue;
            }
            let way = links::path_of(line).flat();
            let on = way.iter().filter(|p| area.contains(pt(p.0, p.1)));
            let center = area.center();
            let away = on.map(|p| (pt(p.0, p.1) - center).len()).reduce(f32::min);
            if let Some(away) = away
                && best.is_none_or(|(least, _)| away < least)
            {
                best = Some((away, item.id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Puts a node into a line, and what comes after it moves aside. Part of the open step.
    pub(super) fn put_into(&mut self, canvas: &mut Canvas, id: Id, line: Id) {
        let Some(Body::Connector(old)) = canvas.get(line).map(|item| item.body.clone()) else { return };
        let Some(kind) = node_of(canvas, id).and_then(NodeBox::def) else { return };
        let sort = |end: &End| {
            end.item.and_then(|id| node_of(canvas, id)).map_or(Sort::Any, |node| nodes::sort_of(node, end.port))
        };
        let into = nodes::best_port(kind, sort(&old.from), false);
        let out = nodes::best_port(kind, sort(&old.to), true);
        let (Some(into), Some(out)) = (into, out) else { return };
        let Some(item) = canvas.get(id).cloned() else { return };
        canvas.remove(line);
        self.join(canvas, old.from, links::end_at(&item, into));
        self.join(canvas, links::end_at(&item, out), old.to);
        let Some(next) = old.to.item.and_then(|id| canvas.get(id)) else { return };
        let missing = item.rect.right() + APART - next.rect.x;
        // Only if the line went to the right in the first place.
        if missing <= 0.0 || next.rect.right() < item.rect.x {
            return;
        }
        let mut stay: HashSet<Id> = HashSet::from([id]);
        stay.extend(old.from.item);
        for id in after(canvas, next.id, &stay) {
            canvas.modify(id, |item| edit::shift_item(item, pt(missing, 0.0)));
        }
    }

    // ---- lists ----

    /// Opens the list for a new node.
    pub fn ask_node(&mut self, at: Point) {
        self.ask = Some(Ask::Add { at, wire: None });
    }

    /// What the open list has in it.
    pub fn offers(&self, canvas: &Canvas) -> Vec<Offer> {
        match self.ask {
            None => Vec::new(),
            Some(Ask::Add { wire, .. }) => {
                let fits = |kind: &&NodeKind| {
                    wire.is_none_or(|wire| nodes::best_port(kind, Sort::Any, !wire.gives).is_some())
                };
                let offer = |kind: &'static NodeKind| Offer {
                    name: kind.name,
                    label: kind.label,
                    about: kind.about,
                    group: kind.group,
                    color: kind.color,
                    chosen: false,
                };
                KINDS.iter().filter(fits).map(offer).collect()
            }
            Some(Ask::Choice { id, row }) => {
                let Some(node) = node_of(canvas, id) else { return Vec::new() };
                let Some(row) = node.rows().get(row) else { return Vec::new() };
                let Field::Choice(all) = row.field else { return Vec::new() };
                let now = node.value(row);
                let offer = |one: &(&'static str, &'static str)| Offer {
                    name: one.0,
                    label: one.1,
                    about: "",
                    group: "",
                    color: Color::NONE,
                    chosen: one.0 == now,
                };
                all.iter().map(offer).collect()
            }
        }
    }

    /// Where the list opens, on the board, and how wide what it belongs to is.
    pub fn ask_place(&self, canvas: &Canvas) -> Option<Rect> {
        match self.ask? {
            Ask::Add { at, .. } => Some(Rect::new(at.x, at.y, 0.0, 0.0)),
            Ask::Choice { id, row } => {
                let item = canvas.get(id)?;
                let node = node_of(canvas, id)?;
                let places = nodes::places(node, item.rect.w, item.rect.h);
                let (_, place) = places.into_iter().find(|(i, _)| *i == row)?;
                Some(nodes::value_area(&node.rows()[row], place).moved(pt(item.rect.x, item.rect.y)))
            }
        }
    }

    /// Something was chosen in the open list, or it was closed.
    pub fn answer(&mut self, canvas: &mut Canvas, name: Option<&str>) {
        let Some(ask) = self.ask.take() else { return };
        let Some(name) = name else { return };
        match ask {
            Ask::Choice { id, row } => {
                edit::step(canvas, |canvas| {
                    change(canvas, id, |node| {
                        if let Some(row) = node.rows().get(row) {
                            node.set(row, name);
                        }
                    });
                });
            }
            Ask::Add { at, wire } => {
                if let Some(kind) = nodes::kind_named(name) {
                    self.new_node(canvas, kind, at, wire);
                }
            }
        }
    }

    /// Puts a node on the board, with the socket that takes `wire` at `at`.
    pub fn new_node(&mut self, canvas: &mut Canvas, kind: &'static NodeKind, at: Point, wire: Option<Loose>) -> Id {
        self.finish_text(canvas);
        let node = NodeBox::new(kind);
        let mut item = Item::new(Rect::new(at.x, at.y, nodes::WIDE, nodes::HEAD), Body::Node(node.clone()));
        self.fit(&mut item);
        let id = item.id;
        let held = wire.and_then(|wire| wire.end.item).and_then(|id| canvas.get(id)).cloned();
        let port = wire.and_then(|wire| {
            let sort = match held.as_ref().map(|item| &item.body) {
                Some(Body::Node(from)) => nodes::sort_of(from, wire.end.port),
                _ => Sort::Any,
            };
            nodes::best_port(kind, sort, !wire.gives)
        });
        let hook = port.and_then(|port| nodes::port_place(&node, port, item.rect.w, item.rect.h));
        let hook = hook.unwrap_or(pt(item.rect.w / 2.0, nodes::HEAD / 2.0));
        item.rect.x = at.x - hook.x;
        item.rect.y = at.y - hook.y;
        item.parent = held.as_ref().and_then(|held| held.parent);
        // Not on top of another one.
        for _ in 0..40 {
            let area = item.rect.grown(8.0);
            let under = canvas.items().find(|other| {
                matches!(other.body, Body::Node(_)) && other.rect.touches(&area)
            });
            let Some(under) = under else { break };
            item.rect.y = under.rect.bottom() + 20.0;
        }
        canvas.begin();
        canvas.put(item.clone());
        if let (Some(wire), Some(port)) = (wire, port) {
            let mine = links::end_at(&item, port);
            let (from, to) = if wire.gives { (wire.end, mine) } else { (mine, wire.end) };
            self.join(canvas, from, to);
        }
        links::adopt(canvas, &[id]);
        edit::settle(canvas);
        self.tool = Tool::Select;
        self.selected = vec![id];
        if matches!(kind.name, "idea" | "task") {
            // The name goes into the same step of undo.
            self.edit_spot(canvas, id, Spot::Title);
        } else if kind.name == "text" {
            self.edit_spot(canvas, id, Spot::Row(0));
        } else {
            canvas.commit();
        }
        self.show_item(canvas, id);
        id
    }

    // ---- text ----

    /// Opens the name or a line of a node for writing.
    pub fn edit_spot(&mut self, canvas: &mut Canvas, id: Id, spot: Spot) {
        let Some(node) = node_of(canvas, id).filter(|_| canvas.get(id).is_some_and(|item| !item.locked)) else {
            return;
        };
        self.before = match spot {
            Spot::Row(row) => node.values.get(node.rows()[row].id).cloned(),
            _ => None,
        };
        canvas.begin();
        self.gesture = Gesture::None;
        self.selected = vec![id];
        self.editing = Some(id);
        self.editing_spot = spot;
    }

    pub(super) fn spot_text(&self, node: &NodeBox) -> String {
        match self.editing_spot {
            Spot::Row(row) => node.rows().get(row).map_or(String::new(), |row| node.value(row).to_string()),
            _ => node.title.clone(),
        }
    }

    pub(super) fn type_spot(&self, node: &mut NodeBox, new: &str) {
        let one_line = || new.replace(['\r', '\n'], " ");
        match self.editing_spot {
            Spot::Row(row) => {
                if let Some(row) = node.rows().get(row) {
                    let new = if row.field == Field::Long { new.to_string() } else { one_line() };
                    node.set(row, &new);
                }
            }
            _ => node.title = one_line(),
        }
    }

    /// What was typed gets its proper form. What cannot be read is taken back.
    pub(super) fn tidy_spot(&mut self, canvas: &mut Canvas, id: Id) {
        let (spot, before) = (self.editing_spot, self.before.take());
        change(canvas, id, |node| {
            let Spot::Row(row) = spot else {
                node.title = node.title.trim().to_string();
                return;
            };
            let Some(row) = node.rows().get(row) else { return };
            let typed = node.value(row).trim().to_string();
            let clean = match row.field {
                Field::Number => nodes::read_number(&typed).map(nodes::write_number),
                Field::Date if typed.is_empty() => Some(String::new()),
                Field::Date => nodes::read_day(&typed)
                    .map(|day| format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)),
                _ => return,
            };
            match clean.or(before) {
                Some(text) => node.set(row, &text),
                None => {
                    node.values.remove(row.id);
                }
            }
        });
    }

    /// Whether Enter closes the open text of a node.
    pub(super) fn spot_is_line(&self, node: &NodeBox) -> bool {
        match self.editing_spot {
            Spot::Row(row) => node.rows().get(row).is_none_or(|row| row.field != Field::Long),
            _ => true,
        }
    }

    /// Tab: on to the next line of this node that can be written in.
    pub(super) fn next_spot(&mut self, canvas: &mut Canvas, id: Id) {
        let from = match self.editing_spot {
            Spot::Row(row) => row + 1,
            _ => 0,
        };
        self.finish_text(canvas);
        let Some(node) = node_of(canvas, id).filter(|node| !node.folded) else { return };
        let writes = |row: &nodes::Row| {
            matches!(row.field, Field::Number | Field::Words | Field::Long | Field::Date) && !node.fed(row)
        };
        let next = node.rows().iter().enumerate().skip(from).find(|(_, row)| writes(row));
        if let Some((row, _)) = next {
            self.edit_spot(canvas, id, Spot::Row(row));
        }
    }

    // ---- commands ----

    fn picked_nodes(&self, canvas: &Canvas) -> Vec<Id> {
        self.selected.iter().copied().filter(|id| node_of(canvas, *id).is_some()).collect()
    }

    /// Folds the selected nodes or turns them off, or back if all of them are.
    fn flip(&mut self, canvas: &mut Canvas, what: &str) -> bool {
        let ids = self.picked_nodes(canvas);
        if ids.is_empty() {
            return false;
        }
        let fold = what == "fold";
        let is = |node: &NodeBox| if fold { node.folded } else { node.muted };
        let on = !ids.iter().all(|id| node_of(canvas, *id).is_some_and(is));
        edit::step(canvas, |canvas| {
            for id in &ids {
                let Some(mut item) = canvas.get(*id).map(|item| (**item).clone()) else { continue };
                if let Body::Node(node) = &mut item.body {
                    if fold { node.folded = on } else { node.muted = on }
                }
                self.fit(&mut item);
                canvas.put(item);
            }
        });
        true
    }

    /// Takes the selected nodes out of their lines, which then go on without them.
    fn take_out(&mut self, canvas: &mut Canvas, delete: bool) -> bool {
        let ids = self.picked_nodes(canvas);
        if ids.is_empty() {
            return false;
        }
        edit::step(canvas, |canvas| {
            for id in &ids {
                let (mut into, mut out) = (Vec::new(), Vec::new());
                for line in links::lines_at(canvas, *id, None) {
                    let Some(Body::Connector(body)) = canvas.get(line).map(|item| item.body.clone()) else {
                        continue;
                    };
                    if body.to.item == Some(*id) { into.push(body.from) } else { out.push(body.to) }
                    canvas.remove(line);
                }
                if let Some(from) = into.first() {
                    for to in out {
                        self.join(canvas, *from, to);
                    }
                }
                if delete {
                    canvas.remove(*id);
                }
            }
        });
        self.check(canvas);
        true
    }

    /// Joins the selected nodes one after the other, from left to right.
    fn chain(&mut self, canvas: &mut Canvas) -> bool {
        let mut ids = self.picked_nodes(canvas);
        if ids.len() < 2 {
            return false;
        }
        let place = |id: &Id| canvas.get(*id).map_or((0.0, 0.0), |item| (item.rect.x, item.rect.y));
        ids.sort_by(|a, b| {
            let (a, b) = (place(a), place(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        edit::step(canvas, |canvas| {
            for pair in ids.windows(2) {
                let (Some(a), Some(b)) = (canvas.get(pair[0]).cloned(), canvas.get(pair[1]).cloned()) else {
                    continue;
                };
                let (Body::Node(from), Body::Node(to)) = (&a.body, &b.body) else { continue };
                let out = from.def().and_then(|kind| nodes::best_port(kind, Sort::Any, true));
                let Some(out) = out else { continue };
                // Rather one that is still free.
                let sort = nodes::sort_of(from, out);
                let free = to.rows().iter().filter(|row| row.port != 0 && !nodes::is_out(row.port));
                let free = free.filter(|row| row.many || links::lines_at(canvas, b.id, Some(row.port)).is_empty());
                let free = free.min_by_key(|row| row.sort != sort).map(|row| row.port);
                if let Some(port) = free {
                    self.join(canvas, links::end_at(&a, out), links::end_at(&b, port));
                }
            }
        });
        true
    }

    /// Puts nodes in columns, each to the right of everything that leads to it.
    fn tidy(&mut self, canvas: &mut Canvas) -> bool {
        let mut ids = self.picked_nodes(canvas);
        if ids.len() < 2 {
            ids = canvas
                .items()
                .filter(|item| matches!(item.body, Body::Node(_)) && !item.locked)
                .map(|item| item.id)
                .collect();
        }
        if ids.len() < 2 {
            return false;
        }
        let known: HashSet<Id> = ids.iter().copied().collect();
        let mut pairs = Vec::new();
        for item in canvas.items() {
            if let Body::Connector(line) = &item.body
                && let (Some(from), Some(to)) = (line.from.item, line.to.item)
                && known.contains(&from)
                && known.contains(&to)
            {
                pairs.push((from, to));
            }
        }
        let mut column: std::collections::HashMap<Id, usize> = ids.iter().map(|id| (*id, 0)).collect();
        // As often as there are nodes: a circle would never come to rest.
        for _ in 0..ids.len() {
            let mut still = true;
            for (from, to) in &pairs {
                let next = (column[from] + 1).min(ids.len() - 1);
                if column[to] < next {
                    column.insert(*to, next);
                    still = false;
                }
            }
            if still {
                break;
            }
        }
        let Some(start) = edit::bounds(canvas, &ids) else { return false };
        let mut x = start.x;
        let mut middle: std::collections::HashMap<Id, f32> = Default::default();
        let mut moves = Vec::new();
        for at in 0..ids.len() {
            let mut here: Vec<(f32, Id, Rect)> = Vec::new();
            for id in ids.iter().filter(|id| column[*id] == at) {
                let Some(rect) = canvas.get(*id).map(|item| item.rect) else { continue };
                // Beside what leads to it, or where it was.
                let before = pairs.iter().filter(|(_, to)| to == id).filter_map(|(from, _)| middle.get(from));
                let before: Vec<f32> = before.copied().collect();
                let mean = before.iter().sum::<f32>() / before.len().max(1) as f32;
                here.push((if before.is_empty() { rect.center().y } else { mean }, *id, rect));
            }
            if here.is_empty() {
                continue;
            }
            here.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.y.total_cmp(&b.2.y)));
            let high = here.iter().map(|(_, _, rect)| rect.h + 28.0).sum::<f32>() - 28.0;
            let mean = here.iter().map(|(y, ..)| y).sum::<f32>() / here.len() as f32;
            let mut y = mean - high / 2.0;
            let mut wide = 0f32;
            for (_, id, rect) in here {
                moves.push((id, pt(x - rect.x, y - rect.y)));
                middle.insert(id, y + rect.h / 2.0);
                y += rect.h + 28.0;
                wide = wide.max(rect.w);
            }
            x += wide + APART + 24.0;
        }
        edit::step(canvas, |canvas| {
            for (id, by) in moves {
                canvas.modify(id, |item| item.rect = item.rect.moved(by));
            }
        });
        true
    }

    /// Makes nodes out of a mind map, or out of boxes and texts with the lines between them.
    fn to_nodes(&mut self, canvas: &mut Canvas) -> bool {
        self.finish_text(canvas);
        let idea = &KINDS[0];
        let fresh = |board: &mut Board, title: &str, color: Color| {
            let node = NodeBox { title: title.replace('\n', " "), color, ..NodeBox::new(idea) };
            let mut item = Item::new(Rect::new(0.0, 0.0, nodes::WIDE, nodes::HEAD), Body::Node(node));
            board.fit(&mut item);
            item
        };
        if let Some(map) = self.selected_map(canvas) {
            let Some((tree, all)) = links::arranged(canvas, map) else { return false };
            if canvas.get(map).is_none_or(|item| item.locked) {
                return false;
            }
            let Some(area) = canvas.get(map).map(|item| item.rect) else { return false };
            let mut made: Vec<Item> = Vec::new();
            let mut wires = Vec::new();
            // Every node of the tree, also what is folded away.
            let mut todo = vec![(&tree.root, None::<usize>, 0u8, 0usize)];
            while let Some((node, parent, level, branch)) = todo.pop() {
                let look = super::super::mindmap::NodeLook::of(0, all.colors, level, branch);
                let one = matches!(all.colors, super::super::mindmap::Colors::One(_));
                let color = if level == 0 && !one { Color(1) } else { look.line };
                let mut item = fresh(self, &node.text, color);
                item.rect.x = area.x + f32::from(level) * (nodes::WIDE + APART + 24.0);
                item.rect.y = all.get(node.id).map_or(area.y, |place| place.area.y);
                let at = made.len();
                made.push(item);
                wires.extend(parent.map(|parent| (parent, at, color)));
                for (i, kid) in node.kids.iter().enumerate().rev() {
                    todo.push((kid, Some(at), level.saturating_add(1), if level == 0 { i } else { branch }));
                }
            }
            canvas.begin();
            edit::delete(canvas, &[map]);
            let ids: Vec<Id> = made.iter().map(|item| item.id).collect();
            for item in made {
                canvas.put(item);
            }
            for (from, to, color) in wires {
                let (Some(a), Some(b)) = (canvas.get(ids[from]).cloned(), canvas.get(ids[to]).cloned()) else {
                    continue;
                };
                let line = self.join(canvas, links::end_at(&a, 101), links::end_at(&b, 1));
                canvas.modify(line, |item| {
                    if let Body::Connector(line) = &mut item.body {
                        line.line.color = color;
                    }
                });
            }
            self.selected = ids;
            self.tidy(canvas);
            links::adopt(canvas, &self.selected.clone());
            edit::settle(canvas);
            canvas.commit();
            return true;
        }
        let boxes: Vec<Rc<Item>> = self
            .selected
            .iter()
            .filter_map(|id| canvas.get(*id))
            .filter(|item| !item.locked && item.node.is_null())
            .filter(|item| matches!(item.body, Body::Shape(_) | Body::Text(_) | Body::Note(_)))
            .cloned()
            .collect();
        if boxes.is_empty() {
            return false;
        }
        canvas.begin();
        let mut new = std::collections::HashMap::new();
        for old in &boxes {
            let (text, color) = match &old.body {
                Body::Shape(shape) => (shape.text.as_str().to_string(), shape.fill),
                Body::Note(note) => (edit::note_text(&note.blocks), note.fill),
                _ => (old.text().map_or(String::new(), |text| text.as_str().to_string()), Color::NONE),
            };
            let color = if (1..=8).contains(&color.0) { color } else { idea.color };
            let (title, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
            let mut item = fresh(self, title, color);
            if let Body::Node(node) = &mut item.body
                && !rest.trim().is_empty()
            {
                node.values.insert("note".into(), rest.trim().into());
            }
            self.fit(&mut item);
            let center = old.rect.center();
            item.rect.x = center.x - item.rect.w / 2.0;
            item.rect.y = center.y - item.rect.h / 2.0;
            item.parent = old.parent;
            item.order = old.order.clone();
            new.insert(old.id, item.id);
            canvas.put(item);
        }
        let lines: Vec<Id> = canvas
            .items()
            .filter(|item| matches!(item.body, Body::Connector(_)))
            .map(|item| item.id)
            .collect();
        for id in lines {
            let Some(Body::Connector(mut line)) = canvas.get(id).map(|item| item.body.clone()) else { continue };
            let mut any = false;
            for (end, port) in [(&mut line.from, 101), (&mut line.to, 1)] {
                let node = end.item.and_then(|id| new.get(&id)).and_then(|id| canvas.get(*id));
                if let Some(node) = node {
                    *end = links::end_at(node, port);
                    any = true;
                }
            }
            if any {
                line.route = super::super::Route::Curve;
                if line.to.port != 0 {
                    line.end = Tip::None;
                }
                canvas.modify(id, |item| item.body = Body::Connector(line));
            }
        }
        for old in &boxes {
            canvas.remove(old.id);
        }
        self.selected = boxes.iter().filter_map(|old| new.get(&old.id).copied()).collect();
        edit::settle(canvas);
        canvas.commit();
        true
    }

    /// False if it is not one of ours.
    pub(super) fn command_node(&mut self, canvas: &mut Canvas, name: &str) -> Option<bool> {
        Some(match name {
            "add-node" => {
                let mut at = self.view.to_board(self.pointer);
                if !self.visible().contains(at) {
                    at = self.visible().center();
                }
                self.ask_node(at);
                true
            }
            // From the bar below, where the mouse is no place for it.
            "add-node-middle" => {
                self.ask_node(self.visible().center());
                true
            }
            "fold" if !self.picked_nodes(canvas).is_empty() => self.flip(canvas, "fold"),
            "mute" => self.flip(canvas, "mute"),
            "take-out" => self.take_out(canvas, false),
            "dissolve" => self.take_out(canvas, true),
            "chain" => self.chain(canvas),
            "tidy" => self.tidy(canvas),
            "to-nodes" => self.to_nodes(canvas),
            _ => return None,
        })
    }

    /// Keys while nodes are selected, and the one that adds a node.
    pub(super) fn key_node(&mut self, canvas: &mut Canvas, key: &str, keys: Keys) -> bool {
        if keys.control || keys.alt || self.tool != Tool::Select {
            return false;
        }
        if self.ask.is_some() && key == "escape" {
            self.ask = None;
            return true;
        }
        if key == "a" {
            return self.command_node(canvas, "add-node").unwrap_or(false);
        }
        let picked = self.picked_nodes(canvas);
        if picked.is_empty() || keys.shift {
            return false;
        }
        match key {
            "m" => self.flip(canvas, "mute"),
            "h" => self.flip(canvas, "fold"),
            "f" if picked.len() > 1 => self.chain(canvas),
            "f2" | "enter" if picked.len() == 1 => {
                self.edit_spot(canvas, picked[0], Spot::Title);
                true
            }
            _ => false,
        }
    }

    pub(super) fn overlay_nodes(&self, canvas: &Canvas, out: &mut Vec<Overlay>) {
        let zoom = self.view.zoom;
        let ring = |p: Point, color: Color| {
            let r = nodes::SOCKET + 3.0;
            let path = Path::ellipse(Rect::new(p.x - r, p.y - r, 2.0 * r, 2.0 * r));
            Overlay { stroke: color, width: 2.0, ..Overlay::guide(path) }
        };
        let socket = |id: Id, port: u8| {
            let item = canvas.get(id)?;
            let node = node_of(canvas, id)?;
            let at = nodes::port_place(node, port, item.rect.w, item.rect.h)?;
            Some((at + pt(item.rect.x, item.rect.y), nodes::sort_of(node, port).color()))
        };
        if let Some((id, Spot::Port(port))) = self.hot_spot(canvas)
            && self.ask.is_none()
            && let Some((at, color)) = socket(id, port)
        {
            out.push(ring(at, color));
        }
        // Where the end of the line would go.
        if let Gesture::Part(tools::Part::End { id, last, .. }) = &self.gesture
            && let Some(Body::Connector(line)) = canvas.get(*id).map(|item| &item.body)
        {
            let end = if *last { line.to } else { line.from };
            if let Some((at, color)) = end.item.and_then(|id| socket(id, end.port)) {
                out.push(ring(at, color));
            }
        }
        if let Gesture::Cut(points) = &self.gesture {
            out.push(Overlay { stroke: Color(2), width: 2.0, ..Overlay::guide(Path::lines(points, false)) });
            for id in links::cut_by(canvas, points) {
                if let Some(Body::Connector(line)) = canvas.get(id).map(|item| &item.body) {
                    let path = links::path_of(line).drawn();
                    out.push(Overlay { stroke: Color(2), width: 3.0 * zoom.max(0.5), ..Overlay::guide(path) });
                }
            }
        }
        if matches!(self.gesture, Gesture::Move(_))
            && let Some(Body::Connector(line)) = self.over_line.and_then(|id| canvas.get(id)).map(|item| &item.body)
        {
            let path = links::path_of(line).drawn();
            out.push(Overlay { width: 4.0 * zoom.max(0.5), ..Overlay::guide(path) });
        }
        // The loose line stays while its list is open.
        if let Some(Ask::Add { at, wire: Some(wire) }) = self.ask {
            let free = End { item: None, x: at.x, y: at.y, auto: false, port: 0 };
            let (from, to) = if wire.gives { (wire.end, free) } else { (free, wire.end) };
            if let Body::Connector(line) = self.wire(canvas, from, to).body {
                let path = links::path_of(&line).drawn();
                out.push(Overlay { stroke: line.line.color, width: 2.5 * zoom, ..Overlay::guide(path) });
            }
        }
    }
}

/// An item and everything that the lines from it lead to.
fn after(canvas: &Canvas, first: Id, stay: &HashSet<Id>) -> Vec<Id> {
    let mut out = vec![first];
    let mut seen = stay.clone();
    seen.insert(first);
    let mut at = 0;
    while at < out.len() {
        for item in canvas.items() {
            if let Body::Connector(line) = &item.body
                && line.from.item == Some(out[at])
                && let Some(next) = line.to.item
                && canvas.get(next).is_some_and(|item| !item.locked)
                && seen.insert(next)
            {
                out.push(next);
            }
        }
        at += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO: Keys = Keys { shift: false, control: false, alt: false };

    fn start(kinds: &[(&str, f32, f32)]) -> (Canvas, Board, Vec<Id>) {
        let mut canvas = Canvas::default();
        let mut board = Board { size: (2000.0, 1000.0), ..Board::default() };
        let mut ids = Vec::new();
        for (kind, x, y) in kinds {
            let id = board.new_node(&mut canvas, nodes::kind_named(kind).unwrap(), pt(*x, *y), None);
            board.finish_text(&mut canvas);
            canvas.modify(id, |item| (item.rect.x, item.rect.y) = (*x, *y));
            ids.push(id);
        }
        board.selected.clear();
        board.view.at = pt(0.0, 0.0);
        (canvas, board, ids)
    }

    fn socket(canvas: &Canvas, id: Id, port: u8) -> Point {
        let item = canvas.get(id).unwrap();
        let at = nodes::port_place(node_of(canvas, id).unwrap(), port, item.rect.w, item.rect.h).unwrap();
        at + pt(item.rect.x, item.rect.y)
    }

    fn drag(board: &mut Board, canvas: &mut Canvas, from: Point, to: Point, keys: Keys) {
        // A new node may have moved the view to be seen; the points here are of the board.
        board.view.at = pt(0.0, 0.0);
        board.press(canvas, from, keys);
        board.moved(canvas, (from + to) * 0.5, keys);
        board.moved(canvas, to, keys);
        board.release(canvas);
    }

    fn join(board: &mut Board, canvas: &mut Canvas, from: Id, to: (Id, u8)) {
        let (a, b) = (socket(canvas, from, 101), socket(canvas, to.0, to.1));
        drag(board, canvas, a, b, NO);
    }

    fn lines(canvas: &Canvas) -> usize {
        canvas.items().filter(|item| matches!(item.body, Body::Connector(_))).count()
    }

    fn shows(canvas: &Canvas, id: Id, name: &str) -> String {
        node_of(canvas, id).unwrap().shown.get(name).cloned().unwrap_or_default()
    }

    #[test]
    fn socket_to_socket() {
        let (mut canvas, mut board, ids) = start(&[("number", 0.0, 0.0), ("math", 400.0, 0.0), ("number", 0.0, 200.0)]);
        join(&mut board, &mut canvas, ids[0], (ids[1], 1));
        assert_eq!((lines(&canvas), shows(&canvas, ids[1], "out")), (1, "1".into()));
        // One step to take back.
        board.undo(&mut canvas);
        assert_eq!((lines(&canvas), shows(&canvas, ids[1], "out")), (0, "0".into()));
        board.redo(&mut canvas);
        // A second line takes the place of the first.
        join(&mut board, &mut canvas, ids[2], (ids[1], 1));
        assert_eq!(lines(&canvas), 1);
        // Pulled the other way round it still leads from the number to the sum.
        let (a, b) = (socket(&canvas, ids[1], 2), socket(&canvas, ids[0], 101));
        drag(&mut board, &mut canvas, a, b, NO);
        assert_eq!((lines(&canvas), shows(&canvas, ids[1], "out")), (2, "2".into()));
        // Taken out and let go in the air it is gone.
        let a = socket(&canvas, ids[1], 2);
        drag(&mut board, &mut canvas, a, pt(300.0, 600.0), NO);
        assert_eq!((lines(&canvas), board.ask), (1, None));
        // With the node its lines go.
        board.selected = vec![ids[1]];
        board.delete(&mut canvas);
        assert_eq!(lines(&canvas), 0);
    }

    #[test]
    fn let_go_in_the_air_a_list_opens() {
        let (mut canvas, mut board, ids) = start(&[("number", 0.0, 0.0)]);
        let from = socket(&canvas, ids[0], 101);
        drag(&mut board, &mut canvas, from, pt(500.0, 100.0), NO);
        assert_eq!(lines(&canvas), 0);
        let names: Vec<&str> = board.offers(&canvas).iter().map(|offer| offer.name).collect();
        assert!(names.contains(&"math") && !names.contains(&"number"));
        board.answer(&mut canvas, Some("math"));
        assert_eq!((lines(&canvas), canvas.len()), (1, 3));
        let new = board.selected[0];
        assert_eq!(socket(&canvas, new, 1), pt(500.0, 100.0));
        board.undo(&mut canvas);
        assert_eq!(canvas.len(), 1);
    }

    #[test]
    fn a_node_goes_into_a_line() {
        let (mut canvas, mut board, ids) =
            start(&[("number", 0.0, 0.0), ("result", 300.0, 0.0), ("math", 100.0, 500.0)]);
        join(&mut board, &mut canvas, ids[0], (ids[1], 1));
        let line = links::lines_at(&canvas, ids[0], None)[0];
        let Body::Connector(body) = &canvas.get(line).unwrap().body else { panic!() };
        let way = links::path_of(body).at(0.5);
        // By its bar, so that nothing in it is changed.
        let bar = canvas.get(ids[2]).unwrap().rect;
        let grip = pt(bar.x + 100.0, bar.y + 15.0);
        let to = pt(way.0, way.1) - (bar.center() - grip);
        drag(&mut board, &mut canvas, grip, to, NO);
        assert_eq!((lines(&canvas), shows(&canvas, ids[1], "value")), (2, "1".into()));
        let (math, result) = (canvas.get(ids[2]).unwrap().rect, canvas.get(ids[1]).unwrap().rect);
        assert!(result.x >= math.right() + APART - 0.1);
        // Out again, and the line closes.
        board.selected = vec![ids[2]];
        assert!(board.command(&mut canvas, "take-out"));
        assert_eq!((lines(&canvas), shows(&canvas, ids[2], "a")), (1, "".into()));
    }

    #[test]
    fn settings_in_the_node() {
        let (mut canvas, mut board, ids) = start(&[("number", 0.0, 0.0), ("math", 400.0, 0.0), ("task", 0.0, 300.0)]);
        let value = |canvas: &Canvas, id: Id, name: &str| {
            node_of(canvas, id).unwrap().values.get(name).cloned().unwrap_or_default()
        };
        // Pulled to the side.
        let at = pt(180.0, nodes::HEAD + 20.0);
        drag(&mut board, &mut canvas, at, at + pt(60.0, 0.0), NO);
        assert_eq!(value(&canvas, ids[0], "value"), "11");
        assert_eq!(canvas.get(ids[0]).unwrap().rect.x, 0.0);
        // Written.
        board.press(&mut canvas, at, NO);
        board.release(&mut canvas);
        assert_eq!(board.edited_text(&canvas).as_deref(), Some("11"));
        board.typed(&mut canvas, "2,5");
        board.finish_text(&mut canvas);
        assert_eq!(value(&canvas, ids[0], "value"), "2.5");
        board.edit_spot(&mut canvas, ids[0], Spot::Row(0));
        board.typed(&mut canvas, "many");
        board.finish_text(&mut canvas);
        assert_eq!(value(&canvas, ids[0], "value"), "2.5");
        // Chosen from a list.
        let op = pt(580.0, nodes::HEAD + 6.0 + nodes::ROW + 10.0);
        board.press(&mut canvas, op, NO);
        board.release(&mut canvas);
        assert_eq!(board.ask, Some(Ask::Choice { id: ids[1], row: 1 }));
        board.answer(&mut canvas, Some("power"));
        assert_eq!(value(&canvas, ids[1], "op"), "power");
        // Ticked.
        let tick = pt(180.0, 300.0 + nodes::HEAD + 20.0);
        board.press(&mut canvas, tick, NO);
        board.release(&mut canvas);
        assert_eq!(value(&canvas, ids[2], "done"), "yes");
    }

    #[test]
    fn folding_cutting_and_columns() {
        let (mut canvas, mut board, ids) =
            start(&[("number", 0.0, 0.0), ("math", 600.0, 0.0), ("result", 300.0, 300.0)]);
        board.selected = ids.clone();
        assert!(board.command(&mut canvas, "chain"));
        assert_eq!(lines(&canvas), 1, "a result gives nothing on");
        join(&mut board, &mut canvas, ids[0], (ids[1], 1));
        board.selected = vec![ids[1]];
        let high = canvas.get(ids[1]).unwrap().rect.h;
        assert!(board.command(&mut canvas, "fold"));
        assert_eq!(canvas.get(ids[1]).unwrap().rect.h, nodes::HEAD);
        assert!(board.command(&mut canvas, "fold"));
        assert_eq!(canvas.get(ids[1]).unwrap().rect.h, high);
        board.selected.clear();
        assert!(board.command(&mut canvas, "tidy"));
        let x = |id: Id| canvas.get(id).unwrap().rect.x;
        assert!(x(ids[1]) > x(ids[0]) + nodes::WIDE && x(ids[2]) == x(ids[1]));
        // Straight down between the columns.
        let between = x(ids[0]) + nodes::WIDE + 20.0;
        let alt = Keys { alt: true, ..NO };
        drag(&mut board, &mut canvas, pt(between, -400.0), pt(between, 900.0), alt);
        assert_eq!(lines(&canvas), 0);
    }

    #[test]
    fn a_mind_map_becomes_nodes() {
        let mut canvas = Canvas::default();
        let mut board = Board { size: (2000.0, 1000.0), ..Board::default() };
        let tree = super::super::super::mindmap::Tree::new("Trip", &["Pack", "Route"]);
        board.add_map(&mut canvas, pt(300.0, 300.0), &tree);
        assert!(board.command(&mut canvas, "to-nodes"));
        assert_eq!((canvas.len(), lines(&canvas)), (5, 2));
        let names: Vec<String> =
            canvas.items().filter_map(|item| node_of(&canvas, item.id)).map(|node| node.title.clone()).collect();
        assert_eq!(names, ["Trip", "Pack", "Route"]);
        board.undo(&mut canvas);
        assert!(canvas.items().any(|item| matches!(item.body, Body::MindMap(_))));
        assert_eq!(lines(&canvas), 0);
    }

    #[test]
    fn undo_selects_only_what_it_was_about() {
        let (mut canvas, mut board, ids) = start(&[("number", 0.0, 0.0), ("math", 400.0, 0.0), ("result", 800.0, 0.0)]);
        join(&mut board, &mut canvas, ids[0], (ids[1], 1));
        join(&mut board, &mut canvas, ids[1], (ids[2], 1));
        let bar = pt(100.0, 15.0);
        drag(&mut board, &mut canvas, bar, bar + pt(0.0, 300.0), NO);
        board.undo(&mut canvas);
        assert_eq!(board.selected, [ids[0]]);
        // Nothing came back: the line went, and other numbers show.
        board.undo(&mut canvas);
        assert!(board.selected.is_empty());
        board.redo(&mut canvas);
        board.selected = vec![ids[1]];
        board.delete(&mut canvas);
        assert_eq!(lines(&canvas), 0);
        board.undo(&mut canvas);
        assert_eq!((board.selected.clone(), lines(&canvas)), (vec![ids[1]], 2));
    }

    #[test]
    fn copies_keep_their_lines() {
        let (mut canvas, mut board, ids) = start(&[("number", 0.0, 0.0), ("math", 400.0, 0.0)]);
        join(&mut board, &mut canvas, ids[0], (ids[1], 1));
        board.selected = ids;
        board.duplicate(&mut canvas, pt(0.0, 300.0));
        assert_eq!((canvas.len(), lines(&canvas)), (6, 2));
    }
}
