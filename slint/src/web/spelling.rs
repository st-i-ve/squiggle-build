//! The browser checks no spelling for a canvas.

use std::ops::Range;
use std::rc::Rc;

pub fn is_on() -> bool {
    false
}

pub fn wrong(_: &str) -> Option<Rc<Vec<Range<usize>>>> {
    Some(Rc::default())
}

pub fn suggest(_: &str) -> Vec<String> {
    Vec::new()
}

pub fn learn(_: &str) {}
