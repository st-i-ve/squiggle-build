//! What an item on the whiteboard can be. `board` owns the three kinds at the end.

use serde_json::{Map, Value, json};

use super::nodes::NodeBox;
use super::{Id, Point, num, pt, read_num};
use crate::file::{read_block_or_keep, read_spans, write_block, write_spans};
use crate::text::COLORS;
use crate::{Block, Text};

/// 0 is nothing, 1 to 8 are the theme's tints, `INK` and `PAPER` follow the theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color(pub u8);

impl Color {
    pub const NONE: Color = Color(0);
    /// The colour of text.
    pub const INK: Color = Color(9);
    /// The colour of the page.
    pub const PAPER: Color = Color(10);

    pub fn name(self) -> &'static str {
        match self.0 {
            9 => "ink",
            10 => "paper",
            n => (n as usize).checked_sub(1).and_then(|i| COLORS.get(i)).copied().unwrap_or("none"),
        }
    }

    pub fn from_name(name: &str) -> Option<Color> {
        (0..=10).map(Color).find(|color| color.name() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    /// No line at all.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub color: Color,
    pub width: f32,
    pub dash: Dash,
}

impl Default for Line {
    fn default() -> Self {
        Line { color: Color::INK, width: 2.0, dash: Dash::Solid }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub size: f32,
    pub color: Color,
    pub align: Align,
}

impl Default for Look {
    fn default() -> Self {
        Look { size: 20.0, color: Color::INK, align: Align::Center }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Form {
    #[default]
    Rect,
    Rounded,
    Ellipse,
    Diamond,
    Triangle,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub form: Form,
    pub fill: Color,
    pub line: Line,
    pub text: Text,
    pub look: Look,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    /// From the top left corner of the item's box.
    pub x: f32,
    pub y: f32,
    /// 0 to 1; a mouse always gives 0.5.
    pub force: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pen {
    pub dots: Vec<Dot>,
    pub color: Color,
    pub width: f32,
    /// Wide, see-through and with one width.
    pub marker: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FreeText {
    pub text: Text,
    pub look: Look,
    /// Lines break at the width of its box. Otherwise the box is as wide as the text.
    pub wraps: bool,
}

/// A card that holds blocks like a page does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub blocks: Vec<Block>,
    pub fill: Color,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    /// The name in the `files` folder, like the image block's.
    pub file: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub url: String,
    pub title: String,
}

/// Its members are the items whose `parent` it is. Its box is worked out from them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub title: String,
}

// ---- owned by `board` ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Route {
    Straight,
    Elbow,
    #[default]
    Curve,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tip {
    #[default]
    None,
    Arrow,
    Triangle,
    Circle,
    Diamond,
}

/// Where a connector ends.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct End {
    /// Follows this item; `x` and `y` are then 0 to 1 inside its box. Otherwise a board point.
    pub item: Option<Id>,
    pub x: f32,
    pub y: f32,
    /// Lets the connector pick the nearest side of the item itself.
    pub auto: bool,
    /// The socket of a node, see nodes.rs. 0: none, for everything else.
    pub port: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connector {
    pub from: End,
    pub to: End,
    pub route: Route,
    pub line: Line,
    pub start: Tip,
    pub end: Tip,
    pub label: Text,
    /// 0 to 1 along the way.
    pub label_at: f32,
    pub look: Look,
    /// The way it takes, as links.rs found it: four points of one Bézier curve if `route` is
    /// `Curve`, else every corner.
    pub path: Vec<Point>,
}

/// Its nodes are items of their own whose `parent` it is. What else they need goes in
/// `Item::node`, so that two people can change two nodes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MindMap {
    pub layout: String,
    pub style: String,
    /// See `mindmap::Colors`.
    pub colors: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub title: String,
    pub fill: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Shape(Shape),
    Pen(Pen),
    Text(FreeText),
    Note(Note),
    Picture(Picture),
    Link(Link),
    Group(Group),
    Connector(Connector),
    MindMap(MindMap),
    Frame(Frame),
    Node(NodeBox),
    /// Written by something newer than this. Kept as it was, and it can still be moved.
    Unknown,
}

impl Route {
    /// `Curve` for a name that nobody knows.
    pub fn read_name(name: &str) -> Route {
        Route::NAMES.iter().find(|(_, known)| *known == name).map_or(Route::Curve, |n| n.0)
    }

    pub fn name(self) -> &'static str {
        Route::NAMES.iter().find(|(route, _)| *route == self).map_or("", |n| n.1)
    }
}

impl Tip {
    pub fn read_name(name: &str) -> Tip {
        Tip::NAMES.iter().find(|(_, known)| *known == name).map_or(Tip::None, |n| n.0)
    }

    pub fn name(self) -> &'static str {
        Tip::NAMES.iter().find(|(tip, _)| *tip == self).map_or("", |n| n.1)
    }
}

// ---- the file ----

/// Names for the file. The first one is used for anything unknown.
trait Named: Copy + PartialEq + 'static {
    const NAMES: &'static [(Self, &'static str)];

    fn read(map: &Map<String, Value>, key: &str) -> Self {
        let name = map.get(key).and_then(Value::as_str);
        let known = Self::NAMES.iter().find(|(_, known)| Some(*known) == name);
        known.unwrap_or(&Self::NAMES[0]).0
    }

    fn write(self) -> Value {
        Self::NAMES.iter().find(|(value, _)| *value == self).map_or(Value::Null, |n| n.1.into())
    }
}

impl Named for Form {
    const NAMES: &'static [(Form, &'static str)] = &[
        (Form::Rect, "rect"),
        (Form::Rounded, "rounded"),
        (Form::Ellipse, "ellipse"),
        (Form::Diamond, "diamond"),
        (Form::Triangle, "triangle"),
    ];
}

impl Named for Dash {
    const NAMES: &'static [(Dash, &'static str)] =
        &[(Dash::Solid, "solid"), (Dash::Dashed, "dashed"), (Dash::None, "none")];
}

impl Named for Align {
    const NAMES: &'static [(Align, &'static str)] =
        &[(Align::Center, "center"), (Align::Left, "left"), (Align::Right, "right")];
}

impl Named for Route {
    const NAMES: &'static [(Route, &'static str)] =
        &[(Route::Curve, "curve"), (Route::Straight, "straight"), (Route::Elbow, "elbow")];
}

impl Named for Tip {
    const NAMES: &'static [(Tip, &'static str)] = &[
        (Tip::None, "none"),
        (Tip::Arrow, "arrow"),
        (Tip::Triangle, "triangle"),
        (Tip::Circle, "circle"),
        (Tip::Diamond, "diamond"),
    ];
}

type Fields = Vec<(&'static str, Value)>;

fn text_of(map: &Map<String, Value>, key: &str) -> String {
    map.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn color_of(map: &Map<String, Value>, key: &str, other: Color) -> Color {
    map.get(key).and_then(Value::as_str).and_then(Color::from_name).unwrap_or(other)
}

fn spans_of(map: &Map<String, Value>, key: &str) -> Text {
    map.get(key).map(read_spans).unwrap_or_default()
}

fn write_text(text: &Text) -> Value {
    if text.is_empty() { Value::Null } else { write_spans(text) }
}

fn read_line(map: &Map<String, Value>) -> Line {
    Line {
        color: color_of(map, "stroke", Color::INK),
        width: read_num(map, "stroke-width", 2.0).clamp(0.0, 100.0),
        dash: Dash::read(map, "dash"),
    }
}

fn line_fields(line: &Line, out: &mut Fields) {
    out.push(("stroke", line.color.name().into()));
    out.push(("stroke-width", num(line.width)));
    out.push(("dash", line.dash.write()));
}

fn read_look(map: &Map<String, Value>) -> Look {
    Look {
        size: read_num(map, "font-size", 20.0).clamp(4.0, 400.0),
        color: color_of(map, "color", Color::INK),
        align: Align::read(map, "align"),
    }
}

fn look_fields(look: &Look, out: &mut Fields) {
    out.push(("font-size", num(look.size)));
    out.push(("color", look.color.name().into()));
    out.push(("align", look.align.write()));
}

fn read_end(map: &Map<String, Value>, key: &str) -> End {
    let Some(Value::Object(end)) = map.get(key) else { return End::default() };
    End {
        item: end.get("item").and_then(Value::as_str).and_then(Id::parse),
        x: read_num(end, "x", 0.0),
        y: read_num(end, "y", 0.0),
        auto: end.get("auto").and_then(Value::as_bool).unwrap_or(false),
        port: end.get("port").and_then(Value::as_u64).map_or(0, |port| port.min(255) as u8),
    }
}

fn read_path(map: &Map<String, Value>) -> Vec<Point> {
    let numbers = map.get("path").and_then(Value::as_array).map_or(&[][..], |v| v);
    let at = |v: &Value| v.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0) as f32;
    numbers.chunks_exact(2).map(|p| pt(at(&p[0]), at(&p[1]))).collect()
}

/// Texts by their names.
fn read_texts(map: &Map<String, Value>, key: &str) -> std::collections::BTreeMap<String, String> {
    let Some(Value::Object(texts)) = map.get(key) else { return Default::default() };
    texts.iter().filter_map(|(name, text)| Some((name.clone(), text.as_str()?.to_string()))).collect()
}

fn write_texts(texts: &std::collections::BTreeMap<String, String>) -> Value {
    if texts.is_empty() { Value::Null } else { json!(texts) }
}

fn write_end(end: &End) -> Value {
    let mut out = json!({ "x": num(end.x), "y": num(end.y) });
    if let Some(item) = end.item {
        out["item"] = item.to_string().into();
    }
    if end.auto {
        out["auto"] = true.into();
    }
    if end.port != 0 {
        out["port"] = end.port.into();
    }
    out
}

impl Body {
    /// The `type` in the file. "" for an unknown one.
    pub fn type_name(&self) -> &'static str {
        match self {
            Body::Shape(_) => "shape",
            Body::Pen(_) => "pen",
            Body::Text(_) => "text",
            Body::Note(_) => "note",
            Body::Picture(_) => "picture",
            Body::Link(_) => "link",
            Body::Group(_) => "group",
            Body::Connector(_) => "connector",
            Body::MindMap(_) => "mindmap",
            Body::Frame(_) => "frame",
            Body::Node(_) => "node",
            Body::Unknown => "",
        }
    }

    pub(super) fn read(map: &Map<String, Value>) -> Body {
        match map.get("type").and_then(Value::as_str).unwrap_or("") {
            "shape" => Body::Shape(Shape {
                form: Form::read(map, "form"),
                fill: color_of(map, "fill", Color::NONE),
                line: read_line(map),
                text: spans_of(map, "text"),
                look: read_look(map),
            }),
            "pen" => {
                let numbers = map.get("dots").and_then(Value::as_array).map_or(&[][..], |v| v);
                let at = |v: &Value| v.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0) as f32;
                let dots = numbers
                    .chunks_exact(3)
                    .map(|d| Dot { x: at(&d[0]), y: at(&d[1]), force: at(&d[2]).clamp(0.0, 1.0) })
                    .collect();
                Body::Pen(Pen {
                    dots,
                    color: color_of(map, "color", Color::INK),
                    width: read_num(map, "width", 4.0).clamp(0.5, 200.0),
                    marker: map.get("marker").and_then(Value::as_bool).unwrap_or(false),
                })
            }
            "text" => {
                Body::Text(FreeText {
                    text: spans_of(map, "text"),
                    look: read_look(map),
                    wraps: map.get("wraps").and_then(Value::as_bool).unwrap_or(false),
                })
            }
            "note" => {
                let blocks = map.get("blocks").and_then(Value::as_array).cloned();
                let blocks = blocks.unwrap_or_default().into_iter().map(read_block_or_keep);
                Body::Note(Note {
                    blocks: blocks.collect(),
                    fill: color_of(map, "fill", Color::PAPER),
                })
            }
            "picture" => {
                Body::Picture(Picture { file: text_of(map, "file"), name: text_of(map, "name") })
            }
            "link" => Body::Link(Link { url: text_of(map, "url"), title: text_of(map, "title") }),
            "group" => Body::Group(Group { title: text_of(map, "title") }),
            "connector" => Body::Connector(Connector {
                from: read_end(map, "from"),
                to: read_end(map, "to"),
                route: Route::read(map, "route"),
                line: read_line(map),
                start: Tip::read(map, "start"),
                end: Tip::read(map, "end"),
                label: spans_of(map, "label"),
                label_at: read_num(map, "label-at", 0.5).clamp(0.0, 1.0),
                look: read_look(map),
                path: read_path(map),
            }),
            "mindmap" => Body::MindMap(MindMap {
                layout: text_of(map, "layout"),
                style: text_of(map, "style"),
                colors: text_of(map, "colors"),
            }),
            "frame" => Body::Frame(Frame {
                title: text_of(map, "title"),
                fill: color_of(map, "fill", Color::NONE),
            }),
            "node" => Body::Node(NodeBox {
                kind: text_of(map, "kind"),
                title: text_of(map, "title"),
                color: color_of(map, "color", Color(1)),
                values: read_texts(map, "values"),
                folded: map.get("folded").and_then(Value::as_bool).unwrap_or(false),
                muted: map.get("muted").and_then(Value::as_bool).unwrap_or(false),
                shown: read_texts(map, "shown"),
            }),
            _ => Body::Unknown,
        }
    }

    /// Every field of this kind. `Null` means that it is left out.
    pub(super) fn fields(&self) -> Fields {
        let mut out: Fields = Vec::new();
        match self {
            Body::Shape(shape) => {
                out.push(("form", shape.form.write()));
                out.push(("fill", shape.fill.name().into()));
                line_fields(&shape.line, &mut out);
                out.push(("text", write_text(&shape.text)));
                look_fields(&shape.look, &mut out);
            }
            Body::Pen(pen) => {
                let dots = pen.dots.iter().flat_map(|d| [num(d.x), num(d.y), num(d.force)]);
                out.push(("dots", dots.collect()));
                out.push(("color", pen.color.name().into()));
                out.push(("width", num(pen.width)));
                out.push(("marker", if pen.marker { true.into() } else { Value::Null }));
            }
            Body::Text(free) => {
                out.push(("text", write_text(&free.text)));
                look_fields(&free.look, &mut out);
                out.push(("wraps", if free.wraps { true.into() } else { Value::Null }));
            }
            Body::Note(note) => {
                out.push(("blocks", note.blocks.iter().map(write_block).collect()));
                out.push(("fill", note.fill.name().into()));
            }
            Body::Picture(picture) => {
                out.push(("file", picture.file.as_str().into()));
                out.push(("name", picture.name.as_str().into()));
            }
            Body::Link(link) => {
                out.push(("url", link.url.as_str().into()));
                out.push(("title", link.title.as_str().into()));
            }
            Body::Group(group) => out.push(("title", group.title.as_str().into())),
            Body::Connector(line) => {
                out.push(("from", write_end(&line.from)));
                out.push(("to", write_end(&line.to)));
                out.push(("route", line.route.write()));
                line_fields(&line.line, &mut out);
                out.push(("start", line.start.write()));
                out.push(("end", line.end.write()));
                out.push(("label", write_text(&line.label)));
                out.push(("label-at", num(line.label_at)));
                look_fields(&line.look, &mut out);
                out.push(("path", line.path.iter().flat_map(|p| [num(p.x), num(p.y)]).collect()));
            }
            Body::MindMap(map) => {
                out.push(("layout", map.layout.as_str().into()));
                out.push(("style", map.style.as_str().into()));
                let colors = map.colors.as_str();
                out.push(("colors", if colors.is_empty() { Value::Null } else { colors.into() }));
            }
            Body::Frame(frame) => {
                out.push(("title", frame.title.as_str().into()));
                out.push(("fill", frame.fill.name().into()));
            }
            Body::Node(node) => {
                let flag = |on: bool| if on { true.into() } else { Value::Null };
                out.push(("kind", node.kind.as_str().into()));
                out.push(("title", node.title.as_str().into()));
                out.push(("color", node.color.name().into()));
                out.push(("values", write_texts(&node.values)));
                out.push(("folded", flag(node.folded)));
                out.push(("muted", flag(node.muted)));
                out.push(("shown", write_texts(&node.shown)));
            }
            Body::Unknown => {}
        }
        out
    }
}
