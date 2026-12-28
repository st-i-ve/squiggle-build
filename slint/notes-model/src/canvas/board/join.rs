//! Boxes joined by hand: the four dots around the box under the mouse, lines pulled out of its
//! edge, and the places where lines cross.

use super::super::links::{self, Crossing};
use super::super::{End, Tip};
use super::*;

/// All in pixels. How far outside of its side a dot stands, how near the mouse has to be to take
/// it, and from how far away the box shows its dots.
const OUT: f32 = 14.0;
const TAKE: f32 = 9.0;
const ZONE: f32 = 26.0;
/// Smaller boxes than this would be covered by their own dots.
const LEAST_SIDE: f32 = 26.0;
/// Between a box and the next one that a click on its dot makes.
const APART: f32 = 80.0;
/// The box that takes the place of a crossing.
const KNOT: f32 = 32.0;

/// Where a line starts that is about to be pulled out of a box.
#[derive(Clone, Copy)]
pub(super) struct Start {
    pub end: End,
    /// The dot it came from: 0 to 3, from the top around the clock.
    pub side: Option<usize>,
}

/// The dots of one box, on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ports {
    pub on: Id,
    pub at: [Point; 4],
    /// The one that a press would take.
    pub hot: Option<usize>,
}

const WAYS: [Point; 4] = [
    Point { x: 0.0, y: -1.0 },
    Point { x: 1.0, y: 0.0 },
    Point { x: 0.0, y: 1.0 },
    Point { x: -1.0, y: 0.0 },
];

impl Board {
    fn has_ports(&self, item: &Item) -> bool {
        links::can_hold(item)
            && !matches!(item.body, Body::Node(_))
            && !item.locked
            && item.node.is_null()
            && !matches!(item.body, Body::Frame(_) | Body::Group(_))
            && item.rect.w.min(item.rect.h) * self.view.zoom >= LEAST_SIDE
    }

    /// The box under the mouse, or the nearest one that it has just left.
    fn port_box<'a>(&self, canvas: &'a Canvas, screen: Point) -> Option<&'a Rc<Item>> {
        let p = self.view.to_board(screen);
        let away = |item: &Item| {
            let p = p.turned(item.rect.center(), -item.turn);
            let r = item.rect;
            pt((r.x - p.x).max(p.x - r.right()).max(0.0), (r.y - p.y).max(p.y - r.bottom()).max(0.0)).len()
        };
        let zone = ZONE / self.view.zoom;
        let mut best: Option<(f32, &Rc<Item>)> = None;
        for item in canvas.items().rev().filter(|item| self.has_ports(item)) {
            let away = away(item);
            // From the top down, so the first of several is the one that is seen.
            if away <= zone && best.is_none_or(|(least, _)| away < least) {
                best = Some((away, item));
            }
        }
        best.map(|(_, item)| item)
    }

    pub fn ports(&self, canvas: &Canvas) -> Option<Ports> {
        let quiet = matches!(self.gesture, Gesture::None | Gesture::Press { .. });
        if self.tool != Tool::Select || !quiet || self.editing.is_some() || self.space {
            return None;
        }
        self.ports_at(canvas, self.pointer)
    }

    fn ports_at(&self, canvas: &Canvas, screen: Point) -> Option<Ports> {
        let item = self.port_box(canvas, screen)?;
        let anchors = links::anchors(item);
        let mut at = anchors;
        for (i, at) in at.iter_mut().enumerate() {
            let way = WAYS[i].turned(pt(0.0, 0.0), item.turn);
            *at = self.view.to_screen(*at) + way * OUT;
        }
        let hot = (0..4).find(|i| (at[*i] - screen).len() <= TAKE);
        Some(Ports { on: item.id, at, hot })
    }

    /// The start of the line that a drag from here would pull out: at a dot, or at the edge of a
    /// box that is not selected. A selected one is resized there, and an empty one can only be
    /// taken by its edge.
    pub(super) fn start_at(&self, canvas: &Canvas, screen: Point) -> Option<(Id, Start)> {
        if let Some(Ports { on, hot: Some(side), .. }) = self.ports_at(canvas, screen) {
            let item = canvas.get(on)?;
            let end = links::edge_of(item, links::anchors(item)[side], 0.5)?;
            return Some((on, Start { end, side: Some(side) }));
        }
        let at = self.view.to_board(screen);
        let id = self.item_at(canvas, at)?;
        let item = canvas.get(id).filter(|item| self.has_ports(item))?;
        let solid = match &item.body {
            Body::Shape(shape) => shape.fill != Color::NONE,
            Body::Note(_) | Body::Picture(_) => true,
            _ => false,
        };
        let grouped = edit::outermost(canvas, id, self.inside) != id;
        if !solid || grouped || self.selected.contains(&id) {
            return None;
        }
        let end = links::edge_of(item, at, NEAR / self.view.zoom)?;
        Some((id, Start { end, side: None }))
    }

    /// The mouse has gone far enough: the line comes out of the box and follows it.
    pub(super) fn pull_line(&mut self, canvas: &mut Canvas, from: End, at: Point) -> Gesture {
        let to = End { item: None, x: at.x, y: at.y, auto: false, port: 0 };
        let line = Connector { from, to, ..self.defaults.connector.clone() };
        let item = links::new_connector(canvas, line);
        let id = item.id;
        canvas.begin();
        canvas.put(item);
        self.selected = vec![id];
        Gesture::Part(tools::Part::End { id, last: true, new: true })
    }

    /// A click on a dot: another box like this one on that side, joined to it and ready for its
    /// text.
    pub(super) fn add_beside(&mut self, canvas: &mut Canvas, id: Id, start: Start) {
        let Some(side) = start.side else { return };
        let Some(item) = canvas.get(id).cloned() else { return };
        let mut new = Item::new(item.rect, Body::Shape(self.defaults.shape.clone()));
        if let Body::Shape(shape) = &item.body {
            new.body = Body::Shape(Shape { text: Text::default(), ..shape.clone() });
        } else {
            new.rect.w = new.rect.w.min(200.0);
            new.rect.h = new.rect.h.min(100.0);
        }
        new.parent = item.parent;
        let way = WAYS[side].turned(pt(0.0, 0.0), item.turn);
        let bounds = item.rect.turned(item.turn);
        let far = |old: f32, new: f32| (old + new) / 2.0 + APART;
        let step = pt(way.x * far(bounds.w, new.rect.w), way.y * far(bounds.h, new.rect.h));
        let first = item.rect.center() + step;
        let aside = pt(way.y.abs() * (new.rect.w + 24.0), way.x.abs() * (new.rect.h + 24.0));
        // Beside what is there already: once on this side, once on the other, further and further.
        for turn in 0..12 {
            let far = ((turn + 1) / 2) as f32 * if turn % 2 == 0 { -1.0 } else { 1.0 };
            let center = first + aside * far;
            new.rect.x = center.x - new.rect.w / 2.0;
            new.rect.y = center.y - new.rect.h / 2.0;
            let free = canvas.items().all(|other| {
                other.hidden()
                    || matches!(other.body, Body::Connector(_) | Body::Frame(_) | Body::Pen(_))
                    || !other.rect.turned(other.turn).touches(&new.rect)
            });
            if free {
                break;
            }
        }
        let new_id = new.id;
        let to = End { item: Some(new_id), x: 0.5, y: 0.5, auto: true, port: 0 };
        canvas.begin();
        canvas.put(new);
        let line = Connector { from: start.end, to, ..self.defaults.connector.clone() };
        let line = Item { parent: item.parent, ..links::new_connector(canvas, line) };
        let line_id = line.id;
        canvas.put(line);
        links::adopt(canvas, &[new_id, line_id]);
        edit::settle(canvas);
        // `edit` goes on with this step, so that the box and its first text are one undo.
        self.edit(canvas, new_id);
        self.show_item(canvas, new_id);
        self.added = Some(self.pointer);
    }

    /// Whether the crossings are offered now.
    pub fn offers_crossings(&self) -> bool {
        self.tool == Tool::Select
            && matches!(self.gesture, Gesture::None)
            && self.editing.is_none()
            && !self.space
            && self.view.zoom >= 0.35
    }

    /// Puts a box where lines cross, and each of the lines becomes two that meet in it.
    pub fn add_knot(&mut self, canvas: &mut Canvas, crossing: &Crossing) -> bool {
        self.finish_text(canvas);
        let lines: Vec<Rc<Item>> = crossing
            .lines
            .iter()
            .filter_map(|id| canvas.get(*id))
            .filter(|item| !item.locked && matches!(item.body, Body::Connector(_)))
            .cloned()
            .collect();
        let Some(first) = lines.first().filter(|_| lines.len() > 1) else { return false };
        let half = KNOT / 2.0;
        let rect = Rect::new(crossing.at.x - half, crossing.at.y - half, KNOT, KNOT);
        let shape = Shape { form: Form::Ellipse, text: Text::default(), ..self.defaults.shape.clone() };
        let mut knot = Item::new(rect, Body::Shape(shape));
        knot.parent = first.parent.filter(|_| lines.iter().all(|line| line.parent == first.parent));
        let knot_id = knot.id;
        canvas.begin();
        canvas.put(knot);
        let mut new = vec![knot_id];
        for item in lines {
            let Body::Connector(line) = &item.body else { continue };
            let part = links::path_of(line).nearest((crossing.at.x, crossing.at.y)).0.clamp(0.01, 0.99);
            let hold = End { item: Some(knot_id), x: 0.5, y: 0.5, auto: true, port: 0 };
            let mut before = Connector { to: hold, end: Tip::None, ..line.clone() };
            let mut after = Connector { from: hold, start: Tip::None, ..line.clone() };
            // The label stays on the half that it was on.
            if line.label_at <= part {
                before.label_at = line.label_at / part;
                after.label = Text::default();
                after.label_at = 0.5;
            } else {
                after.label_at = (line.label_at - part) / (1.0 - part);
                before.label = Text::default();
                before.label_at = 0.5;
            }
            canvas.modify(item.id, |item| item.body = Body::Connector(before));
            let after = Item { parent: item.parent, ..links::new_connector(canvas, after) };
            new.push(after.id);
            canvas.put(after);
        }
        links::adopt(canvas, &new);
        edit::settle(canvas);
        canvas.commit();
        self.selected = vec![knot_id];
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO: Keys = Keys { shift: false, control: false, alt: false };

    fn boxes(places: &[(f32, f32)]) -> (Canvas, Board, Vec<Id>) {
        let mut canvas = Canvas::default();
        let mut ids = Vec::new();
        for (x, y) in places {
            let shape = Shape { fill: Color(7), ..Shape::default() };
            let item = Item::new(Rect::new(*x, *y, 100.0, 100.0), Body::Shape(shape));
            ids.push(item.id);
            canvas.put(item);
        }
        (canvas, Board { size: (1000.0, 800.0), ..Board::default() }, ids)
    }

    fn drag(board: &mut Board, canvas: &mut Canvas, from: (f32, f32), to: (f32, f32)) {
        board.press(canvas, pt(from.0, from.1), NO);
        board.moved(canvas, pt((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0), NO);
        board.moved(canvas, pt(to.0, to.1), NO);
        board.release(canvas);
    }

    fn lines(canvas: &Canvas) -> Vec<Connector> {
        let line = |item: &Rc<Item>| match &item.body {
            Body::Connector(line) => Some(line.clone()),
            _ => None,
        };
        canvas.items().filter_map(line).collect()
    }

    #[test]
    fn from_a_dot_and_from_the_edge_to_another_box() {
        let (mut canvas, mut board, ids) = boxes(&[(0.0, 0.0), (300.0, 0.0)]);
        board.moved(&mut canvas, pt(105.0, 50.0), NO);
        let ports = board.ports(&canvas).unwrap();
        assert_eq!((ports.on, ports.at[1]), (ids[0], pt(114.0, 50.0)));
        for from in [(114.0, 50.0), (99.0, 30.0)] {
            board.selected.clear();
            drag(&mut board, &mut canvas, from, (350.0, 50.0));
            let all = lines(&canvas);
            let line = all.last().unwrap();
            assert_eq!((line.from.item, line.to.item), (Some(ids[0]), Some(ids[1])));
        }
        assert_eq!(lines(&canvas).len(), 2);
        // The boxes stayed where they were.
        assert_eq!(canvas.get(ids[0]).unwrap().rect.x, 0.0);
        canvas.undo();
        canvas.undo();
        assert_eq!(canvas.len(), 2);
    }

    #[test]
    fn a_box_is_still_moved_by_its_inside_and_resized_by_its_edge() {
        let (mut canvas, mut board, ids) = boxes(&[(0.0, 0.0)]);
        drag(&mut board, &mut canvas, (50.0, 50.0), (150.0, 50.0));
        assert_eq!(canvas.get(ids[0]).unwrap().rect.x, 100.0);
        // Now it is selected.
        drag(&mut board, &mut canvas, (200.0, 30.0), (260.0, 30.0));
        assert!(canvas.get(ids[0]).unwrap().rect.w > 140.0);
        assert!(lines(&canvas).is_empty());
    }

    #[test]
    fn a_click_on_the_edge_selects_and_on_a_dot_adds_a_box() {
        let (mut canvas, mut board, ids) = boxes(&[(0.0, 0.0), (180.0, 0.0)]);
        board.press(&mut canvas, pt(99.0, 30.0), NO);
        board.release(&mut canvas);
        assert_eq!((board.selected.clone(), canvas.len()), (vec![ids[0]], 2));
        board.press(&mut canvas, pt(114.0, 50.0), NO);
        board.release(&mut canvas);
        assert_eq!(canvas.len(), 4);
        let new = board.editing.unwrap();
        // Not on the box that is there already.
        let rect = canvas.get(new).unwrap().rect;
        assert!(!rect.touches(&canvas.get(ids[1]).unwrap().rect), "{rect:?}");
        // The second half of a double click.
        board.press(&mut canvas, pt(114.0, 50.0), NO);
        board.release(&mut canvas);
        board.double_press(&mut canvas, pt(114.0, 50.0));
        assert_eq!((canvas.len(), board.editing), (4, Some(new)));
        board.typed(&mut canvas, "Next");
        board.finish_text(&mut canvas);
        canvas.undo();
        assert_eq!(canvas.len(), 2);
    }

    #[test]
    fn a_box_where_lines_cross() {
        let (mut canvas, mut board, ids) =
            boxes(&[(0.0, 0.0), (400.0, 400.0), (400.0, 0.0), (0.0, 400.0)]);
        let end = |id| End { item: Some(id), x: 0.5, y: 0.5, auto: true, port: 0 };
        for (from, to) in [(0, 1), (2, 3)] {
            let line = Connector {
                from: end(ids[from]),
                to: end(ids[to]),
                route: super::super::super::Route::Straight,
                end: Tip::Arrow,
                label: Text::new("Label", 0),
                label_at: 0.2,
                ..Connector::default()
            };
            let item = links::new_connector(&canvas, line);
            canvas.put(item);
        }
        let found = links::crossings(&canvas);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lines.len(), 2);
        assert!((found[0].at.y - 250.0).abs() < 1.0, "{found:?}");
        assert!(board.offers_crossings());
        assert!(board.add_knot(&mut canvas, &found[0]));
        let knot = board.selected[0];
        let all = lines(&canvas);
        assert_eq!(all.len(), 4);
        assert_eq!(all.iter().filter(|line| line.to.item == Some(knot)).count(), 2);
        assert_eq!(all.iter().filter(|line| line.from.item == Some(knot)).count(), 2);
        // Arrows only where the lines arrive, and the label only once.
        assert!(all.iter().all(|line| (line.end == Tip::Arrow) == (line.from.item == Some(knot))));
        assert_eq!(all.iter().filter(|line| !line.label.is_empty()).count(), 2);
        assert!(links::crossings(&canvas).is_empty());
        canvas.undo();
        assert_eq!((canvas.len(), lines(&canvas).len()), (6, 2));
    }
}
