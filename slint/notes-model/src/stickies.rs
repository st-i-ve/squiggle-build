//! Sticky notes: small coloured notes on a wall of their own, outside of the pages. Any of them
//! can be put on a whiteboard, as a copy.
//!
//! `stickies.json` keeps whatever this version does not know.

use serde_json::{Map, Value, json};

use crate::canvas::{Body, Canvas, Color, Item, Note, Rect};
use crate::library::{is_uid, new_uid};
use crate::{Block, Kind, Text};

/// How wide a note is on a whiteboard, and the least height.
const WIDE: f32 = 240.0;
const HIGH: f32 = 140.0;
/// Between a new note and what is on the board already.
const APART: f32 = 40.0;
const OPEN: &str = "☐ ";
const DONE: &str = "☑ ";
/// The same two while somebody writes: the app's font has these, and they are as long in bytes,
/// so the caret stays right.
const OPEN_SHOWN: &str = "□ ";
const DONE_SHOWN: &str = "■ ";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sticky {
    pub uid: String,
    /// Lines that start with "☐ " or "☑ " have a box to tick.
    pub text: String,
    /// 1 to 8 like the colours of text, 0: like paper.
    pub color: u8,
    pub pinned: bool,
    /// Milliseconds since 1970.
    pub edited: u64,
    rest: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    None,
    Open,
    Done,
}

/// A line without its mark, and its box. What people type for a box counts too.
pub fn read_line(line: &str) -> (Mark, &str) {
    let marks = [(OPEN, Mark::Open), (DONE, Mark::Done), (OPEN_SHOWN, Mark::Open), (DONE_SHOWN, Mark::Done), ("[ ] ", Mark::Open), ("[] ", Mark::Open), ("[x] ", Mark::Done), ("[X] ", Mark::Done)];
    for (mark, kind) in marks {
        if let Some(rest) = line.strip_prefix(mark) {
            return (kind, rest);
        }
        if line == mark.trim_end() {
            return (kind, "");
        }
    }
    (Mark::None, line)
}

fn write_line(tick: Mark, text: &str) -> String {
    match tick {
        Mark::None => text.to_string(),
        Mark::Open => format!("{OPEN}{text}"),
        Mark::Done => format!("{DONE}{text}"),
    }
}

/// The marks at the start of lines in another form.
fn swap_marks(text: &str, marks: [(&str, &str); 2]) -> String {
    let swap = |line: &str| {
        for (from, to) in marks {
            if let Some(rest) = line.strip_prefix(from) {
                return format!("{to}{rest}");
            }
        }
        line.to_string()
    };
    text.split('\n').map(swap).collect::<Vec<_>>().join("\n")
}

/// The text of a note for the field it is written in.
pub fn to_field(text: &str) -> String {
    swap_marks(text, [(OPEN, OPEN_SHOWN), (DONE, DONE_SHOWN)])
}

/// What the field has, as it is kept.
pub fn from_field(text: &str) -> String {
    swap_marks(text, [(OPEN_SHOWN, OPEN), (DONE_SHOWN, DONE)])
}

impl Sticky {
    pub fn new(color: u8, now: u64) -> Sticky {
        Sticky { uid: new_uid(), color, edited: now, ..Default::default() }
    }

    pub fn is_blank(&self) -> bool {
        self.text.lines().all(|line| read_line(line).1.trim().is_empty())
    }

    /// What Enter does in a list: the next line gets a box too, and an empty one loses its own.
    /// `at` is where the new line break stands. Returns the text and the caret.
    pub fn after_enter(text: &str, at: usize) -> Option<(String, usize)> {
        let before = text.get(..at)?.strip_suffix('\n').map(|_| &text[..at - 1])?;
        let from = before.rfind('\n').map_or(0, |i| i + 1);
        let (tick, words) = read_line(&before[from..]);
        if tick == Mark::None {
            return None;
        }
        if words.is_empty() {
            return Some((format!("{}{}", &text[..from], &text[at..]), from));
        }
        // A box that was typed as "[]" is a real one from here on.
        let start = format!("{}{}\n{OPEN}", &text[..from], write_line(tick, words));
        Some((format!("{start}{}", &text[at..]), start.len()))
    }

    /// Boxes that were typed as "[ ]" become real ones.
    pub fn tidy(&mut self) {
        self.change_lines(|_, tick, text| write_line(tick, text));
    }

    /// Ticks a line or takes the tick away.
    pub fn tick(&mut self, line: usize) {
        self.change_lines(|i, tick, text| {
            let new = match tick {
                Mark::Open if i == line => Mark::Done,
                Mark::Done if i == line => Mark::Open,
                same => same,
            };
            write_line(new, text)
        });
    }

    /// Every line with words gets a box, or if all of them have one, none does.
    pub fn toggle_list(&mut self) {
        let boxed = |line: &str| read_line(line).0 != Mark::None || line.trim().is_empty();
        let all = !self.is_blank() && self.text.lines().all(boxed);
        if self.text.is_empty() {
            self.text = OPEN.to_string();
            return;
        }
        self.change_lines(|_, tick, text| match tick {
            _ if all => text.to_string(),
            Mark::None if !text.trim().is_empty() => write_line(Mark::Open, text),
            tick => write_line(tick, text),
        });
    }

    fn change_lines(&mut self, change: impl Fn(usize, Mark, &str) -> String) {
        let lines = self.text.split('\n').enumerate();
        let new: Vec<String> = lines.map(|(i, line)| {
            let (tick, text) = read_line(line);
            change(i, tick, text)
        }).collect();
        self.text = new.join("\n");
    }

    /// As it looks on a whiteboard, in blocks like those of a page.
    pub fn to_blocks(&self) -> Vec<Block> {
        let block = |line: &str| {
            let (tick, text) = read_line(line);
            let kind = if tick == Mark::None { Kind::P } else { Kind::Todo };
            Block { done: tick == Mark::Done, ..Block::new(kind, Text::new(text, 0)) }
        };
        self.text.trim_end().split('\n').map(block).collect()
    }

    fn from_value(value: &Value) -> Option<Sticky> {
        let mut rest = value.as_object()?.clone();
        let uid = rest.remove("id")?.as_str().filter(|uid| is_uid(uid))?.to_string();
        let text = rest.remove("text").and_then(|text| text.as_str().map(str::to_string));
        let number = |value: Option<Value>| value.and_then(|n| n.as_u64()).unwrap_or(0);
        Some(Sticky {
            uid,
            text: text.unwrap_or_default(),
            color: number(rest.remove("color")).min(8) as u8,
            pinned: rest.remove("pinned") == Some(Value::Bool(true)),
            edited: number(rest.remove("edited")),
            rest,
        })
    }

    fn to_value(&self) -> Value {
        let mut map = self.rest.clone();
        map.insert("id".into(), self.uid.as_str().into());
        map.insert("text".into(), self.text.as_str().into());
        map.insert("color".into(), self.color.into());
        map.insert("pinned".into(), self.pinned.into());
        map.insert("edited".into(), self.edited.into());
        Value::Object(map)
    }
}

/// `None`: the file makes no sense, so it must not be written over.
pub fn from_json(json: &str) -> Option<Vec<Sticky>> {
    let value: Value = serde_json::from_str(json).ok()?;
    let list = value.get("notes")?.as_array()?;
    Some(list.iter().filter_map(Sticky::from_value).collect())
}

pub fn to_json(list: &[Sticky]) -> String {
    let notes: Vec<Value> = list.iter().map(Sticky::to_value).collect();
    json!({ "version": 1, "notes": notes }).to_string()
}

/// Whether all words of the search are in the note.
pub fn fits(note: &Sticky, query: &str) -> bool {
    let text = note.text.to_lowercase();
    query.to_lowercase().split_whitespace().all(|word| text.contains(word))
}

/// The order on the wall: pinned ones first, otherwise as they are in the list.
pub fn shown(list: &[Sticky], query: &str) -> Vec<usize> {
    let fitting = |pinned: bool| {
        list.iter().enumerate().filter(move |(_, note)| note.pinned == pinned && fits(note, query)).map(|(i, _)| i)
    };
    fitting(true).chain(fitting(false)).collect()
}

/// Puts notes of these heights into columns, each where the most room is. Returns left and top.
pub fn wall(heights: &[f32], columns: usize, width: f32, gap: f32) -> (Vec<(f32, f32)>, f32) {
    let mut ends = vec![0.0f32; columns.max(1)];
    let mut places = Vec::with_capacity(heights.len());
    for height in heights {
        // The leftmost of those that end highest.
        let best = (0..ends.len()).rev().min_by(|a, b| ends[*a].total_cmp(&ends[*b])).unwrap_or(0);
        let best = (0..=best).find(|i| ends[*i] <= ends[best] + 0.5).unwrap_or(best);
        places.push((best as f32 * (width + gap), ends[best]));
        ends[best] += height + gap;
    }
    (places, ends.into_iter().fold(0.0, f32::max))
}

/// Puts a copy of a note on a whiteboard, in the middle of `at`, or else beside what is there, as
/// a step to undo. Returns its id.
pub fn put_on_board(canvas: &mut Canvas, note: &Sticky, at: Option<(f32, f32)>) -> crate::canvas::Id {
    let mut blocks = note.to_blocks();
    crate::canvas::edit::name_blocks(&mut blocks);
    let lines: usize = note.text.lines().map(|line| 1 + line.chars().count() / 26).sum();
    let height = (32.0 + lines as f32 * 30.0).max(HIGH);
    let there = canvas.items().filter(|item| !item.hidden()).map(|item| item.bounds()).reduce(Rect::union);
    let (x, y) = match (at, there) {
        (Some((x, y)), _) => (x - WIDE / 2.0, y - height / 2.0),
        (None, Some(all)) => (all.x + all.w + APART, all.y),
        (None, None) => (0.0, 0.0),
    };
    let fill = if note.color == 0 { Color::NONE } else { Color(note.color) };
    let item = Item::new(Rect::new(x, y, WIDE, height), Body::Note(Note { blocks, fill }));
    let id = item.id;
    canvas.begin();
    canvas.put(item);
    canvas.commit();
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str) -> Sticky {
        Sticky { text: text.into(), ..Sticky::new(3, 5) }
    }

    #[test]
    fn the_file_keeps_everything() {
        let mut list = vec![note("Milk\n☑ Eggs"), Sticky { pinned: true, ..note("Call") }];
        list[0].rest.insert("later".into(), json!([1]));
        assert_eq!(from_json(&to_json(&list)), Some(list));
        assert_eq!(from_json("{}"), None);
        assert_eq!(from_json("x"), None);
        // One without a proper name is left out, not everything.
        assert_eq!(from_json(r#"{"notes":[{"id":"../x","text":"a"}]}"#), Some(vec![]));
    }

    #[test]
    fn ticks_and_lists() {
        let mut one = note("Milk\n\nEggs");
        one.toggle_list();
        assert_eq!(one.text, "☐ Milk\n\n☐ Eggs");
        one.tick(2);
        one.tick(1);
        assert_eq!(one.text, "☐ Milk\n\n☑ Eggs");
        one.tick(2);
        one.toggle_list();
        assert_eq!(one.text, "Milk\n\nEggs");
        let mut typed = note("[ ] Milk\n[x] Eggs\n[]");
        typed.tidy();
        assert_eq!(typed.text, "☐ Milk\n☑ Eggs\n☐ ");
        let mut empty = note("");
        empty.toggle_list();
        assert_eq!(empty.text, "☐ ");
        assert!(empty.is_blank());
    }

    #[test]
    fn the_field_has_marks_its_font_knows() {
        let kept = "☐ Milk\n☑ Eggs ☐ \n\n[] x";
        let shown = to_field(kept);
        assert_eq!(shown, "□ Milk\n■ Eggs ☐ \n\n[] x");
        assert_eq!(shown.len(), kept.len());
        assert_eq!(from_field(&shown), kept);
    }

    #[test]
    fn enter_in_a_list() {
        assert_eq!(Sticky::after_enter("☑ a\nb", 6), Some(("☑ a\n☐ b".into(), 10)));
        assert_eq!(Sticky::after_enter("☐ a\n☐ \nb", 11), Some(("☐ a\nb".into(), 6)));
        assert_eq!(Sticky::after_enter("a\n[] b\n", 7), Some(("a\n☐ b\n☐ ".into(), 12)));
        assert_eq!(Sticky::after_enter("■ a\n", 6), Some(("☑ a\n☐ ".into(), 10)));
        assert_eq!(Sticky::after_enter("a\n", 2), None);
        assert_eq!(Sticky::after_enter("", 0), None);
        assert_eq!(Sticky::after_enter("ä", 1), None);
    }

    #[test]
    fn pinned_ones_come_first_and_search_narrows() {
        let list = [note("Buy milk"), Sticky { pinned: true, ..note("Call Ana") }, note("Milk the cow")];
        assert_eq!(shown(&list, ""), [1, 0, 2]);
        assert_eq!(shown(&list, "MILK cow"), [2]);
    }

    #[test]
    fn the_wall_fills_the_shortest_column() {
        let (places, height) = wall(&[100.0, 50.0, 80.0, 30.0], 2, 200.0, 10.0);
        assert_eq!(places, [(0.0, 0.0), (210.0, 0.0), (210.0, 60.0), (0.0, 110.0)]);
        assert_eq!(height, 150.0);
        assert_eq!(wall(&[], 0, 1.0, 1.0), (vec![], 0.0));
    }

    #[test]
    fn a_note_goes_on_a_board_beside_the_others() {
        let mut canvas = Canvas::default();
        let first = put_on_board(&mut canvas, &note("One\n☑ Two"), None);
        let second = put_on_board(&mut canvas, &note("Three"), None);
        let third = put_on_board(&mut canvas, &note("Four"), Some((500.0, 500.0)));
        let rect = |id| canvas.get(id).unwrap().rect;
        assert_eq!(rect(second).x, rect(first).x + WIDE + APART);
        assert_eq!(rect(third).x, 500.0 - WIDE / 2.0);
        let Body::Note(note) = &canvas.get(first).unwrap().body else { panic!("a note") };
        assert_eq!((note.blocks.len(), note.blocks[1].done, note.fill), (2, true, Color(3)));
        canvas.undo();
        assert_eq!(canvas.len(), 2);
    }
}
