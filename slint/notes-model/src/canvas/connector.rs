//! The way of a line between two things on a whiteboard: straight, with corners, or curved.
//!
//! Ends that are attached to a shape are worked out anew from where the shape is now, so a line
//! follows its shapes without anyone telling it to. Nothing here knows about items or the screen.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use super::path::{Path as Drawn, Seg};
use super::{Form, Point, Rect, Tip, pt};
pub use super::Route as Mode;

pub type Pt = (f32, f32);

/// How far a line with corners stays away from shapes.
const MARGIN: f32 = 20.0;
/// What one corner costs, in units of length. High enough that a line rather goes a bit further.
const CORNER: f32 = 60.0;
/// More shapes than this in the way are not walked around: it has to stay fast while dragging.
const MOST_OBSTACLES: usize = 16;
const ROUND: f32 = 8.0;

fn mid(area: &Rect) -> Pt {
    (area.x + area.w / 2.0, area.y + area.h / 2.0)
}

/// The smallest area around some points.
fn around(points: &[Pt]) -> Rect {
    Rect::around(points.iter().map(|p| pt(p.0, p.1))).unwrap_or_default()
}

/// Something a line can be attached to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Body {
    pub area: Rect,
    /// Degrees, clockwise, around the middle.
    pub angle: f32,
    pub form: Form,
}

impl Body {
    pub fn rect(area: Rect) -> Self {
        Body { area, ..Body::default() }
    }

    /// The area with its rotation taken in.
    pub fn bounds(&self) -> Rect {
        if self.angle == 0.0 {
            return self.area;
        }
        let a = self.area;
        let corners = [(a.x, a.y), (a.right(), a.y), (a.right(), a.bottom()), (a.x, a.bottom())];
        around(&corners.map(|p| turn(p, mid(&a), self.angle)))
    }

    /// The middle of the four sides, as parts of width and height: top, right, bottom, left.
    pub fn anchors(&self) -> [Pt; 4] {
        match self.form {
            Form::Triangle => [(0.5, 0.0), (0.75, 0.5), (0.5, 1.0), (0.25, 0.5)],
            _ => [(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)],
        }
    }

    /// Where a relative place is on the board.
    pub fn place(&self, at: Pt) -> Pt {
        let p = (self.area.x + at.0 * self.area.w, self.area.y + at.1 * self.area.h);
        turn(p, mid(&self.area), self.angle)
    }

    fn relative(&self, p: Pt) -> Pt {
        let p = turn(p, mid(&self.area), -self.angle);
        let part = |v: f32, size: f32| if size > 0.0 { v / size } else { 0.5 };
        (part(p.0 - self.area.x, self.area.w), part(p.1 - self.area.y, self.area.h))
    }

    /// The place on the outline in the direction of `p`, relative.
    fn on_outline(&self, p: Pt) -> Pt {
        let (x, y) = self.relative(p);
        if matches!(self.form, Form::Rect | Form::Rounded) {
            let (cx, cy) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
            if (cx, cy) != (x, y) {
                return (cx, cy);
            }
            let (w, h) = (self.area.w, self.area.h);
            let sides = [(y * h, (x, 0.0)), ((1.0 - x) * w, (1.0, y)), ((1.0 - y) * h, (x, 1.0)), (x * w, (0.0, y))];
            let near = sides.iter().min_by(|a, b| a.0.total_cmp(&b.0));
            return near.map_or((0.5, 0.0), |side| side.1);
        }
        // From the middle, with every side at a distance of one.
        let (dx, dy) = ((x - 0.5) * 2.0, (y - 0.5) * 2.0);
        if dx == 0.0 && dy == 0.0 {
            return (0.5, 0.0);
        }
        let reach = match self.form {
            Form::Rect | Form::Rounded => dx.abs().max(dy.abs()),
            Form::Ellipse => dx.hypot(dy),
            Form::Diamond => dx.abs() + dy.abs(),
            // The slopes are |dx| = (1 + dy) / 2, the ground is dy = 1.
            Form::Triangle => dy.max(2.0 * dx.abs() - dy),
        };
        (0.5 + dx / reach / 2.0, 0.5 + dy / reach / 2.0)
    }

    /// Which way a line leaves at a place on the outline: right, down, left or up.
    fn way_out(&self, at: Pt) -> Pt {
        let (dx, dy) = (at.0 - 0.5, at.1 - 0.5);
        let out: Pt = if self.form == Form::Triangle && dy < 0.49 && dx != 0.0 {
            (dx.signum(), 0.0)
        } else if dx.abs() > dy.abs() {
            (dx.signum(), 0.0)
        } else {
            (0.0, if dy > 0.0 { 1.0 } else { -1.0 })
        };
        let turned = turn(out, (0.0, 0.0), self.angle);
        if turned.0.abs() > turned.1.abs() {
            (turned.0.signum(), 0.0)
        } else {
            (0.0, turned.1.signum())
        }
    }

    /// Where a line that is let go at `p` holds on: a side's middle if it is near, else that
    /// place on the outline. Deep inside the shape it is `None`: the best side, chosen anew
    /// whenever something moves. `near` is a distance on the board, so it depends on the zoom.
    pub fn catch(&self, p: Pt, near: f32) -> Option<Option<Pt>> {
        for at in self.anchors() {
            if distance(self.place(at), p) <= near {
                return Some(Some(at));
            }
        }
        let edge = self.on_outline(p);
        if distance(self.place(edge), p) <= near {
            return Some(Some(edge));
        }
        let (x, y) = self.relative(p);
        let inside = (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
        inside.then_some(None)
    }
}

/// One end of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    Free(Pt),
    /// `at` is a place in parts of width and height; `None` picks the best side.
    On { body: Body, at: Option<Pt> },
}

impl Hold {
    fn middle(&self) -> Pt {
        match self {
            Hold::Free(p) => *p,
            Hold::On { body, at: Some(at) } => body.place(*at),
            Hold::On { body, at: None } => mid(&body.area),
        }
    }

    /// The places this end may be at, each with its way out. A free end has none.
    fn choices(&self) -> Vec<(Pt, Option<Pt>)> {
        match self {
            Hold::Free(p) => vec![(*p, None)],
            Hold::On { body, at: Some(at) } => vec![(body.place(*at), Some(body.way_out(*at)))],
            Hold::On { body, at: None } => {
                body.anchors().iter().map(|at| (body.place(*at), Some(body.way_out(*at)))).collect()
            }
        }
    }

    fn bounds(&self) -> Option<Rect> {
        match self {
            Hold::Free(_) => None,
            Hold::On { body, .. } => Some(body.bounds()),
        }
    }
}

/// The finished way of a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    /// A curve has exactly four: start, two handles, end. Any other line goes from one to the
    /// next.
    pub points: Vec<Pt>,
    pub curved: bool,
}

pub fn route(mode: Mode, from: &Hold, to: &Hold, obstacles: &[Rect]) -> Path {
    let ((start, out), (end, back)) = best_sides(from, to);
    match mode {
        Mode::Straight => Path { points: vec![start, end], curved: false },
        Mode::Curve => curve(start, out, end, back),
        Mode::Elbow => Path { points: elbow(from, to, (start, out), (end, back), obstacles), curved: false },
    }
}

type Side = (Pt, Option<Pt>);

/// The pair of sides with the shortest way between them that does not start backwards.
fn best_sides(from: &Hold, to: &Hold) -> (Side, Side) {
    let mut best = None;
    let mut least = f32::MAX;
    for a in from.choices() {
        for b in to.choices() {
            let way = (b.0.0 - a.0.0, b.0.1 - a.0.1);
            let backwards = |out: Option<Pt>, sign: f32| {
                let along = out.map_or(0.0, |out| (out.0 * way.0 + out.1 * way.1) * sign);
                if along < 0.0 { MARGIN * 2.0 - along } else { 0.0 }
            };
            let cost = way.0.hypot(way.1) + backwards(a.1, 1.0) + backwards(b.1, -1.0);
            if cost < least {
                least = cost;
                best = Some((a, b));
            }
        }
    }
    best.unwrap_or(((from.middle(), None), (to.middle(), None)))
}

fn curve(start: Pt, out: Option<Pt>, end: Pt, back: Option<Pt>) -> Path {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    // A free end leaves along the longer way, so that a loose line is an S and not a bow.
    let free = if dx.abs() >= dy.abs() { (sign(dx), 0.0) } else { (0.0, sign(dy)) };
    let out = out.unwrap_or(free);
    let back = back.unwrap_or((-free.0, -free.1));
    let reach = |way: Pt, sign: f32| {
        let along = (way.0 * dx + way.1 * dy) * sign;
        let far = dx.hypot(dy);
        if along > 0.0 { (along / 2.0).max(far / 4.0) } else { (far / 2.0).min(160.0) }
    };
    let (a, b) = (reach(out, 1.0), reach(back, -1.0));
    let first = (start.0 + out.0 * a, start.1 + out.1 * a);
    let second = (end.0 + back.0 * b, end.1 + back.1 * b);
    Path { points: vec![start, first, second, end], curved: true }
}

// ---- lines with corners ----

fn elbow(from: &Hold, to: &Hold, a: Side, b: Side, obstacles: &[Rect]) -> Vec<Pt> {
    let (area_a, area_b) = (from.bounds(), to.bounds());
    // Two shapes close together: the line goes through the middle of the gap.
    let margin = match (area_a, area_b) {
        (Some(one), Some(two)) => {
            let gap_x = (two.x - one.right()).max(one.x - two.right());
            let gap_y = (two.y - one.bottom()).max(one.y - two.bottom());
            let gap = gap_x.max(gap_y);
            if gap > 0.0 { (gap / 2.0).min(MARGIN) } else { MARGIN }
        }
        _ => MARGIN,
    };
    let step = |side: Side| match side.1 {
        Some(out) => (side.0.0 + out.0 * margin, side.0.1 + out.1 * margin),
        None => side.0,
    };
    let (start, end) = (step(a), step(b));
    let own: Vec<Rect> = [area_a, area_b].into_iter().flatten().collect();
    // A shape that one of the ends stands in cannot be walked around.
    let near = around(&[start, end]).grown(200.0);
    let others: Vec<Rect> = obstacles
        .iter()
        .filter(|other| near.touches(other) && !own.contains(other))
        .map(|other| other.grown(margin))
        .filter(|other| !inside(other, start) && !inside(other, end))
        .take(MOST_OBSTACLES)
        .collect();
    let own: Vec<Rect> = own.iter().map(|area| area.grown(margin)).collect();

    let mut all = own.clone();
    all.extend(&others);
    let way = walk(start, a.1, end, b.1, &all)
        .or_else(|| walk(start, a.1, end, b.1, &own))
        .or_else(|| walk(start, a.1, end, b.1, &[]))
        .unwrap_or_else(|| vec![start, (end.0, start.1), end]);
    let mut points = vec![a.0];
    points.extend(way);
    points.push(b.0);
    straighten(points)
}

/// Whether `p` is really inside, not on the edge.
fn inside(area: &Rect, p: Pt) -> bool {
    p.0 > area.x + 0.01 && p.0 < area.right() - 0.01 && p.1 > area.y + 0.01 && p.1 < area.bottom() - 0.01
}

#[derive(PartialEq)]
struct Open {
    cost: f32,
    state: usize,
}

impl Eq for Open {}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // Turned round: the heap gives the largest first.
        other.cost.total_cmp(&self.cost).then(other.state.cmp(&self.state))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

const WAYS: [Pt; 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];

/// The cheapest way over the lines along the edges of the obstacles, the ends and the middle.
fn walk(start: Pt, out: Option<Pt>, end: Pt, back: Option<Pt>, blocked: &[Rect]) -> Option<Vec<Pt>> {
    let middle = ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0);
    let mut xs = vec![start.0, end.0, middle.0];
    let mut ys = vec![start.1, end.1, middle.1];
    for area in blocked {
        xs.extend([area.x, area.right()]);
        ys.extend([area.y, area.bottom()]);
    }
    for line in [&mut xs, &mut ys] {
        line.sort_by(f32::total_cmp);
        line.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    }
    let nearest = |line: &[f32], v: f32| line.iter().position(|x| (x - v).abs() < 0.011);
    let (wide, high) = (xs.len(), ys.len());
    let (first, last) = (
        (nearest(&xs, start.0)?, nearest(&ys, start.1)?),
        (nearest(&xs, end.0)?, nearest(&ys, end.1)?),
    );

    // A state is a crossing and the way the line came in.
    let number = |x: usize, y: usize, way: usize| (y * wide + x) * 4 + way;
    let mut cost = vec![f32::MAX; wide * high * 4];
    let mut came = vec![usize::MAX; wide * high * 4];
    let mut open = BinaryHeap::new();
    for (way, step) in WAYS.iter().enumerate() {
        if out.is_none_or(|out| out == *step) {
            let state = number(first.0, first.1, way);
            cost[state] = 0.0;
            open.push(Open { cost: 0.0, state });
        }
    }
    let mut found = None;
    let mut found_cost = f32::MAX;
    while let Some(Open { cost: so_far, state }) = open.pop() {
        if so_far >= found_cost {
            break;
        }
        if so_far > cost[state] {
            continue;
        }
        let (way, x, y) = (state % 4, state / 4 % wide, state / 4 / wide);
        if (x, y) == last {
            // The last piece goes into the shape, against its way out.
            let turn = match back {
                Some(back) if WAYS[way] == back => CORNER * 3.0,
                Some(back) if (-WAYS[way].0, -WAYS[way].1) != back => CORNER,
                _ => 0.0,
            };
            if so_far + turn < found_cost {
                found_cost = so_far + turn;
                found = Some(state);
            }
            continue;
        }
        for (next_way, step) in WAYS.iter().enumerate() {
            if (next_way + 2) % 4 == way {
                continue;
            }
            let (nx, ny) = (x as i32 + step.0 as i32, y as i32 + step.1 as i32);
            if nx < 0 || ny < 0 || nx as usize >= wide || ny as usize >= high {
                continue;
            }
            let (nx, ny) = (nx as usize, ny as usize);
            let (p, q) = ((xs[x], ys[y]), (xs[nx], ys[ny]));
            // Crossings are close enough together that the middle tells about the whole piece.
            let half = ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
            if blocked.iter().any(|area| inside(area, half)) {
                continue;
            }
            let mut length = distance(p, q);
            // Of ways that are equally long, the one through the middle looks best.
            let central = if step.0 == 0.0 { p.0 == middle.0 } else { p.1 == middle.1 };
            if central {
                length *= 0.98;
            }
            let corner = if next_way == way { 0.0 } else { CORNER };
            let next = number(nx, ny, next_way);
            let total = so_far + length + corner;
            if total < cost[next] {
                cost[next] = total;
                came[next] = state;
                open.push(Open { cost: total, state: next });
            }
        }
    }
    let mut state = found?;
    let mut points = Vec::new();
    while state != usize::MAX {
        points.push((xs[state / 4 % wide], ys[state / 4 / wide]));
        state = came[state];
    }
    points.reverse();
    Some(points)
}

/// Leaves out points that are not corners.
fn straighten(points: Vec<Pt>) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for p in points {
        if out.last().is_some_and(|last| distance(*last, p) < 0.01) {
            continue;
        }
        if let [.., a, b] = out[..] {
            let same = |f: fn(Pt) -> f32| (f(a) - f(b)).abs() < 0.01 && (f(b) - f(p)).abs() < 0.01;
            if same(|p| p.0) || same(|p| p.1) {
                out.pop();
            }
        }
        out.push(p);
    }
    if out.len() == 1 {
        out.push(out[0]);
    }
    out
}

// ---- using a path ----

impl Path {
    /// For drawing. Corners are rounded.
    pub fn drawn(&self) -> Drawn {
        let p: Vec<Point> = self.points.iter().map(|p| pt(p.0, p.1)).collect();
        if self.curved && p.len() == 4 {
            return Drawn(vec![Seg::Move(p[0]), Seg::Curve(p[1], p[2], p[3])]);
        }
        let mut out = Vec::new();
        for (i, at) in self.points.iter().enumerate() {
            if i == 0 {
                out.push(Seg::Move(p[0]));
            } else if i + 1 == p.len() {
                out.push(Seg::Line(p[i]));
            } else {
                let (last, next) = (self.points[i - 1], self.points[i + 1]);
                let round = ROUND.min(distance(last, *at) / 2.0).min(distance(*at, next) / 2.0);
                let near = |to: Pt, by: f32| {
                    let p = toward(*at, to, by);
                    pt(p.0, p.1)
                };
                // The handles make it close to a quarter of a circle.
                let handle = round * 0.448;
                out.push(Seg::Line(near(last, round)));
                out.push(Seg::Curve(near(last, handle), near(next, handle), near(next, round)));
            }
        }
        Drawn(out)
    }

    /// The line as straight pieces, close enough for the eye and the mouse.
    pub fn flat(&self) -> Vec<Pt> {
        if !self.curved || self.points.len() != 4 {
            return self.points.clone();
        }
        let p = &self.points;
        (0..=24)
            .map(|i| {
                let t = i as f32 / 24.0;
                let u = 1.0 - t;
                let parts = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                parts.iter().zip(p).fold((0.0, 0.0), |sum, (part, p)| {
                    (sum.0 + part * p.0, sum.1 + part * p.1)
                })
            })
            .collect()
    }

    pub fn bounds(&self) -> Rect {
        around(&self.flat())
    }

    pub fn distance(&self, p: Pt) -> f32 {
        self.nearest(p).1
    }

    /// The place on the line nearest to `p`, from 0 at the start to 1 at the end, and how far
    /// away it is.
    pub fn nearest(&self, p: Pt) -> (f32, f32) {
        let flat = self.flat();
        let whole = length(&flat).max(0.001);
        let (mut walked, mut best) = (0.0, (0.0, f32::MAX));
        for pair in flat.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let long = distance(a, b);
            let along = if long > 0.0 {
                (((p.0 - a.0) * (b.0 - a.0) + (p.1 - a.1) * (b.1 - a.1)) / long).clamp(0.0, long)
            } else {
                0.0
            };
            let away = distance(toward(a, b, along), p);
            if away < best.1 {
                best = ((walked + along) / whole, away);
            }
            walked += long;
        }
        best
    }

    /// The place at a part of the length. Labels stand at 0.5 unless they were moved.
    pub fn at(&self, part: f32) -> Pt {
        let flat = self.flat();
        let mut left = length(&flat) * part.clamp(0.0, 1.0);
        for pair in flat.windows(2) {
            let long = distance(pair[0], pair[1]);
            if left <= long {
                return toward(pair[0], pair[1], left);
            }
            left -= long;
        }
        flat.last().copied().unwrap_or_default()
    }

    /// The ends and the way the line points there, outwards. For the tips.
    pub fn tips(&self) -> [(Pt, Pt); 2] {
        let flat = self.flat();
        let way = |from: Pt, to: Pt| {
            let long = distance(from, to).max(0.001);
            ((to.0 - from.0) / long, (to.1 - from.1) / long)
        };
        let n = flat.len();
        if n < 2 {
            return [(Pt::default(), Pt::default()); 2];
        }
        [(flat[0], way(flat[1], flat[0])), (flat[n - 1], way(flat[n - 2], flat[n - 1]))]
    }
}

impl Tip {
    /// Whether it is painted full. An arrow is only two strokes.
    pub fn filled(self) -> bool {
        !matches!(self, Tip::None | Tip::Arrow)
    }

    /// The tip of a line `width` wide that ends at `end` going `way`.
    pub fn drawn(self, end: Pt, way: Pt, width: f32) -> Drawn {
        let size = 6.0 + width * 3.0;
        // A place behind the end and to its side.
        let at = |back: f32, side: f32| {
            pt(end.0 - way.0 * back - way.1 * side, end.1 - way.1 * back + way.0 * side)
        };
        match self {
            Tip::None => Drawn::default(),
            Tip::Arrow => {
                Drawn::lines(&[at(size, size * 0.6), at(0.0, 0.0), at(size, -size * 0.6)], false)
            }
            Tip::Triangle => {
                Drawn::lines(&[at(size, size * 0.5), at(0.0, 0.0), at(size, -size * 0.5)], true)
            }
            Tip::Diamond => {
                let (half, side) = (size * 0.6, size * 0.45);
                let corners = [at(0.0, 0.0), at(half, side), at(2.0 * half, 0.0), at(half, -side)];
                Drawn::lines(&corners, true)
            }
            Tip::Circle => {
                let r = size * 0.4;
                let c = at(r, 0.0);
                Drawn::ellipse(Rect::new(c.x - r, c.y - r, 2.0 * r, 2.0 * r))
            }
        }
    }
}

fn turn(p: Pt, around: Pt, degrees: f32) -> Pt {
    if degrees == 0.0 {
        return p;
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (dx, dy) = (p.0 - around.0, p.1 - around.1);
    (around.0 + dx * cos - dy * sin, around.1 + dx * sin + dy * cos)
}

fn distance(a: Pt, b: Pt) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// `by` further from `a` to `b`.
fn toward(a: Pt, b: Pt, by: f32) -> Pt {
    let long = distance(a, b);
    if long == 0.0 {
        return a;
    }
    (a.0 + (b.0 - a.0) * by / long, a.1 + (b.1 - a.1) * by / long)
}

fn length(points: &[Pt]) -> f32 {
    points.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
}

fn sign(v: f32) -> f32 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(x: f32, y: f32, w: f32, h: f32, at: Option<Pt>) -> Hold {
        Hold::On { body: Body::rect(Rect::new(x, y, w, h)), at }
    }

    fn square(points: &[Pt]) -> bool {
        points.windows(2).all(|p| (p[0].0 - p[1].0).abs() < 0.01 || (p[0].1 - p[1].1).abs() < 0.01)
    }

    fn misses(points: &[Pt], area: Rect) -> bool {
        points.windows(2).all(|p| {
            (0..=50).all(|i| {
                let t = i as f32 / 50.0;
                !inside(&area, (p[0].0 + (p[1].0 - p[0].0) * t, p[0].1 + (p[1].1 - p[0].1) * t))
            })
        })
    }

    #[test]
    fn straight_line_uses_facing_sides() {
        let line = route(Mode::Straight, &on(0., 0., 100., 50., None), &on(300., 0., 100., 50., None), &[]);
        assert_eq!(line.points, vec![(100., 25.), (300., 25.)]);
        assert_eq!(line.at(0.5), (200., 25.));
        assert_eq!(line.drawn(), Drawn::lines(&[pt(100., 25.), pt(300., 25.)], false));
    }

    #[test]
    fn line_follows_its_shape() {
        let before = route(Mode::Elbow, &on(0., 0., 100., 50., None), &on(300., 200., 100., 50., None), &[]);
        let after = route(Mode::Elbow, &on(0., 0., 100., 50., None), &on(0., 200., 100., 50., None), &[]);
        assert_ne!(before.points.last(), after.points.last());
        assert_eq!(after.points, vec![(50., 50.), (50., 200.)]);
    }

    #[test]
    fn elbow_bends_in_the_middle() {
        let a = on(0., 0., 100., 50., Some((1.0, 0.5)));
        let b = on(300., 200., 100., 50., Some((0.0, 0.5)));
        let line = route(Mode::Elbow, &a, &b, &[]);
        assert_eq!(line.points, vec![(100., 25.), (200., 25.), (200., 225.), (300., 225.)]);
    }

    #[test]
    fn elbow_goes_around_what_is_in_the_way() {
        let a = on(0., 0., 100., 50., Some((1.0, 0.5)));
        let b = on(400., 0., 100., 50., Some((0.0, 0.5)));
        let wall = Rect::new(200., -40., 60., 130.);
        let line = route(Mode::Elbow, &a, &b, &[wall]);
        assert!(square(&line.points), "{:?}", line.points);
        assert!(misses(&line.points, wall), "{:?}", line.points);
        assert_eq!(line.points.first(), Some(&(100., 25.)));
        assert_eq!(line.points.last(), Some(&(400., 25.)));
    }

    #[test]
    fn elbow_goes_around_its_own_shapes() {
        // Out on the right, although the other shape is on the left.
        let a = Rect::new(300., 0., 100., 50.);
        let b = Rect::new(0., 0., 100., 50.);
        for at_a in [(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)] {
            for at_b in [(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)] {
                let from = Hold::On { body: Body::rect(a), at: Some(at_a) };
                let to = Hold::On { body: Body::rect(b), at: Some(at_b) };
                let line = route(Mode::Elbow, &from, &to, &[a, b]);
                assert!(square(&line.points), "{:?}", line.points);
                assert!(misses(&line.points, a) && misses(&line.points, b), "{:?}", line.points);
            }
        }
    }

    #[test]
    fn shapes_that_overlap_still_get_a_line() {
        let line = route(Mode::Elbow, &on(0., 0., 100., 50., None), &on(20., 10., 100., 50., None), &[]);
        assert!(line.points.len() >= 2 && square(&line.points));
        let line = route(Mode::Elbow, &Hold::Free((5., 5.)), &Hold::Free((5., 5.)), &[]);
        assert_eq!(line.points, vec![(5., 5.), (5., 5.)]);
    }

    #[test]
    fn many_shapes_are_no_problem() {
        let all: Vec<Rect> = (0..400)
            .map(|i| Rect::new((i % 20) as f32 * 60., (i / 20) as f32 * 60., 30., 30.))
            .collect();
        let line = route(Mode::Elbow, &Hold::Free((-30., -30.)), &Hold::Free((1300., 1300.)), &all);
        assert!(square(&line.points));
    }

    #[test]
    fn curve_leaves_and_arrives_square() {
        let line = route(Mode::Curve, &on(0., 0., 100., 50., None), &on(300., 200., 100., 50., None), &[]);
        assert!(line.curved);
        let [(_, first), (_, last)] = line.tips();
        assert!(first.0.abs() > 0.9 || first.1.abs() > 0.9);
        assert!(last.0.abs() > 0.9 || last.1.abs() > 0.9);
        assert!(matches!(line.drawn().0[..], [Seg::Move(_), Seg::Curve(..)]));
    }

    #[test]
    fn catching_an_end() {
        let body = Body::rect(Rect::new(0., 0., 100., 60.));
        assert_eq!(body.catch((103., 31.), 8.), Some(Some((1.0, 0.5))));
        assert_eq!(body.catch((50., 30.), 8.), Some(None));
        assert_eq!(body.catch((150., 30.), 8.), None);
        let Some(Some(edge)) = body.catch((20., -3.), 8.) else { panic!() };
        assert!(edge.1.abs() < 0.001);
        let round = Body { form: Form::Ellipse, ..Body::rect(Rect::new(0., 0., 100., 100.)) };
        assert_eq!(round.catch((2., 2.), 8.), Some(None));
        let Some(Some(edge)) = round.catch((15., 15.), 8.) else { panic!() };
        assert!((edge.0 - 0.1464).abs() < 0.01);
    }

    #[test]
    fn turned_shapes() {
        let body = Body { angle: 90.0, ..Body::rect(Rect::new(0., 0., 100., 50.)) };
        let top = body.place((0.5, 0.0));
        assert!((top.0 - 75.).abs() < 0.01 && (top.1 - 25.).abs() < 0.01);
        assert_eq!(body.way_out((0.5, 0.0)), (1.0, 0.0));
        let bounds = body.bounds();
        assert!((bounds.w - 50.).abs() < 0.01 && (bounds.h - 100.).abs() < 0.01);
    }

    #[test]
    fn nearest_place_for_a_label() {
        let line = Path { points: vec![(0., 0.), (100., 0.), (100., 100.)], curved: false };
        let (part, away) = line.nearest((110., 50.));
        assert!((part - 0.75).abs() < 0.001 && (away - 10.).abs() < 0.001);
        assert_eq!(line.at(0.75), (100., 50.));
    }

    #[test]
    fn tips_are_drawn() {
        assert_eq!(Tip::None.drawn((0., 0.), (1., 0.), 2.), Drawn::default());
        let tip = Tip::Triangle.drawn((0., 0.), (1., 0.), 2.);
        assert_eq!(tip, Drawn::lines(&[pt(-12., 6.), pt(0., 0.), pt(-12., -6.)], true));
    }
}
