//! The whiteboard of a page. No screen code.
//!
//! In the page file it is a block of its own, so that versions that know no whiteboard keep it:
//!
//! ```json
//! { "type": "whiteboard", "data": { "items": {
//!     "3f0c9a52d1e87b46": { "type": "shape", "order": "V0000", "box": [0, 0, 160, 100],
//!                           "form": "ellipse", "fill": "blue" } } } }
//! ```
//!
//! Items are found by a random id that never changes, and lie on each other in the order of
//! their `order` keys (then of their ids), so two copies of a board can be merged item by item
//! and field by field. Whatever we do not understand is written back as it was: unknown types,
//! unknown fields, and unknown values of fields that the user did not change.

mod board;
pub mod connector;
pub mod edit;
mod geo;
pub mod hooks;
mod kinds;
pub mod links;
pub mod mindmap;
pub mod nodes;
pub mod order;
pub mod path;
pub mod templates;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use serde_json::{Map, Value};

pub use board::*;
pub use geo::{Point, Rect, distance_to_line, in_polygon, pt};
pub use kinds::*;
pub use mindmap::MAX_NODE;

/// Sixteen hex digits in the file. Random, so that two computers never make the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(pub u64);

impl Id {
    pub fn random() -> Id {
        Id(getrandom::u64().expect("the system has random numbers"))
    }

    pub fn parse(text: &str) -> Option<Id> {
        let known = text.len() == 16 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if known { u64::from_str_radix(text, 16).ok().map(Id) } else { None }
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// Numbers in the file have at most two decimals.
fn num(value: f32) -> Value {
    let rounded = (f64::from(value) * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 && rounded.abs() < 1e15 {
        Value::from(rounded as i64)
    } else {
        Value::from(rounded)
    }
}

fn read_num(map: &Map<String, Value>, key: &str, other: f32) -> f32 {
    let value = map.get(key).and_then(Value::as_f64).map(|n| n as f32);
    value.filter(|n| n.is_finite()).unwrap_or(other)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Id,
    /// See `order`. An empty one makes `Canvas::put` lay the item on top.
    pub order: String,
    /// Before turning. For groups and connectors it only follows from other items.
    pub rect: Rect,
    /// Degrees, clockwise around the middle.
    pub turn: f32,
    /// The group, frame or mind map this belongs to.
    pub parent: Option<Id>,
    pub locked: bool,
    pub body: Body,
    /// Free for `board`: what a mind map knows about this node. `Null` for all others.
    pub node: Value,
    /// As it was read from the file.
    raw: Rc<Map<String, Value>>,
}

impl Item {
    pub fn new(rect: Rect, body: Body) -> Item {
        Item {
            id: Id::random(),
            order: String::new(),
            rect,
            turn: 0.0,
            parent: None,
            locked: false,
            body,
            node: Value::Null,
            raw: Rc::default(),
        }
    }

    /// A copy with an id of its own that will lie on top.
    pub fn duplicate(&self) -> Item {
        Item { id: Id::random(), order: String::new(), ..self.clone() }
    }

    pub fn from_value(id: Id, map: Map<String, Value>) -> Item {
        let side = |i: usize| {
            let value = map.get("box").and_then(|b| b.get(i)).and_then(Value::as_f64);
            value.map(|n| n as f32).filter(|n| n.is_finite()).unwrap_or(0.0)
        };
        Item {
            id,
            order: map.get("order").and_then(Value::as_str).unwrap_or("").to_string(),
            rect: Rect::new(side(0), side(1), side(2).max(0.0), side(3).max(0.0)),
            turn: read_num(&map, "turn", 0.0),
            parent: map.get("parent").and_then(Value::as_str).and_then(Id::parse),
            locked: map.get("locked").and_then(Value::as_bool).unwrap_or(false),
            body: Body::read(&map),
            node: map.get("node").cloned().unwrap_or_default(),
            raw: Rc::new(map),
        }
    }

    fn fields(&self) -> Vec<(&'static str, Value)> {
        let rect = [self.rect.x, self.rect.y, self.rect.w, self.rect.h];
        let mut out = vec![
            ("order", Value::from(self.order.as_str())),
            ("box", rect.into_iter().map(num).collect()),
            ("turn", if self.turn == 0.0 { Value::Null } else { num(self.turn) }),
            ("parent", self.parent.map_or(Value::Null, |id| id.to_string().into())),
            ("locked", if self.locked { true.into() } else { Value::Null }),
            ("node", self.node.clone()),
        ];
        let name = self.body.type_name();
        if !name.is_empty() {
            out.push(("type", name.into()));
        }
        out.extend(self.body.fields());
        out
    }

    /// Only what differs from the file is written, so nothing we misread gets lost.
    pub fn to_value(&self) -> Value {
        let mut map = (*self.raw).clone();
        let before = if self.raw.is_empty() {
            HashMap::new()
        } else {
            Item::from_value(self.id, map.clone()).fields().into_iter().collect()
        };
        for (key, value) in self.fields() {
            if before.get(key) == Some(&value) {
                continue;
            }
            if value.is_null() {
                map.remove(key);
            } else {
                map.insert(key.into(), value);
            }
        }
        Value::Object(map)
    }

    /// Folded away in a mind map: not drawn, not hit, not selected.
    pub fn hidden(&self) -> bool {
        self.node.get("hidden").and_then(Value::as_bool).unwrap_or(false)
    }

    /// The upright box around everything this item draws.
    pub fn bounds(&self) -> Rect {
        if let Body::Connector(line) = &self.body {
            return links::line_bounds(line, self.rect);
        }
        if let Body::Frame(_) = self.body {
            let title = Rect::new(self.rect.x, self.rect.y - hooks::TITLE, self.rect.w, hooks::TITLE);
            return self.rect.grown(1.0).union(title);
        }
        let line = match &self.body {
            Body::Shape(shape) if shape.line.dash != Dash::None => shape.line.width / 2.0,
            _ => 0.0,
        };
        self.rect.grown(line).turned(self.turn)
    }

    /// Everything that is drawn for this item, with titles, labels and tips.
    pub fn covers(&self) -> Rect {
        let bounds = self.bounds();
        match &self.body {
            Body::Frame(_) => {
                let title = Rect::new(self.rect.x, self.rect.y - hooks::TITLE, 1.0, 1.0);
                bounds.grown(2.0).union(title)
            }
            Body::Connector(line) => bounds.grown(12.0).union(links::label_box(line).grown(4.0)),
            Body::MindMap(_) => bounds.grown(32.0),
            Body::Node(_) => bounds.grown(nodes::SOCKET + 3.0),
            _ => bounds.grown(1.0),
        }
    }

    /// The text inside, for kinds that have one.
    pub fn text(&self) -> Option<&crate::Text> {
        match &self.body {
            Body::Shape(shape) => Some(&shape.text),
            Body::Text(free) => Some(&free.text),
            Body::Connector(line) => Some(&line.label),
            _ => None,
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut crate::Text> {
        match &mut self.body {
            Body::Shape(shape) => Some(&mut shape.text),
            Body::Text(free) => Some(&mut free.text),
            Body::Connector(line) => Some(&mut line.label),
            _ => None,
        }
    }
}

/// One item before and after. `None`: it was not there.
type Changed = (Option<Rc<Item>>, Option<Rc<Item>>);
type Step = BTreeMap<Id, Changed>;

#[derive(Default)]
pub struct Canvas {
    items: HashMap<Id, Rc<Item>>,
    /// From the bottom to the top.
    sorted: Vec<Id>,
    /// Items we cannot even find an id for, and whatever else is in the file.
    strange: Map<String, Value>,
    extra: Map<String, Value>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    open: Option<Step>,
    /// Which parts of the board have to be drawn again.
    stale: Vec<(Id, Rect)>,
    /// Counts every change, for caches.
    rev: u64,
}

impl Canvas {
    pub fn items(&self) -> impl DoubleEndedIterator<Item = &Rc<Item>> {
        self.sorted.iter().filter_map(|id| self.items.get(id))
    }

    pub fn get(&self, id: Id) -> Option<&Rc<Item>> {
        self.items.get(&id)
    }

    /// Nothing on it that the file would have to keep.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.strange.is_empty() && self.extra.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// The items that a group, frame or mind map holds, from the bottom to the top.
    pub fn children(&self, parent: Id) -> impl DoubleEndedIterator<Item = &Rc<Item>> {
        self.items().filter(move |item| item.parent == Some(parent))
    }

    // ---- changing ----

    /// Everything up to `commit` becomes one step of undo. While a drag goes on, `put` can be
    /// called for every move of the mouse.
    pub fn begin(&mut self) {
        if self.open.is_none() {
            self.open = Some(Step::new());
        }
    }

    /// Whether anything changed since `begin`.
    pub fn commit(&mut self) -> bool {
        let mut step = self.open.take().unwrap_or_default();
        step.retain(|_, (before, after)| before != after);
        if step.is_empty() {
            return false;
        }
        self.undo.push(step);
        self.redo.clear();
        true
    }

    /// Takes back everything since `begin`.
    pub fn cancel(&mut self) {
        for (id, (before, _)) in self.open.take().unwrap_or_default() {
            self.set(id, before);
        }
    }

    /// What changed since `begin`.
    pub fn touched(&self) -> HashSet<Id> {
        self.open.iter().flat_map(|step| step.keys().copied()).collect()
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Adds the item, or replaces the one with its id. Outside of `begin` and `commit` it is a
    /// step of its own.
    pub fn put(&mut self, mut item: Item) {
        if item.order.is_empty() {
            item.order = self.top();
        }
        self.change(item.id, Some(Rc::new(item)));
    }

    /// Only this item: see `edit::delete` for one with everything that belongs to it.
    pub fn remove(&mut self, id: Id) {
        self.change(id, None);
    }

    /// Changes one item in place. Does nothing if it is gone.
    pub fn modify(&mut self, id: Id, f: impl FnOnce(&mut Item)) {
        if let Some(item) = self.items.get(&id) {
            let mut item = (**item).clone();
            f(&mut item);
            self.put(item);
        }
    }

    fn change(&mut self, id: Id, after: Option<Rc<Item>>) {
        let alone = self.open.is_none();
        self.begin();
        let before = self.set(id, after.clone());
        if let Some(step) = &mut self.open {
            step.entry(id).or_insert((before, None)).1 = after;
        }
        if alone {
            self.commit();
        }
    }

    /// The one place where the board changes.
    fn set(&mut self, id: Id, after: Option<Rc<Item>>) -> Option<Rc<Item>> {
        let before = match &after {
            Some(item) => self.items.insert(id, item.clone()),
            None => self.items.remove(&id),
        };
        if before == after {
            return before;
        }
        self.rev += 1;
        for item in before.iter().chain(&after) {
            self.stale.push((id, item.covers()));
            // The lines between nodes belong to their map.
            if let Some(map) = item.parent.filter(|_| !item.node.is_null())
                && let Some(map) = self.items.get(&map)
            {
                self.stale.push((map.id, map.covers()));
            }
        }
        if before.as_ref().map(|item| &item.order) != after.as_ref().map(|item| &item.order) {
            self.sorted.retain(|other| *other != id);
            if let Some(item) = &after {
                let key = (item.order.as_str(), id);
                let at = self
                    .sorted
                    .partition_point(|other| (self.items[other].order.as_str(), *other) < key);
                self.sorted.insert(at, id);
            }
        }
        before
    }

    /// Which items changed since the last call, and the parts they cover or covered.
    pub fn take_stale(&mut self) -> Vec<(Id, Rect)> {
        std::mem::take(&mut self.stale)
    }

    /// The order key for something on top of all others.
    pub fn top(&self) -> String {
        order::between(self.sorted.last().map(|id| self.items[id].order.as_str()), None)
    }

    pub fn bottom(&self) -> String {
        order::between(None, self.sorted.first().map(|id| self.items[id].order.as_str()))
    }

    /// The ids of what changed, for the selection.
    pub fn undo(&mut self) -> Option<Vec<Id>> {
        self.commit();
        let step = self.undo.pop()?;
        for (id, (before, _)) in &step {
            self.set(*id, before.clone());
        }
        let ids = step.keys().copied().collect();
        self.redo.push(step);
        Some(ids)
    }

    pub fn redo(&mut self) -> Option<Vec<Id>> {
        self.commit();
        let step = self.redo.pop()?;
        for (id, (_, after)) in &step {
            self.set(*id, after.clone());
        }
        let ids = step.keys().copied().collect();
        self.undo.push(step);
        Some(ids)
    }

    // ---- the file ----

    /// Reads the `data` of a whiteboard block. Never fails: what makes no sense is kept aside.
    pub fn from_value(data: &Value) -> Canvas {
        let mut canvas = Canvas::default();
        canvas.add_value(data);
        canvas
    }

    /// Adds the items of a second whiteboard block, which a careless merge can leave.
    pub(crate) fn add_value(&mut self, data: &Value) {
        let Value::Object(data) = data else { return };
        for (key, value) in data {
            match value {
                Value::Object(items) if key == "items" => {
                    for (name, value) in items {
                        match (Id::parse(name), value) {
                            (Some(id), Value::Object(map)) if !self.items.contains_key(&id) => {
                                let item = Item::from_value(id, map.clone());
                                self.items.insert(id, Rc::new(item));
                            }
                            (Some(id), _) if self.items.contains_key(&id) => {}
                            _ => {
                                self.strange.insert(name.clone(), value.clone());
                            }
                        }
                    }
                }
                _ => {
                    self.extra.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
        }
        let mut sorted: Vec<Id> = self.items.keys().copied().collect();
        sorted.sort_by_cached_key(|id| (self.items[id].order.clone(), *id));
        self.sorted = sorted;
    }

    pub fn to_value(&self) -> Value {
        let mut items = self.strange.clone();
        for (id, item) in &self.items {
            items.insert(id.to_string(), item.to_value());
        }
        let mut data = self.extra.clone();
        data.insert("items".into(), Value::Object(items));
        Value::Object(data)
    }

    /// Everything that can name a kept file, also what undo could bring back.
    pub(crate) fn each_value_with_files(&self, mut f: impl FnMut(&Value)) {
        let steps = self.undo.iter().chain(&self.redo).chain(&self.open);
        let past = steps.flat_map(|step| step.values()).flat_map(|(a, b)| a.iter().chain(b));
        for item in self.items.values().chain(past) {
            // Pen lines are long and name nothing.
            if matches!(item.body, Body::Picture(_) | Body::Note(_) | Body::Unknown) {
                f(&item.to_value());
            }
        }
        self.strange.values().chain(self.extra.values()).for_each(f);
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for item in self.items() {
            match &item.body {
                Body::Note(note) => {
                    for block in &note.blocks {
                        out.push_str(block.text.as_str());
                        out.push('\n');
                    }
                    continue;
                }
                Body::Link(link) => out.push_str(&format!("{} {}", link.title, link.url)),
                Body::Picture(picture) => out.push_str(&picture.name),
                Body::Node(node) => out.push_str(&node.words()),
                Body::Group(Group { title }) | Body::Frame(Frame { title, .. }) => out.push_str(title),
                _ => out.push_str(item.text().map_or("", |text| text.as_str())),
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }

    /// Everything in `ids` and all that belongs to it, however deep.
    pub fn with_children(&self, ids: impl IntoIterator<Item = Id>) -> HashSet<Id> {
        let mut all: HashSet<Id> = ids.into_iter().collect();
        loop {
            let before = all.len();
            let more = self.items.values().filter(|i| i.parent.is_some_and(|p| all.contains(&p)));
            let more: Vec<Id> = more.map(|item| item.id).collect();
            all.extend(more);
            if all.len() == before {
                return all;
            }
        }
    }
}

/// Undo is not compared: two boards are the same if their files are.
impl PartialEq for Canvas {
    fn eq(&self, other: &Canvas) -> bool {
        self.items == other.items && self.strange == other.strange && self.extra == other.extra
    }
}
