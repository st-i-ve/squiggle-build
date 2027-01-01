//! Nodes: boxes with settings of their own and sockets at their sides. A line from a socket on
//! the right of one to a socket on the left of another carries a value, so that a change in one
//! node shows in everything that comes after it.
//!
//! What there is stands in `KINDS`: a new kind needs an entry there and a branch in `Work::make`.
//! The numbers of sockets are in the page files, so they never change: 1 to 99 take a value in,
//! 101 and up give one out.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::connector::Pt;
use super::{Body, Canvas, Color, Id, Item, Point, Rect, pt};
use crate::day::Day;
use crate::meta::{PropKind, clean_value};

/// The bar with the name.
pub const HEAD: f32 = 34.0;
/// One line of settings.
pub const ROW: f32 = 28.0;
const TOP: f32 = 6.0;
const FOOT: f32 = 8.0;
/// Between the sides and what is in the node.
pub const PAD: f32 = 12.0;
/// Between the edge of a box to write in and its text.
const INSET: f32 = 8.0;
/// The line that shows a result is higher.
const SHOWN: f32 = 52.0;
pub const WIDE: f32 = 220.0;
pub const LEAST_WIDE: f32 = 150.0;
/// How far a socket reaches out of its side.
pub const SOCKET: f32 = 5.5;
/// Sockets with this number or a higher one give a value out.
const OUT: u8 = 101;

/// What a socket carries. Any value fits into any socket; this is for the colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Any,
    Number,
    Words,
    Yes,
    Date,
}

impl Sort {
    pub fn color(self) -> Color {
        Color(match self {
            Sort::Any => 1,
            Sort::Number => 5,
            Sort::Words => 7,
            Sort::Yes => 8,
            Sort::Date => 3,
        })
    }
}

/// What a line of a node shows, and how it is changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    /// Only a socket, in the bar with the name.
    Head,
    /// A socket with its name and what goes through it.
    Socket,
    Number,
    Words,
    /// Text of any length. Always the last line.
    Long,
    Date,
    Tick,
    Choice(&'static [(&'static str, &'static str)]),
    /// The value itself, large.
    Show,
}

#[derive(Debug, PartialEq)]
pub struct Row {
    /// Its name in the page file.
    pub id: &'static str,
    pub label: &'static str,
    pub field: Field,
    /// 0: no socket.
    pub port: u8,
    pub sort: Sort,
    /// The socket takes any number of lines.
    pub many: bool,
    /// What stands there in a new node.
    pub first: &'static str,
}

#[derive(Debug, PartialEq)]
pub struct Kind {
    pub name: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub group: &'static str,
    pub color: Color,
    pub rows: &'static [Row],
}

const fn row(id: &'static str, label: &'static str, field: Field, port: u8, sort: Sort) -> Row {
    Row { id, label, field, port, sort, many: false, first: "" }
}

const fn many(row: Row) -> Row {
    Row { many: true, ..row }
}

const fn first(row: Row, first: &'static str) -> Row {
    Row { first, ..row }
}

const STATES: Field =
    Field::Choice(&[("", "None"), ("todo", "To do"), ("doing", "Doing"), ("done", "Done")]);
const MATHS: Field = Field::Choice(&[
    ("add", "Add"),
    ("subtract", "Subtract"),
    ("multiply", "Multiply"),
    ("divide", "Divide"),
    ("percent", "Percent of"),
    ("power", "Power"),
    ("rest", "Remainder"),
    ("least", "Smaller one"),
    ("most", "Larger one"),
]);
const TOTALS: Field = Field::Choice(&[
    ("sum", "Sum"),
    ("mean", "Average"),
    ("least", "Smallest"),
    ("most", "Largest"),
    ("count", "How many"),
    ("done", "Share that is done"),
]);
const TESTS: Field = Field::Choice(&[
    ("more", "Is more than"),
    ("less", "Is less than"),
    ("same", "Is the same as"),
    ("other", "Is not the same as"),
    ("has", "Contains"),
]);

pub static KINDS: [Kind; 11] = [
    Kind {
        name: "idea",
        label: "Idea",
        about: "A thought with a note and a state",
        group: "Plan",
        color: Color(7),
        rows: &[
            many(row("from", "From", Field::Head, 1, Sort::Any)),
            row("to", "To", Field::Head, 101, Sort::Any),
            row("state", "State", STATES, 0, Sort::Any),
            row("note", "Note", Field::Long, 0, Sort::Words),
        ],
    },
    Kind {
        name: "task",
        label: "Task",
        about: "Waits until everything before it is done",
        group: "Plan",
        color: Color(8),
        rows: &[
            many(row("after", "After", Field::Head, 1, Sort::Yes)),
            row("ready", "Done", Field::Head, 101, Sort::Yes),
            row("done", "Done", Field::Tick, 0, Sort::Yes),
            row("who", "Who", Field::Words, 0, Sort::Words),
            row("due", "Due", Field::Date, 2, Sort::Date),
        ],
    },
    Kind {
        name: "result",
        label: "Result",
        about: "Shows large what comes in",
        group: "Plan",
        color: Color(1),
        rows: &[row("value", "Value", Field::Show, 1, Sort::Any)],
    },
    Kind {
        name: "number",
        label: "Number",
        about: "Type it, or pull it to the side",
        group: "Values",
        color: Color(5),
        rows: &[first(row("value", "Value", Field::Number, 101, Sort::Number), "1")],
    },
    Kind {
        name: "text",
        label: "Text",
        about: "Words to use in other nodes",
        group: "Values",
        color: Color(7),
        rows: &[row("value", "Text", Field::Long, 101, Sort::Words)],
    },
    Kind {
        name: "date",
        label: "Date",
        about: "A day, to count from or to",
        group: "Values",
        color: Color(3),
        rows: &[row("value", "Day", Field::Date, 101, Sort::Date)],
    },
    Kind {
        name: "math",
        label: "Math",
        about: "Works something out from two values",
        group: "Work out",
        color: Color(6),
        rows: &[
            row("out", "Result", Field::Socket, 101, Sort::Number),
            row("op", "", MATHS, 0, Sort::Any),
            first(row("a", "A", Field::Number, 1, Sort::Number), "0"),
            first(row("b", "B", Field::Number, 2, Sort::Number), "0"),
        ],
    },
    Kind {
        name: "total",
        label: "Total",
        about: "Any number of values into one",
        group: "Work out",
        color: Color(6),
        rows: &[
            row("out", "Result", Field::Socket, 101, Sort::Number),
            row("op", "", TOTALS, 0, Sort::Any),
            many(row("in", "Values", Field::Socket, 1, Sort::Any)),
        ],
    },
    Kind {
        name: "compare",
        label: "Compare",
        about: "Yes or no",
        group: "Work out",
        color: Color(2),
        rows: &[
            row("out", "Answer", Field::Socket, 101, Sort::Yes),
            row("op", "", TESTS, 0, Sort::Any),
            row("a", "A", Field::Words, 1, Sort::Any),
            row("b", "B", Field::Words, 2, Sort::Any),
        ],
    },
    Kind {
        name: "if",
        label: "If",
        about: "One value for yes, another for no",
        group: "Work out",
        color: Color(2),
        rows: &[
            row("out", "Result", Field::Socket, 101, Sort::Any),
            row("if", "If", Field::Tick, 1, Sort::Yes),
            row("yes", "Then", Field::Words, 2, Sort::Any),
            row("no", "Else", Field::Words, 3, Sort::Any),
        ],
    },
    Kind {
        name: "join",
        label: "Join text",
        about: "Texts one after the other, from the top",
        group: "Work out",
        color: Color(4),
        rows: &[
            row("out", "Text", Field::Socket, 101, Sort::Words),
            many(row("in", "Texts", Field::Socket, 1, Sort::Words)),
            first(row("between", "Between", Field::Words, 0, Sort::Words), ", "),
        ],
    },
];

pub fn kind_named(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.name == name)
}

pub fn is_out(port: u8) -> bool {
    port >= OUT
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeBox {
    /// A name in `KINDS`, or one from something newer than this.
    pub kind: String,
    /// "": the name of its kind.
    pub title: String,
    pub color: Color,
    /// By the names of the rows, only what was set.
    pub values: BTreeMap<String, String>,
    pub folded: bool,
    /// Lets through what comes in first, as if it was not there.
    pub muted: bool,
    /// What `refresh` worked out: by the names of the rows, what comes in or goes out there, and
    /// under `STATE` what is to be said about the whole node.
    pub shown: BTreeMap<String, String>,
}

/// See `NodeBox::shown`.
pub const STATE: &str = "!";
const CIRCLE: &str = "Goes in a circle";
pub const WAITS: &str = "Waiting";

/// A part of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Port(u8),
    Fold,
    Title,
    /// A line, by its place in the kind's rows.
    Row(usize),
    /// Nothing to change here.
    Rest,
}

impl NodeBox {
    pub fn new(kind: &'static Kind) -> NodeBox {
        NodeBox { kind: kind.name.into(), color: kind.color, ..NodeBox::default() }
    }

    pub fn def(&self) -> Option<&'static Kind> {
        kind_named(&self.kind)
    }

    pub fn rows(&self) -> &'static [Row] {
        self.def().map_or(&[], |kind| kind.rows)
    }

    /// What is set in a row, or what a new node has there.
    pub fn value(&self, row: &Row) -> &str {
        match (self.values.get(row.id), row.field) {
            (Some(value), Field::Choice(all)) if all.iter().any(|(name, _)| name == value) => value,
            (Some(value), field) if !matches!(field, Field::Choice(_)) => value,
            (_, Field::Choice(all)) => all[0].0,
            _ => row.first,
        }
    }

    pub fn set(&mut self, row: &Row, value: &str) {
        if value == row.first && !matches!(row.field, Field::Choice(_)) {
            self.values.remove(row.id);
        } else {
            self.values.insert(row.id.into(), value.into());
        }
    }

    /// What the bar says.
    pub fn name(&self) -> &str {
        if !self.title.is_empty() {
            return &self.title;
        }
        let Some(kind) = self.def() else { return "Something from a newer version" };
        // What it does says more than that it does something.
        let op = kind.rows.iter().find(|row| row.id == "op").map(|row| self.said(row));
        op.unwrap_or(kind.label)
    }

    /// The words for the option that is chosen in a row.
    pub fn said(&self, row: &Row) -> &'static str {
        let Field::Choice(all) = row.field else { return "" };
        let now = self.value(row);
        all.iter().find(|(name, _)| *name == now).map_or("", |(_, label)| label)
    }

    /// Everything someone wrote in it, for the search and the clipboard.
    pub fn words(&self) -> String {
        let written = self.rows().iter().filter(|row| {
            matches!(row.field, Field::Words | Field::Long | Field::Number | Field::Date)
        });
        let values = written.filter_map(|row| self.values.get(row.id));
        let all = std::iter::once(self.name()).chain(values.map(String::as_str));
        all.filter(|text| !text.trim().is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// Whether a line comes into this row, so that its own setting does not count.
    pub fn fed(&self, row: &Row) -> bool {
        row.port != 0 && !is_out(row.port) && self.shown.contains_key(row.id)
    }

    pub fn is_done(&self) -> bool {
        self.values.get("done").or(self.values.get("state")).is_some_and(|v| v == "yes" || v == "done")
    }
}

// ---- where things are ----

/// The rows below the bar with their place from the top left corner of a node of this size.
pub fn places(node: &NodeBox, w: f32, h: f32) -> Vec<(usize, Rect)> {
    let mut out = Vec::new();
    if node.folded {
        return out;
    }
    let mut y = HEAD + TOP;
    for (i, row) in node.rows().iter().enumerate() {
        let high = match row.field {
            Field::Head => continue,
            Field::Show => SHOWN,
            Field::Long => (h - y - FOOT).max(ROW),
            _ => ROW,
        };
        out.push((i, Rect::new(PAD, y, (w - 2.0 * PAD).max(1.0), high)));
        y += high;
    }
    out
}

/// How high the node has to be. `long` is the height of the text in its last row.
pub fn height(node: &NodeBox, long: f32) -> f32 {
    let rows = places(node, WIDE, 0.0);
    let Some((last, place)) = rows.last() else { return HEAD };
    let more = if node.rows()[*last].field == Field::Long { (long + 16.0).max(ROW) - ROW } else { 0.0 };
    place.bottom() + more + FOOT
}

/// Where the value of a row stands and is written, inside the row's place.
pub fn value_area(row: &Row, place: Rect) -> Rect {
    match row.field {
        Field::Long => Rect::new(place.x, place.y + 3.0, place.w, (place.h - 6.0).max(1.0)),
        _ if row.label.is_empty() => Rect::new(place.x, place.y + 2.0, place.w, place.h - 4.0),
        _ => {
            let x = place.x + (place.w * 0.4).min(84.0);
            Rect::new(x, place.y + 2.0, (place.right() - x).max(1.0), place.h - 4.0)
        }
    }
}

/// Where the letters of a value stand, for painting them and for the field to write them in.
pub fn text_area(row: &Row, place: Rect) -> Rect {
    let area = value_area(row, place);
    let (x, y) = if row.field == Field::Long { (INSET, 5.0) } else { (INSET, 0.0) };
    // What cannot be written in has no box around it.
    let x = if matches!(row.field, Field::Socket | Field::Show) { 0.0 } else { x };
    Rect::new(area.x + x, area.y + y, (area.w - 2.0 * x).max(1.0), (area.h - 2.0 * y).max(1.0))
}

/// How wide the lines of a long text are in a node of this width.
pub fn long_width(w: f32) -> f32 {
    (w - 2.0 * PAD - 2.0 * INSET).max(1.0)
}

/// Where the name stands in the bar.
pub fn title_area(w: f32) -> Rect {
    Rect::new(30.0, 7.0, (w - 30.0 - PAD).max(1.0), 20.0)
}

/// The middle of a socket, from the top left corner. `None` if this kind has no such socket.
pub fn port_place(node: &NodeBox, port: u8, w: f32, h: f32) -> Option<Point> {
    let at = node.rows().iter().position(|row| row.port == port && port != 0)?;
    let x = if is_out(port) { w } else { 0.0 };
    let place = places(node, w, h).into_iter().find(|(i, _)| *i == at).map(|(_, place)| place);
    // Folded away, all of them are at the bar.
    let y = place.map_or(HEAD / 2.0, |place| place.y + place.h.min(ROW) / 2.0);
    Some(pt(x, y))
}

/// The same in parts of the box, for connectors.
pub fn port_part(node: &NodeBox, port: u8, rect: Rect) -> Option<Pt> {
    let p = port_place(node, port, rect.w, rect.h)?;
    Some((p.x / rect.w.max(1.0), p.y / rect.h.max(1.0)))
}

/// Which socket is at a point of the board or nearest to it. `out`: only those that give, or
/// only those that take.
pub fn port_near(item: &Item, p: Point, reach: f32, out: Option<bool>) -> Option<u8> {
    let Body::Node(node) = &item.body else { return None };
    let p = p - pt(item.rect.x, item.rect.y);
    let mut best: Option<(f32, u8)> = None;
    for row in node.rows().iter().filter(|row| row.port != 0) {
        if out.is_some_and(|out| out != is_out(row.port)) {
            continue;
        }
        let Some(at) = port_place(node, row.port, item.rect.w, item.rect.h) else { continue };
        let away = (at - p).len();
        if away <= reach && best.is_none_or(|(least, _)| away < least) {
            best = Some((away, row.port));
        }
    }
    best.map(|(_, port)| port)
}

/// The part of a node at a point of the board. `slack` is how far beside a socket still counts.
pub fn spot_at(item: &Item, p: Point, slack: f32) -> Option<Spot> {
    let Body::Node(node) = &item.body else { return None };
    if let Some(port) = port_near(item, p, SOCKET + slack, None) {
        return Some(Spot::Port(port));
    }
    if !item.rect.contains(p) {
        return None;
    }
    let p = p - pt(item.rect.x, item.rect.y);
    if p.y < HEAD {
        return Some(if p.x < 28.0 { Spot::Fold } else { Spot::Title });
    }
    let rows = places(node, item.rect.w, item.rect.h);
    let found = rows.into_iter().find(|(_, place)| place.contains(p));
    Some(match found {
        Some((i, place)) => {
            let row = &node.rows()[i];
            let fixed = matches!(row.field, Field::Socket | Field::Show | Field::Head) || node.fed(row);
            // Only the value can be changed. By its name the node can be moved.
            let on = matches!(row.field, Field::Tick) || value_area(row, place).contains(p);
            if fixed || !on { Spot::Rest } else { Spot::Row(i) }
        }
        None => Spot::Rest,
    })
}

pub fn sort_of(node: &NodeBox, port: u8) -> Sort {
    node.rows().iter().find(|row| row.port == port).map_or(Sort::Any, |row| row.sort)
}

pub fn takes_many(node: &NodeBox, port: u8) -> bool {
    node.rows().iter().any(|row| row.port == port && row.many)
}

/// The socket of a kind that a line of this sort would rather go to. `out`: one that gives.
pub fn best_port(kind: &Kind, sort: Sort, out: bool) -> Option<u8> {
    let of = |row: &&Row| row.port != 0 && is_out(row.port) == out;
    let same = kind.rows.iter().filter(of).find(|row| row.sort == sort);
    same.or(kind.rows.iter().find(of)).map(|row| row.port)
}

// ---- values ----

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nothing,
    Number(f64),
    Words(String),
    Yes(bool),
    Day(Day),
}

/// `1200`, `1 200`, `1,200.5` and `3,5` are numbers.
pub fn read_number(text: &str) -> Option<f64> {
    let plain: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let digits = plain.trim_end_matches('%');
    if !digits.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let thousands = |text: &str| {
        let mut parts = text.trim_start_matches('-').split(',');
        let first = parts.next().is_some_and(|part| (1..=3).contains(&part.len()) && part != "0");
        first && text.contains(',') && parts.all(|part| part.len() == 3)
    };
    let (whole, _) = digits.split_once('.').unwrap_or((digits, ""));
    let clean = if thousands(whole) {
        digits.replace(',', "")
    } else if !digits.contains('.') {
        digits.replacen(',', ".", 1)
    } else {
        digits.to_string()
    };
    clean.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// What was typed into a date: also "today" and "tomorrow". The form of page files, or `None`.
pub fn read_day(text: &str) -> Option<Day> {
    let now = || {
        let today = crate::database::today();
        Day::new(today / 10_000, today / 100 % 100, today % 100)
    };
    match text.trim().to_lowercase().as_str() {
        "today" => now(),
        "tomorrow" => now().map(|day| day.plus(1)),
        "yesterday" => now().map(|day| day.plus(-1)),
        typed => Day::parse(&clean_value(PropKind::Date, typed)?),
    }
}

fn write_day(day: Day) -> String {
    format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
}

/// At most four decimals, and none that say nothing.
pub fn write_number(number: f64) -> String {
    if number != 0.0 && number.abs() < 0.0001 || number.abs() >= 1e15 {
        return format!("{number:e}");
    }
    let text = format!("{number:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

impl Value {
    /// The value that a text stands for.
    pub fn read(text: &str) -> Value {
        let text = text.trim();
        if text.is_empty() {
            return Value::Nothing;
        }
        match text.to_lowercase().as_str() {
            "yes" => return Value::Yes(true),
            "no" => return Value::Yes(false),
            _ => {}
        }
        if let Some(day) = Day::parse(text) {
            return Value::Day(day);
        }
        read_number(text).map_or_else(|| Value::Words(text.into()), Value::Number)
    }

    pub fn show(&self) -> String {
        match self {
            Value::Nothing => String::new(),
            Value::Number(number) => write_number(*number),
            Value::Words(text) => text.clone(),
            Value::Yes(yes) => if *yes { "Yes" } else { "No" }.into(),
            Value::Day(day) => day.short(),
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Number(number) => Some(*number),
            Value::Yes(yes) => Some(f64::from(u8::from(*yes))),
            Value::Words(text) => read_number(text),
            Value::Day(_) | Value::Nothing => None,
        }
    }

    pub fn yes(&self) -> bool {
        match self {
            Value::Nothing => false,
            Value::Yes(yes) => *yes,
            Value::Number(number) => *number != 0.0,
            Value::Words(_) | Value::Day(_) => true,
        }
    }
}

/// Where a line comes from: an item and its socket, 0 for things that are no nodes.
type Source = (Id, u8);

/// Works out what every node gives.
struct Work<'a> {
    canvas: &'a Canvas,
    /// What comes into each socket, from the top of the board down.
    into: HashMap<(Id, u8), Vec<Source>>,
    done: HashMap<Id, Value>,
    /// Being worked out right now: meeting one of these again is a circle.
    open: Vec<Id>,
    circles: HashSet<Id>,
}

impl<'a> Work<'a> {
    fn new(canvas: &'a Canvas) -> Work<'a> {
        let mut into: HashMap<(Id, u8), Vec<Source>> = HashMap::new();
        for item in canvas.items() {
            let Body::Connector(line) = &item.body else { continue };
            let (Some(from), Some(to)) = (line.from.item, line.to.item) else { continue };
            if line.to.port != 0 && !is_out(line.to.port) {
                into.entry((to, line.to.port)).or_default().push((from, line.from.port));
            }
        }
        for sources in into.values_mut() {
            sources.sort_by(|a, b| {
                let place = |id: Id| canvas.get(id).map_or((0.0, 0.0), |item| (item.rect.y, item.rect.x));
                let (a, b) = (place(a.0), place(b.0));
                a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
            });
        }
        Work { canvas, into, done: HashMap::new(), open: Vec::new(), circles: HashSet::new() }
    }

    fn all_into(&mut self, id: Id, port: u8) -> Vec<Value> {
        let sources = self.into.get(&(id, port)).cloned().unwrap_or_default();
        sources.into_iter().map(|(from, _)| self.of(from)).collect()
    }

    /// What an item gives. Boxes, notes and links that are no nodes give what is written on them.
    fn of(&mut self, id: Id) -> Value {
        if let Some(value) = self.done.get(&id) {
            return value.clone();
        }
        let Some(item) = self.canvas.get(id) else { return Value::Nothing };
        let node = match &item.body {
            Body::Node(node) => node,
            Body::Note(note) => return Value::read(&super::edit::note_text(&note.blocks)),
            Body::Link(link) => return Value::read(if link.title.is_empty() { &link.url } else { &link.title }),
            Body::Frame(frame) => return Value::read(&frame.title),
            _ => return item.text().map_or(Value::Nothing, |text| Value::read(text.as_str())),
        };
        if let Some(at) = self.open.iter().position(|open| *open == id) {
            self.circles.extend(self.open[at..].iter().copied());
            return Value::Nothing;
        }
        // A longer chain that is worked out from its end would need too deep a stack.
        if self.open.len() > 400 {
            return Value::Nothing;
        }
        self.open.push(id);
        let value = self.make(id, node);
        self.open.pop();
        self.done.insert(id, value.clone());
        value
    }

    /// The value of a row: what comes in there, or what is set in it.
    fn get(&mut self, id: Id, node: &NodeBox, name: &str) -> Value {
        let Some(row) = node.rows().iter().find(|row| row.id == name) else { return Value::Nothing };
        if row.port != 0 && !is_out(row.port) && self.into.contains_key(&(id, row.port)) {
            return self.all_into(id, row.port).into_iter().next().unwrap_or(Value::Nothing);
        }
        match row.field {
            Field::Number => read_number(node.value(row)).map_or(Value::Nothing, Value::Number),
            Field::Tick => Value::Yes(node.value(row) == "yes"),
            Field::Date => read_day(node.value(row)).map_or(Value::Nothing, Value::Day),
            _ => Value::read(node.value(row)),
        }
    }

    fn make(&mut self, id: Id, node: &NodeBox) -> Value {
        if node.muted {
            let first = node.rows().iter().find(|row| {
                row.port != 0 && !is_out(row.port) && self.into.contains_key(&(id, row.port))
            });
            return first.map_or(Value::Nothing, |row| self.get(id, node, row.id));
        }
        let op = node.rows().iter().find(|row| row.id == "op").map_or("", |row| node.value(row));
        match node.kind.as_str() {
            "idea" => {
                // Gives its state if it has one, so that ideas can be counted like tasks.
                let state = node.values.get("state").map_or("", String::as_str);
                if state.is_empty() { Value::read(&node.title) } else { Value::Yes(state == "done") }
            }
            "task" => Value::Yes(node.is_done()),
            "number" | "date" => self.get(id, node, "value"),
            // Digits in a text node are still a number to those who ask for one.
            "text" => Value::read(node.values.get("value").map_or("", String::as_str)),
            "math" => {
                let (a, b) = (self.get(id, node, "a"), self.get(id, node, "b"));
                math(op, &a, &b)
            }
            "total" => total(op, &self.all_into(id, 1)),
            "compare" => {
                let (a, b) = (self.get(id, node, "a"), self.get(id, node, "b"));
                Value::Yes(compare(op, &a, &b))
            }
            "if" => {
                let yes = self.get(id, node, "if").yes();
                self.get(id, node, if yes { "yes" } else { "no" })
            }
            "join" => {
                let between = node.values.get("between").map_or(", ", String::as_str);
                let texts: Vec<String> = self.all_into(id, 1).iter().map(Value::show).collect();
                let texts: Vec<&str> =
                    texts.iter().map(String::as_str).filter(|text| !text.is_empty()).collect();
                Value::Words(texts.join(between))
            }
            "result" => self.get(id, node, "value"),
            _ => Value::Nothing,
        }
    }

    /// What the node says about itself. See `NodeBox::shown`.
    fn shown(&mut self, id: Id, node: &NodeBox) -> BTreeMap<String, String> {
        let gives = self.of(id);
        let mut out = BTreeMap::new();
        for row in node.rows().iter().filter(|row| row.port != 0) {
            if is_out(row.port) {
                if row.field == Field::Socket {
                    out.insert(row.id.to_string(), gives.show());
                }
                continue;
            }
            let count = self.into.get(&(id, row.port)).map_or(0, Vec::len);
            if count == 0 {
                continue;
            }
            let text = if row.many && count > 1 {
                format!("{count} lines")
            } else {
                self.all_into(id, row.port).first().map_or(String::new(), Value::show)
            };
            out.insert(row.id.to_string(), text);
        }
        if self.circles.contains(&id) {
            out.insert(STATE.into(), CIRCLE.into());
        } else if node.kind == "task" && !node.is_done() && !self.all_into(id, 1).iter().all(Value::yes) {
            out.insert(STATE.into(), WAITS.into());
        }
        out
    }
}

fn math(op: &str, a: &Value, b: &Value) -> Value {
    // With days one can count, but not much else.
    match (op, a, b) {
        ("subtract", Value::Day(a), Value::Day(b)) => {
            return Value::Number((a.number() - b.number()) as f64);
        }
        ("add" | "subtract", Value::Day(day), days) => {
            let days = days.number().unwrap_or(0.0).clamp(-3e6, 3e6).round() as i64;
            return Value::Day(day.plus(if op == "add" { days } else { -days }));
        }
        ("add", days, Value::Day(day)) => {
            return Value::Day(day.plus(days.number().unwrap_or(0.0).clamp(-3e6, 3e6).round() as i64));
        }
        _ => {}
    }
    let (a, b) = (a.number().unwrap_or(0.0), b.number().unwrap_or(0.0));
    let made = match op {
        "subtract" => a - b,
        "multiply" => a * b,
        "divide" => a / b,
        "percent" => a / 100.0 * b,
        "power" => a.powf(b),
        "rest" => a.rem_euclid(b),
        "least" => a.min(b),
        "most" => a.max(b),
        _ => a + b,
    };
    // Dividing by nothing has no answer.
    if made.is_finite() { Value::Number(made) } else { Value::Nothing }
}

fn total(op: &str, all: &[Value]) -> Value {
    let numbers: Vec<f64> = all.iter().filter_map(Value::number).collect();
    let share = |part: usize| (part as f64 / all.len() as f64 * 1000.0).round() / 10.0;
    match op {
        "count" => Value::Number(all.len() as f64),
        "done" if all.is_empty() => Value::Nothing,
        "done" => {
            let done = all.iter().filter(|value| **value == Value::Yes(true)).count();
            Value::Words(format!("{} %", write_number(share(done))))
        }
        "least" => numbers.into_iter().reduce(f64::min).map_or(Value::Nothing, Value::Number),
        "most" => numbers.into_iter().reduce(f64::max).map_or(Value::Nothing, Value::Number),
        "mean" if numbers.is_empty() => Value::Nothing,
        "mean" => Value::Number(numbers.iter().sum::<f64>() / numbers.len() as f64),
        _ => Value::Number(numbers.iter().sum()),
    }
}

fn compare(op: &str, a: &Value, b: &Value) -> bool {
    let order = match (a, b) {
        (Value::Day(a), Value::Day(b)) => a.partial_cmp(b),
        _ => match (a.number(), b.number()) {
            (Some(a), Some(b)) => a.partial_cmp(&b),
            _ => Some(a.show().to_lowercase().cmp(&b.show().to_lowercase())),
        },
    };
    match op {
        "less" => order.is_some_and(|order| order.is_lt()),
        "same" => order.is_some_and(|order| order.is_eq()),
        "other" => order.is_none_or(|order| order.is_ne()),
        "has" => a.show().to_lowercase().contains(&b.show().to_lowercase()),
        _ => order.is_some_and(|order| order.is_gt()),
    }
}

/// Works everything out anew and changes the nodes that show something else now. Part of the
/// step that is open.
pub fn refresh(canvas: &mut Canvas) {
    let nodes = canvas.items().filter(|item| matches!(item.body, Body::Node(_)));
    let mut nodes: Vec<(f32, Id)> = nodes.map(|item| (item.rect.x, item.id)).collect();
    if nodes.is_empty() {
        return;
    }
    // Lines mostly go to the right: so each node finds what comes before it worked out already.
    nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let nodes: Vec<Id> = nodes.into_iter().map(|(_, id)| id).collect();
    let mut new = Vec::new();
    {
        let mut work = Work::new(canvas);
        // First all of them: only then is it known which ones go in a circle.
        for id in &nodes {
            work.of(*id);
        }
        for id in nodes {
            let Some(item) = canvas.get(id) else { continue };
            let Body::Node(node) = &item.body else { continue };
            let shown = work.shown(id, node);
            if shown != node.shown {
                new.push((id, shown));
            }
        }
    }
    for (id, shown) in new {
        canvas.modify(id, |item| {
            if let Body::Node(node) = &mut item.body {
                node.shown = shown;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Connector, End, Item, links};
    use super::*;

    fn add(canvas: &mut Canvas, kind: &str, y: f32, set: &[(&str, &str)]) -> Id {
        let mut node = NodeBox::new(kind_named(kind).unwrap());
        for (name, value) in set {
            node.values.insert(name.to_string(), value.to_string());
        }
        let item = Item::new(Rect::new(0.0, y, WIDE, height(&node, 0.0)), Body::Node(node));
        let id = item.id;
        canvas.put(item);
        id
    }

    fn wire(canvas: &mut Canvas, from: Id, to: Id, port: u8) {
        let end = |item, port| End { item: Some(item), port, ..End::default() };
        let line = Connector { from: end(from, 101), to: end(to, port), ..Connector::default() };
        let item = links::new_connector(canvas, line);
        canvas.put(item);
        refresh(canvas);
    }

    fn shown(canvas: &Canvas, id: Id, name: &str) -> String {
        let Body::Node(node) = &canvas.get(id).unwrap().body else { panic!() };
        node.shown.get(name).cloned().unwrap_or_default()
    }

    #[test]
    fn values_go_along_the_lines() {
        let mut canvas = Canvas::default();
        let a = add(&mut canvas, "number", 0.0, &[("value", "3")]);
        let b = add(&mut canvas, "number", 100.0, &[("value", "4,5")]);
        let math = add(&mut canvas, "math", 0.0, &[("op", "multiply"), ("b", "10")]);
        wire(&mut canvas, a, math, 1);
        assert_eq!(shown(&canvas, math, "out"), "30");
        wire(&mut canvas, b, math, 2);
        assert_eq!((shown(&canvas, math, "out"), shown(&canvas, math, "b")), ("13.5".into(), "4.5".into()));
        let total = add(&mut canvas, "total", 0.0, &[]);
        for id in [a, b, math] {
            wire(&mut canvas, id, total, 1);
        }
        assert_eq!((shown(&canvas, total, "out"), shown(&canvas, total, "in")), ("21".into(), "3 lines".into()));
        let end = add(&mut canvas, "result", 0.0, &[]);
        wire(&mut canvas, total, end, 1);
        assert_eq!(shown(&canvas, end, "value"), "21");
        // Off: what comes in first goes through.
        canvas.modify(math, |item| {
            if let Body::Node(node) = &mut item.body {
                node.muted = true;
            }
        });
        refresh(&mut canvas);
        assert_eq!(shown(&canvas, end, "value"), "10.5");
    }

    #[test]
    fn tasks_wait_for_each_other() {
        let mut canvas = Canvas::default();
        let (one, two) = (add(&mut canvas, "task", 0.0, &[]), add(&mut canvas, "task", 0.0, &[]));
        let total = add(&mut canvas, "total", 0.0, &[("op", "done")]);
        wire(&mut canvas, one, two, 1);
        wire(&mut canvas, one, total, 1);
        wire(&mut canvas, two, total, 1);
        assert_eq!((shown(&canvas, one, STATE), shown(&canvas, two, STATE)), ("".into(), WAITS.into()));
        canvas.modify(one, |item| {
            if let Body::Node(node) = &mut item.body {
                node.values.insert("done".into(), "yes".into());
            }
        });
        refresh(&mut canvas);
        assert_eq!((shown(&canvas, two, STATE), shown(&canvas, total, "out")), ("".into(), "50 %".into()));
    }

    #[test]
    fn a_circle_is_found() {
        let mut canvas = Canvas::default();
        let (a, b) = (add(&mut canvas, "math", 0.0, &[]), add(&mut canvas, "math", 0.0, &[]));
        wire(&mut canvas, a, b, 1);
        assert_eq!(shown(&canvas, a, STATE), "");
        wire(&mut canvas, b, a, 1);
        assert_eq!((shown(&canvas, a, STATE), shown(&canvas, b, STATE)), (CIRCLE.into(), CIRCLE.into()));
    }

    #[test]
    fn days_can_be_counted() {
        let day = |text: &str| Value::Day(Day::parse(text).unwrap());
        assert_eq!(math("add", &day("2026-12-27"), &Value::Number(7.0)), day("2027-01-03"));
        assert_eq!(math("subtract", &day("2027-01-03"), &day("2026-12-27")), Value::Number(7.0));
        assert!(compare("less", &day("2026-12-27"), &day("2027-01-03")));
        assert_eq!(math("divide", &Value::Number(1.0), &Value::Number(0.0)), Value::Nothing);
    }

    #[test]
    fn numbers_as_people_write_them() {
        for (text, number) in
            [("1200", 1200.0), ("1 200", 1200.0), ("1,200", 1200.0), ("1,200.5", 1200.5), ("3,5", 3.5), ("-0.25", -0.25), ("0,125", 0.125)]
        {
            assert_eq!(read_number(text), Some(number), "{text}");
        }
        assert_eq!(read_number("three"), None);
        assert_eq!(write_number(0.1 + 0.2), "0.3");
        assert_eq!(write_number(100.0), "100");
        assert_eq!(write_number(-0.0), "0");
    }

    #[test]
    fn the_file_keeps_everything() {
        let mut canvas = Canvas::default();
        let id = add(&mut canvas, "math", 0.0, &[("op", "power"), ("a", "2")]);
        canvas.modify(id, |item| {
            if let Body::Node(node) = &mut item.body {
                node.title = "Twice".into();
                node.folded = true;
            }
        });
        let item = canvas.get(id).unwrap();
        let value = item.to_value();
        let again = Item::from_value(id, value.as_object().unwrap().clone());
        assert_eq!(again.body, item.body);
    }

    #[test]
    fn sockets_are_where_the_lines_are() {
        let mut canvas = Canvas::default();
        let id = add(&mut canvas, "math", 0.0, &[]);
        let item = canvas.get(id).unwrap().clone();
        let Body::Node(node) = &item.body else { panic!() };
        let b = port_place(node, 2, item.rect.w, item.rect.h).unwrap();
        assert_eq!(spot_at(&item, b, 2.0), Some(Spot::Port(2)));
        assert_eq!(port_near(&item, b + pt(9.0, 4.0), 300.0, Some(true)), Some(101));
        assert_eq!(spot_at(&item, pt(10.0, 10.0), 2.0), Some(Spot::Fold));
        assert_eq!(spot_at(&item, pt(190.0, HEAD + TOP + ROW + 10.0), 2.0), Some(Spot::Row(1)));
        assert_eq!(height(node, 0.0), HEAD + TOP + 4.0 * ROW + FOOT);
    }
}
