//! How a node looks. Where everything in it stands is in notes_model's canvas/nodes.rs, because
//! the mouse has to find it again.

use notes_model::Text;
use notes_model::canvas::nodes::{self, Field, HEAD, NodeBox, Row, SOCKET, STATE, Spot, WAITS};
use notes_model::canvas::path::{NODE_CORNER, Path, Seg};
use notes_model::canvas::{Align, Color, Dash, NODE_TEXT, Rect, pt};
use notes_model::day::Day;

use super::draw::{Artist, Drawing, Op, Rgba, Setting, mix};

/// The upper or the lower part of a box with round corners.
fn part(r: Rect, upper: bool) -> Path {
    let c = NODE_CORNER.min(r.h / 2.0);
    let k = c * 0.45;
    let (x, y, right, bottom) = (r.x, r.y, r.right(), r.bottom());
    Path(if upper {
        vec![
            Seg::Move(pt(x, bottom)),
            Seg::Line(pt(x, y + c)),
            Seg::Curve(pt(x, y + k), pt(x + k, y), pt(x + c, y)),
            Seg::Line(pt(right - c, y)),
            Seg::Curve(pt(right - k, y), pt(right, y + k), pt(right, y + c)),
            Seg::Line(pt(right, bottom)),
            Seg::Close,
        ]
    } else {
        vec![
            Seg::Move(pt(x, y)),
            Seg::Line(pt(right, y)),
            Seg::Line(pt(right, bottom - c)),
            Seg::Curve(pt(right, bottom - k), pt(right - k, bottom), pt(right - c, bottom)),
            Seg::Line(pt(x + c, bottom)),
            Seg::Curve(pt(x + k, bottom), pt(x, bottom - k), pt(x, bottom - c)),
            Seg::Close,
        ]
    })
}

impl Artist {
    fn plain(&self, ink: Rgba) -> Setting {
        Setting { size: NODE_TEXT, line: 18.0, bold: false, mono: false, align: Align::Left, ink }
    }

    /// One line in the middle of `area` from top to bottom, cut off where it does not fit.
    /// Returns how wide it is.
    fn node_line(&mut self, to: &mut Drawing, text: &str, set: &Setting, area: Rect) -> f32 {
        let one = text.lines().next().unwrap_or("");
        let wide = self.wide(one, set).min(area.w);
        let x = match set.align {
            Align::Left => area.x,
            Align::Center => area.x + (area.w - wide) / 2.0,
            Align::Right => area.right() - wide,
        };
        let place = Rect::new(x, area.y + (area.h - set.line) / 2.0, area.right() - x + 1.0, set.line);
        self.write_line(to, one, &Setting { align: Align::Left, ..*set }, place);
        wide
    }

    /// `hide`: this text is being written right now, in a field on top of it.
    pub(super) fn draw_node(&mut self, to: &mut Drawing, node: &NodeBox, area: Rect, hide: Option<Spot>) {
        let (ink, muted, card, border) =
            (self.palette.ink, self.palette.muted, self.palette.card, self.palette.border);
        let accent = self.palette.strong(node.color);
        let body = Path::rounded(area, NODE_CORNER);
        let bar = Rect { h: HEAD.min(area.h), ..area };
        if node.folded || area.h <= HEAD {
            to.fill(&body, mix(card, accent, 0.26));
        } else {
            to.fill(&part(bar, true), mix(card, accent, 0.26));
            to.fill(&part(Rect::new(area.x, HEAD, area.w, area.h - HEAD), false), card);
        }
        to.line(&body, border, 1.0, Dash::Solid);

        let y = HEAD / 2.0;
        let arrow = if node.folded {
            [pt(14.0, y - 4.0), pt(18.0, y), pt(14.0, y + 4.0)]
        } else {
            [pt(12.0, y - 2.0), pt(16.0, y + 2.0), pt(20.0, y - 2.0)]
        };
        to.line(&Path::lines(&arrow, false), ink, 1.5, Dash::Solid);

        let mut title = nodes::title_area(area.w);
        let done = node.kind == "task" && node.is_done();
        let state = node.shown.get(STATE).map(String::as_str);
        let (state, color) = match state {
            Some(state) => (state, if state == WAITS { muted } else { self.palette.strong(Color(2)) }),
            None if done => ("Done", self.palette.strong(Color(5))),
            None => ("", muted),
        };
        if !state.is_empty() {
            let set = Setting { size: 12.0, align: Align::Right, ..self.plain(color) };
            title.w -= self.node_line(to, state, &set, title) + 8.0;
        }
        if hide != Some(Spot::Title) && title.w > 8.0 {
            let set = Setting { bold: true, ..self.plain(if done { muted } else { ink }) };
            self.node_line(to, node.name(), &set, title);
        }

        for (i, place) in nodes::places(node, area.w, area.h) {
            self.draw_row(to, node, &node.rows()[i], place, hide == Some(Spot::Row(i)));
        }
        if node.muted {
            for op in &mut to.ops {
                match op {
                    Op::Fill { color, .. } | Op::Stroke { color, .. } | Op::Letters { color, .. } => {
                        color[3] = (f32::from(color[3]) * 0.45) as u8;
                    }
                    Op::Picture { .. } => {}
                }
            }
        }
        for row in node.rows().iter().filter(|row| row.port != 0) {
            let Some(at) = nodes::port_place(node, row.port, area.w, area.h) else { continue };
            // A socket for many lines is longer.
            let high = if row.many { SOCKET + 4.0 } else { SOCKET };
            let dot = Rect::new(at.x - SOCKET, at.y - high, 2.0 * SOCKET, 2.0 * high);
            let path = Path::rounded(dot, SOCKET);
            to.fill(&path, self.palette.strong(row.sort.color()));
            to.line(&path, self.palette.paper, 1.5, Dash::Solid);
        }
    }

    fn draw_row(&mut self, to: &mut Drawing, node: &NodeBox, row: &Row, place: Rect, hidden: bool) {
        let (ink, muted, card) = (self.palette.ink, self.palette.muted, self.palette.card);
        let field = nodes::value_area(row, place);
        let inside = nodes::text_area(row, place);
        let fed = node.fed(row);
        let shown = node.shown.get(row.id).map_or("", String::as_str);
        let left = self.plain(muted);
        let right = Setting { align: Align::Right, ..self.plain(ink) };
        if !matches!(row.field, Field::Long | Field::Show) && !row.label.is_empty() {
            self.node_line(to, row.label, &left, Rect { w: field.x - place.x - 4.0, ..place });
        }
        if row.field == Field::Show {
            let empty = shown.is_empty();
            let text = if empty { if fed { "Nothing" } else { "Nothing comes in yet" } } else { shown };
            let set = if empty {
                Setting { align: Align::Center, ..left }
            } else {
                Setting { size: 24.0, line: 32.0, bold: true, align: Align::Center, ..right }
            };
            self.node_line(to, text, &set, place);
            return;
        }
        if row.field == Field::Socket || fed {
            self.node_line(to, shown, &right, inside);
            return;
        }
        let well = mix(card, ink, 0.07);
        let value = node.value(row);
        if row.field == Field::Tick {
            let on = value == "yes";
            let square = Path::rounded(Rect::new(place.right() - 17.0, place.y + 6.0, 16.0, 16.0), 4.0);
            if on {
                to.fill(&square, self.palette.strong(Color(5)));
                let (x, y) = (place.right() - 17.0, place.y + 6.0);
                let tick = [pt(x + 4.0, y + 8.3), pt(x + 7.0, y + 11.3), pt(x + 12.0, y + 5.2)];
                to.line(&Path::lines(&tick, false), card, 1.8, Dash::Solid);
            } else {
                to.line(&square, muted, 1.5, Dash::Solid);
            }
            return;
        }
        to.fill(&Path::rounded(field, 6.0), well);
        if hidden {
            return;
        }
        match row.field {
            Field::Choice(_) => {
                self.node_line(to, node.said(row), &self.plain(ink), Rect { w: inside.w - 16.0, ..inside });
                let (x, y) = (field.right() - 13.0, field.y + field.h / 2.0);
                let arrow = [pt(x - 4.0, y - 2.0), pt(x, y + 2.0), pt(x + 4.0, y - 2.0)];
                to.line(&Path::lines(&arrow, false), muted, 1.5, Dash::Solid);
            }
            Field::Long if !value.is_empty() => {
                // As the field for writing sets it, so that nothing moves when it opens.
                let set = Setting { line: 0.0, ..self.plain(ink) };
                self.write(to, &Text::new(value, 0), &set, inside);
            }
            Field::Number => {
                self.node_line(to, value, &right, inside);
            }
            _ => {
                let day = if row.field == Field::Date { Day::parse(value).map(Day::short) } else { None };
                let text = day.as_deref().unwrap_or(value);
                let (text, ink) = if text.is_empty() { (empty_text(row), self.palette.muted) } else { (text, ink) };
                // An empty long text has its hint where the first line would be.
                let h = if row.field == Field::Long { inside.h.min(nodes::ROW - 10.0) } else { inside.h };
                self.node_line(to, text, &self.plain(ink), Rect { h, ..inside });
            }
        }
    }
}

fn empty_text(row: &Row) -> &'static str {
    match row.field {
        Field::Long => "Write here",
        Field::Date => "No day",
        _ => "Empty",
    }
}
