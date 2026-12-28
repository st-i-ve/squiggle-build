//! Points and rectangles in board units. One unit is one pixel at 100 % zoom; y grows downwards.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}

impl std::ops::Add for Point {
    type Output = Point;
    fn add(self, other: Point) -> Point {
        pt(self.x + other.x, self.y + other.y)
    }
}

impl std::ops::Sub for Point {
    type Output = Point;
    fn sub(self, other: Point) -> Point {
        pt(self.x - other.x, self.y - other.y)
    }
}

impl std::ops::Mul<f32> for Point {
    type Output = Point;
    fn mul(self, by: f32) -> Point {
        pt(self.x * by, self.y * by)
    }
}

impl Point {
    pub fn len(self) -> f32 {
        self.x.hypot(self.y)
    }

    /// Turned clockwise on the screen around `center`.
    pub fn turned(self, center: Point, degrees: f32) -> Point {
        if degrees == 0.0 {
            return self;
        }
        let (sin, cos) = degrees.to_radians().sin_cos();
        let d = self - center;
        center + pt(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
    }
}

/// `w` and `h` are never negative.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    /// The rectangle with these two points as opposite corners, in any order.
    pub fn span(a: Point, b: Point) -> Rect {
        Rect::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
    }

    /// The smallest one around all points. `None` without points.
    pub fn around(points: impl IntoIterator<Item = Point>) -> Option<Rect> {
        points.into_iter().map(|p| Rect::new(p.x, p.y, 0.0, 0.0)).reduce(Rect::union)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> Point {
        pt(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn corners(&self) -> [Point; 4] {
        let (r, b) = (self.right(), self.bottom());
        [pt(self.x, self.y), pt(r, self.y), pt(r, b), pt(self.x, b)]
    }

    pub fn union(self, other: Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let (r, b) = (self.right().max(other.right()), self.bottom().max(other.bottom()));
        Rect::new(x, y, r - x, b - y)
    }

    pub fn grown(self, by: f32) -> Rect {
        let (w, h) = ((self.w + 2.0 * by).max(0.0), (self.h + 2.0 * by).max(0.0));
        Rect::new(self.x - by, self.y - by, w, h)
    }

    pub fn moved(self, by: Point) -> Rect {
        Rect::new(self.x + by.x, self.y + by.y, self.w, self.h)
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn covers(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn touches(&self, other: &Rect) -> bool {
        other.x <= self.right()
            && other.right() >= self.x
            && other.y <= self.bottom()
            && other.bottom() >= self.y
    }

    /// The upright box around this one after turning it around its own centre.
    pub fn turned(self, degrees: f32) -> Rect {
        if degrees == 0.0 {
            return self;
        }
        let center = self.center();
        Rect::around(self.corners().map(|p| p.turned(center, degrees))).unwrap_or(self)
    }
}

/// How far `p` is from the line between `a` and `b`.
pub fn distance_to_line(p: Point, a: Point, b: Point) -> f32 {
    let d = b - a;
    let len2 = d.x * d.x + d.y * d.y;
    if len2 == 0.0 {
        return (p - a).len();
    }
    let t = (((p.x - a.x) * d.x + (p.y - a.y) * d.y) / len2).clamp(0.0, 1.0);
    (p - (a + d * t)).len()
}

/// Whether `p` is inside the closed shape with these corners.
pub fn in_polygon(p: Point, corners: &[Point]) -> bool {
    let mut inside = false;
    let mut before = match corners.last() {
        Some(last) => *last,
        None => return false,
    };
    for corner in corners {
        if (corner.y > p.y) != (before.y > p.y)
            && p.x < (before.x - corner.x) * (p.y - corner.y) / (before.y - corner.y) + corner.x
        {
            inside = !inside;
        }
        before = *corner;
    }
    inside
}
