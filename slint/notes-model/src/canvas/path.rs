//! Outlines in board units, and whether a point is on an item.

use super::{Body, Form, Item, Pen, Point, Rect, distance_to_line, in_polygon, pt};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(Point),
    Line(Point),
    /// Two control points and the end.
    Curve(Point, Point, Point),
    Close,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path(pub Vec<Seg>);

/// How far the control points of a quarter circle are from its ends.
const ROUND: f32 = 0.552_285;

impl Path {
    pub fn lines(points: &[Point], closed: bool) -> Path {
        let mut path = Path::default();
        for (i, p) in points.iter().enumerate() {
            path.0.push(if i == 0 { Seg::Move(*p) } else { Seg::Line(*p) });
        }
        if closed && !points.is_empty() {
            path.0.push(Seg::Close);
        }
        path
    }

    pub fn rect(r: Rect) -> Path {
        Path::lines(&r.corners(), true)
    }

    pub fn rounded(r: Rect, radius: f32) -> Path {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        if radius == 0.0 {
            return Path::rect(r);
        }
        let k = radius * (1.0 - ROUND);
        let (x, y, right, bottom) = (r.x, r.y, r.right(), r.bottom());
        Path(vec![
            Seg::Move(pt(x + radius, y)),
            Seg::Line(pt(right - radius, y)),
            Seg::Curve(pt(right - k, y), pt(right, y + k), pt(right, y + radius)),
            Seg::Line(pt(right, bottom - radius)),
            Seg::Curve(pt(right, bottom - k), pt(right - k, bottom), pt(right - radius, bottom)),
            Seg::Line(pt(x + radius, bottom)),
            Seg::Curve(pt(x + k, bottom), pt(x, bottom - k), pt(x, bottom - radius)),
            Seg::Line(pt(x, y + radius)),
            Seg::Curve(pt(x, y + k), pt(x + k, y), pt(x + radius, y)),
            Seg::Close,
        ])
    }

    pub fn ellipse(r: Rect) -> Path {
        let c = r.center();
        let (kx, ky) = (r.w / 2.0 * ROUND, r.h / 2.0 * ROUND);
        let (x, y, right, bottom) = (r.x, r.y, r.right(), r.bottom());
        Path(vec![
            Seg::Move(pt(c.x, y)),
            Seg::Curve(pt(c.x + kx, y), pt(right, c.y - ky), pt(right, c.y)),
            Seg::Curve(pt(right, c.y + ky), pt(c.x + kx, bottom), pt(c.x, bottom)),
            Seg::Curve(pt(c.x - kx, bottom), pt(x, c.y + ky), pt(x, c.y)),
            Seg::Curve(pt(x, c.y - ky), pt(c.x - kx, y), pt(c.x, y)),
            Seg::Close,
        ])
    }

    /// A smooth line through what the hand drew: curves between the middles of the pieces.
    pub fn smooth(points: &[Point]) -> Path {
        let [first, .., last] = points else {
            // A single dot is a line without length, which round ends turn into a circle.
            let line: Vec<Point> = points.iter().flat_map(|p| [*p, pt(p.x + 0.01, p.y)]).collect();
            return Path::lines(&line, false);
        };
        let mut path = Path(vec![Seg::Move(*first)]);
        let mut at = *first;
        for pair in points[1..].windows(2) {
            let (control, end) = (pair[0], (pair[0] + pair[1]) * 0.5);
            let third = |p: Point| p + (control - p) * (2.0 / 3.0);
            path.0.push(Seg::Curve(third(at), third(end), end));
            at = end;
        }
        path.0.push(Seg::Line(*last));
        path
    }

    pub fn map(&self, f: impl Fn(Point) -> Point) -> Path {
        let change = |seg: &Seg| match seg {
            Seg::Move(p) => Seg::Move(f(*p)),
            Seg::Line(p) => Seg::Line(f(*p)),
            Seg::Curve(a, b, p) => Seg::Curve(f(*a), f(*b), f(*p)),
            Seg::Close => Seg::Close,
        };
        Path(self.0.iter().map(change).collect())
    }

    pub fn append(&mut self, other: Path) {
        self.0.extend(other.0);
    }

    /// SVG commands, which is what Slint's `Path` reads.
    pub fn commands(&self) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(self.0.len() * 14);
        for seg in &self.0 {
            // Writing into a String cannot fail.
            let _ = match seg {
                Seg::Move(p) => write!(out, "M{:.2} {:.2}", p.x, p.y),
                Seg::Line(p) => write!(out, "L{:.2} {:.2}", p.x, p.y),
                Seg::Curve(a, b, p) => write!(
                    out,
                    "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                    a.x, a.y, b.x, b.y, p.x, p.y
                ),
                Seg::Close => write!(out, "Z"),
            };
        }
        out
    }

    /// Straight pieces that follow the path, one list for each part.
    pub fn flat(&self) -> Vec<Vec<Point>> {
        let mut out: Vec<Vec<Point>> = Vec::new();
        for seg in &self.0 {
            if let Seg::Move(p) = seg {
                out.push(vec![*p]);
                continue;
            }
            let Some(part) = out.last_mut() else { continue };
            let (Some(first), Some(at)) = (part.first().copied(), part.last().copied()) else {
                continue;
            };
            match seg {
                Seg::Line(p) => part.push(*p),
                Seg::Curve(a, b, p) => {
                    for i in 1..=12 {
                        let t = i as f32 / 12.0;
                        let u = 1.0 - t;
                        part.push(
                            at * (u * u * u)
                                + *a * (3.0 * u * u * t)
                                + *b * (3.0 * u * t * t)
                                + *p * (t * t * t),
                        );
                    }
                }
                _ => part.push(first),
            }
        }
        out
    }

    pub fn distance(&self, p: Point) -> f32 {
        let mut nearest = f32::INFINITY;
        for part in self.flat() {
            for line in part.windows(2) {
                nearest = nearest.min(distance_to_line(p, line[0], line[1]));
            }
        }
        nearest
    }

    pub fn holds(&self, p: Point) -> bool {
        self.flat().iter().any(|part| in_polygon(p, part))
    }
}

/// How round the corners of nodes are.
pub const NODE_CORNER: f32 = 10.0;
/// How round the corners of cards and rounded rectangles are.
pub const CORNER: f32 = 8.0;

pub fn form_path(form: Form, r: Rect) -> Path {
    match form {
        Form::Rect => Path::rect(r),
        Form::Rounded => Path::rounded(r, (r.w.min(r.h) * 0.1).max(CORNER)),
        Form::Ellipse => Path::ellipse(r),
        Form::Diamond => {
            let c = r.center();
            let corners = [pt(c.x, r.y), pt(r.right(), c.y), pt(c.x, r.bottom()), pt(r.x, c.y)];
            Path::lines(&corners, true)
        }
        Form::Triangle => {
            let corners = [pt(r.center().x, r.y), pt(r.right(), r.bottom()), pt(r.x, r.bottom())];
            Path::lines(&corners, true)
        }
    }
}

/// Where text goes inside a shape. The same shares as in AFFiNE.
pub fn text_area(form: Form, r: Rect) -> Rect {
    let part = |x: f32, y: f32, w: f32, h: f32| {
        Rect::new(r.x + r.w * x, r.y + r.h * y, r.w * w, r.h * h)
    };
    match form {
        Form::Rect | Form::Rounded => {
            let (x, y) = ((r.w / 4.0).min(12.0), (r.h / 4.0).min(8.0));
            Rect::new(r.x + x, r.y + y, r.w - 2.0 * x, r.h - 2.0 * y)
        }
        Form::Ellipse => part(0.146, 0.146, 0.708, 0.708),
        Form::Diamond => part(0.25, 0.25, 0.5, 0.5),
        Form::Triangle => part(0.25, 0.5, 0.5, 0.5),
    }
}

/// The line of a pen, from the corner of its box.
pub fn pen_path(pen: &Pen) -> Path {
    let points: Vec<Point> = pen.dots.iter().map(|dot| pt(dot.x, dot.y)).collect();
    Path::smooth(&points)
}

/// The outline of an item before it is turned.
pub fn outline(item: &Item) -> Path {
    match &item.body {
        Body::Shape(shape) => form_path(shape.form, item.rect),
        Body::Note(_) | Body::Link(_) => Path::rounded(item.rect, CORNER),
        Body::Node(_) => Path::rounded(item.rect, NODE_CORNER),
        _ => Path::rect(item.rect),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hit {
    /// Inside of something empty: only counts if there is nothing else.
    Hollow,
    Full,
}

/// `slack` is how far beside a thin line still counts. Groups are found through their members,
/// and connectors, frames and mind maps in `hooks`.
pub fn hit(item: &Item, p: Point, slack: f32) -> Option<Hit> {
    if !item.bounds().grown(slack).contains(p) {
        return None;
    }
    let p = p.turned(item.rect.center(), -item.turn);
    match &item.body {
        Body::Shape(shape) => {
            let path = form_path(shape.form, item.rect);
            if path.distance(p) <= shape.line.width / 2.0 + slack {
                return Some(Hit::Full);
            }
            let full = shape.fill != super::Color::NONE || !shape.text.is_empty();
            path.holds(p).then_some(if full { Hit::Full } else { Hit::Hollow })
        }
        Body::Pen(pen) => {
            let p = p - pt(item.rect.x, item.rect.y);
            let near = pen_path(pen).distance(p) <= pen.width / 2.0 + slack;
            near.then_some(Hit::Full)
        }
        Body::Group(_) => None,
        _ => item.rect.contains(p).then_some(Hit::Full),
    }
}

/// Leaves out dots that hardly change the line.
pub fn simplify(points: &[Point], tolerance: f32) -> Vec<usize> {
    let mut keep = Vec::new();
    if points.is_empty() {
        return keep;
    }
    let last = points.len() - 1;
    keep.push(0);
    let mut todo = vec![(0, last)];
    while let Some((from, to)) = todo.pop() {
        let far = (from + 1..to)
            .map(|i| (i, distance_to_line(points[i], points[from], points[to])))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, distance)) = far
            && distance > tolerance
        {
            keep.push(i);
            todo.push((from, i));
            todo.push((i, to));
        }
    }
    if last > 0 {
        keep.push(last);
    }
    keep.sort_unstable();
    keep
}
