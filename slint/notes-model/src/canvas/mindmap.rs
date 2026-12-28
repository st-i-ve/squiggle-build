//! Mind maps: a tree of short texts that places itself.
//!
//! On the board every node is an item of its own (see links.rs). Here is the tree they form, what
//! can be done with it, and where the boxes go.

use super::connector::Pt;
use super::path::{Path, Seg};
use super::{Color, Form, Id, Rect, pt};

const GAP_Y: f32 = 18.0;
const GAP_X: f32 = 64.0;
/// The first level stands further away, so that the middle has room.
const GAP_FIRST: f32 = 88.0;
/// A text wider than this is broken into lines.
pub const MAX_NODE: f32 = 360.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Right,
    Left,
    Balanced,
}

impl Layout {
    pub const ALL: [(Layout, &'static str); 3] =
        [(Layout::Right, "right"), (Layout::Left, "left"), (Layout::Balanced, "balanced")];

    pub fn name(self) -> &'static str {
        Layout::ALL.iter().find(|(layout, _)| *layout == self).map_or("right", |(_, name)| name)
    }

    pub fn from_name(name: &str) -> Self {
        let known = Layout::ALL.iter().find(|(_, known)| *known == name);
        known.map_or(Layout::Right, |(layout, _)| *layout)
    }
}

/// Where the colours of a map come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colors {
    /// Another one for each branch, always in the same order.
    #[default]
    Many,
    /// Another one for each branch, in an order that this number gives.
    Random(u32),
    One(Color),
}

impl Colors {
    pub fn random() -> Colors {
        Colors::Random((Id::random().0 >> 40) as u32)
    }

    /// As in the page file: "", "random:123" or the name of a colour.
    pub fn from_name(name: &str) -> Colors {
        if let Some(number) = name.strip_prefix("random") {
            return number.strip_prefix(':').and_then(|n| n.parse().ok()).map_or_else(Colors::random, Colors::Random);
        }
        Color::from_name(name).filter(|color| *color != Color::NONE).map_or(Colors::Many, Colors::One)
    }

    pub fn name(self) -> String {
        match self {
            Colors::Many => String::new(),
            Colors::Random(number) => format!("random:{number}"),
            Colors::One(color) => color.name().into(),
        }
    }

    fn at(self, branch: usize) -> Color {
        let mut order = ORDER;
        match self {
            Colors::One(color) => return color,
            Colors::Many => {}
            Colors::Random(number) => {
                let mut state = u64::from(number);
                for i in (1..order.len()).rev() {
                    // The well-known steps of a linear generator; good enough to mix seven colours.
                    state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    order.swap(i, (state >> 33) as usize % (i + 1));
                }
            }
        }
        Color(order[branch % order.len()])
    }
}

/// The four looks, as they are named in the file. See `NodeLook`.
pub const STYLES: [&str; 4] = ["branches", "blocks", "filled", "lines"];

pub fn style_from_name(name: &str) -> u8 {
    STYLES.iter().position(|known| *known == name).unwrap_or(0) as u8
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: Id,
    /// Only used for making a node; the text that counts is the item's.
    pub text: String,
    pub closed: bool,
    /// Only for the first level of a balanced map: on the left of the middle.
    pub left: bool,
    /// The place among its siblings, as a key like `Item::order`. "" for a new node.
    pub key: String,
    /// How far it was dragged from where the layout puts it. What is below it comes along.
    pub by: Pt,
    pub kids: Vec<Node>,
}

impl Node {
    pub fn new(text: &str, left: bool) -> Node {
        Node {
            id: Id::random(),
            text: text.into(),
            closed: false,
            left,
            key: String::new(),
            by: (0.0, 0.0),
            kids: Vec::new(),
        }
    }

    /// This node and everything below it.
    pub fn count(&self) -> usize {
        1 + self.kids.iter().map(Node::count).sum::<usize>()
    }

    fn find(&self, id: Id) -> Option<&Node> {
        if self.id == id { Some(self) } else { self.kids.iter().find_map(|kid| kid.find(id)) }
    }

    fn find_mut(&mut self, id: Id) -> Option<&mut Node> {
        if self.id == id { Some(self) } else { self.kids.iter_mut().find_map(|kid| kid.find_mut(id)) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub layout: Layout,
    /// A place in `STYLES`.
    pub style: u8,
    pub colors: Colors,
    pub root: Node,
}

/// Where a dragged node would go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drop {
    pub parent: Id,
    pub index: usize,
    pub left: bool,
    /// A line to show the place, from the parent to here.
    pub from: Pt,
    pub to: Pt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

impl Tree {
    /// A new map with only its first branches.
    pub fn new(title: &str, branches: &[&str]) -> Self {
        let mut root = Node::new(title, false);
        root.kids = branches.iter().map(|text| Node::new(text, false)).collect();
        Tree { layout: Layout::Right, style: 0, colors: Colors::Many, root }
    }

    pub fn node(&self, id: Id) -> Option<&Node> {
        self.root.find(id)
    }

    pub fn node_mut(&mut self, id: Id) -> Option<&mut Node> {
        self.root.find_mut(id)
    }

    /// The parent and the place among its children. `None` for the middle.
    pub fn place(&self, id: Id) -> Option<(Id, usize)> {
        fn look(node: &Node, id: Id) -> Option<(Id, usize)> {
            match node.kids.iter().position(|kid| kid.id == id) {
                Some(at) => Some((node.id, at)),
                None => node.kids.iter().find_map(|kid| look(kid, id)),
            }
        }
        look(&self.root, id)
    }

    /// The side a new branch of the middle goes to: the one with less on it.
    fn lighter_side(&self) -> bool {
        let weight = |left: bool| -> usize {
            self.root.kids.iter().filter(|kid| kid.left == left).map(Node::count).sum()
        };
        self.layout == Layout::Balanced && weight(true) < weight(false)
    }

    /// Tab. Opens the parent if it was closed. Gives the id of the new node.
    pub fn add_child(&mut self, parent: Id, text: &str) -> Option<Id> {
        let new = Node::new(text, parent == self.root.id && self.lighter_side());
        let id = new.id;
        let node = self.node_mut(parent)?;
        node.closed = false;
        node.kids.push(new);
        Some(id)
    }

    /// Enter. The middle has no siblings and gets a child.
    pub fn add_sibling(&mut self, of: Id, text: &str) -> Option<Id> {
        let Some((parent, at)) = self.place(of) else { return self.add_child(of, text) };
        let node = self.node_mut(parent)?;
        let new = Node::new(text, node.kids[at].left);
        let id = new.id;
        node.kids.insert(at + 1, new);
        Some(id)
    }

    /// Takes a node out with all below it, and gives the one to select next. `None` for the
    /// middle: then the whole map has to go.
    pub fn remove(&mut self, id: Id) -> Option<Id> {
        let (parent, at) = self.place(id)?;
        let node = self.node_mut(parent)?;
        node.kids.remove(at);
        let next = node.kids.get(at).or_else(|| node.kids.last());
        Some(next.map_or(parent, |next| next.id))
    }

    pub fn toggle(&mut self, id: Id) {
        let middle = self.root.id;
        if let Some(node) = self.node_mut(id)
            && id != middle
            && !node.kids.is_empty()
        {
            node.closed = !node.closed;
        }
    }

    /// Puts a node under another parent. `index` counts the children as they are before the
    /// move. False if nothing changed; a node cannot go below itself.
    pub fn move_to(&mut self, id: Id, parent: Id, index: usize, left: bool) -> bool {
        let Some((from, at)) = self.place(id) else { return false };
        let inside = self.node(id).is_some_and(|node| node.find(parent).is_some());
        if inside || self.node(parent).is_none() {
            return false;
        }
        let left = left && parent == self.root.id && self.layout == Layout::Balanced;
        let index = if from == parent && at < index { index - 1 } else { index };
        let Some(old) = self.node_mut(from) else { return false };
        if from == parent && at == index && old.kids[at].left == left {
            return false;
        }
        let mut node = old.kids.remove(at);
        node.left = left;
        node.by = (0.0, 0.0);
        node.key.clear();
        let Some(new) = self.node_mut(parent) else { return false };
        new.closed = false;
        let index = index.min(new.kids.len());
        new.kids.insert(index, node);
        true
    }

    /// Everything goes back to where the layout puts it. False if nothing was moved.
    pub fn straighten(&mut self) -> bool {
        fn clear(node: &mut Node) -> bool {
            let mut any = std::mem::take(&mut node.by) != (0.0, 0.0);
            for kid in &mut node.kids {
                any |= clear(kid);
            }
            any
        }
        clear(&mut self.root)
    }

    /// Moves a node from where it is. `alone`: what is below it stays where it is. `size` as in
    /// `arrange`.
    pub fn shift(&mut self, id: Id, by: Pt, alone: bool, center: Pt, size: &dyn Fn(Id) -> (f32, f32)) {
        let before = self.arrange(center, size);
        let Some(node) = self.node_mut(id) else { return };
        node.by = (node.by.0 + by.0, node.by.1 + by.1);
        if !alone {
            return;
        }
        let kids: Vec<Id> = node.kids.iter().map(|kid| kid.id).collect();
        let after = self.arrange(center, size);
        for kid in kids {
            let (Some(old), Some(new)) = (before.get(kid), after.get(kid)) else { continue };
            let back = (old.area.x - new.area.x, old.area.y - new.area.y);
            if let Some(node) = self.node_mut(kid) {
                node.by = (node.by.0 + back.0, node.by.1 + back.1);
            }
        }
    }

    pub fn set_layout(&mut self, layout: Layout) {
        self.straighten();
        self.layout = layout;
        let all: usize = self.root.kids.iter().map(Node::count).sum();
        // The first half stays on the right, so the map is read clockwise from the top right.
        let mut before = 0;
        for kid in &mut self.root.kids {
            kid.left = layout == Layout::Balanced && before * 2 >= all;
            before += kid.count();
        }
    }

    /// The node an arrow key goes to, as things are on the screen.
    pub fn neighbour(&self, id: Id, way: Way) -> Option<Id> {
        if matches!(way, Way::Up | Way::Down) {
            let (parent, at) = self.place(id)?;
            let kids = &self.node(parent)?.kids;
            let same = |kid: &&Node| self.layout != Layout::Balanced || kid.left == kids[at].left;
            let next = if way == Way::Up {
                kids[..at].iter().rev().find(same)
            } else {
                kids[at + 1..].iter().find(same)
            };
            return next.map(|kid| kid.id);
        }
        let to_left = way == Way::Left;
        let node = self.node(id)?;
        if id == self.root.id {
            return node.kids.iter().find(|kid| self.is_left(kid) == to_left).map(|kid| kid.id);
        }
        if self.on_left(id) == to_left {
            if node.closed { None } else { node.kids.first().map(|kid| kid.id) }
        } else {
            self.place(id).map(|(parent, _)| parent)
        }
    }

    fn is_left(&self, branch: &Node) -> bool {
        match self.layout {
            Layout::Right => false,
            Layout::Left => true,
            Layout::Balanced => branch.left,
        }
    }

    /// Whether the branch with this node grows to the left.
    pub fn on_left(&self, id: Id) -> bool {
        let branch = self.root.kids.iter().find(|kid| kid.find(id).is_some());
        branch.is_some_and(|kid| self.is_left(kid)) || (branch.is_none() && self.layout == Layout::Left)
    }

    // ---- lists ----

    /// From lines with a depth, such as a bulleted list. One line at the top becomes the
    /// middle; with several, `title` does.
    pub fn from_list(title: &str, lines: &[(u8, String)]) -> Self {
        let least = lines.iter().map(|line| line.0).min().unwrap_or(0);
        let one = lines.iter().filter(|line| line.0 == least).count() == 1
            && lines.first().is_some_and(|line| line.0 == least);
        let mut map = Tree::new(title, &[]);
        let mut lines = lines.iter();
        if one && let Some(first) = lines.next() {
            map.root.text = first.1.clone();
        }
        // The ids of the nodes above the next line, with their depths.
        let mut above: Vec<(u8, Id)> = Vec::new();
        for (depth, text) in lines {
            while above.last().is_some_and(|last| last.0 >= *depth) {
                above.pop();
            }
            let parent = above.last().map_or(map.root.id, |last| last.1);
            if let Some(id) = map.add_child(parent, text) {
                above.push((*depth, id));
            }
        }
        map
    }

    /// The other way: the middle at depth 0, its branches at 1 and so on.
    pub fn to_list(&self) -> Vec<(u8, String)> {
        fn add(node: &Node, depth: u8, out: &mut Vec<(u8, String)>) {
            out.push((depth, node.text.clone()));
            for kid in &node.kids {
                add(kid, depth.saturating_add(1), out);
            }
        }
        let mut out = Vec::new();
        add(&self.root, 0, &mut out);
        out
    }

    // ---- places ----

    /// Places every visible node. `size` gives the size of its box. The middle of the map is
    /// centred on `center`.
    pub fn arrange(&self, center: Pt, size: &dyn Fn(Id) -> (f32, f32)) -> Arranged {
        let (w, h) = size(self.root.id);
        let mut out = Arranged {
            nodes: vec![Placed {
                id: self.root.id,
                area: Rect::new(center.0 - w / 2.0, center.1 - h / 2.0, w, h),
                level: 0,
                branch: 0,
                parent: None,
                left: self.layout == Layout::Left,
                hidden: 0,
                kids: !self.root.kids.is_empty(),
            }],
            style: self.style,
            colors: self.colors,
        };
        for left in [false, true] {
            let mut side = Vec::new();
            for (branch, kid) in self.root.kids.iter().enumerate() {
                if self.is_left(kid) == left {
                    side.push(measure(kid, 1, branch, size));
                }
            }
            put(&side, 0, left, &mut out);
        }
        out
    }
}

fn measure<'a>(
    node: &'a Node,
    level: u8,
    branch: usize,
    size: &dyn Fn(Id) -> (f32, f32),
) -> Room<'a> {
    let (w, h) = size(node.id);
    let below = level.saturating_add(1);
    let kids: Vec<Room> = if node.closed {
        Vec::new()
    } else {
        node.kids.iter().map(|kid| measure(kid, below, branch, size)).collect()
    };
    let tall = height(&kids).max(h);
    Room { node, level, branch, w, h, tall, kids }
}

/// A node with the room it and everything below it needs.
struct Room<'a> {
    node: &'a Node,
    level: u8,
    branch: usize,
    w: f32,
    h: f32,
    tall: f32,
    kids: Vec<Room<'a>>,
}

fn height(kids: &[Room]) -> f32 {
    let gaps = kids.len().saturating_sub(1) as f32 * GAP_Y;
    kids.iter().map(|kid| kid.tall).sum::<f32>() + gaps
}

fn put(kids: &[Room], parent: usize, left: bool, out: &mut Arranged) {
    let from = out.nodes[parent].area;
    let gap = if parent == 0 { GAP_FIRST } else { GAP_X };
    let mut y = from.center().y - height(kids) / 2.0;
    for kid in kids {
        let x = if left { from.x - gap - kid.w } else { from.right() + gap };
        let by = kid.node.by;
        let area = Rect::new(x + by.0, y + (kid.tall - kid.h) / 2.0 + by.1, kid.w, kid.h);
        // Dragged over to the other side of its parent, it grows that way.
        let moved = by != (0.0, 0.0);
        let left = if moved { area.center().x < from.center().x } else { left };
        out.nodes.push(Placed {
            id: kid.node.id,
            area,
            level: kid.level,
            branch: kid.branch,
            parent: Some(parent),
            left,
            hidden: if kid.node.closed { kid.node.count() - 1 } else { 0 },
            kids: !kid.node.kids.is_empty(),
        });
        let at = out.nodes.len() - 1;
        put(&kid.kids, at, left, out);
        y += kid.tall + GAP_Y;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub id: Id,
    pub area: Rect,
    /// 0 is the middle.
    pub level: u8,
    /// Which branch of the middle it belongs to. It picks the colour.
    pub branch: usize,
    /// A place in `Arranged::nodes`.
    pub parent: Option<usize>,
    pub left: bool,
    /// How many nodes are folded away in it.
    pub hidden: usize,
    pub kids: bool,
}

impl Placed {
    /// The middle of the button that folds and unfolds.
    pub fn knob(&self) -> Pt {
        let x = if self.left { self.area.x - 14.0 } else { self.area.right() + 14.0 };
        (x, self.area.center().y)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arranged {
    /// Parents come before their children.
    pub nodes: Vec<Placed>,
    pub style: u8,
    pub colors: Colors,
}

impl Arranged {
    pub fn bounds(&self) -> Rect {
        let Some(first) = self.nodes.first() else { return Rect::default() };
        let mut all = first.area;
        for node in &self.nodes {
            all = all.union(node.area);
            if node.hidden > 0 {
                let knob = node.knob();
                all = all.union(Rect::new(knob.0 - 12.0, knob.1 - 12.0, 24.0, 24.0));
            }
        }
        all
    }

    pub fn get(&self, id: Id) -> Option<&Placed> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn hit(&self, p: Pt) -> Option<Id> {
        self.nodes.iter().find(|node| node.area.contains(pt(p.0, p.1))).map(|node| node.id)
    }

    /// The node whose folding button is at `p`.
    pub fn hit_knob(&self, p: Pt) -> Option<Id> {
        let near = |node: &&Placed| {
            let knob = node.knob();
            node.level > 0 && node.kids && (knob.0 - p.0).hypot(knob.1 - p.1) <= 12.0
        };
        self.nodes.iter().find(near).map(|node| node.id)
    }

    /// The line from a node to its parent.
    pub fn line(&self, at: usize) -> Path {
        let Some((node, parent)) =
            self.nodes.get(at).and_then(|node| Some((node, self.nodes.get(node.parent?)?)))
        else {
            return Path::default();
        };
        let way = if node.left { -1.0 } else { 1.0 };
        let from = (
            if node.left { parent.area.x } else { parent.area.right() },
            parent.area.center().y,
        );
        let to =
            (if node.left { node.area.right() } else { node.area.x }, node.area.center().y);
        link(from, to, way, NodeLook::of(self.style, self.colors, node.level, node.branch).square)
    }

    /// The node that `dragged` would hang below if it was let go at `p`: only one that `p` is on.
    pub fn drop_on(&self, map: &Tree, dragged: Id, p: Pt) -> Option<Drop> {
        let own = map.node(dragged)?;
        let on = self.hit(p).filter(|id| own.find(*id).is_none())?;
        // Its own parent has it already.
        if map.place(dragged).is_some_and(|(parent, _)| parent == on) {
            return None;
        }
        self.drop_at(map, dragged, p, 24.0).filter(|drop| drop.parent == on)
    }

    /// Where `dragged` would go if it was let go at `p`. Near a node it becomes its last child;
    /// between two siblings it goes between them.
    pub fn drop_at(&self, map: &Tree, dragged: Id, p: Pt, near: f32) -> Option<Drop> {
        let own = map.node(dragged)?;
        let mut best: Option<(f32, Drop)> = None;
        for (at, node) in self.nodes.iter().enumerate() {
            if own.find(node.id).is_some() {
                continue;
            }
            // Behind the node, on the side where it grows, is the place for its children.
            for left in [false, true] {
                let grows = if at == 0 {
                    map.layout == Layout::Balanced || (map.layout == Layout::Left) == left
                } else {
                    node.left == left
                };
                if !grows {
                    continue;
                }
                let room = if at == 0 { GAP_FIRST } else { GAP_X } + 60.0;
                let kids: Vec<&Placed> = self
                    .nodes
                    .iter()
                    .filter(|kid| kid.parent == Some(at) && kid.left == left && kid.id != dragged)
                    .collect();
                let mut zone = node.area;
                for kid in &kids {
                    zone = zone.union(kid.area);
                }
                if left {
                    zone.x = zone.x.min(node.area.x - room);
                    zone.w = node.area.right() - zone.x;
                } else {
                    zone.w = zone.right().max(node.area.right() + room) - node.area.x;
                    zone.x = node.area.x;
                }
                if !zone.grown(near).contains(pt(p.0, p.1)) {
                    continue;
                }
                let next = kids.iter().position(|kid| p.1 < kid.area.center().y);
                let parent = map.node(node.id)?;
                let place = |id: Id| parent.kids.iter().position(|kid| kid.id == id);
                let index = match next {
                    Some(next) => place(kids[next].id)?,
                    None => match kids.last() {
                        Some(last) => place(last.id)? + 1,
                        None => parent.kids.len(),
                    },
                };
                let y = match (next, kids.last()) {
                    (Some(0), _) => kids[0].area.y - GAP_Y / 2.0,
                    (Some(next), _) => {
                        (kids[next - 1].area.bottom() + kids[next].area.y) / 2.0
                    }
                    (None, Some(last)) => last.area.bottom() + GAP_Y / 2.0,
                    (None, None) => node.area.center().y,
                };
                let gap = if at == 0 { GAP_FIRST } else { GAP_X };
                let (from, to) = if left {
                    ((node.area.x, node.area.center().y), (node.area.x - gap, y))
                } else {
                    ((node.area.right(), node.area.center().y), (node.area.right() + gap, y))
                };
                // The pointer on a node always means that node.
                let on = node.area.contains(pt(p.0, p.1));
                let away = if on { -1.0 } else { (to.0 - p.0).hypot(to.1 - p.1) };
                if best.as_ref().is_none_or(|(least, _)| away < *least) {
                    best = Some((away, Drop { parent: node.id, index, left, from, to }));
                }
            }
        }
        best.map(|(_, drop)| drop)
    }
}

impl Drop {
    pub fn drawn(&self) -> Path {
        link(self.from, self.to, if self.left { -1.0 } else { 1.0 }, false)
    }
}

fn link(from: Pt, to: Pt, way: f32, square: bool) -> Path {
    let half = (to.0 - from.0) / 2.0;
    let (start, end) = (pt(from.0, from.1), pt(to.0, to.1));
    if square {
        let x = from.0 + half;
        Path::lines(&[start, pt(x, from.1), pt(x, to.1), end], false)
    } else {
        let bend = half.abs() * way;
        Path(vec![Seg::Move(start), Seg::Curve(pt(from.0 + bend, from.1), pt(to.0 - bend, to.1), end)])
    }
}

/// The box around a text of this size. It leaves what `path::text_area` takes away, and more.
pub fn box_for(form: Form, w: f32, h: f32, size: f32) -> (f32, f32) {
    let (w, h) = (w.max(size), h.max(size));
    let (pad_x, pad_y) = if size >= 20.0 { (20.0, 12.0) } else { (14.0, 9.0) };
    match form {
        Form::Rect | Form::Rounded => (w + 2.0 * pad_x, h + 2.0 * pad_y),
        Form::Ellipse => (w / 0.7 + 8.0, h / 0.7 + 4.0),
        Form::Diamond | Form::Triangle => (2.0 * w + 8.0, 2.0 * h + 4.0),
    }
}

/// How a node is drawn. The colours are those of any other item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeLook {
    pub form: Form,
    pub fill: Color,
    pub edge: Color,
    pub edge_width: f32,
    pub text: Color,
    pub size: f32,
    pub bold: bool,
    pub line: Color,
    pub line_width: f32,
    /// Lines with corners instead of curves.
    pub square: bool,
}

/// Blue, purple, orange, green, yellow, teal, red: neighbours are easy to tell apart.
const ORDER: [u8; 7] = [7, 8, 3, 5, 4, 6, 2];

impl NodeLook {
    pub fn of(style: u8, colors: Colors, level: u8, branch: usize) -> NodeLook {
        let root = level == 0;
        let one = matches!(colors, Colors::One(_));
        let tint = colors.at(branch);
        let base = NodeLook {
            form: Form::Rounded,
            fill: Color::PAPER,
            edge: if root && !one { Color::INK } else { tint },
            edge_width: 2.0,
            text: Color::INK,
            size: if root { 20.0 } else if level == 1 { 16.0 } else { 15.0 },
            bold: root,
            line: tint,
            line_width: 2.0,
            square: false,
        };
        match style {
            // Every level full of its own colour, lines with corners.
            1 => {
                let tint = match colors {
                    // With one colour the levels differ by how full they are.
                    Colors::One(color) if level < 2 => color,
                    Colors::One(_) => Color::PAPER,
                    Colors::Many if root => Color(4),
                    _ => colors.at((level as usize).wrapping_sub(1).min(98)),
                };
                NodeLook {
                    form: Form::Rect,
                    fill: tint,
                    edge: if one { base.edge } else { Color::NONE },
                    edge_width: if one && level > 1 { 1.5 } else { 0.0 },
                    line: if one { base.line } else { Color::INK },
                    square: true,
                    ..base
                }
            }
            2 => NodeLook {
                fill: if root && !one { Color::INK } else { tint },
                edge: Color::NONE,
                edge_width: 0.0,
                ..base
            },
            3 => NodeLook {
                fill: Color::NONE,
                edge: Color::NONE,
                edge_width: 0.0,
                text: if root && !one { Color::INK } else { tint },
                ..base
            },
            _ => base,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(_: Id) -> (f32, f32) {
        (60.0, 34.0)
    }

    fn sample() -> Tree {
        let lines = [(0, "Trip"), (1, "Pack"), (2, "Socks"), (2, "Tent"), (1, "Route"), (1, "Food")];
        let lines: Vec<(u8, String)> = lines.iter().map(|(d, t)| (*d, t.to_string())).collect();
        Tree::from_list("Title", &lines)
    }

    fn id(map: &Tree, text: &str) -> Id {
        fn look(node: &Node, text: &str) -> Option<Id> {
            if node.text == text { Some(node.id) } else { node.kids.iter().find_map(|k| look(k, text)) }
        }
        look(&map.root, text).unwrap()
    }

    fn no_overlap(all: &Arranged) {
        for (i, a) in all.nodes.iter().enumerate() {
            for b in &all.nodes[i + 1..] {
                assert!(!a.area.touches(&b.area), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn moved_with_and_without_what_is_below() {
        let mut map = sample();
        let (pack, socks, route) = (id(&map, "Pack"), id(&map, "Socks"), id(&map, "Route"));
        let at = |map: &Tree, id: Id| map.arrange((0.0, 0.0), &size).get(id).unwrap().area;
        let (old, below, other) = (at(&map, pack), at(&map, socks), at(&map, route));
        map.shift(pack, (40.0, -200.0), false, (0.0, 0.0), &size);
        assert_eq!(at(&map, pack), old.moved(pt(40.0, -200.0)));
        assert_eq!(at(&map, socks), below.moved(pt(40.0, -200.0)));
        assert_eq!(at(&map, route), other);
        map.shift(pack, (-10.0, 60.0), true, (0.0, 0.0), &size);
        assert_eq!(at(&map, pack), old.moved(pt(30.0, -140.0)));
        let stays = at(&map, socks);
        assert!((stays.x - below.x - 40.0).abs() < 0.01 && (stays.y - below.y + 200.0).abs() < 0.01);
        // On the other side of the middle its children go to the left of it.
        map.straighten();
        map.shift(pack, (-600.0, 0.0), false, (0.0, 0.0), &size);
        assert!(at(&map, socks).right() < at(&map, pack).x);
        assert!(map.straighten() && !map.straighten());
        assert_eq!(at(&map, socks), below);
    }

    #[test]
    fn list_and_back() {
        let map = sample();
        assert_eq!(map.root.text, "Trip");
        assert_eq!(map.root.kids.len(), 3);
        let again = Tree::from_list("", &map.to_list());
        assert_eq!(again.to_list(), map.to_list());
        let two = Tree::from_list("Title", &[(1, "a".into()), (3, "b".into()), (1, "c".into())]);
        assert_eq!(two.to_list(), vec![
            (0, "Title".into()),
            (1, "a".into()),
            (2, "b".into()),
            (1, "c".into())
        ]);
    }

    #[test]
    fn right_left_and_balanced() {
        let mut map = sample();
        let all = map.arrange((0.0, 0.0), &size);
        assert_eq!(all.nodes.len(), 6);
        assert!(all.nodes[1..].iter().all(|node| node.area.x > all.nodes[0].area.right()));
        no_overlap(&all);
        map.set_layout(Layout::Left);
        let all = map.arrange((0.0, 0.0), &size);
        assert!(all.nodes[1..].iter().all(|node| node.area.right() < all.nodes[0].area.x));
        no_overlap(&all);
        map.set_layout(Layout::Balanced);
        let all = map.arrange((0.0, 0.0), &size);
        assert!(!map.on_left(id(&map, "Tent")) && map.on_left(id(&map, "Food")));
        assert!(all.nodes.iter().any(|node| node.area.x > 0.0));
        assert!(all.nodes.iter().any(|node| node.area.right() < 0.0));
        no_overlap(&all);
    }

    #[test]
    fn a_parent_is_in_the_middle_of_its_children() {
        let map = sample();
        let all = map.arrange((0.0, 0.0), &size);
        let y = |text: &str| all.get(id(&map, text)).unwrap().area.center().y;
        assert!((y("Pack") - (y("Socks") + y("Tent")) / 2.0).abs() < 0.01);
        assert_eq!(y("Trip"), 0.0);
    }

    #[test]
    fn closing_hides_and_counts() {
        let mut map = sample();
        let pack = id(&map, "Pack");
        map.toggle(pack);
        let all = map.arrange((0.0, 0.0), &size);
        assert_eq!(all.nodes.len(), 4);
        assert_eq!(all.get(pack).unwrap().hidden, 2);
        assert_eq!(all.hit_knob(all.get(pack).unwrap().knob()), Some(pack));
        // A new child has to be seen.
        map.add_child(pack, "Map").unwrap();
        assert!(!map.node(pack).unwrap().closed);
        map.toggle(map.root.id);
        assert!(!map.root.closed);
    }

    #[test]
    fn tab_and_enter() {
        let mut map = sample();
        let socks = id(&map, "Socks");
        let new = map.add_sibling(socks, "Hat").unwrap();
        assert_eq!(map.place(new), Some((id(&map, "Pack"), 1)));
        let child = map.add_child(new, "").unwrap();
        assert_eq!(map.place(child), Some((new, 0)));
        let branch = map.add_sibling(map.root.id, "More").unwrap();
        assert_eq!(map.place(branch), Some((map.root.id, 3)));
    }

    #[test]
    fn removing_gives_the_next() {
        let mut map = sample();
        let (pack, socks, tent) = (id(&map, "Pack"), id(&map, "Socks"), id(&map, "Tent"));
        assert_eq!(map.remove(socks), Some(tent));
        assert_eq!(map.remove(tent), Some(pack));
        assert_eq!(map.remove(map.root.id), None);
    }

    #[test]
    fn moving_to_another_parent() {
        let mut map = sample();
        let (pack, socks, tent) = (id(&map, "Pack"), id(&map, "Socks"), id(&map, "Tent"));
        let route = id(&map, "Route");
        assert!(!map.move_to(pack, socks, 0, false), "not below itself");
        assert!(!map.move_to(map.root.id, socks, 0, false));
        assert!(map.move_to(socks, route, 0, false));
        assert_eq!(map.place(socks), Some((route, 0)));
        assert!(map.move_to(pack, map.root.id, 3, false));
        assert_eq!(map.place(pack), Some((map.root.id, 2)));
        assert!(!map.move_to(pack, map.root.id, 2, false), "already there");
        assert_eq!(map.place(tent), Some((pack, 0)));
    }

    #[test]
    fn dropping() {
        let map = sample();
        let all = map.arrange((0.0, 0.0), &size);
        let (pack, route) = (id(&map, "Pack"), id(&map, "Route"));
        let middle = |id: Id| {
            let p = all.get(id).unwrap().area.center();
            (p.x, p.y)
        };
        let on = middle(route);
        let drop = all.drop_at(&map, pack, on, 10.0).unwrap();
        assert_eq!((drop.parent, drop.index), (route, 0));
        let food = all.get(id(&map, "Food")).unwrap().area;
        let drop = all.drop_at(&map, pack, (food.x, food.bottom() + 12.0), 14.0).unwrap();
        assert_eq!((drop.parent, drop.index), (map.root.id, 3));
        assert!(all.drop_at(&map, pack, (5000.0, 5000.0), 10.0).is_none());
        // Never on something of its own.
        let socks = middle(id(&map, "Socks"));
        let own = [pack, id(&map, "Socks"), id(&map, "Tent")];
        assert!(all.drop_at(&map, pack, socks, 10.0).is_none_or(|drop| !own.contains(&drop.parent)));
    }

    #[test]
    fn arrow_keys() {
        let mut map = sample();
        let (pack, socks, tent) = (id(&map, "Pack"), id(&map, "Socks"), id(&map, "Tent"));
        assert_eq!(map.neighbour(map.root.id, Way::Right), Some(pack));
        assert_eq!(map.neighbour(map.root.id, Way::Left), None);
        assert_eq!(map.neighbour(pack, Way::Right), Some(socks));
        assert_eq!(map.neighbour(socks, Way::Down), Some(tent));
        assert_eq!(map.neighbour(tent, Way::Left), Some(pack));
        map.set_layout(Layout::Left);
        assert_eq!(map.neighbour(tent, Way::Right), Some(pack));
    }

    #[test]
    fn colours_of_the_branches() {
        for colors in [Colors::Many, Colors::Random(77), Colors::One(Color(3))] {
            assert_eq!(Colors::from_name(&colors.name()), colors);
        }
        assert_eq!(Colors::from_name("something new"), Colors::Many);
        assert!(matches!(Colors::from_name("random"), Colors::Random(_)));
        // Any order has every colour once.
        for number in 0..50 {
            let mut all: Vec<u8> = (0..7).map(|branch| Colors::Random(number).at(branch).0).collect();
            all.sort_unstable();
            assert_eq!(all, [2, 3, 4, 5, 6, 7, 8]);
        }
        let orders = (0..50).map(|number| (0..7).map(|b| Colors::Random(number).at(b).0).collect::<Vec<_>>());
        assert!(orders.collect::<std::collections::HashSet<_>>().len() > 20);
        for level in 0..4 {
            let look = NodeLook::of(1, Colors::One(Color(3)), level, 5);
            assert_eq!(look.line, Color(3));
        }
    }

    #[test]
    fn lines_are_drawn() {
        let mut map = sample();
        let all = map.arrange((0.0, 0.0), &size);
        assert_eq!(all.line(0), Path::default());
        assert!(matches!(all.line(1).0[1], Seg::Curve(..)));
        map.style = 1;
        assert_eq!(map.arrange((0.0, 0.0), &size).line(1).0.len(), 4);
    }
}
