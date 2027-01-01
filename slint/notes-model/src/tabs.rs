//! The open tabs: what each one shows, and which one is in front. Pages themselves, with their
//! undo history and unsaved changes, belong to the editor, so closing a tab loses nothing.

use serde_json::{Value, json};

/// How many closed tabs can be opened again.
const MOST_CLOSED: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Page(u32),
    AllPages,
    /// The wall of sticky notes.
    Stickies,
    Collection(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    pub view: View,
    /// A second page beside it.
    pub side: Option<u32>,
    /// The page that is edited is the one on the right.
    pub flipped: bool,
}

impl Tab {
    pub fn new(view: View) -> Tab {
        Tab { view, side: None, flipped: false }
    }

    /// The same without what is gone. `None` if nothing is left.
    fn without(self, gone: &impl Fn(View) -> bool) -> Option<Tab> {
        let side = self.side.filter(|id| !gone(View::Page(*id)));
        if !gone(self.view) {
            return Some(Tab { side, ..self });
        }
        side.map(|id| Tab::new(View::Page(id)))
    }
}

/// Always has at least one tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tabs {
    list: Vec<Tab>,
    active: usize,
    /// Closed ones with the place they had, newest last.
    closed: Vec<(usize, Tab)>,
}

impl Tabs {
    pub fn new(view: View) -> Tabs {
        Tabs { list: vec![Tab::new(view)], active: 0, closed: Vec::new() }
    }

    pub fn list(&self) -> &[Tab] {
        &self.list
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn current(&self) -> Tab {
        self.list[self.active]
    }

    /// Shows something else in the tab in front.
    pub fn go(&mut self, view: View) {
        let tab = &mut self.list[self.active];
        tab.view = view;
        // The same page twice would be two places to edit one text.
        if tab.side.map(View::Page) == Some(view) || !matches!(view, View::Page(_)) {
            tab.side = None;
        }
    }

    /// Opens a tab right of the one in front.
    pub fn open(&mut self, view: View, to_front: bool) {
        self.list.insert(self.active + 1, Tab::new(view));
        if to_front {
            self.active += 1;
        }
    }

    /// Only beside a page, and never the same page.
    pub fn set_side(&mut self, side: Option<u32>) -> bool {
        let tab = &mut self.list[self.active];
        let side = side.filter(|id| {
            matches!(tab.view, View::Page(page) if page != *id)
        });
        let changed = tab.side != side;
        tab.side = side;
        changed
    }

    /// The page beside becomes the one that is edited, and the other way round.
    pub fn swap(&mut self) -> bool {
        let tab = &mut self.list[self.active];
        let (View::Page(page), Some(side)) = (tab.view, tab.side) else { return false };
        (tab.view, tab.side) = (View::Page(side), Some(page));
        tab.flipped = !tab.flipped;
        true
    }

    pub fn pick(&mut self, index: usize) -> bool {
        let new = index < self.list.len() && index != self.active;
        if new {
            self.active = index;
        }
        new
    }

    /// Ctrl+Tab and Ctrl+Shift+Tab: from the last one on to the first.
    pub fn step(&mut self, by: isize) -> bool {
        let count = self.list.len() as isize;
        self.pick((self.active as isize + by).rem_euclid(count) as usize)
    }

    /// The last tab stays.
    pub fn close(&mut self, index: usize) -> bool {
        if self.list.len() < 2 || index >= self.list.len() {
            return false;
        }
        let tab = self.list.remove(index);
        self.closed.push((index, tab));
        if self.closed.len() > MOST_CLOSED {
            self.closed.remove(0);
        }
        // The neighbour on the right takes its place, or the one on the left at the end.
        if index < self.active || self.active == self.list.len() {
            self.active -= 1;
        }
        true
    }

    pub fn close_others(&mut self, index: usize) {
        if index >= self.list.len() {
            return;
        }
        for i in (0..self.list.len()).rev().filter(|i| *i != index) {
            self.closed.push((i, self.list[i]));
        }
        let extra = self.closed.len().saturating_sub(MOST_CLOSED);
        self.closed.drain(..extra);
        self.list = vec![self.list[index]];
        self.active = 0;
    }

    /// Brings back the tab that was closed last.
    pub fn reopen(&mut self) -> bool {
        let Some((index, tab)) = self.closed.pop() else { return false };
        self.active = index.min(self.list.len());
        self.list.insert(self.active, tab);
        true
    }

    /// Moves a tab to another place. The one in front stays in front.
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if from >= self.list.len() || to >= self.list.len() || from == to {
            return false;
        }
        let tab = self.list.remove(from);
        self.list.insert(to, tab);
        self.active = match self.active {
            at if at == from => to,
            at if from < at && at <= to => at - 1,
            at if to <= at && at < from => at + 1,
            at => at,
        };
        true
    }

    /// Drops what no longer exists, also from the closed tabs. If that leaves no tab, there is
    /// one with `instead`.
    pub fn forget(&mut self, gone: impl Fn(View) -> bool, instead: View) {
        let mut active = 0;
        let mut list = Vec::new();
        for (i, tab) in self.list.iter().enumerate() {
            if i == self.active {
                active = list.len();
            }
            list.extend(tab.without(&gone));
        }
        if list.is_empty() {
            list.push(Tab::new(instead));
        }
        self.active = active.min(list.len() - 1);
        self.list = list;
        let closed = std::mem::take(&mut self.closed).into_iter();
        self.closed = closed.filter_map(|(i, tab)| Some((i, tab.without(&gone)?))).collect();
    }

    // ---- on disk ----

    /// `name` gives the lasting name of a page or collection.
    pub fn to_value(&self, name: impl Fn(View) -> Option<String>) -> Value {
        let one = |tab: &Tab| -> Option<Value> {
            let mut out = match tab.view {
                View::AllPages => json!({ "all": true }),
                View::Stickies => json!({ "stickies": true }),
                View::Page(_) => json!({ "page": name(tab.view)? }),
                View::Collection(_) => json!({ "collection": name(tab.view)? }),
            };
            if let Some(side) = tab.side.and_then(|id| name(View::Page(id))) {
                out["side"] = side.into();
                out["flipped"] = tab.flipped.into();
            }
            Some(out)
        };
        let list: Vec<Value> = self.list.iter().filter_map(one).collect();
        json!({ "active": self.active, "list": list })
    }

    /// Leaves out what is not there any more. `None` if that is everything.
    pub fn from_value(
        value: &Value,
        page: impl Fn(&str) -> Option<u32>,
        collection: impl Fn(&str) -> Option<u32>,
    ) -> Option<Tabs> {
        let wanted = value["active"].as_u64().unwrap_or(0) as usize;
        let mut tabs = Tabs { list: Vec::new(), active: 0, closed: Vec::new() };
        for (i, tab) in value["list"].as_array()?.iter().enumerate() {
            let view = if tab["all"] == true {
                Some(View::AllPages)
            } else if tab["stickies"] == true {
                Some(View::Stickies)
            } else if let Some(name) = tab["collection"].as_str() {
                collection(name).map(View::Collection)
            } else {
                tab["page"].as_str().and_then(&page).map(View::Page)
            };
            if i == wanted {
                tabs.active = tabs.list.len();
            }
            if let Some(view) = view {
                let side = tab["side"].as_str().and_then(&page);
                let side = side.filter(|id| {
                    matches!(view, View::Page(page) if page != *id)
                });
                tabs.list.push(Tab { view, side, flipped: tab["flipped"] == true });
            }
        }
        tabs.active = tabs.active.min(tabs.list.len().checked_sub(1)?);
        Some(tabs)
    }
}
