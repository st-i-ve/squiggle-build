//! How connectors, frames and mind maps are drawn, and when the pointer is on them. `board` owns this file.

use super::connector::Pt;
use super::links;
use super::mindmap::NodeLook;
use super::path::{Hit, Path, Seg};
use super::{Body, Canvas, Color, Connector, Dash, Id, Item, Line, Point, Rect, Tip, pt};

/// One thing to draw, in board units.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub path: Path,
    /// `Color::NONE`: not filled.
    pub fill: Color,
    /// A line with `Dash::None` is not drawn.
    pub line: Line,
}

/// How high above a frame its title stands, in board units.
pub const TITLE: f32 = 26.0;

/// The lines and areas of a connector, frame or mind map. Its text is drawn after them.
pub fn drawn(canvas: &Canvas, item: &Item) -> Vec<Drawn> {
    match &item.body {
        Body::Connector(line) => connector(line),
        Body::MindMap(_) => map(canvas, item.id),
        Body::Frame(frame) => {
            let line = Line { color: Color(1), width: 1.0, dash: Dash::Solid };
            vec![Drawn { path: super::path::form_path(super::Form::Rounded, item.rect), fill: frame.fill, line }]
        }
        _ => Vec::new(),
    }
}

fn connector(body: &Connector) -> Vec<Drawn> {
    let mut way = links::path_of(body);
    if way.points.len() < 2 {
        return Vec::new();
    }
    let line = body.line;
    let [start, end] = way.tips();
    let mut tips = Vec::new();
    let last = way.points.len() - 1;
    for (tip, at, i) in [(body.start, start, 0), (body.end, end, last)] {
        if tip == Tip::None {
            continue;
        }
        let path = tip.drawn(at.0, at.1, line.width);
        let solid = Line { dash: Dash::Solid, ..line };
        if tip.filled() {
            // The line ends inside of the tip, so that it does not blunt the point.
            let p = way.points[i];
            let back = 3.0 + line.width;
            way.points[i] = (p.0 - at.1.0 * back, p.1 - at.1.1 * back);
            let none = Line { dash: Dash::None, ..line };
            tips.push(Drawn { path, fill: line.color, line: none });
        } else {
            tips.push(Drawn { path, fill: Color::NONE, line: solid });
        }
    }
    let mut out = vec![Drawn { path: way.drawn(), fill: Color::NONE, line }];
    out.extend(tips);
    out
}

fn map(canvas: &Canvas, id: Id) -> Vec<Drawn> {
    let Some((_, all)) = links::arranged(canvas, id) else { return Vec::new() };
    let mut out = Vec::new();
    for (at, node) in all.nodes.iter().enumerate() {
        let look = NodeLook::of(all.style, all.colors, node.level, node.branch);
        let line = Line { color: look.line, width: look.line_width, dash: Dash::Solid };
        if at > 0 {
            out.push(Drawn { path: all.line(at), fill: Color::NONE, line });
        }
        if node.hidden > 0 {
            out.extend(knob(node.knob(), true, look.line));
        }
    }
    out
}

/// The round button that folds a branch: a plus while it is folded, else a minus.
pub fn knob(at: Pt, folded: bool, color: Color) -> Vec<Drawn> {
    let r = 8.0;
    let line = |color: Color, width: f32| Line { color, width, dash: Dash::Solid };
    let mut sign = Path(vec![Seg::Move(pt(at.0 - 4.0, at.1)), Seg::Line(pt(at.0 + 4.0, at.1))]);
    if folded {
        sign.0.extend([Seg::Move(pt(at.0, at.1 - 4.0)), Seg::Line(pt(at.0, at.1 + 4.0))]);
    }
    vec![
        Drawn {
            path: Path::ellipse(Rect::new(at.0 - r, at.1 - r, 2.0 * r, 2.0 * r)),
            fill: Color::PAPER,
           
            line: line(color, 1.5),
        },
        Drawn { path: sign, fill: Color::NONE, line: line(color, 1.5) },
    ]
}

/// Whether the pointer is on it.
pub fn hit(canvas: &Canvas, item: &Item, p: Point, slack: f32) -> Option<Hit> {
    let on = match &item.body {
        Body::Connector(line) => {
            links::path_of(line).distance((p.x, p.y)) <= slack + line.line.width / 2.0
                || !line.label.is_empty() && links::label_box(line).contains(p)
        }
        Body::MindMap(_) => map(canvas, item.id).iter().any(|part| part.path.distance(p) <= slack),
        Body::Frame(_) => {
            let title = Rect::new(item.rect.x, item.rect.y - TITLE, item.rect.w.min(240.0), TITLE);
            title.contains(p) || Path::rect(item.rect).distance(p) <= slack
        }
        _ => false,
    };
    on.then_some(Hit::Full)
}
