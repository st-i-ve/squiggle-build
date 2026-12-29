//! Ready-made boards. Ours are drawn by the code below; the user's own are saved boards.

use std::collections::HashMap;

use super::links::{
    follow, guess_size, move_slide, new_connector, new_frame, new_map, repoint, slides,
};
use super::mindmap::{Colors, Layout, NodeLook, Tree};
use super::{
    Align, Body, Canvas, Color, Connector, Dash, End, Form, FreeText, Id, Item, Line, Look, Point,
    Rect, Route, Shape, Tip, pt,
};
use crate::Text;
use crate::text::BOLD;

pub struct Template {
    pub name: &'static str,
    pub words: &'static str,
    make: fn() -> Canvas,
}

impl Template {
    pub fn canvas(&self) -> Canvas {
        (self.make)()
    }
}

pub const TEMPLATES: [Template; 8] = [
    Template { name: "Brainstorm", words: "mind map ideas", make: brainstorm },
    Template { name: "Flow chart", words: "process steps decision", make: flow },
    Template { name: "Task board", words: "kanban to do doing done", make: tasks },
    Template { name: "Weekly plan", words: "week days calendar", make: week },
    Template { name: "Timeline", words: "roadmap milestones", make: timeline },
    Template { name: "Strengths and weaknesses", words: "swot analysis", make: swot },
    Template { name: "Urgent and important", words: "matrix eisenhower priority", make: matrix },
    Template { name: "Slides", words: "presentation frames talk", make: talk },
];

const GRAY: Color = Color(1);
const RED: Color = Color(2);
const ORANGE: Color = Color(3);
const YELLOW: Color = Color(4);
const GREEN: Color = Color(5);
const TEAL: Color = Color(6);
const BLUE: Color = Color(7);
const PURPLE: Color = Color(8);

/// A filled box, or an empty one with an edge.
fn block(canvas: &mut Canvas, form: Form, fill: Color, rect: Rect, text: &str) -> Id {
    let empty = fill == Color::NONE;
    let shape = Shape {
        form,
        fill,
        line: Line {
            color: GRAY,
            width: 2.0,
            dash: if empty { Dash::Solid } else { Dash::None },
        },
        text: Text::new(text, 0),
        look: Look { size: 16.0, color: Color::INK, align: Align::Center },
    };
    let item = Item::new(rect, Body::Shape(shape));
    let id = item.id;
    canvas.put(item);
    id
}

fn title(canvas: &mut Canvas, x: f32, y: f32, w: f32, size: f32, text: &str) {
    let free = FreeText {
        text: Text::new(text, BOLD),
        look: Look { size, color: Color::INK, align: Align::Left },
        wraps: true,
    };
    canvas.put(Item::new(Rect::new(x, y, w, size * 1.4), Body::Text(free)));
}

fn arrow(canvas: &mut Canvas, from: (Id, f32, f32), to: (Id, f32, f32), label: &str) {
    let end = |(id, x, y)| End { item: Some(id), x, y, auto: false, port: 0 };
    let line = Connector {
        from: end(from),
        to: end(to),
        route: Route::Elbow,
        line: Line { color: GRAY, ..Line::default() },
        end: Tip::Triangle,
        label: Text::new(label, 0),
        label_at: 0.5,
        look: Look { size: 14.0, ..Look::default() },
        ..Connector::default()
    };
    let item = new_connector(canvas, line);
    canvas.put(item);
}

const TOP: (f32, f32) = (0.5, 0.0);
const RIGHT: (f32, f32) = (1.0, 0.5);
const BOTTOM: (f32, f32) = (0.5, 1.0);
const LEFT: (f32, f32) = (0.0, 0.5);

fn at(id: Id, side: (f32, f32)) -> (Id, f32, f32) {
    (id, side.0, side.1)
}

fn brainstorm() -> Canvas {
    let mut canvas = Canvas::default();
    let lines: Vec<(u8, String)> = [
        (0, "Topic"),
        (1, "Why"),
        (2, "What it changes"),
        (2, "For whom"),
        (1, "Ideas"),
        (2, "First idea"),
        (2, "Second idea"),
        (1, "Risks"),
        (2, "What could go wrong"),
        (1, "Next steps"),
        (2, "This week"),
        (2, "Later"),
    ]
    .into_iter()
    .map(|(depth, text)| (depth, text.to_string()))
    .collect();
    let mut tree = Tree::from_list("", &lines);
    tree.set_layout(Layout::Balanced);
    new_map(&mut canvas, pt(0.0, 0.0), &tree, &|item| {
        let look = match &item.body {
            Body::Shape(shape) if shape.look.size >= 20.0 => NodeLook::of(0, Colors::Many, 0, 0),
            Body::Shape(shape) if shape.look.size >= 16.0 => NodeLook::of(0, Colors::Many, 1, 0),
            _ => NodeLook::of(0, Colors::Many, 2, 0),
        };
        guess_size(item.text().map_or("", |text| text.as_str()), &look)
    });
    canvas
}

fn flow() -> Canvas {
    let mut canvas = Canvas::default();
    let c = &mut canvas;
    let start = block(c, Form::Ellipse, GREEN, Rect::new(20.0, 0.0, 140.0, 64.0), "Start");
    let step = block(c, Form::Rounded, BLUE, Rect::new(0.0, 124.0, 180.0, 72.0), "First step");
    let ask = block(c, Form::Diamond, YELLOW, Rect::new(-10.0, 256.0, 200.0, 120.0), "All good?");
    let fix = block(c, Form::Rounded, ORANGE, Rect::new(300.0, 280.0, 180.0, 72.0), "Fix it");
    let next = block(c, Form::Rounded, BLUE, Rect::new(0.0, 446.0, 180.0, 72.0), "Next step");
    let end = block(c, Form::Ellipse, GRAY, Rect::new(20.0, 578.0, 140.0, 64.0), "End");
    arrow(c, at(start, BOTTOM), at(step, TOP), "");
    arrow(c, at(step, BOTTOM), at(ask, TOP), "");
    arrow(c, at(ask, RIGHT), at(fix, LEFT), "No");
    arrow(c, at(fix, TOP), at(step, RIGHT), "");
    arrow(c, at(ask, BOTTOM), at(next, TOP), "Yes");
    arrow(c, at(next, BOTTOM), at(end, TOP), "");
    canvas
}

/// A frame around some columns with a head each and empty cards below.
fn columns(name: &str, heads: &[(&str, Color, &[&str])], width: f32, height: f32) -> Canvas {
    let mut canvas = Canvas::default();
    let gap = 20.0;
    let all = heads.len() as f32 * (width + gap) + gap;
    let mut frame = new_frame(&canvas, Rect::new(0.0, 0.0, all, height));
    if let Body::Frame(body) = &mut frame.body {
        body.title = name.into();
    }
    let inside = frame.id;
    canvas.put(frame);
    for (i, (head, color, cards)) in heads.iter().enumerate() {
        let x = gap + i as f32 * (width + gap);
        block(&mut canvas, Form::Rounded, *color, Rect::new(x, gap, width, 40.0), head);
        for (row, card) in cards.iter().enumerate() {
            let y = gap + 56.0 + row as f32 * 76.0;
            block(&mut canvas, Form::Rounded, Color::NONE, Rect::new(x, y, width, 64.0), card);
        }
    }
    put_in(&mut canvas, inside);
    canvas
}

/// Everything that has no parent yet goes into this frame.
fn put_in(canvas: &mut Canvas, frame: Id) {
    let ids: Vec<Id> = canvas
        .items()
        .filter(|item| item.id != frame && item.parent.is_none())
        .map(|item| item.id)
        .collect();
    for id in ids {
        canvas.modify(id, |item| item.parent = Some(frame));
    }
}

fn tasks() -> Canvas {
    let heads: [(&str, Color, &[&str]); 3] = [
        ("To do", GRAY, &["A task", "Another task", ""]),
        ("Doing", BLUE, &["What I am on"]),
        ("Done", GREEN, &["Finished"]),
    ];
    columns("Task board", &heads, 220.0, 320.0)
}

fn week() -> Canvas {
    let empty: &[&str] = &["", "", ""];
    let heads = [
        ("Monday", BLUE, empty),
        ("Tuesday", BLUE, empty),
        ("Wednesday", BLUE, empty),
        ("Thursday", BLUE, empty),
        ("Friday", BLUE, empty),
        ("Weekend", TEAL, empty),
    ];
    columns("Weekly plan", &heads, 160.0, 320.0)
}

fn timeline() -> Canvas {
    let mut canvas = Canvas::default();
    let steps = [
        ("January", "Plan", BLUE),
        ("March", "Build", PURPLE),
        ("May", "Try it out", ORANGE),
        ("July", "Finish", GREEN),
    ];
    let long = steps.len() as f32 * 220.0;
    let line = Connector {
        from: End { x: 0.0, y: 120.0, ..End::default() },
        to: End { x: long, y: 120.0, ..End::default() },
        route: Route::Straight,
        line: Line { color: GRAY, width: 4.0, dash: Dash::Solid },
        end: Tip::Triangle,
        label_at: 0.5,
        ..Connector::default()
    };
    let line = new_connector(&canvas, line);
    canvas.put(line);
    for (i, (month, what, color)) in steps.into_iter().enumerate() {
        let x = 20.0 + i as f32 * 220.0;
        title(&mut canvas, x, 70.0, 160.0, 18.0, month);
        block(&mut canvas, Form::Ellipse, color, Rect::new(x, 110.0, 20.0, 20.0), "");
        block(&mut canvas, Form::Rounded, color, Rect::new(x, 150.0, 170.0, 80.0), what);
    }
    canvas
}

/// Four fields, two by two.
fn fields(name: &str, parts: [(&str, Color); 4]) -> Canvas {
    let mut canvas = Canvas::default();
    let mut frame = new_frame(&canvas, Rect::new(0.0, 0.0, 700.0, 500.0));
    if let Body::Frame(body) = &mut frame.body {
        body.title = name.into();
    }
    let inside = frame.id;
    canvas.put(frame);
    for (i, (text, color)) in parts.into_iter().enumerate() {
        let (x, y) = (20.0 + (i % 2) as f32 * 340.0, 20.0 + (i / 2) as f32 * 240.0);
        block(&mut canvas, Form::Rounded, Color::NONE, Rect::new(x, y, 320.0, 220.0), "");
        block(&mut canvas, Form::Rounded, color, Rect::new(x + 12.0, y + 12.0, 296.0, 36.0), text);
    }
    put_in(&mut canvas, inside);
    canvas
}

fn swot() -> Canvas {
    let parts = [
        ("Strengths", GREEN),
        ("Weaknesses", RED),
        ("Chances", BLUE),
        ("Threats", ORANGE),
    ];
    fields("Strengths and weaknesses", parts)
}

fn matrix() -> Canvas {
    let parts = [
        ("Urgent and important: do", RED),
        ("Important: plan", BLUE),
        ("Urgent: hand over", YELLOW),
        ("Neither: leave", GRAY),
    ];
    fields("Urgent and important", parts)
}

fn talk() -> Canvas {
    let mut canvas = Canvas::default();
    let slides = [("Title", "What this is about"), ("Problem", "What is wrong today"), ("Answer", "What we do")];
    for (i, (name, text)) in slides.into_iter().enumerate() {
        let x = i as f32 * 860.0;
        let mut frame = new_frame(&canvas, Rect::new(x, 0.0, 800.0, 450.0));
        if let Body::Frame(body) = &mut frame.body {
            body.title = name.into();
            body.fill = Color::PAPER;
        }
        let inside = frame.id;
        canvas.put(frame);
        title(&mut canvas, x + 60.0, 70.0, 680.0, 44.0, name);
        title(&mut canvas, x + 60.0, 160.0, 680.0, 22.0, text);
        put_in(&mut canvas, inside);
    }
    canvas
}

/// Copies everything on `from` onto the board, with its middle at `at`, as one step of undo.
/// Gives the ids of the new items that belong to nothing else, for the selection.
pub fn insert(canvas: &mut Canvas, from: &Canvas, at: Point) -> Vec<Id> {
    let whole = from.items().map(|item| item.bounds()).reduce(Rect::union);
    let Some(whole) = whole else { return Vec::new() };
    let by = at - whole.center();
    let ids: HashMap<Id, Id> = from.items().map(|item| (item.id, Id::random())).collect();
    let mut copies: Vec<Item> = from.items().map(|item| (**item).clone()).collect();
    repoint(&mut copies, &ids);
    let alone = !canvas.is_open();
    canvas.begin();
    let mut new = Vec::new();
    for mut item in copies {
        item.id = ids[&item.id];
        // On top of everything, in the order it had.
        item.order = String::new();
        item.parent = item.parent.and_then(|parent| ids.get(&parent)).copied();
        item.rect = item.rect.moved(by);
        if let Body::Connector(line) = &mut item.body {
            super::links::move_line(line, by);
            for p in &mut line.path {
                *p = *p + by;
            }
        }
        if item.parent.is_none() {
            new.push(item.id);
        }
        canvas.put(item);
    }
    let all: Vec<Id> = ids.values().copied().collect();
    for frame in slides(from) {
        move_slide(canvas, ids[&frame], usize::MAX);
    }
    follow(canvas, &all);
    if alone {
        canvas.commit();
    }
    new
}

/// Some items of a board with all that belongs to them, as a board of their own: for the user's
/// templates and for export.
pub fn take(canvas: &Canvas, ids: &[Id]) -> Canvas {
    let all = canvas.with_children(ids.iter().copied());
    let mut out = Canvas::default();
    for item in canvas.items().filter(|item| all.contains(&item.id)) {
        let mut item = (**item).clone();
        if item.parent.is_some_and(|parent| !all.contains(&parent)) {
            item.parent = None;
        }
        if let Body::Connector(line) = &mut item.body {
            let ends = (line.path.first().copied(), line.path.last().copied());
            for (end, last) in [(&mut line.from, ends.0), (&mut line.to, ends.1)] {
                if end.item.is_some_and(|id| !all.contains(&id)) {
                    let p = last.unwrap_or_default();
                    *end = End { item: None, x: p.x, y: p.y, auto: false, port: 0 };
                }
            }
        }
        out.put(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::links::tree;

    #[test]
    fn every_template_can_be_put_on_a_board() {
        for template in &TEMPLATES {
            let from = template.canvas();
            let mut canvas = Canvas::default();
            let new = insert(&mut canvas, &from, pt(1000.0, 1000.0));
            assert!(!new.is_empty(), "{}", template.name);
            assert_eq!(canvas.len(), from.len(), "{}", template.name);
            let whole = canvas.items().map(|item| item.bounds()).reduce(Rect::union).unwrap();
            assert!((whole.center() - pt(1000.0, 1000.0)).len() < 2.0, "{}", template.name);
            for item in canvas.items() {
                assert!(from.get(item.id).is_none(), "ids are new");
                assert!(item.parent.is_none_or(|parent| canvas.get(parent).is_some()));
            }
            canvas.undo();
            assert!(canvas.is_empty(), "one step of undo");
        }
    }

    #[test]
    fn a_map_stays_a_map_when_copied() {
        let from = brainstorm();
        let mut canvas = Canvas::default();
        let map = insert(&mut canvas, &from, pt(0.0, 0.0))[0];
        assert_eq!(tree(&canvas, map).unwrap().root.count(), 12);
    }

    #[test]
    fn frames_keep_their_order() {
        let mut canvas = Canvas::default();
        insert(&mut canvas, &talk(), pt(0.0, 0.0));
        let names: Vec<String> = slides(&canvas)
            .iter()
            .map(|id| match &canvas.get(*id).unwrap().body {
                Body::Frame(frame) => frame.title.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(names, ["Title", "Problem", "Answer"]);
    }

    #[test]
    fn taking_a_part_lets_go_of_the_rest() {
        let from = flow();
        let line = from.items().find(|item| matches!(item.body, Body::Connector(_))).unwrap().id;
        let part = take(&from, &[line]);
        assert_eq!(part.len(), 1);
        let item = part.get(line).unwrap();
        let Body::Connector(body) = &item.body else { panic!() };
        assert_eq!((body.from.item, body.to.item), (None, None));
        assert_eq!(body.from.x, 90.0);
    }
}
