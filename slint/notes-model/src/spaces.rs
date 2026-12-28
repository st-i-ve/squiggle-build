//! `spaces.json`: the workspaces of this PC, which one was open last, and the user's own picture.
//!
//! Every workspace is a folder of notes. The first one is the program's own folder, from before
//! there were several; the others are in `workspaces\<id>` inside it.

use serde_json::{Map, Value, json};

use crate::library::is_uid;

/// The id of the first workspace. It is always there and cannot be removed.
pub const HOME: &str = "home";
/// What the first one is called until it gets a name.
const HOME_NAME: &str = "My notes";
const MOST_LETTERS: usize = 60;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space {
    pub id: String,
    pub name: String,
    /// The name of a file in the folder with the pictures. "": none.
    pub picture: String,
    /// Not in the lists any more. Its folder is still there.
    pub removed: bool,
    /// What a newer version wrote about it.
    rest: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spaces {
    /// The one that opens at the start.
    current: String,
    /// The user's picture, like `Space::picture`.
    pub person: String,
    /// The first one is always `HOME`.
    list: Vec<Space>,
    rest: Map<String, Value>,
}

impl Default for Spaces {
    fn default() -> Self {
        let home = Space { id: HOME.into(), name: HOME_NAME.into(), ..Space::default() };
        Spaces { current: HOME.into(), person: String::new(), list: vec![home], rest: Map::new() }
    }
}

/// Whether this can be the id of a workspace. Ids become the names of folders, one of which may
/// be deleted later, so nothing else is ever let through.
pub fn is_id(id: &str) -> bool {
    id == HOME || is_uid(id)
}

fn take_text(from: &mut Map<String, Value>, key: &str) -> String {
    match from.remove(key) {
        Some(Value::String(text)) => text,
        _ => String::new(),
    }
}

/// A name as it is kept: one line, not too long.
pub fn clean_name(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ").chars().take(MOST_LETTERS).collect::<String>().trim_end().to_string()
}

/// What stands in for a picture.
pub fn letter(name: &str) -> String {
    let first = name.chars().find(|c| c.is_alphanumeric()).or_else(|| name.chars().next());
    first.into_iter().flat_map(char::to_uppercase).collect()
}

impl Spaces {
    /// An error: this is not such a file.
    pub fn from_json(json: &str) -> Result<Spaces, String> {
        let value: Value = serde_json::from_str(json).map_err(|error| error.to_string())?;
        let Value::Object(mut rest) = value else { return Err("not a list of workspaces".into()) };
        let mut current = take_text(&mut rest, "current");
        if current.is_empty() {
            current = HOME.into();
        }
        let person = take_text(&mut rest, "person");
        let mut spaces = Spaces { current, person, rest, ..Spaces::default() };
        let Some(Value::Array(all)) = spaces.rest.remove("spaces") else { return Ok(spaces) };
        for one in all {
            let Value::Object(mut one) = one else { continue };
            let space = Space {
                id: take_text(&mut one, "id"),
                name: clean_name(&take_text(&mut one, "name")),
                picture: take_text(&mut one, "picture"),
                removed: one.remove("removed") == Some(Value::Bool(true)),
                rest: one,
            };
            if space.id == HOME {
                let name = if space.name.is_empty() { HOME_NAME.into() } else { space.name };
                spaces.list[0] = Space { name, removed: false, ..space };
            } else if is_uid(&space.id) && spaces.get(&space.id).is_none() {
                spaces.list.push(space);
            }
        }
        Ok(spaces)
    }

    pub fn to_json(&self) -> String {
        let list = self.list.iter().map(|space| {
            let mut out = space.rest.clone();
            out.insert("id".into(), json!(space.id));
            out.insert("name".into(), json!(space.name));
            out.insert("picture".into(), json!(space.picture));
            out.insert("removed".into(), json!(space.removed));
            Value::Object(out)
        });
        let mut out = self.rest.clone();
        out.insert("spaces".into(), Value::Array(list.collect()));
        out.insert("current".into(), json!(self.current));
        out.insert("person".into(), json!(self.person));
        serde_json::to_string_pretty(&out).unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Option<&Space> {
        self.list.iter().find(|space| space.id == id)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Space> {
        self.list.iter_mut().find(|space| space.id == id)
    }

    /// Those in the menu, in the order they were made.
    pub fn shown(&self) -> impl Iterator<Item = &Space> {
        self.list.iter().filter(|space| !space.removed)
    }

    pub fn removed(&self) -> impl Iterator<Item = &Space> {
        self.list.iter().filter(|space| space.removed)
    }

    /// The one to open at the start.
    pub fn current(&self) -> &str {
        let there = self.get(&self.current).is_some_and(|space| !space.removed);
        if there { &self.current } else { HOME }
    }

    pub fn set_current(&mut self, id: &str) {
        if self.get(id).is_some() {
            self.current = id.into();
        }
    }

    /// False if there is one with this id, or it cannot be an id.
    pub fn add(&mut self, id: &str, name: &str) -> bool {
        if !is_uid(id) || self.get(id).is_some() {
            return false;
        }
        let name = clean_name(name);
        let name = if name.is_empty() { self.free_name() } else { name };
        self.list.push(Space { id: id.into(), name, ..Space::default() });
        true
    }

    fn free_name(&self) -> String {
        let taken = |name: &String| self.list.iter().any(|space| space.name == *name);
        (2..).map(|n| format!("Workspace {n}")).find(|name| !taken(name)).unwrap_or_default()
    }

    /// Folders of workspaces that the list does not know come back into it. Returns whether there
    /// were any.
    pub fn adopt(&mut self, mut ids: Vec<String>) -> bool {
        ids.sort_unstable();
        let mut any = false;
        for id in ids {
            any |= self.add(&id, "");
        }
        any
    }

    /// An empty name changes nothing.
    pub fn rename(&mut self, id: &str, name: &str) {
        let name = clean_name(name);
        if let Some(space) = self.get_mut(id).filter(|_| !name.is_empty()) {
            space.name = name;
        }
    }

    /// Returns the picture that was there before.
    pub fn set_picture(&mut self, id: &str, picture: &str) -> String {
        let space = self.get_mut(id);
        space.map(|space| std::mem::replace(&mut space.picture, picture.into())).unwrap_or_default()
    }

    /// Takes it out of the lists, or puts it back. The first one always stays.
    pub fn set_removed(&mut self, id: &str, removed: bool) {
        if let Some(space) = self.get_mut(id).filter(|space| space.id != HOME) {
            space.removed = removed;
        }
    }

    /// After its folder was deleted. Only one that was removed before can go.
    pub fn forget(&mut self, id: &str) -> Option<Space> {
        let at = self.list.iter().position(|space| space.id == id && space.removed && id != HOME)?;
        Some(self.list.remove(at))
    }
}
