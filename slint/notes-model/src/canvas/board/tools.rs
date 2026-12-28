//! The mouse and keys for connectors, mind maps and frames. The rest is in board.rs.

use std::cell::RefCell;

use super::super::connector::Pt;
use super::super::mindmap::{Colors, Drop, Layout, NodeLook, Tree, box_for, style_from_name};
use super::super::{Connector, End, MAX_NODE, hooks, nodes, templates};
use super::*;

const FRAME: (f32, f32) = (800.0, 450.0);

pub(super) enum Part {
    /// One end of a connector is held. `new`: it was just made and goes if it leads nowhere.
    End { id: Id, last: bool, new: bool },
    Label { id: Id },
    /// A node of a mind map that is moved, with the map as it was before. `drop`: the node it
    /// would hang below instead.
    Node { id: Id, before: Box<Tree>, alone: bool, drop: Option<Drop> },
}

fn line_of(canvas: &Canvas, id: Id) -> Option<&Connector> {
    match &canvas.get(id)?.body {
        Body::Connector(line) => Some(line),
        _ => None,
    }
}

fn is_node(canvas: &Canvas, id: Id) -> bool {
    links::map_of(canvas, id).is_some_and(|map| map != id)
}

/// The part of a connector around its label, on the board.
fn label_box(line: &Connector) -> Option<Rect> {
    (!line.label.is_empty()).then(|| links::label_box(line))
}

impl Board {
    pub(super) fn only(&self) -> Option<Id> {
        match self.selected[..] {
            [one] => Some(one),
            _ => None,
        }
    }

    // ---- mouse ----

    /// A press with one of our tools.
    pub(super) fn press_tool(&mut self, canvas: &mut Canvas, at: Point) {
        match self.tool {
            Tool::Connector => {
                let near = 2.0 * NEAR / self.view.zoom;
                let port = links::catch_port(canvas, at, near, true, None);
                let from = port.unwrap_or_else(|| links::catch(canvas, at, near, None));
                let to = End { item: None, x: at.x, y: at.y, auto: false, port: 0 };
                let line = Connector { from, to, ..self.defaults.connector.clone() };
                let item = links::new_connector(canvas, line);
                let id = item.id;
                canvas.begin();
                canvas.put(item);
                self.selected = vec![id];
                self.gesture = Gesture::Part(Part::End { id, last: true, new: true });
            }
            Tool::Frame => {
                let item = links::new_frame(canvas, Rect::new(at.x, at.y, 0.0, 0.0));
                let id = item.id;
                canvas.begin();
                canvas.put(item);
                self.selected = vec![id];
                self.gesture = Gesture::Create { id };
            }
            Tool::MindMap => {
                let mut tree = Tree::new("Mind map", &["First", "Second", "Third"]);
                tree.colors = Colors::from_name(&self.defaults.map);
                self.add_map(canvas, at, &tree);
            }
            _ => {}
        }
    }

    /// Small things that lie above the items: ends and labels of the selected connector, and
    /// the buttons that fold a mind map. True if one was there.
    pub(super) fn press_part(&mut self, canvas: &mut Canvas, at: Point) -> bool {
        let near = (NEAR + 3.0) / self.view.zoom;
        if let Some(id) = self.only()
            && canvas.get(id).is_some_and(|item| !item.locked)
            && let Some(line) = line_of(canvas, id).cloned()
        {
            for (last, end) in [(true, line.path.last()), (false, line.path.first())] {
                if end.is_some_and(|end| (*end - at).len() <= near) {
                    canvas.begin();
                    self.gesture = Gesture::Part(Part::End { id, last, new: false });
                    return true;
                }
            }
            if label_box(&line).is_some_and(|area| area.contains(at)) {
                canvas.begin();
                self.gesture = Gesture::Part(Part::Label { id });
                return true;
            }
        }
        if let Some((map, node)) = self.knob_at(canvas, at)
            && let Some(mut tree) = links::tree(canvas, map)
        {
            tree.toggle(node);
            self.save(canvas, map, &tree, false);
            self.selected = vec![node];
            return true;
        }
        false
    }

    /// The map and the node whose folding button is at `p`.
    fn knob_at(&self, canvas: &Canvas, p: Point) -> Option<(Id, Id)> {
        for item in canvas.items().rev() {
            // The button of the outermost nodes is a little outside of the map's box.
            let open = matches!(item.body, Body::MindMap(_)) && !item.locked;
            if open && item.rect.grown(30.0).contains(p) {
                let node = links::arranged(canvas, item.id).and_then(|(_, all)| all.hit_knob((p.x, p.y)));
                if let Some(node) = node {
                    return Some((item.id, node));
                }
            }
        }
        None
    }

    /// Dragging a node takes it to another parent; dragging the middle takes the whole map.
    pub(super) fn start_node(&mut self, canvas: &mut Canvas, on: Id) -> Option<Gesture> {
        if self.only() != Some(on) || !is_node(canvas, on) {
            return None;
        }
        let map = links::map_of(canvas, on)?;
        let locked = |id: Id| canvas.get(id).is_some_and(|item| item.locked);
        if locked(on) || locked(map) {
            return Some(Gesture::None);
        }
        let tree = links::tree(canvas, map)?;
        if tree.root.id != on {
            canvas.begin();
            return Some(Gesture::Part(Part::Node { id: on, before: Box::new(tree), alone: false, drop: None }));
        }
        self.selected = vec![map];
        let moving = self.start_move(canvas, false);
        self.selected = vec![on];
        moving.map(Gesture::Move)
    }

    pub(super) fn move_part(&mut self, canvas: &mut Canvas, part: &mut Part, at: Point, keys: Keys) {
        match part {
            Part::End { id, last, .. } => {
                let mut at = at;
                let other = line_of(canvas, *id).and_then(|line| {
                    if *last { line.path.first() } else { line.path.last() }.copied()
                });
                if let Some(other) = other
                    && keys.shift
                {
                    // Straight across, down, or half way between.
                    let d = at - other;
                    let step = std::f32::consts::FRAC_PI_4;
                    let angle = (d.y.atan2(d.x) / step).round() * step;
                    at = other + pt(angle.cos(), angle.sin()) * d.len();
                }
                let free = End { item: None, x: at.x, y: at.y, auto: false, port: 0 };
                let end = if keys.control || keys.shift {
                    free
                } else {
                    let port = line_of(canvas, *id).and_then(|line| self.port_for(canvas, line, *last, at));
                    port.unwrap_or_else(|| links::catch(canvas, at, 2.0 * NEAR / self.view.zoom, Some(*id)))
                };
                canvas.modify(*id, |item| {
                    let Body::Connector(line) = &mut item.body else { return };
                    let (mine, other) = if *last {
                        (&mut line.to, &line.from)
                    } else {
                        (&mut line.from, &line.to)
                    };
                    // From a shape to itself only between two places on its edge.
                    let same = end.item.is_some() && end.item == other.item;
                    *mine = if same && (end.auto || other.auto) { free } else { end };
                });
                edit::settle(canvas);
            }
            Part::Label { id } => {
                canvas.modify(*id, |item| {
                    let Body::Connector(line) = &mut item.body else { return };
                    let part = links::path_of(line).nearest((at.x, at.y)).0;
                    // The middle is where a label wants to be.
                    line.label_at = if (part - 0.5).abs() < 0.03 { 0.5 } else { part };
                });
            }
            Part::Node { id, before, alone, drop } => {
                let Some(map) = links::map_of(canvas, *id) else { return };
                let Some(center) = canvas.get(before.root.id).map(|item| item.rect.center()) else { return };
                *alone = self.defaults.alone != keys.alt;
                let size = |id: Id| canvas.get(id).map_or((0.0, 0.0), |item| (item.rect.w, item.rect.h));
                let all = before.arrange((center.x, center.y), &size);
                *drop = if *alone { None } else { all.drop_on(before, *id, (at.x, at.y)) };
                let by = at - self.from.1;
                let mut tree = (**before).clone();
                tree.shift(*id, (by.x, by.y), *alone, (center.x, center.y), &size);
                self.save(canvas, map, &tree, false);
            }
        }
    }

    pub(super) fn release_part(&mut self, canvas: &mut Canvas, part: Part) {
        let still = (self.pointer - self.from.0).len() < FAR;
        match part {
            Part::End { id, new: true, .. } if still => {
                // Only a click: nothing to connect.
                canvas.cancel();
                self.selected.retain(|other| *other != id);
            }
            Part::End { id, last, new } => {
                let at = self.view.to_board(self.pointer);
                if new {
                    self.tool = Tool::Select;
                }
                if !self.plug(canvas, id, last, new, at) {
                    return;
                }
                if new {
                    links::adopt(canvas, &[id]);
                }
                edit::settle(canvas);
                canvas.commit();
            }
            Part::Label { .. } => {
                canvas.commit();
            }
            Part::Node { id, before, drop, .. } => {
                if let Some(drop) = drop
                    && let Some(map) = links::map_of(canvas, id)
                {
                    let mut tree = *before;
                    tree.move_to(id, drop.parent, drop.index, drop.left);
                    self.save(canvas, map, &tree, false);
                }
                edit::settle(canvas);
                canvas.commit();
            }
        }
        self.check(canvas);
    }

    // ---- mind maps ----

    /// Writes a changed tree back, as one step of undo or as part of the open one.
    fn save(&mut self, canvas: &mut Canvas, map: Id, tree: &Tree, restyle: bool) {
        let measure = RefCell::new(&mut self.measure);
        let size = |item: &Item| node_size(item, &mut **measure.borrow_mut());
        links::save_tree(canvas, map, tree, restyle, &size);
    }

    /// Puts a map on the board and selects its middle.
    pub fn add_map(&mut self, canvas: &mut Canvas, at: Point, tree: &Tree) {
        self.finish_text(canvas);
        canvas.begin();
        let (map, root) = {
            let measure = RefCell::new(&mut self.measure);
            let size = |item: &Item| node_size(item, &mut **measure.borrow_mut());
            links::new_map(canvas, at, tree, &size)
        };
        links::adopt(canvas, &[map]);
        edit::settle(canvas);
        canvas.commit();
        self.tool = Tool::Select;
        self.selected = vec![root];
    }

    /// A box that is as large as its text, for nodes. False for anything else.
    pub(super) fn fit_node(&mut self, item: &mut Item) -> bool {
        if let Body::Node(node) = &item.body {
            let last = node.rows().last().filter(|row| row.field == nodes::Field::Long && !node.folded);
            let long = last.map_or(0.0, |row| {
                let text = Text::new(node.value(row), 0);
                let look = Look { size: NODE_TEXT, align: super::super::Align::Left, ..Look::default() };
                (self.measure)(&text, &look, Some(nodes::long_width(item.rect.w.max(nodes::LEAST_WIDE)))).1
            });
            item.rect.w = item.rect.w.max(nodes::LEAST_WIDE);
            item.rect.h = nodes::height(node, long);
            return true;
        }
        if !matches!(item.body, Body::Shape(_)) || !item.node.is_object() {
            return false;
        }
        let (w, h) = node_size(item, &mut self.measure);
        let center = item.rect.center();
        item.rect = Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h);
        true
    }

    /// Adds a node to the selected one and opens its text. `child`: below it, else beside it.
    pub fn add_node(&mut self, canvas: &mut Canvas, child: bool) -> bool {
        self.finish_text(canvas);
        let Some(on) = self.only() else { return false };
        let Some(map) = links::map_of(canvas, on) else { return false };
        if canvas.get(map).is_some_and(|item| item.locked) {
            return false;
        }
        let Some(mut tree) = links::tree(canvas, map) else { return false };
        let on = if on == map { tree.root.id } else { on };
        let new = if child { tree.add_child(on, "") } else { tree.add_sibling(on, "") };
        let Some(new) = new else { return false };
        // The new node and its first text are one step of undo: `edit` goes on with this one.
        canvas.begin();
        self.save(canvas, map, &tree, false);
        self.edit(canvas, new);
        self.show_item(canvas, new);
        true
    }

    /// Moves the view if an item is outside of it.
    pub fn show_item(&mut self, canvas: &Canvas, id: Id) {
        let Some(area) = canvas.get(id).map(|item| item.rect.grown(24.0 / self.view.zoom)) else { return };
        if !self.visible().covers(&area) {
            let half = pt(self.size.0, self.size.1) * (0.5 / self.view.zoom);
            self.view.at = area.center() - half;
        }
    }

    /// The mind map that the selection is in, or is.
    pub fn selected_map(&self, canvas: &Canvas) -> Option<Id> {
        self.only().and_then(|id| links::map_of(canvas, id))
    }

    /// Turns the lists in the selected note into a mind map beside it.
    fn map_from_note(&mut self, canvas: &mut Canvas) -> bool {
        let Some(item) = self.only().and_then(|id| canvas.get(id)).cloned() else { return false };
        let Body::Note(note) = &item.body else { return false };
        let (title, lines) = links::list_of(&note.blocks);
        if lines.is_empty() {
            return false;
        }
        let title = if title.is_empty() { "Mind map" } else { &title };
        let mut tree = Tree::from_list(title, &lines);
        tree.colors = Colors::from_name(&self.defaults.map);
        self.add_map(canvas, pt(item.rect.right() + 160.0, item.rect.center().y), &tree);
        true
    }

    /// Puts the selected map as a bulleted list into a new note below it.
    fn note_from_map(&mut self, canvas: &mut Canvas) -> bool {
        let Some(map) = self.selected_map(canvas) else { return false };
        let Some(rect) = canvas.get(map).map(|item| item.rect) else { return false };
        let mut blocks = links::list_blocks(canvas, map);
        edit::name_blocks(&mut blocks);
        let height = 32.0 + blocks.len() as f32 * 30.0;
        let place = Rect::new(rect.x, rect.bottom() + 40.0, NOTE.0, height.max(NOTE.1));
        let item = Item::new(place, Body::Note(Note { blocks, fill: self.defaults.note }));
        self.selected = vec![item.id];
        edit::step(canvas, |canvas| canvas.put(item));
        true
    }

    // ---- frames ----

    /// A frame around everything that is selected.
    fn frame_selection(&mut self, canvas: &mut Canvas) -> bool {
        let Some(rect) = edit::bounds(canvas, &self.selected) else { return false };
        let item = links::new_frame(canvas, rect.grown(40.0));
        let id = item.id;
        edit::step(canvas, |canvas| {
            canvas.put(item);
            links::adopt(canvas, &[id]);
        });
        self.selected = vec![id];
        true
    }

    pub(super) fn default_frame(from: Point) -> Rect {
        Rect::new(from.x, from.y, FRAME.0, FRAME.1)
    }

    /// Puts a template in the middle of the screen.
    pub fn add_template(&mut self, canvas: &mut Canvas, template: &Canvas) {
        self.finish_text(canvas);
        let at = self.visible().center();
        self.selected = templates::insert(canvas, template, at);
        self.tool = Tool::Select;
        let area = edit::bounds(canvas, &self.selected);
        if let Some(area) = area.filter(|area| !self.visible().covers(area)) {
            self.show(area);
        }
    }

    // ---- commands, keys and looks ----

    /// False if it is not one of ours.
    pub(super) fn command_more(&mut self, canvas: &mut Canvas, name: &str) -> bool {
        if let Some(done) = self.command_node(canvas, name) {
            return done;
        }
        match name {
            // Every node back to where the layout puts it.
            "straighten" => {
                if let Some(map) = self.selected_map(canvas)
                    && let Some(mut tree) = links::tree(canvas, map)
                    && tree.straighten()
                {
                    self.save(canvas, map, &tree, false);
                }
                true
            }
            // Dragging takes a whole branch, or only the one box.
            "move-alone" => {
                self.defaults.alone = !self.defaults.alone;
                true
            }
            "add-child" => self.add_node(canvas, true),
            "add-sibling" => self.add_node(canvas, false),
            "map-from-note" => self.map_from_note(canvas),
            "note-from-map" => self.note_from_map(canvas),
            "frame-selection" => self.frame_selection(canvas),
            "fold" => {
                let Some(node) = self.only() else { return false };
                let Some(map) = links::map_of(canvas, node) else { return false };
                let Some(mut tree) = links::tree(canvas, map) else { return false };
                tree.toggle(node);
                self.save(canvas, map, &tree, false);
                true
            }
            _ => false,
        }
    }

    /// Keys on one selected node or connector, before anything else gets them. Slint's names
    /// are used, as in `key`, and "tab".
    pub(super) fn key_more(&mut self, canvas: &mut Canvas, key: &str, keys: Keys) -> bool {
        if keys.control || keys.alt {
            return false;
        }
        if self.tool == Tool::Select && !keys.shift {
            let tool = match key {
                "c" => Some(Tool::Connector),
                "f" => Some(Tool::Frame),
                "m" => Some(Tool::MindMap),
                _ => None,
            };
            if let Some(tool) = tool {
                self.set_tool(canvas, tool);
                return true;
            }
        }
        let Some(on) = self.only() else { return false };
        let Some(map) = links::map_of(canvas, on) else { return false };
        if canvas.get(map).is_some_and(|item| item.locked) {
            return false;
        }
        use super::super::mindmap::Way as To;
        let way = match key {
            "tab" => return self.add_node(canvas, true),
            "enter" => return self.add_node(canvas, false),
            "f2" => {
                self.edit(canvas, on);
                return self.editing.is_some();
            }
            "." | " " => return self.command_more(canvas, "fold"),
            "delete" if on != map => {
                let Some(mut tree) = links::tree(canvas, map) else { return false };
                match tree.remove(on) {
                    Some(next) => {
                        self.save(canvas, map, &tree, false);
                        self.selected = vec![next];
                    }
                    None => {
                        edit::delete(canvas, &[map]);
                        self.selected.clear();
                    }
                }
                return true;
            }
            "left" if on != map => To::Left,
            "right" if on != map => To::Right,
            "up" if on != map => To::Up,
            "down" if on != map => To::Down,
            _ => return false,
        };
        if let Some(next) = links::tree(canvas, map).and_then(|tree| tree.neighbour(on, way)) {
            self.selected = vec![next];
            self.show_item(canvas, next);
        }
        true
    }

    /// Enter and Tab while the text of a node is open. True: the key is used up.
    pub fn key_in_text(&mut self, canvas: &mut Canvas, key: &str, shift: bool) -> bool {
        let Some(id) = self.editing else { return false };
        let Some(item) = canvas.get(id) else { return false };
        if let Body::Node(node) = &item.body {
            match key {
                "enter" if self.spot_is_line(node) => self.finish_text(canvas),
                "tab" => {
                    self.next_spot(canvas, id);
                    true
                }
                _ => return false,
            };
            return true;
        }
        let one_line = matches!(item.body, Body::Connector(_) | Body::Frame(_));
        let node = is_node(canvas, id);
        match key {
            "enter" if (one_line || node) && !shift => self.finish_text(canvas),
            "tab" if node && !shift => {
                self.finish_text(canvas);
                self.selected = vec![id];
                self.add_node(canvas, true)
            }
            _ => false,
        }
    }

    /// "layout", "style" and "colors" of a mind map, "route", "start" and "end" of connectors. True if
    /// the name is one of these.
    pub(super) fn look_more(&mut self, canvas: &mut Canvas, name: &str, value: &str) -> bool {
        if matches!(name, "layout" | "style" | "colors") {
            let Some(map) = self.selected_map(canvas) else { return true };
            let Some(mut tree) = links::tree(canvas, map) else { return true };
            if name == "layout" {
                tree.set_layout(Layout::from_name(value));
            } else if name == "colors" {
                tree.colors = Colors::from_name(value);
                // The next map looks like this one.
                self.defaults.map = if matches!(tree.colors, Colors::Random(_)) { "random".into() } else { value.into() };
            } else {
                tree.style = style_from_name(value);
            }
            self.save(canvas, map, &tree, name != "layout");
            return true;
        }
        if !matches!(name, "route" | "start" | "end") {
            return false;
        }
        let ids = self.selected.clone();
        let change = |line: &mut Connector| match name {
            "route" => line.route = links::route_named(value),
            "start" => line.start = links::tip_named(value),
            _ => line.end = links::tip_named(value),
        };
        change(&mut self.defaults.connector);
        edit::step(canvas, |canvas| {
            for id in ids {
                if canvas.get(id).is_none_or(|item| item.locked) {
                    continue;
                }
                canvas.modify(id, |item| {
                    if let Body::Connector(line) = &mut item.body {
                        change(line);
                    }
                });
            }
        });
        true
    }

    // ---- what is drawn over the board ----

    pub(super) fn overlay_more(&self, canvas: &Canvas, out: &mut Vec<Overlay>) {
        let zoom = self.view.zoom;
        let at = self.view.to_board(self.pointer);
        let dot = |p: Point, r: f32, fill: Color| {
            let r = r / zoom;
            let path = Path::ellipse(Rect::new(p.x - r, p.y - r, 2.0 * r, 2.0 * r));
            Overlay { fill, width: 1.5, ..Overlay::guide(path) }
        };
        // The places a line can hold on to, on what is under the pointer.
        let connecting = matches!(self.gesture, Gesture::Part(Part::End { .. }))
            || self.tool == Tool::Connector && matches!(self.gesture, Gesture::None);
        if connecting {
            let own = match &self.gesture {
                Gesture::Part(Part::End { id, .. }) => Some(*id),
                _ => None,
            };
            let near = 2.0 * NEAR / zoom;
            let line = own.and_then(|id| line_of(canvas, id));
            let ends_in_node = line.is_some_and(|line| line.from.port != 0 && line.to.port != 0);
            let end = if ends_in_node { End::default() } else { links::catch(canvas, at, near, own) };
            if let Some(item) = end.item.and_then(|id| canvas.get(id)) {
                let center = item.rect.center();
                let outline = super::super::path::outline(item).map(|p| p.turned(center, item.turn));
                out.push(Overlay { width: 2.0, ..Overlay::guide(outline) });
                for p in links::anchors(item) {
                    out.push(dot(p, 4.0, Color::PAPER));
                }
                if !end.auto {
                    let p = pt(item.rect.x + end.x * item.rect.w, item.rect.y + end.y * item.rect.h);
                    out.push(dot(p.turned(center, item.turn), 4.0, Color(7)));
                }
            }
        }
        if let Some(line) = self.only().and_then(|id| line_of(canvas, id))
            && self.editing.is_none()
        {
            out.push(Overlay { see_through: true, ..Overlay::guide(links::path_of(line).drawn()) });
            for p in [line.path.first(), line.path.last()].into_iter().flatten() {
                out.push(dot(*p, 5.0, Color::PAPER));
            }
        }
        // Let go here, it would hang below this node.
        if let Gesture::Part(Part::Node { drop: Some(drop), .. }) = &self.gesture
            && let Some(item) = canvas.get(drop.parent)
        {
            let path = Path::rounded(item.rect.grown(5.0), 11.0);
            out.push(Overlay { width: 3.0, fill: Color(7), see_through: true, ..Overlay::guide(path) });
        }
        // The button that folds a branch shows up near the pointer or on the selected node.
        let quiet = matches!(self.gesture, Gesture::None) && self.tool == Tool::Select;
        if quiet && self.editing.is_none() {
            let under = canvas.items().rev().find(|item| {
                matches!(item.body, Body::MindMap(_)) && item.rect.grown(30.0).contains(at)
            });
            let map = under.map(|item| item.id).or_else(|| self.selected_map(canvas));
            if let Some((_, all)) = map.and_then(|map| links::arranged(canvas, map)) {
                let p: Pt = (at.x, at.y);
                let hovered = all.hit(p).or_else(|| all.hit_knob(p));
                for node in &all.nodes {
                    let shown = hovered == Some(node.id) || self.only() == Some(node.id);
                    if shown && node.level > 0 && node.kids && node.hidden == 0 {
                        let look = NodeLook::of(all.style, all.colors, node.level, node.branch);
                        for part in hooks::knob(node.knob(), false, look.line) {
                            out.push(Overlay {
                                path: part.path,
                                stroke: part.line.color,
                                fill: part.fill,
                                width: part.line.width,
                                scaled: true,
                                see_through: false,
                            });
                        }
                    }
                }
            }
        }
    }

    /// Where the label of a connector is or would be: the field for its text opens there.
    pub fn label_place(&self, canvas: &Canvas, id: Id) -> Option<Rect> {
        line_of(canvas, id).map(links::label_box)
    }
}

fn node_size(
    item: &Item,
    measure: &mut dyn FnMut(&Text, &Look, Option<f32>) -> (f32, f32),
) -> (f32, f32) {
    let Body::Shape(shape) = &item.body else { return (item.rect.w, item.rect.h) };
    let (mut w, mut h) = measure(&shape.text, &shape.look, None);
    if w > MAX_NODE {
        (w, h) = measure(&shape.text, &shape.look, Some(MAX_NODE));
    }
    box_for(shape.form, w, h, shape.look.size)
}


#[cfg(test)]
mod tests {
    use super::*;

    const NO: Keys = Keys { shift: false, control: false, alt: false };

    fn two() -> (Canvas, Board, Id, Id) {
        let mut canvas = Canvas::default();
        let a = Item::new(Rect::new(0.0, 0.0, 100.0, 100.0), Body::Shape(Shape::default()));
        let b = Item::new(Rect::new(300.0, 0.0, 100.0, 100.0), Body::Shape(Shape::default()));
        let ids = (a.id, b.id);
        canvas.put(a);
        canvas.put(b);
        let board = Board { size: (1000.0, 800.0), ..Board::default() };
        (canvas, board, ids.0, ids.1)
    }

    fn drag(board: &mut Board, canvas: &mut Canvas, from: (f32, f32), to: (f32, f32)) {
        board.press(canvas, pt(from.0, from.1), NO);
        board.moved(canvas, pt((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0), NO);
        board.moved(canvas, pt(to.0, to.1), NO);
        board.release(canvas);
    }

    #[test]
    fn drawing_a_connector_and_moving_its_shape() {
        let (mut canvas, mut board, a, b) = two();
        board.set_tool(&mut canvas, Tool::Connector);
        drag(&mut board, &mut canvas, (50.0, 50.0), (350.0, 50.0));
        let id = board.selected[0];
        let line = line_of(&canvas, id).unwrap();
        assert_eq!((line.from.item, line.to.item), (Some(a), Some(b)));
        assert_eq!(board.tool, Tool::Select);
        board.selected.clear();
        // The shape is empty, so it is taken by its edge.
        drag(&mut board, &mut canvas, (350.0, 0.0), (350.0, 400.0));
        let end = *line_of(&canvas, id).unwrap().path.last().unwrap();
        assert!(end.y > 300.0, "{end:?}");
        canvas.undo();
        canvas.undo();
        assert!(canvas.get(id).is_none());
    }

    #[test]
    fn a_click_with_the_connector_tool_leaves_nothing() {
        let (mut canvas, mut board, ..) = two();
        board.set_tool(&mut canvas, Tool::Connector);
        board.press(&mut canvas, pt(50.0, 50.0), NO);
        board.release(&mut canvas);
        assert_eq!(canvas.len(), 2);
    }

    #[test]
    fn taking_an_end_somewhere_else() {
        let (mut canvas, mut board, a, _) = two();
        board.set_tool(&mut canvas, Tool::Connector);
        drag(&mut board, &mut canvas, (50.0, 50.0), (350.0, 50.0));
        let id = board.selected[0];
        let end = *line_of(&canvas, id).unwrap().path.last().unwrap();
        drag(&mut board, &mut canvas, (end.x, end.y), (600.0, 600.0));
        let line = line_of(&canvas, id).unwrap();
        assert_eq!((line.from.item, line.to.item), (Some(a), None));
        assert_eq!((line.to.x, line.to.y), (600.0, 600.0));
    }

    fn map() -> (Canvas, Board, Id) {
        let mut canvas = Canvas::default();
        let mut board = Board { size: (2000.0, 1500.0), ..Board::default() };
        board.set_tool(&mut canvas, Tool::MindMap);
        board.press(&mut canvas, pt(500.0, 500.0), NO);
        board.release(&mut canvas);
        let map = board.selected_map(&canvas).unwrap();
        (canvas, board, map)
    }

    #[test]
    fn writing_a_map_with_the_keyboard() {
        let (mut canvas, mut board, map) = map();
        let count = |canvas: &Canvas| links::tree(canvas, map).unwrap().root.count();
        assert_eq!(count(&canvas), 4);
        assert!(board.key(&mut canvas, "tab", NO));
        board.typed(&mut canvas, "Fourth");
        assert!(board.key_in_text(&mut canvas, "enter", false));
        assert_eq!(count(&canvas), 5);
        assert!(board.key(&mut canvas, "enter", NO));
        board.typed(&mut canvas, "Fifth");
        assert!(board.key_in_text(&mut canvas, "tab", false));
        board.typed(&mut canvas, "Below");
        board.finish_text(&mut canvas);
        let tree = links::tree(&canvas, map).unwrap();
        assert_eq!(tree.root.kids[3].text, "Fourth");
        assert_eq!(tree.root.kids[4].text, "Fifth");
        assert_eq!(tree.root.kids[4].kids[0].text, "Below");
        board.key(&mut canvas, "left", NO);
        assert_eq!(board.selected, vec![tree.root.kids[4].id]);
        board.key(&mut canvas, "delete", NO);
        assert_eq!(count(&canvas), 5);
        board.undo(&mut canvas);
        assert_eq!(count(&canvas), 7);
    }

    #[test]
    fn dragging_a_node_to_another_parent() {
        let (mut canvas, mut board, map) = map();
        let tree = links::tree(&canvas, map).unwrap();
        let (first, third) = (tree.root.kids[0].id, tree.root.kids[2].id);
        let middle = |canvas: &Canvas, id| canvas.get(id).unwrap().rect.center();
        let (from, to) = (middle(&canvas, first), middle(&canvas, third));
        drag(&mut board, &mut canvas, (from.x, from.y), (to.x, to.y));
        let tree = links::tree(&canvas, map).unwrap();
        assert_eq!(tree.place(first), Some((third, 0)));
        // The middle takes everything along.
        let root = middle(&canvas, tree.root.id);
        let before = middle(&canvas, first);
        drag(&mut board, &mut canvas, (root.x, root.y), (root.x + 300.0, root.y + 40.0));
        let by = middle(&canvas, first) - before;
        assert!((by.x - 300.0).abs() < 10.0 && (by.y - 40.0).abs() < 10.0, "{by:?}");
    }

    #[test]
    fn dragging_a_node_to_a_free_place() {
        let (mut canvas, mut board, map) = map();
        let tree = links::tree(&canvas, map).unwrap();
        let (first, second) = (tree.root.kids[0].id, tree.root.kids[1].id);
        board.selected = vec![first];
        board.key(&mut canvas, "tab", NO);
        board.typed(&mut canvas, "Below");
        board.finish_text(&mut canvas);
        let below = links::tree(&canvas, map).unwrap().root.kids[0].kids[0].id;
        let middle = |canvas: &Canvas, id| canvas.get(id).unwrap().rect.center();
        let was = [first, below, second].map(|id| middle(&canvas, id));
        let near = |a: Point, b: Point| (a - b).len() < 0.5;
        let by = pt(60.0, -260.0);
        // At once, without selecting it first.
        board.selected.clear();
        drag(&mut board, &mut canvas, (was[0].x, was[0].y), (was[0].x + by.x, was[0].y + by.y));
        assert!(near(middle(&canvas, first), was[0] + by));
        assert!(near(middle(&canvas, below), was[1] + by), "its child comes along");
        assert!(near(middle(&canvas, second), was[2]), "the others stay");
        // As one step.
        board.undo(&mut canvas);
        assert!(near(middle(&canvas, first), was[0]) && near(middle(&canvas, below), was[1]));
        // Alone.
        assert!(board.command(&mut canvas, "move-alone"));
        drag(&mut board, &mut canvas, (was[0].x, was[0].y), (was[0].x + by.x, was[0].y + by.y));
        assert!(near(middle(&canvas, first), was[0] + by) && near(middle(&canvas, below), was[1]));
        assert!(board.command(&mut canvas, "straighten"));
        assert!(near(middle(&canvas, first), was[0]));
    }

    #[test]
    fn folding_with_the_button() {
        let (mut canvas, mut board, map) = map();
        let tree = links::tree(&canvas, map).unwrap();
        let first = tree.root.kids[0].id;
        board.selected = vec![first];
        board.key(&mut canvas, "tab", NO);
        board.typed(&mut canvas, "Below");
        board.finish_text(&mut canvas);
        let (_, all) = links::arranged(&canvas, map).unwrap();
        let knob = all.get(first).unwrap().knob();
        board.press(&mut canvas, pt(knob.0, knob.1), NO);
        board.release(&mut canvas);
        assert!(links::tree(&canvas, map).unwrap().root.kids[0].closed);
    }

    #[test]
    fn map_and_list_and_back() {
        let (mut canvas, mut board, _) = map();
        assert!(board.command(&mut canvas, "note-from-map"));
        let note = board.selected[0];
        assert!(matches!(&canvas.get(note).unwrap().body, Body::Note(note) if note.blocks.len() == 4));
        assert!(board.command(&mut canvas, "map-from-note"));
        let map = board.selected_map(&canvas).unwrap();
        assert_eq!(links::tree(&canvas, map).unwrap().to_list().len(), 4);
    }

    #[test]
    fn frames() {
        let (mut canvas, mut board, a, _) = two();
        board.set_tool(&mut canvas, Tool::Frame);
        drag(&mut board, &mut canvas, (-0.0, 150.0), (200.0, 300.0));
        assert_eq!(canvas.get(a).unwrap().parent, None);
        board.selected = vec![a];
        assert!(board.command(&mut canvas, "frame-selection"));
        let frame = board.selected[0];
        assert_eq!(canvas.get(a).unwrap().parent, Some(frame));
        board.edit(&mut canvas, frame);
        board.typed(&mut canvas, "My frame");
        assert!(board.key_in_text(&mut canvas, "enter", false));
        assert!(matches!(&canvas.get(frame).unwrap().body, Body::Frame(f) if f.title == "My frame"));
    }

    #[test]
    fn looks() {
        let (mut canvas, mut board, map) = map();
        board.set_look(&mut canvas, "layout", "balanced");
        let (tree, all) = links::arranged(&canvas, map).unwrap();
        assert_eq!(tree.layout, Layout::Balanced);
        assert!(all.nodes.iter().any(|node| node.left));
        board.set_look(&mut canvas, "style", "blocks");
        assert_eq!(links::tree(&canvas, map).unwrap().style, 1);
    }
}
