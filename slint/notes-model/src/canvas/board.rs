//! What the mouse and the keys do on a whiteboard: the view, the selection and the tools.
//! Positions come in as pixels of the window's whiteboard area.

mod gear;
mod join;
mod tools;

use std::collections::HashSet;
use std::rc::Rc;

use super::edit::{self, Layer};
use super::nodes::Spot;
use super::path::{Hit, Path, hit, pen_path, simplify, text_area};
use super::{
    Body, Canvas, Color, Connector, Dash, Dot, Form, FreeText, Id, Item, Line, Link, Look, Note, Pen, Picture,
    Point, Rect, Shape, hooks, links, pt,
};
use crate::{Block, Kind, Text};

pub use gear::{Ask, Loose, Offer};
pub use join::Ports;

pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 6.0;
/// How far, in pixels, the mouse moves before a press becomes a drag.
const FAR: f32 = 4.0;
/// How near, in pixels, things snap to each other.
const SNAP: f32 = 6.0;
/// How near a press has to be to a thin line or a handle.
const NEAR: f32 = 5.0;
const NOTE: (f32, f32) = (400.0, 92.0);
const SHAPE: f32 = 100.0;
const LEAST: f32 = 4.0;
/// The size of the text in a node.
pub const NODE_TEXT: f32 = 13.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The board point in the top left corner.
    pub at: Point,
    pub zoom: f32,
}

impl View {
    pub fn to_board(&self, p: Point) -> Point {
        self.at + p * (1.0 / self.zoom)
    }

    pub fn to_screen(&self, p: Point) -> Point {
        (p - self.at) * self.zoom
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Hand,
    Shape(Form),
    Pen,
    Marker,
    Eraser,
    Text,
    Note,
    /// Owned by `board`: a press with it goes to the branches marked in `press`.
    Connector,
    Frame,
    MindMap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// The eight places to resize at, as shares of the box, and the one to turn at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handle {
    Size(f32, f32),
    Turn,
}

/// Things drawn over the board, in board units.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub path: Path,
    pub stroke: Color,
    pub fill: Color,
    /// In pixels of the screen, whatever the zoom is. See `scaled`.
    pub width: f32,
    /// The width is in board units instead, for things that will look like this on the board.
    pub scaled: bool,
    pub see_through: bool,
}

impl Overlay {
    pub fn guide(path: Path) -> Overlay {
        let fill = Color::NONE;
        Overlay { path, stroke: Color(7), fill, width: 1.0, scaled: false, see_through: false }
    }
}

/// How new things look: the way the user made the last one.
#[derive(Clone, Debug)]
pub struct Defaults {
    pub shape: Shape,
    pub text: Look,
    pub pen: (Color, f32),
    pub marker: (Color, f32),
    pub note: Color,
    pub connector: Connector,
    /// Every line in another colour: of the pen, and of the highlighter.
    pub any_ink: [bool; 2],
    /// The colours of new mind maps: see `mindmap::Colors::from_name`.
    pub map: String,
    /// Dragging a node of a mind map leaves what is below it. Alt: the other way round.
    pub alone: bool,
}

enum Gesture {
    None,
    /// The mouse went down, but has not moved far yet.
    Press { on: Option<Id>, add: bool },
    Pan { view: Point },
    Marquee { before: Vec<Id>, to: Point },
    Move(Moving),
    Size { handle: (f32, f32), rect: Rect, items: Vec<Item> },
    Turn { center: Point, items: Vec<Item>, rect: Rect },
    Create { id: Id },
    Draw { dots: Vec<Point>, marker: bool },
    Erase,
    /// See tools.rs.
    Part(tools::Part),
    /// See gear.rs.
    Pull(gear::Pull),
    Cut(Vec<Point>),
}

struct Moving {
    items: Vec<Item>,
    ids: HashSet<Id>,
    rect: Rect,
    /// The lines that others offer to snap to.
    xs: Vec<f32>,
    ys: Vec<f32>,
    by: Point,
}

/// The size that free text needs. A second width: the lines break there.
pub type Measure = Box<dyn FnMut(&Text, &Look, Option<f32>) -> (f32, f32)>;
/// How high a note of this width has to be for its blocks.
pub type MeasureNote = Box<dyn FnMut(&[Block], f32) -> f32>;

pub struct Board {
    pub view: View,
    pub size: (f32, f32),
    pub tool: Tool,
    pub selected: Vec<Id>,
    /// The group whose members can be selected one by one.
    pub inside: Option<Id>,
    /// The item whose text is being written.
    pub editing: Option<Id>,
    pub defaults: Defaults,
    pub measure: Measure,
    pub measure_note: MeasureNote,
    /// Space is held: the mouse moves the view with any tool.
    pub space: bool,
    /// Where the mouse is.
    pub pointer: Point,
    gesture: Gesture,
    /// Where the mouse went down: on the screen and on the board.
    from: (Point, Point),
    guides: Vec<Path>,
    pasted: u32,
    /// The mouse went down where a line can be pulled out of a box: see join.rs.
    start: Option<(Id, join::Start)>,
    /// Where a click just added a box, so that a double click does not add two.
    added: Option<Point>,
    /// The part of a node that the mouse went down on, and the line that is taken out of it.
    spot: Option<(Id, Spot)>,
    taken: Option<Id>,
    /// Which text of a node is open, and what was there before.
    pub editing_spot: Spot,
    before: Option<String>,
    /// The list that is open: see gear.rs.
    pub ask: Option<Ask>,
    /// The line that the node being moved would go into.
    over_line: Option<Id>,
    /// The colour of the next line, if each has another one.
    next_ink: Color,
}

impl Default for Board {
    fn default() -> Self {
        // Only for tests: the app measures with the real font.
        let guess = |text: &Text, look: &Look, _: Option<f32>| {
            let longest = text.as_str().lines().map(|l| l.chars().count()).max().unwrap_or(1);
            let lines = text.as_str().split('\n').count();
            (longest as f32 * look.size * 0.6, lines as f32 * look.size * 1.4)
        };
        let blue = Line { color: Color(7), width: 2.0, dash: Dash::Solid };
        Board {
            view: View { at: pt(0.0, 0.0), zoom: 1.0 },
            size: (1.0, 1.0),
            tool: Tool::Select,
            selected: Vec::new(),
            inside: None,
            editing: None,
            defaults: Defaults {
                shape: Shape { fill: Color(7), line: blue, ..Shape::default() },
                text: Look { size: 24.0, align: super::Align::Left, ..Look::default() },
                pen: (Color::INK, 4.0),
                marker: (Color(4), 22.0),
                note: Color::PAPER,
                connector: Connector {
                    line: Line { color: Color(1), ..Line::default() },
                    end: super::Tip::Arrow,
                    label_at: 0.5,
                    look: Look { size: 14.0, ..Look::default() },
                    ..Connector::default()
                },
                any_ink: [false; 2],
                map: String::new(),
                alone: false,
            },
            measure: Box::new(guess),
            measure_note: Box::new(|_, _| 0.0),
            space: false,
            pointer: pt(0.0, 0.0),
            gesture: Gesture::None,
            from: (pt(0.0, 0.0), pt(0.0, 0.0)),
            guides: Vec::new(),
            pasted: 0,
            start: None,
            added: None,
            spot: None,
            taken: None,
            editing_spot: Spot::Title,
            before: None,
            ask: None,
            over_line: None,
            next_ink: Color(7),
        }
    }
}

impl Board {
    /// For another page. The tools' looks, the size and the measuring stay.
    pub fn reset(&mut self) {
        let new = Board::default();
        self.view = new.view;
        self.tool = new.tool;
        self.selected = Vec::new();
        self.inside = None;
        self.editing = None;
        self.space = false;
        self.gesture = Gesture::None;
        self.guides = Vec::new();
        self.start = None;
        self.spot = None;
        self.taken = None;
        self.ask = None;
        self.over_line = None;
        self.pasted = 0;
    }

    // ---- view ----

    /// The colour and the width of what the pen or the highlighter draws now.
    pub fn ink(&self, marker: bool) -> (Color, f32) {
        let (color, width) = if marker { self.defaults.marker } else { self.defaults.pen };
        (if self.defaults.any_ink[usize::from(marker)] { self.next_ink } else { color }, width)
    }

    /// The part of the board that is on the screen.
    pub fn visible(&self) -> Rect {
        let zoom = self.view.zoom;
        Rect::new(self.view.at.x, self.view.at.y, self.size.0 / zoom, self.size.1 / zoom)
    }

    pub fn pan(&mut self, by: Point) {
        self.view.at = self.view.at - by * (1.0 / self.view.zoom);
    }

    /// `at` stays where it is on the screen.
    pub fn zoom_at(&mut self, zoom: f32, at: Point) {
        let fixed = self.view.to_board(at);
        self.view.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.view.at = fixed - at * (1.0 / self.view.zoom);
    }

    pub fn zoom_by(&mut self, factor: f32) {
        let middle = pt(self.size.0 / 2.0, self.size.1 / 2.0);
        self.zoom_at(self.view.zoom * factor, middle);
    }

    /// Shows all of `rect`, never larger than at 100 %.
    pub fn show(&mut self, rect: Rect) {
        let room = 80.0;
        let fit = |side: f32, need: f32| (side - 2.0 * room).max(40.0) / need.max(1.0);
        let zoom = fit(self.size.0, rect.w).min(fit(self.size.1, rect.h)).min(1.0);
        self.view.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let half = pt(self.size.0, self.size.1) * (0.5 / self.view.zoom);
        self.view.at = rect.center() - half;
    }

    pub fn show_all(&mut self, canvas: &Canvas) {
        match canvas.items().map(|item| item.bounds()).reduce(Rect::union) {
            Some(all) => self.show(all),
            None => self.view = View { at: pt(0.0, 0.0), zoom: 1.0 },
        }
    }

    // ---- selection ----

    pub fn select(&mut self, ids: Vec<Id>) {
        self.selected = ids;
    }

    /// Forgets what is gone, for example after undo.
    pub fn check(&mut self, canvas: &Canvas) {
        self.selected.retain(|id| canvas.get(*id).is_some());
        self.editing = self.editing.filter(|id| canvas.get(*id).is_some());
        self.inside = self.inside.filter(|id| canvas.get(*id).is_some());
    }

    /// The topmost item at a point, itself and not its group.
    pub fn item_at(&self, canvas: &Canvas, p: Point) -> Option<Id> {
        let slack = NEAR / self.view.zoom;
        let mut hollow = None;
        for item in canvas.items().rev().filter(|item| !item.hidden()) {
            let found = match item.body {
                Body::Connector(_) | Body::Frame(_) | Body::MindMap(_) => {
                    hooks::hit(canvas, item, p, slack)
                },
                _ => hit(item, p, slack),
            };
            match found {
                Some(Hit::Full) => return Some(item.id),
                Some(Hit::Hollow) => hollow = hollow.or(Some(item.id)),
                None => {}
            }
        }
        hollow
    }

    /// The box of the selection and how far it is turned: only one item alone can be turned.
    pub fn frame(&self, canvas: &Canvas) -> Option<(Rect, f32)> {
        match &self.selected[..] {
            [one] => canvas.get(*one).map(|item| (item.rect, item.turn)),
            all => edit::bounds(canvas, all).map(|rect| (rect, 0.0)),
        }
    }

    fn all_free(&self, canvas: &Canvas) -> bool {
        self.selected.iter().all(|id| canvas.get(*id).is_some_and(|item| !item.locked))
    }

    /// Whether the selection shows its handles, and whether those in the middle of its sides.
    pub fn handles(&self, canvas: &Canvas) -> (bool, bool) {
        let derived = |id: &Id| {
            let body = canvas.get(*id).map(|item| &item.body);
            matches!(body, Some(Body::Connector(_) | Body::MindMap(_)))
                || links::map_of(canvas, *id).is_some()
        };
        // Nodes are as high as what is in them: see `handle_at` for their width.
        let all = canvas.with_children(self.selected.iter().copied());
        let has_node = |id: &Id| canvas.get(*id).is_some_and(|item| matches!(item.body, Body::Node(_)));
        let shown = !self.selected.is_empty()
            && !all.iter().any(has_node)
            && self.editing.is_none()
            && self.tool == Tool::Select
            && self.all_free(canvas)
            && !self.selected.iter().any(derived);
        let sides = match &self.selected[..] {
            [one] => canvas.get(*one).is_some_and(|item| {
                !matches!(item.body, Body::Group(_) | Body::Picture(_) | Body::Pen(_))
            }),
            _ => false,
        };
        (shown, shown && sides)
    }

    fn handle_at(&self, canvas: &Canvas, screen: Point) -> Option<Handle> {
        let (shown, sides) = self.handles(canvas);
        if let [one] = self.selected[..]
            && let Some(item) = canvas.get(one).filter(|item| matches!(item.body, Body::Node(_)))
        {
            let p = self.view.to_board(screen);
            let near = NEAR / self.view.zoom;
            let free = !item.locked && self.editing.is_none() && self.tool == Tool::Select;
            let beside = p.y > item.rect.y && p.y < item.rect.bottom();
            let on = |x: f32| free && beside && (p.x - x).abs() <= near;
            let side = if on(item.rect.x) { 0.0 } else { 1.0 };
            return (on(item.rect.x) || on(item.rect.right())).then_some(Handle::Size(side, 0.5));
        }
        let (rect, turn) = self.frame(canvas).filter(|_| shown)?;
        let middle = rect.center();
        let place = |x: f32, y: f32| {
            let p = pt(rect.x + rect.w * x, rect.y + rect.h * y).turned(middle, turn);
            self.view.to_screen(p)
        };
        let near = |p: Point| (p - screen).len() <= NEAR + 3.0;
        for (x, y) in [(1.0, 1.0), (0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            if near(place(x, y)) {
                return Some(Handle::Size(x, y));
            }
        }
        // The knob for turning floats above the box.
        let top = place(0.5, 0.0);
        let up = pt(0.0, -TURN_KNOB).turned(pt(0.0, 0.0), turn);
        if near(top + up) {
            return Some(Handle::Turn);
        }
        if sides {
            // Anywhere on a side, as long as the box is not tiny.
            let p = self.view.to_board(screen).turned(middle, -turn);
            let slack = NEAR / self.view.zoom;
            if rect.grown(slack).contains(p) && rect.w.min(rect.h) > 3.0 * slack {
                let on = |a: f32, b: f32| (a - b).abs() <= slack;
                if on(p.x, rect.x) {
                    return Some(Handle::Size(0.0, 0.5));
                }
                if on(p.x, rect.right()) {
                    return Some(Handle::Size(1.0, 0.5));
                }
                if on(p.y, rect.y) {
                    return Some(Handle::Size(0.5, 0.0));
                }
                if on(p.y, rect.bottom()) {
                    return Some(Handle::Size(0.5, 1.0));
                }
            }
        }
        None
    }

    /// What the mouse would do here, as a name for the pointer's shape.
    pub fn cursor(&self, canvas: &Canvas) -> &'static str {
        if let Some(name) = self.node_cursor(canvas) {
            return name;
        }
        match (&self.gesture, self.tool) {
            (Gesture::Pan { .. }, _) => return "grabbing",
            _ if self.space => return "grab",
            (_, Tool::Hand) => return "grab",
            (Gesture::Move(_), _) => return "move",
            (_, Tool::Select) => {}
            (_, Tool::Text) => return "text",
            _ => return "cross",
        }
        let handle = match &self.gesture {
            Gesture::Size { handle, .. } => Some(Handle::Size(handle.0, handle.1)),
            Gesture::Turn { .. } => Some(Handle::Turn),
            _ => self.handle_at(canvas, self.pointer),
        };
        let quiet = matches!(self.gesture, Gesture::None | Gesture::Press { .. });
        if quiet && handle.is_none() && self.start_at(canvas, self.pointer).is_some() {
            return "cross";
        }
        match handle {
            Some(Handle::Turn) => "grab",
            Some(Handle::Size(x, y)) => {
                let turn = self.frame(canvas).map_or(0.0, |frame| frame.1);
                let angle = (y - 0.5).atan2(x - 0.5).to_degrees() + turn;
                // Four shapes, one for each 45 degrees, the same on both ends.
                match ((angle / 45.0).round() as i32).rem_euclid(4) {
                    0 => "ew",
                    1 => "nwse",
                    2 => "ns",
                    _ => "nesw",
                }
            }
            None => "default",
        }
    }

    // ---- mouse ----

    pub fn press(&mut self, canvas: &mut Canvas, screen: Point, keys: Keys) {
        let at = self.view.to_board(screen);
        self.pointer = screen;
        self.from = (screen, at);
        self.guides.clear();
        self.start = None;
        self.spot = None;
        self.taken = None;
        self.over_line = None;
        self.ask = None;
        let added = self.added.take().is_some_and(|at| (at - screen).len() < FAR);
        if added && self.editing.is_some() {
            self.gesture = Gesture::None;
            return;
        }
        self.finish_text(canvas);
        if self.space || self.tool == Tool::Hand {
            self.gesture = Gesture::Pan { view: self.view.at };
            return;
        }
        match self.tool {
            Tool::Hand => {}
            Tool::Select => self.press_select(canvas, screen, at, keys),
            Tool::Pen | Tool::Marker => {
                self.selected.clear();
                let marker = self.tool == Tool::Marker;
                self.gesture = Gesture::Draw { dots: vec![at], marker };
            }
            Tool::Eraser => {
                self.selected.clear();
                canvas.begin();
                self.gesture = Gesture::Erase;
                self.erase(canvas, at);
            }
            Tool::Shape(form) => {
                let shape = Shape { form, ..self.defaults.shape.clone() };
                self.create(canvas, Rect::new(at.x, at.y, 0.0, 0.0), Body::Shape(shape));
            }
            Tool::Note => {
                let note = Note { blocks: vec![empty_line()], fill: self.defaults.note };
                self.create(canvas, Rect::new(at.x, at.y, 0.0, 0.0), Body::Note(note));
            }
            Tool::Text => {
                self.new_text(canvas, at);
                self.tool = Tool::Select;
            }
            // ---- branches for `board` ----
            Tool::Connector | Tool::Frame | Tool::MindMap => self.press_tool(canvas, at),
        }
    }

    fn create(&mut self, canvas: &mut Canvas, rect: Rect, body: Body) {
        canvas.begin();
        let item = Item::new(rect, body);
        let id = item.id;
        self.selected = vec![id];
        canvas.put(item);
        self.gesture = Gesture::Create { id };
    }

    fn press_select(&mut self, canvas: &mut Canvas, screen: Point, at: Point, keys: Keys) {
        if self.press_part(canvas, at) || self.press_node(canvas, at, keys) {
            return;
        }
        match self.handle_at(canvas, screen) {
            Some(handle) => {
                let Some((rect, _)) = self.frame(canvas) else { return };
                let mut all = canvas.with_children(self.selected.iter().copied());
                // What is in a frame keeps its size.
                if let [one] = self.selected[..]
                    && canvas.get(one).is_some_and(|item| matches!(item.body, Body::Frame(_)))
                {
                    all.retain(|id| *id == one);
                }
                let items = canvas.items().filter(|item| all.contains(&item.id));
                let items: Vec<Item> = items.map(|item| (**item).clone()).collect();
                canvas.begin();
                self.gesture = match handle {
                    Handle::Size(x, y) => Gesture::Size { handle: (x, y), rect, items },
                    Handle::Turn => Gesture::Turn { center: rect.center(), items, rect },
                };
                return;
            }
            None => self.gesture = Gesture::None,
        }
        if !keys.shift && !keys.control {
            self.start = self.start_at(canvas, screen);
            if let Some((id, _)) = self.start {
                if !self.selected.contains(&id) {
                    self.selected = vec![id];
                }
                self.gesture = Gesture::Press { on: Some(id), add: false };
                return;
            }
        }
        // An empty place inside the box of a selected group still belongs to the group.
        let on = self.item_at(canvas, at).or_else(|| {
            let group = |id: &&Id| {
                let item = canvas.get(**id);
                item.is_some_and(|i| matches!(i.body, Body::Group(_)) && i.rect.contains(at))
            };
            self.selected.iter().find(group).copied()
        });
        let on = on.map(|id| edit::outermost(canvas, id, self.inside));
        if let Some(id) = on
            && self.inside.is_some_and(|group| canvas.get(id).is_none_or(|i| i.parent != Some(group)))
        {
            self.inside = None; // Outside of the group that was opened.
        }
        let on = on.map(|id| edit::outermost(canvas, id, self.inside));
        let add = keys.shift || keys.control;
        match on {
            Some(id) if !self.selected.contains(&id) => {
                if !add {
                    self.selected.clear();
                }
                self.selected.push(id);
                self.gesture = Gesture::Press { on, add: false };
            }
            Some(_) => self.gesture = Gesture::Press { on, add },
            None => {
                if !add {
                    self.selected.clear();
                    self.inside = None;
                }
                self.gesture = Gesture::Press { on: None, add };
            }
        }
    }

    /// The mouse moved, pressed or not.
    pub fn moved(&mut self, canvas: &mut Canvas, screen: Point, keys: Keys) {
        self.pointer = screen;
        let at = self.view.to_board(screen);
        let by = at - self.from.1;
        let far = (screen - self.from.0).len() >= FAR;
        if matches!(self.gesture, Gesture::Press { .. }) {
            if !far {
                return;
            }
            if let Some((_, start)) = self.start.take() {
                self.gesture = self.pull_line(canvas, start.end, at);
            } else if let Some(gesture) = self.drag_spot(canvas, at) {
                self.gesture = gesture;
            }
        }
        if let Gesture::Press { on, .. } = self.gesture {
            let node = on.and_then(|id| self.start_node(canvas, id));
            self.gesture = match on {
                _ if node.is_some() => node.unwrap_or(Gesture::None),
                Some(_) => match self.start_move(canvas, keys.alt) {
                    Some(moving) => Gesture::Move(moving),
                    None => Gesture::None, // Locked.
                },
                None => Gesture::Marquee { before: self.selected.clone(), to: at },
            };
        }
        let mut gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        match &mut gesture {
            Gesture::None | Gesture::Press { .. } => {}
            Gesture::Pan { view } => {
                self.view.at = *view - (screen - self.from.0) * (1.0 / self.view.zoom);
            }
            Gesture::Marquee { before, to } => {
                *to = at;
                self.marquee(canvas, before, Rect::span(self.from.1, at));
            }
            Gesture::Move(moving) => {
                self.move_to(canvas, moving, by, keys);
                self.over_line = if keys.control { None } else { self.line_under(canvas) };
            }
            Gesture::Pull(pull) => self.pull_number(canvas, pull, screen.x - self.from.0.x, keys),
            Gesture::Cut(points) => {
                if points.last().is_none_or(|last| (*last - at).len() * self.view.zoom >= 2.0) {
                    points.push(at);
                }
            }
            Gesture::Size { handle, rect, items } => {
                self.resize(canvas, *handle, *rect, items, at, keys);
            }
            Gesture::Turn { center, items, rect } => {
                let angle = |p: Point| (p.y - center.y).atan2(p.x - center.x).to_degrees();
                let mut turn = angle(at) - angle(self.from.1);
                if let [one] = &items[..] {
                    turn += one.turn;
                }
                if keys.shift {
                    turn = (turn / 15.0).round() * 15.0;
                } else if (turn / 90.0 - (turn / 90.0).round()).abs() < 0.03 {
                    turn = (turn / 90.0).round() * 90.0;
                }
                turn_items(canvas, items, rect.center(), turn);
                edit::settle(canvas);
            }
            Gesture::Create { id } => {
                let mut to = at;
                if keys.shift {
                    let side = by.x.abs().max(by.y.abs());
                    to = self.from.1 + pt(side.copysign(by.x), side.copysign(by.y));
                }
                let rect = Rect::span(self.from.1, to);
                canvas.modify(*id, |item| item.rect = rect);
                edit::settle(canvas);
            }
            Gesture::Draw { dots, .. } => {
                if keys.shift {
                    dots.truncate(1);
                }
                if dots.last().is_none_or(|last| (*last - at).len() * self.view.zoom >= 1.0) {
                    dots.push(at);
                }
            }
            Gesture::Erase => self.erase(canvas, at),
            Gesture::Part(part) => self.move_part(canvas, part, at, keys),
        }
        self.gesture = gesture;
    }

    pub fn release(&mut self, canvas: &mut Canvas) {
        self.guides.clear();
        let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        if matches!(gesture, Gesture::Press { .. }) && self.click_spot(canvas) {
            return;
        }
        if let (Gesture::Move(_), Some(line), Some(id)) = (&gesture, self.over_line.take(), self.only()) {
            self.put_into(canvas, id, line);
        }
        match gesture {
            Gesture::Part(part) => self.release_part(canvas, part),
            Gesture::Pull(_) => {
                canvas.commit();
            }
            Gesture::Cut(points) => self.cut(canvas, &points),
            Gesture::None | Gesture::Pan { .. } | Gesture::Marquee { .. } => {}
            Gesture::Press { on: Some(id), .. } if self.start.is_some_and(|(_, start)| start.side.is_some()) => {
                if let Some((_, start)) = self.start.take() {
                    self.add_beside(canvas, id, start);
                }
            }
            Gesture::Press { on: Some(id), add } => {
                // A click on one of several selected items leaves only that one.
                if add {
                    self.selected.retain(|other| *other != id);
                } else {
                    self.selected = vec![id];
                }
            }
            Gesture::Press { on: None, .. } => {}
            Gesture::Create { id } => {
                let from = self.from.1;
                let (is_note, small) = canvas.get(id).map_or((false, false), |item| {
                    let small = item.rect.w < LEAST && item.rect.h < LEAST;
                    (matches!(item.body, Body::Note(_)), small)
                });
                canvas.modify(id, |item| {
                    if small {
                        let (w, h) = if is_note { NOTE } else { (SHAPE, SHAPE) };
                        item.rect = Rect::new(from.x, from.y, w, h);
                        if matches!(item.body, Body::Frame(_)) {
                            item.rect = Board::default_frame(from);
                        }
                    }
                    item.rect.w = item.rect.w.max(LEAST);
                    item.rect.h = item.rect.h.max(LEAST);
                });
                links::adopt(canvas, &[id]);
                edit::settle(canvas);
                canvas.commit();
                self.tool = Tool::Select;
                if is_note {
                    self.edit(canvas, id);
                }
            }
            Gesture::Draw { dots, marker } => self.finish_line(canvas, &dots, marker),
            Gesture::Move(_) | Gesture::Size { .. } | Gesture::Turn { .. } | Gesture::Erase => {
                let touched: Vec<Id> = canvas.touched().into_iter().collect();
                links::adopt(canvas, &touched);
                edit::settle(canvas);
                canvas.commit();
                self.check(canvas);
            }
        }
    }

    /// Takes back what the mouse is doing right now. False if it does nothing.
    pub fn cancel(&mut self, canvas: &mut Canvas) -> bool {
        self.guides.clear();
        let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        match gesture {
            Gesture::None => return false,
            Gesture::Marquee { before, .. } => self.selected = before,
            Gesture::Pan { view } => self.view.at = view,
            _ => {}
        }
        if self.editing.is_none() {
            canvas.cancel();
        }
        self.check(canvas);
        true
    }

    pub fn double_press(&mut self, canvas: &mut Canvas, screen: Point) {
        if self.tool != Tool::Select || self.editing.is_some() {
            return;
        }
        let at = self.view.to_board(screen);
        let Some(id) = self.item_at(canvas, at) else {
            self.new_text(canvas, at);
            return;
        };
        let outer = edit::outermost(canvas, id, self.inside);
        if outer == id {
            // The parts of a node do what they do with the first click.
            if !matches!(self.hot_spot(canvas), Some((_, Spot::Port(_) | Spot::Fold | Spot::Row(_)))) {
                self.edit(canvas, id);
            }
            return;
        }
        // One level into the group.
        self.inside = Some(outer);
        self.selected = vec![edit::outermost(canvas, id, self.inside)];
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self.gesture, Gesture::None | Gesture::Press { .. })
    }

    /// What is being moved as it is, and how far: it can be drawn once and pushed around.
    pub fn moving(&self) -> Option<(&HashSet<Id>, Point)> {
        match &self.gesture {
            Gesture::Move(moving) => Some((&moving.ids, moving.by)),
            _ => None,
        }
    }

    fn start_move(&mut self, canvas: &mut Canvas, duplicate: bool) -> Option<Moving> {
        if !duplicate {
            let free = |id: &Id| canvas.get(*id).is_some_and(|item| !item.locked);
            if !self.selected.iter().any(free) {
                return None;
            }
        }
        canvas.begin();
        if duplicate {
            self.duplicate(canvas, pt(0.0, 0.0));
        }
        let free = self.selected.iter().copied();
        let free = free.filter(|id| canvas.get(*id).is_some_and(|item| !item.locked));
        let ids = canvas.with_children(free);
        let mut items = Vec::new();
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        let visible = self.visible();
        for item in canvas.items() {
            if ids.contains(&item.id) {
                items.push((**item).clone());
                continue;
            }
            let rect = item.rect.turned(item.turn);
            if offers_lines(canvas, item) && rect.touches(&visible) {
                xs.extend([rect.x, rect.center().x, rect.right()]);
                ys.extend([rect.y, rect.center().y, rect.bottom()]);
            }
        }
        let rect = items.iter().map(|item| item.rect.turned(item.turn)).reduce(Rect::union)?;
        Some(Moving { items, ids, rect, xs, ys, by: pt(0.0, 0.0) })
    }

    fn move_to(&mut self, canvas: &mut Canvas, moving: &mut Moving, by: Point, keys: Keys) {
        let mut by = by;
        if keys.shift {
            // Straight along one side.
            if by.x.abs() > by.y.abs() { by.y = 0.0 } else { by.x = 0.0 }
        }
        self.guides.clear();
        if !keys.control {
            let near = SNAP / self.view.zoom;
            let rect = moving.rect.moved(by);
            let mine_x = [rect.x, rect.center().x, rect.right()];
            let mine_y = [rect.y, rect.center().y, rect.bottom()];
            if let Some(d) = nearest(&mine_x, &moving.xs, near) {
                by.x += d;
            }
            if let Some(d) = nearest(&mine_y, &moving.ys, near) {
                by.y += d;
            }
            self.show_guides(canvas, moving.rect.moved(by), &moving.ids);
        }
        moving.by = by;
        for item in &moving.items {
            let mut item = item.clone();
            edit::shift_item(&mut item, by);
            canvas.put(item);
        }
        edit::settle(canvas);
    }

    /// Lines through everything that the box now lines up with.
    fn show_guides(&mut self, canvas: &Canvas, rect: Rect, moving: &HashSet<Id>) {
        let visible = self.visible();
        let same = |a: f32, b: f32| (a - b).abs() < 0.05;
        for x in [rect.x, rect.center().x, rect.right()] {
            let mut reach: Option<(f32, f32)> = None;
            for item in canvas.items().filter(|item| !moving.contains(&item.id)) {
                let other = item.rect.turned(item.turn);
                if !offers_lines(canvas, item) || !other.touches(&visible) {
                    continue;
                }
                if [other.x, other.center().x, other.right()].iter().any(|o| same(*o, x)) {
                    let (top, bottom) = reach.unwrap_or((rect.y, rect.bottom()));
                    reach = Some((top.min(other.y), bottom.max(other.bottom())));
                }
            }
            if let Some((top, bottom)) = reach {
                self.guides.push(Path::lines(&[pt(x, top), pt(x, bottom)], false));
            }
        }
        for y in [rect.y, rect.center().y, rect.bottom()] {
            let mut reach: Option<(f32, f32)> = None;
            for item in canvas.items().filter(|item| !moving.contains(&item.id)) {
                let other = item.rect.turned(item.turn);
                if !offers_lines(canvas, item) || !other.touches(&visible) {
                    continue;
                }
                if [other.y, other.center().y, other.bottom()].iter().any(|o| same(*o, y)) {
                    let (left, right) = reach.unwrap_or((rect.x, rect.right()));
                    reach = Some((left.min(other.x), right.max(other.right())));
                }
            }
            if let Some((left, right)) = reach {
                self.guides.push(Path::lines(&[pt(left, y), pt(right, y)], false));
            }
        }
    }

    fn resize(
        &mut self,
        canvas: &mut Canvas,
        handle: (f32, f32),
        rect: Rect,
        items: &[Item],
        at: Point,
        keys: Keys,
    ) {
        let single = match items {
            [one] => Some(one),
            _ => None,
        };
        let turn = single.map_or(0.0, |item| item.turn);
        let middle = rect.center();
        // Everything happens as if the box was upright, then the far corner is put back.
        let by = at.turned(middle, -turn) - self.from.1.turned(middle, -turn);
        let anchor = pt(1.0 - handle.0, 1.0 - handle.1);
        let fixed = pt(rect.x + rect.w * anchor.x, rect.y + rect.h * anchor.y);
        let (mut w, mut h) = (rect.w, rect.h);
        if handle.0 != 0.5 {
            w += by.x * if handle.0 == 1.0 { 1.0 } else { -1.0 };
        }
        if handle.1 != 0.5 {
            h += by.y * if handle.1 == 1.0 { 1.0 } else { -1.0 };
        }
        let corner = handle.0 != 0.5 && handle.1 != 0.5;
        let keeps = |body: &Body| matches!(body, Body::Picture(_) | Body::Pen(_) | Body::Text(_));
        let even = corner && (keys.shift || single.is_none_or(|item| keeps(&item.body)));
        let least = LEAST;
        if even {
            let (ow, oh) = (rect.w.max(0.01), rect.h.max(0.01));
            let scale = (w / ow).max(h / oh).max(least / ow.max(oh));
            (w, h) = (ow * scale, oh * scale);
        }
        let new = if even || w > 0.0 && h > 0.0 || single.is_none() {
            let (w, h) = (w.max(least), h.max(least));
            Rect::new(fixed.x - w * anchor.x, fixed.y - h * anchor.y, w, h)
        } else {
            // Pulled over to the other side.
            let near = |a: f32, size: f32, from: f32, share: f32, full: f32| {
                if share == 0.5 {
                    (from, full)
                } else {
                    let to = a + if share == 0.0 { size } else { -size };
                    (a.min(to), (a - to).abs().max(least))
                }
            };
            let (x, w) = near(fixed.x, w, rect.x, anchor.x, rect.w);
            let (y, h) = near(fixed.y, h, rect.y, anchor.y, rect.h);
            Rect::new(x, y, w, h)
        };
        if let Some(item) = single {
            let mut item = item.clone();
            edit::stretch(&mut item, new, corner);
            self.fit(&mut item);
            // Turning happens around the middle, which has moved.
            let share = pt(
                if item.rect.w > 0.0 { (fixed.x - item.rect.x) / item.rect.w } else { 0.0 },
                if item.rect.h > 0.0 { (fixed.y - item.rect.y) / item.rect.h } else { 0.0 },
            );
            let now = pt(
                item.rect.x + item.rect.w * share.x,
                item.rect.y + item.rect.h * share.y,
            );
            let wanted = fixed.turned(middle, turn);
            let is = now.turned(item.rect.center(), turn);
            item.rect = item.rect.moved(wanted - is);
            canvas.put(item);
        } else {
            let scale = new.w / rect.w.max(0.01);
            for item in items {
                let mut item = item.clone();
                let center = fixed + (item.rect.center() - fixed) * scale;
                let (w, h) = (item.rect.w * scale, item.rect.h * scale);
                edit::stretch(
                    &mut item,
                    Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h),
                    true,
                );
                self.fit(&mut item);
                canvas.put(item);
            }
        }
        edit::settle(canvas);
    }

    fn marquee(&mut self, canvas: &Canvas, before: &[Id], area: Rect) {
        self.selected = before.to_vec();
        for item in canvas.items().filter(|item| !item.hidden()) {
            // Frames only when all of them is inside, so that one can select what is in them.
            let bounds = item.rect.turned(item.turn);
            let inside = match item.body {
                Body::Frame(_) => area.covers(&bounds),
                Body::Group(_) | Body::MindMap(_) => false,
                _ => area.touches(&bounds),
            };
            if inside {
                let id = edit::outermost(canvas, item.id, self.inside);
                if !self.selected.contains(&id) {
                    self.selected.push(id);
                }
            }
        }
    }

    fn erase(&mut self, canvas: &mut Canvas, at: Point) {
        if let Some(id) = self.item_at(canvas, at)
            && canvas.get(id).is_some_and(|item| !item.locked)
        {
            edit::delete(canvas, &[id]);
        }
    }

    fn finish_line(&mut self, canvas: &mut Canvas, dots: &[Point], marker: bool) {
        let keep = simplify(dots, 0.4 / self.view.zoom);
        let dots: Vec<Point> = keep.into_iter().map(|i| dots[i]).collect();
        let Some(rect) = Rect::around(dots.iter().copied()) else { return };
        let (color, width) = self.ink(marker);
        if self.defaults.any_ink[usize::from(marker)] {
            // Any of the seven, but never the same one twice.
            let next = 1 + (Id::random().0 >> 32) as u8 % 6;
            self.next_ink = Color(2 + (color.0.saturating_sub(2) + next) % 7);
        }
        // Its box goes around the whole line, not only around the middle of it.
        let rect = rect.grown(width / 2.0);
        let place = |p: &Point| Dot { x: p.x - rect.x, y: p.y - rect.y, force: 0.5 };
        let pen = Pen { dots: dots.iter().map(place).collect(), color, width, marker };
        edit::step(canvas, |canvas| canvas.put(Item::new(rect, Body::Pen(pen))));
    }

    // ---- text ----

    /// Free text gets the size it needs. The height of a note only grows.
    pub fn fit(&mut self, item: &mut Item) {
        if self.fit_node(item) {
            return;
        }
        if let Body::Text(free) = &item.body {
            let width = free.wraps.then_some(item.rect.w);
            let (w, h) = (self.measure)(&free.text, &free.look, width);
            item.rect.w = width.unwrap_or(w.max(2.0));
            item.rect.h = h;
            return;
        }
        // Shapes and notes only grow: they can be larger than what is in them.
        let least = match &item.body {
            Body::Shape(shape) if !shape.text.is_empty() => {
                let unit = Rect::new(0.0, 0.0, item.rect.w, 1000.0);
                let area = text_area(shape.form, unit);
                let (_, h) = (self.measure)(&shape.text, &shape.look, Some(area.w));
                match shape.form {
                    Form::Rect | Form::Rounded => h + 16.0,
                    _ => h * 1000.0 / area.h,
                }
            }
            Body::Note(note) => (self.measure_note)(&note.blocks, item.rect.w),
            _ => return,
        };
        item.rect.h = item.rect.h.max(least);
    }

    fn new_text(&mut self, canvas: &mut Canvas, at: Point) {
        let look = self.defaults.text;
        let body = FreeText { text: Text::default(), look, wraps: false };
        let mut item = Item::new(Rect::new(at.x, at.y - look.size * 0.7, 2.0, 0.0), Body::Text(body));
        self.fit(&mut item);
        let id = item.id;
        canvas.begin();
        canvas.put(item);
        self.gesture = Gesture::None;
        self.edit(canvas, id);
    }

    /// Opens the text of an item. Everything until `finish_text` is one step of undo.
    pub fn edit(&mut self, canvas: &mut Canvas, id: Id) {
        if canvas.get(id).is_some_and(|item| matches!(item.body, Body::Node(_))) {
            return self.edit_spot(canvas, id, Spot::Title);
        }
        let can = canvas.get(id).is_some_and(|item| {
            !item.locked && (item.text().is_some() || matches!(item.body, Body::Note(_) | Body::Frame(_)))
        });
        if can {
            canvas.begin();
            self.gesture = Gesture::None;
            self.selected = vec![id];
            self.editing = Some(id);
        }
    }

    pub fn edited_text(&self, canvas: &Canvas) -> Option<String> {
        let item = canvas.get(self.editing?)?;
        Some(match &item.body {
            Body::Note(note) => edit::note_text(&note.blocks),
            Body::Frame(frame) => frame.title.clone(),
            Body::Node(node) => self.spot_text(node),
            _ => item.text()?.as_str().to_string(),
        })
    }

    pub fn typed(&mut self, canvas: &mut Canvas, new: &str) {
        let Some(id) = self.editing else { return };
        let Some(mut item) = canvas.get(id).map(|item| (**item).clone()) else { return };
        let before = item.rect;
        if let Body::Note(note) = &mut item.body {
            edit::retype_note(&mut note.blocks, new);
            edit::name_blocks(&mut note.blocks);
        } else if let Body::Frame(frame) = &mut item.body {
            frame.title = new.replace(['\r', '\n'], " ");
        } else if let Body::Node(node) = &mut item.body {
            self.type_spot(node, new);
        } else if let Some(text) = item.text_mut() {
            edit::retype(text, new);
        }
        self.fit(&mut item);
        if let Body::Text(free) = &item.body
            && !free.wraps
        {
            // Grows away from the side it is aligned to.
            item.rect.x = before.x
                + match free.look.align {
                    super::Align::Left => 0.0,
                    super::Align::Center => (before.w - item.rect.w) / 2.0,
                    super::Align::Right => before.w - item.rect.w,
                };
        }
        canvas.put(item);
        edit::settle(canvas);
    }

    /// Closes the open text. True if there was one.
    pub fn finish_text(&mut self, canvas: &mut Canvas) -> bool {
        let Some(id) = self.editing.take() else { return false };
        self.tidy_spot(canvas, id);
        let empty = canvas.get(id).is_some_and(|item| match &item.body {
            Body::Text(free) => free.text.as_str().trim().is_empty(),
            _ => false,
        });
        if empty {
            canvas.remove(id);
        } else {
            let marks = canvas.get(id).is_some_and(|item| matches!(item.body, Body::Note(_)));
            if marks {
                canvas.modify(id, |item| {
                    if let Body::Note(note) = &mut item.body {
                        edit::note_marks(&mut note.blocks);
                    }
                });
            }
        }
        edit::settle(canvas);
        canvas.commit();
        self.check(canvas);
        true
    }

    // ---- commands ----

    fn place(&self, w: f32, h: f32) -> Rect {
        let c = self.visible().center();
        Rect::new(c.x - w / 2.0, c.y - h / 2.0, w, h)
    }

    /// Puts something new in the middle of the screen and selects it.
    pub fn add(&mut self, canvas: &mut Canvas, w: f32, h: f32, body: Body) {
        self.finish_text(canvas);
        let item = Item::new(self.place(w, h), body);
        self.selected = vec![item.id];
        self.tool = Tool::Select;
        edit::step(canvas, |canvas| canvas.put(item));
    }

    pub fn add_picture(&mut self, canvas: &mut Canvas, file: &str, name: &str, w: f32, h: f32) {
        let room = self.visible();
        let scale = (room.w * 0.7 / w.max(1.0)).min(room.h * 0.7 / h.max(1.0)).min(1.0);
        let body = Picture { file: file.into(), name: name.into() };
        self.add(canvas, w * scale, h * scale, Body::Picture(body));
    }

    pub fn add_link(&mut self, canvas: &mut Canvas, url: &str) {
        let body = Link { url: url.into(), title: String::new() };
        self.add(canvas, 320.0, 64.0, Body::Link(body));
    }

    pub fn undo(&mut self, canvas: &mut Canvas) {
        self.cancel(canvas);
        self.finish_text(canvas);
        let there: HashSet<Id> = canvas.items().map(|item| item.id).collect();
        if let Some(ids) = canvas.undo() {
            self.after_history(canvas, ids, &there);
        }
    }

    pub fn redo(&mut self, canvas: &mut Canvas) {
        self.cancel(canvas);
        self.finish_text(canvas);
        let there: HashSet<Id> = canvas.items().map(|item| item.id).collect();
        if let Some(ids) = canvas.redo() {
            self.after_history(canvas, ids, &there);
        }
    }

    /// `there`: what was on the board before.
    fn after_history(&mut self, canvas: &Canvas, ids: Vec<Id>, there: &HashSet<Id>) {
        let known: HashSet<Id> = ids.iter().copied().collect();
        // Only the outermost, not each member of a group.
        let outer = |id: &Id| {
            let item = canvas.get(*id);
            item.is_some_and(|item| item.parent.is_none_or(|parent| !known.contains(&parent)))
        };
        // What was selected stays so: lines and nodes further on changed only because of it. If it
        // is gone, what came back is selected, and lines only if there is nothing else. If things
        // only went away, the rest changed because of them.
        let back = ids.iter().any(|id| !there.contains(id));
        let gone = ids.iter().any(|id| canvas.get(*id).is_none());
        self.selected.retain(|id| known.contains(id) && canvas.get(*id).is_some());
        if self.selected.is_empty() && (back || !gone) {
            self.selected = ids.iter().copied().filter(outer).filter(|id| !back || !there.contains(id)).collect();
            let line = |id: &Id| canvas.get(*id).is_some_and(|item| matches!(item.body, Body::Connector(_)));
            if !self.selected.iter().all(line) {
                self.selected.retain(|id| !line(id));
            }
        }
        self.inside = None;
        self.check(canvas);
    }

    pub fn select_all(&mut self, canvas: &Canvas) {
        self.inside = None;
        self.selected =
            canvas.items().filter(|item| item.parent.is_none()).map(|item| item.id).collect();
    }

    pub fn delete(&mut self, canvas: &mut Canvas) {
        edit::delete(canvas, &self.selected);
        self.check(canvas);
    }

    pub fn duplicate(&mut self, canvas: &mut Canvas, by: Point) {
        let all = edit::with_lines(canvas, &self.selected);
        if let Some(items) = edit::copied(&edit::copy(canvas, &all)) {
            self.selected = edit::paste(canvas, items, by);
        }
    }

    pub fn copy(&mut self, canvas: &Canvas) -> Option<String> {
        self.pasted = 0;
        (!self.selected.is_empty()).then(|| edit::copy(canvas, &edit::with_lines(canvas, &self.selected)))
    }

    /// Our own items land beside where they were, or in the middle if that is not on the screen.
    /// Any other text becomes free text.
    pub fn paste(&mut self, canvas: &mut Canvas, text: &str) {
        self.finish_text(canvas);
        if let Some(items) = edit::copied(text) {
            let Some(rect) = items.iter().map(|item| item.rect).reduce(Rect::union) else { return };
            self.pasted += 1;
            let mut by = pt(1.0, 1.0) * (20.0 * self.pasted as f32);
            if !self.visible().contains(rect.moved(by).center()) {
                by = self.visible().center() - rect.center();
            }
            self.selected = edit::paste(canvas, items, by);
            return;
        }
        if text.trim().is_empty() {
            return;
        }
        if let Some(url) = crate::address(text.trim()) {
            self.add_link(canvas, &url);
            return;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let long = text.chars().count() > 60;
        let free = FreeText { text: Text::new(&text, 0), look: self.defaults.text, wraps: long };
        let mut item = Item::new(self.place(480.0, 10.0), Body::Text(free));
        self.fit(&mut item);
        let center = self.visible().center();
        item.rect.x = center.x - item.rect.w / 2.0;
        item.rect.y = center.y - item.rect.h / 2.0;
        self.selected = vec![item.id];
        edit::step(canvas, |canvas| canvas.put(item));
    }

    /// Changes how the selection looks, and how the next new thing will. See `edit::set_look`.
    pub fn set_look(&mut self, canvas: &mut Canvas, name: &str, value: &str) {
        if self.look_more(canvas, name, value) {
            return;
        }
        let ids = canvas.with_children(self.selected.iter().copied());
        let ids: Vec<Id> = ids
            .into_iter()
            .filter(|id| canvas.get(*id).is_some_and(|item| !item.locked))
            .collect();
        let mut seen: Vec<Item> = Vec::new();
        edit::step(canvas, |canvas| {
            for id in ids {
                let Some(mut item) = canvas.get(id).map(|item| (**item).clone()) else { continue };
                if edit::set_look(&mut item, name, value) {
                    self.fit(&mut item);
                    seen.push(item.clone());
                    canvas.put(item);
                }
            }
        });
        for item in seen {
            match item.body {
                Body::Shape(shape) => {
                    self.defaults.shape = Shape { text: Text::default(), ..shape };
                }
                Body::Text(free) => self.defaults.text = free.look,
                Body::Pen(pen) if pen.marker => self.defaults.marker = (pen.color, pen.width),
                Body::Pen(pen) => self.defaults.pen = (pen.color, pen.width),
                Body::Note(note) => self.defaults.note = note.fill,
                Body::Connector(line) => {
                    self.defaults.connector.line = line.line;
                    self.defaults.connector.look = line.look;
                }
                _ => {}
            }
        }
        if self.selected.is_empty() {
            if name == "stroke" && matches!(self.tool, Tool::Pen | Tool::Marker) {
                self.defaults.any_ink[usize::from(self.tool == Tool::Marker)] = value == "random";
            }
            let color = Color::from_name(value);
            let width = value.parse::<f32>().ok().map(|n| n.clamp(0.5, 200.0));
            let marker = self.tool == Tool::Marker;
            let pen = if marker { &mut self.defaults.marker } else { &mut self.defaults.pen };
            if matches!(self.tool, Tool::Pen | Tool::Marker) {
                match name {
                    "stroke" => pen.0 = color.unwrap_or(pen.0),
                    "stroke-width" => pen.1 = width.unwrap_or(pen.1),
                    _ => {}
                }
            }
        }
    }

    pub fn set_tool(&mut self, canvas: &mut Canvas, tool: Tool) {
        self.cancel(canvas);
        self.finish_text(canvas);
        self.tool = tool;
        if tool != Tool::Select {
            self.selected.clear();
        }
    }

    /// Things that a menu, a button or a key does. False if there is no such thing.
    pub fn command(&mut self, canvas: &mut Canvas, name: &str) -> bool {
        use edit::Side::*;
        let ids = self.selected.clone();
        let step = match name {
            "left" => Some(pt(-1.0, 0.0)),
            "right" => Some(pt(1.0, 0.0)),
            "up" => Some(pt(0.0, -1.0)),
            "down" => Some(pt(0.0, 1.0)),
            _ => None,
        };
        if let Some(step) = step {
            edit::shift(canvas, &ids, step);
            return true;
        }
        match name {
            "undo" => self.undo(canvas),
            "redo" => self.redo(canvas),
            "delete" => self.delete(canvas),
            "duplicate" => self.duplicate(canvas, pt(20.0, 20.0)),
            "select-all" => self.select_all(canvas),
            "group" => {
                if let Some(group) = edit::group(canvas, &ids) {
                    self.selected = vec![group];
                }
            }
            "ungroup" => {
                self.selected = edit::ungroup(canvas, &ids);
                self.inside = None;
            }
            "lock" => {
                let on = self.all_free(canvas);
                edit::lock(canvas, &ids, on);
            }
            "front" => edit::layer(canvas, &ids, Layer::Front),
            "forward" => edit::layer(canvas, &ids, Layer::Forward),
            "backward" => edit::layer(canvas, &ids, Layer::Backward),
            "back" => edit::layer(canvas, &ids, Layer::Back),
            "align-left" => edit::align(canvas, &ids, Left),
            "align-center" => edit::align(canvas, &ids, Center),
            "align-right" => edit::align(canvas, &ids, Right),
            "align-top" => edit::align(canvas, &ids, Top),
            "align-middle" => edit::align(canvas, &ids, Middle),
            "align-bottom" => edit::align(canvas, &ids, Bottom),
            "distribute-across" => edit::distribute(canvas, &ids, false),
            "distribute-down" => edit::distribute(canvas, &ids, true),
            "zoom-in" => self.zoom_by(1.25),
            "zoom-out" => self.zoom_by(0.8),
            "zoom-full" => self.zoom_by(1.0 / self.view.zoom),
            "show-all" => self.show_all(canvas),
            "show-selection" => {
                if let Some((rect, turn)) = self.frame(canvas) {
                    self.show(rect.turned(turn));
                }
            }
            _ => return self.command_more(canvas, name),
        }
        true
    }

    /// A key while no text is open. `text` is what Slint calls the key; named keys come as
    /// "escape", "enter", "delete" and "left" to "down". False: not ours.
    pub fn key(&mut self, canvas: &mut Canvas, text: &str, keys: Keys) -> bool {
        let lower = text.to_lowercase();
        let Keys { shift, control, alt } = keys;
        if self.key_node(canvas, &lower, keys) || self.key_more(canvas, &lower, keys) {
            return true;
        }
        if alt {
            return false;
        }
        if control {
            let name = match (lower.as_str(), shift) {
                ("z", false) => "undo",
                ("z", true) | ("y", _) => "redo",
                ("a", _) => "select-all",
                ("d", _) => "duplicate",
                ("g", false) => "group",
                ("g", true) => "ungroup",
                ("l", true) => "lock",
                ("]" | "}", true) => "front",
                ("]", false) => "forward",
                ("[" | "{", true) => "back",
                ("[", false) => "backward",
                ("=" | "+", _) => "zoom-in",
                ("-" | "_", _) => "zoom-out",
                ("0" | ")", _) => "zoom-full",
                _ => return false,
            };
            return self.command(canvas, name);
        }
        match lower.as_str() {
            "escape" => {
                if self.cancel(canvas) {
                } else if self.tool != Tool::Select {
                    self.tool = Tool::Select;
                } else if let Some(group) = self.inside.take() {
                    self.selected = vec![group];
                } else {
                    self.selected.clear();
                }
                return true;
            }
            "enter" => {
                if let [one] = self.selected[..] {
                    self.edit(canvas, one);
                }
                return true;
            }
            "left" | "right" | "up" | "down" => {
                let times = if shift { 10 } else { 1 };
                let ids = self.selected.clone();
                let way = match lower.as_str() {
                    "left" => pt(-1.0, 0.0),
                    "right" => pt(1.0, 0.0),
                    "up" => pt(0.0, -1.0),
                    _ => pt(0.0, 1.0),
                };
                if ids.is_empty() {
                    self.pan(way * -60.0);
                } else {
                    edit::shift(canvas, &ids, way * times as f32);
                }
                return true;
            }
            "delete" => return self.command(canvas, "delete"),
            // Shift and 1 or 2, which other keyboards write differently.
            "!" => return self.command(canvas, "show-all"),
            "@" | "\"" => return self.command(canvas, "show-selection"),
            _ => {}
        }
        let next = match self.tool {
            Tool::Shape(Form::Rect) => Form::Ellipse,
            Tool::Shape(Form::Ellipse) => Form::Diamond,
            Tool::Shape(Form::Diamond) => Form::Triangle,
            Tool::Shape(Form::Triangle) => Form::Rounded,
            Tool::Shape(Form::Rounded) => Form::Rect,
            _ => self.defaults.shape.form,
        };
        let tool = match (lower.as_str(), shift) {
            ("v", false) => Tool::Select,
            ("h", false) => Tool::Hand,
            ("s", _) => Tool::Shape(next),
            ("p", false) => Tool::Pen,
            ("p", true) => Tool::Marker,
            ("e", false) => Tool::Eraser,
            ("t", false) => Tool::Text,
            ("n", false) => Tool::Note,
            _ => return false,
        };
        self.set_tool(canvas, tool);
        true
    }

    // ---- what is drawn over the board ----

    pub fn overlay(&self, canvas: &Canvas) -> Vec<Overlay> {
        let mut out: Vec<Overlay> = Vec::new();
        // With several items, each one shows its own box inside the common one.
        if self.selected.len() > 1 && self.selected.len() <= 200 {
            let mut boxes = Path::default();
            let lines = |item: &&std::rc::Rc<Item>| !matches!(item.body, Body::Connector(_));
            for item in self.selected.iter().filter_map(|id| canvas.get(*id)).filter(lines) {
                let center = item.rect.center();
                boxes.append(Path::rect(item.rect).map(|p| p.turned(center, item.turn)));
            }
            out.push(Overlay::guide(boxes));
        }
        out.extend(self.guides.iter().cloned().map(|path| Overlay {
            stroke: Color(2),
            ..Overlay::guide(path)
        }));
        match &self.gesture {
            Gesture::Marquee { to, .. } => {
                let path = Path::rect(Rect::span(self.from.1, *to));
                out.push(Overlay { fill: Color(7), see_through: true, ..Overlay::guide(path) });
            }
            Gesture::Draw { dots, marker } => {
                let (stroke, width) = self.ink(*marker);
                let dot = |p: &Point| Dot { x: p.x, y: p.y, force: 0.5 };
                let pen = Pen {
                    dots: dots.iter().map(dot).collect(),
                    color: stroke,
                    width,
                    marker: *marker,
                };
                out.push(Overlay {
                    path: pen_path(&pen),
                    stroke,
                    fill: Color::NONE,
                    width,
                    scaled: true,
                    see_through: *marker,
                });
            }
            _ => {}
        }
        self.overlay_more(canvas, &mut out);
        self.overlay_nodes(canvas, &mut out);
        out
    }
}

/// How far above the box the knob for turning is, in pixels.
/// Beyond the dot for lines: see join.rs.
pub const TURN_KNOB: f32 = 34.0;

fn empty_line() -> Block {
    let mut block = Block::new(Kind::P, Text::default());
    edit::name_blocks(std::slice::from_mut(&mut block));
    block
}

/// Whether other things snap to it. Lines do not, and neither does what is inside of a group.
fn offers_lines(canvas: &Canvas, item: &Item) -> bool {
    let held = item.parent.and_then(|id| canvas.get(id));
    !matches!(item.body, Body::Connector(_) | Body::Pen(_))
        && !item.hidden()
        && held.is_none_or(|parent| matches!(parent.body, Body::Frame(_)))
}

/// The smallest step that puts one of `mine` on one of `others`.
fn nearest(mine: &[f32], others: &[f32], near: f32) -> Option<f32> {
    others
        .iter()
        .flat_map(|other| mine.iter().map(move |own| other - own))
        .filter(|d| d.abs() <= near)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
}

/// `turn` is the new angle for one item, and what is added for several.
fn turn_items(canvas: &mut Canvas, items: &[Item], center: Point, turn: f32) {
    let tidy = |turn: f32| {
        let turn = turn.rem_euclid(360.0);
        if turn >= 359.995 { 0.0 } else { turn }
    };
    if let [one] = items {
        canvas.put(Item { turn: tidy(turn), ..one.clone() });
        return;
    }
    for item in items {
        let mut item = item.clone();
        // A group or connector follows from others and is never turned itself.
        if !matches!(item.body, Body::Group(_) | Body::Connector(_) | Body::MindMap(_)) {
            let to = item.rect.center().turned(center, turn);
            item.rect = item.rect.moved(to - item.rect.center());
            item.turn = tidy(item.turn + turn);
        }
        canvas.put(item);
    }
}
