//! The list of pages: a tree, favourites, a Trash and search. It holds titles and places, never
//! page text.
//!
//! Every page has a `uid`, which stays the same everywhere: in the list's file, in the name of
//! the page's own file, in links and on other devices. The `id` is a short number for this
//! session only and is never written down.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::place;

/// How many of the pages opened last are remembered.
const MOST_RECENT: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageInfo {
    pub id: u32,
    pub uid: String,
    /// The number this page had up to version 0.3, where its file was called `<number>.json`.
    pub old: Option<u32>,
    pub title: String,
    /// Name of a Lucide icon. `None` shows the plain page icon.
    pub icon: Option<String>,
    pub parent: Option<u32>,
    /// The `uid` of a parent that is not in the list, for example because it has not arrived from
    /// another device yet. Until then the page shows at the top level.
    pub awaits: Option<String>,
    /// Where it stands among all pages: see place.rs.
    pub place: i64,
    /// Whether its nested pages are shown in the sidebar.
    pub open: bool,
    /// Set on the page that was deleted. Pages nested in it go along without a mark of their own.
    pub trashed: bool,
    /// A row of a database on a page above. Only so that the tree is right before every page
    /// was read; `set_entries` keeps it.
    pub entry: bool,
}

/// A page to add together with others: see `Library::add_all`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPage {
    pub uid: String,
    /// The `uid` of a page that is there already or comes earlier in the same list.
    pub parent: Option<String>,
    pub title: String,
    pub icon: Option<String>,
}

thread_local! {
    /// Not 0: ids come from this number.
    static FIXED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// For tests: the same ids every time on this thread, so that a failure can be repeated.
#[doc(hidden)]
pub fn repeat_uids(seed: u64) {
    FIXED.set(seed);
}

/// A name that no other page has, on this or any other device: 128 random bits in hexadecimal.
pub fn new_uid() -> String {
    let mut bytes = [0u8; 16];
    let fixed = FIXED.get();
    if fixed == 0 {
        getrandom::fill(&mut bytes).expect("the system has random numbers");
    } else {
        // Mixed well, as ids are cut short and compared.
        let mut state = fixed;
        for half in bytes.chunks_mut(8) {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            half.copy_from_slice(&(z ^ (z >> 31)).to_le_bytes());
        }
        FIXED.set(state);
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether this can be the name of a page. It becomes part of a path, so nothing else will do.
pub fn is_uid(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One line of the page tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: u32,
    pub depth: usize,
    pub has_children: bool,
    /// The last page of its parent: the line beside the tree ends here.
    pub last: bool,
    /// Bit `n`: beside this row runs the line of depth `n + 1`, to a page further down.
    pub through: u32,
}

/// Where a dragged page would go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub parent: Option<u32>,
    /// The sibling it goes above. `None`: it becomes the last one.
    pub before: Option<u32>,
    pub depth: usize,
    /// Dropped on a page instead of between two.
    pub inside: bool,
}

#[derive(Clone, Debug)]
pub struct Library {
    /// The page that is open.
    pub current: u32,
    pub sidebar: bool,
    pub pages_open: bool,
    pub favourites_open: bool,
    pub recents_open: bool,
    pub trash_open: bool,
    /// Siblings are shown in the order they have here.
    pages: Vec<PageInfo>,
    favourites: Vec<u32>,
    /// Pages in the order they were last opened, newest first.
    recent: Vec<u32>,
    /// The file names, without their ending, of pages that were deleted for good.
    deleted: Vec<String>,
    /// Colours that were chosen for tags, as numbers in `COLORS` from 1. Pages name their tags
    /// themselves, so a tag that is not here only has no colour of its own choosing.
    pub tag_colors: BTreeMap<String, u8>,
    /// Belongs to syncing. Read and written with the list, and never looked at here.
    pub sync: String,
    /// The tree also shows pages that are rows of a database on a page above them.
    pub entries_shown: bool,
    /// Opening a branch of the tree closes the others.
    pub one_branch: bool,
    next_id: u32,
}

/// `library.json`.
#[derive(Serialize, Deserialize)]
struct FileLibrary {
    version: u32,
    #[serde(default)]
    current: String,
    #[serde(default = "yes")]
    sidebar: bool,
    #[serde(default = "yes")]
    pages_open: bool,
    #[serde(default = "yes")]
    favourites_open: bool,
    #[serde(default = "yes")]
    recents_open: bool,
    #[serde(default)]
    trash_open: bool,
    pages: Vec<FilePage>,
    #[serde(default)]
    favourites: Vec<String>,
    #[serde(default)]
    recent: Vec<String>,
    #[serde(default)]
    deleted: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tag_colors: BTreeMap<String, u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sync: String,
}

#[derive(Serialize, Deserialize)]
struct FilePage {
    uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    old: Option<u32>,
    #[serde(default)]
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    #[serde(default)]
    place: i64,
    #[serde(default)]
    open: bool,
    #[serde(default)]
    trashed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    entry: bool,
}

/// The same file up to version 0.3, with numbers for pages.
#[derive(Deserialize)]
struct OldLibrary {
    #[serde(default)]
    current: u32,
    #[serde(default = "yes")]
    sidebar: bool,
    #[serde(default = "yes")]
    pages_open: bool,
    #[serde(default)]
    trash_open: bool,
    pages: Vec<OldPage>,
}

#[derive(Deserialize)]
struct OldPage {
    id: u32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    parent: Option<u32>,
    #[serde(default)]
    open: bool,
    #[serde(default)]
    trashed: bool,
}

fn yes() -> bool {
    true
}

impl Default for Library {
    fn default() -> Self {
        Library {
            current: 0,
            sidebar: true,
            pages_open: true,
            favourites_open: true,
            recents_open: true,
            trash_open: false,
            pages: Vec::new(),
            favourites: Vec::new(),
            recent: Vec::new(),
            deleted: Vec::new(),
            tag_colors: BTreeMap::new(),
            sync: String::new(),
            entries_shown: false,
            one_branch: false,
            next_id: 1,
        }
    }
}

impl Library {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let version = value.get("version").and_then(Value::as_u64);
        let mut library = match version {
            Some(1) => Library::from_old(serde_json::from_value(value).map_err(|e| e.to_string())?),
            Some(2) => Library::from_file(serde_json::from_value(value).map_err(|e| e.to_string())?),
            _ => return Err("unknown version".into()),
        };
        library.repair();
        library.settle();
        Ok(library)
    }

    /// Whether this is the list of version 0.3 or older, whose page files need new names.
    pub fn is_old(json: &str) -> bool {
        let value: Option<Value> = serde_json::from_str(json).ok();
        value.is_some_and(|value| value.get("version").and_then(Value::as_u64) == Some(1))
    }

    /// Every page gets its lasting name here. The list has to be saved before anything is
    /// written under these names, or the next start would choose others.
    fn from_old(file: OldLibrary) -> Self {
        let pages: Vec<PageInfo> = file
            .pages
            .into_iter()
            .map(|page| PageInfo {
                id: page.id,
                uid: new_uid(),
                old: Some(page.id),
                title: page.title,
                icon: page.icon,
                parent: page.parent,
                open: page.open,
                trashed: page.trashed,
                ..Default::default()
            })
            .collect();
        Library {
            current: file.current,
            sidebar: file.sidebar,
            pages_open: file.pages_open,
            trash_open: file.trash_open,
            next_id: pages.iter().map(|page| page.id).max().unwrap_or(0).saturating_add(1),
            pages,
            ..Library::default()
        }
    }

    fn from_file(file: FileLibrary) -> Self {
        let uids: Vec<String> = file.pages.iter().map(|page| page.uid.clone()).collect();
        // 0: not there.
        let find = |uid: &str| -> u32 {
            uids.iter().position(|known| known == uid).map_or(0, |i| i as u32 + 1)
        };
        let find_all = |list: &[String]| -> Vec<u32> {
            list.iter().map(|uid| find(uid)).filter(|id| *id != 0).collect()
        };
        let pages: Vec<PageInfo> = file
            .pages
            .iter()
            .enumerate()
            .map(|(i, page)| PageInfo {
                id: i as u32 + 1,
                uid: page.uid.clone(),
                old: page.old,
                title: page.title.clone(),
                icon: page.icon.clone(),
                parent: None,
                awaits: page.parent.clone(),
                place: page.place,
                open: page.open,
                trashed: page.trashed,
                entry: page.entry,
            })
            .collect();
        Library {
            current: find(&file.current),
            sidebar: file.sidebar,
            pages_open: file.pages_open,
            favourites_open: file.favourites_open,
            recents_open: file.recents_open,
            trash_open: file.trash_open,
            next_id: pages.len() as u32 + 1,
            pages,
            favourites: find_all(&file.favourites),
            recent: find_all(&file.recent),
            deleted: file.deleted,
            tag_colors: file.tag_colors,
            sync: file.sync,
            entries_shown: false,
            one_branch: false,
        }
    }

    pub fn to_json(&self) -> String {
        let uid = |id: &u32| self.get(*id).map(|page| page.uid.clone());
        let file = FileLibrary {
            version: 2,
            current: uid(&self.current).unwrap_or_default(),
            sidebar: self.sidebar,
            pages_open: self.pages_open,
            favourites_open: self.favourites_open,
            recents_open: self.recents_open,
            trash_open: self.trash_open,
            pages: self
                .pages
                .iter()
                .map(|page| FilePage {
                    uid: page.uid.clone(),
                    old: page.old,
                    title: page.title.clone(),
                    icon: page.icon.clone(),
                    parent: page.parent.as_ref().and_then(uid).or(page.awaits.clone()),
                    place: page.place,
                    open: page.open,
                    trashed: page.trashed,
                    entry: page.entry,
                })
                .collect(),
            favourites: self.favourites.iter().filter_map(uid).collect(),
            recent: self.recent.iter().filter_map(uid).collect(),
            deleted: self.deleted.clone(),
            tag_colors: self.tag_colors.clone(),
            sync: self.sync.clone(),
        };
        // Plain structs with string keys: this cannot fail.
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }

    /// A page file of version 0.3 or older with its links to pages, which were numbers, turned
    /// into lasting names. `None` if this is not a page file.
    pub fn convert_page(&self, json: &str) -> Option<String> {
        let mut page: Value = serde_json::from_str(json).ok()?;
        for block in page.get_mut("blocks")?.as_array_mut()? {
            if block.get("type").and_then(Value::as_str) != Some("page") {
                continue;
            }
            if let Some(link) = block.pointer_mut("/data/page")
                && let Some(id) = link.as_u64()
                && let Some(to) = self.pages.iter().find(|p| p.old.map(u64::from) == Some(id))
            {
                *link = to.uid.as_str().into();
            }
        }
        Some(page.to_string())
    }

    /// A file edited by hand must not hide pages: drops repeated pages, and moves pages whose
    /// parent is missing, or is one of their own nested pages, to the top level.
    fn repair(&mut self) {
        let mut seen = HashSet::new();
        self.pages.retain(|page| seen.insert(page.id));
        let mut seen = HashSet::new();
        self.pages.retain(|page| seen.insert(page.uid.clone()));
        for page in self.pages.iter_mut().filter(|page| !is_uid(&page.uid)) {
            page.uid = new_uid();
        }
        self.find_parents();
        self.break_loops();
    }

    /// Gives pages the parent they wait for, if it is there now.
    fn find_parents(&mut self) {
        let ids: HashMap<String, u32> =
            self.pages.iter().map(|page| (page.uid.clone(), page.id)).collect();
        for page in &mut self.pages {
            if let Some(parent) = page.awaits.as_ref().and_then(|uid| ids.get(uid)) {
                page.parent = Some(*parent);
                page.awaits = None;
            }
        }
    }

    fn break_loops(&mut self) {
        for i in 0..self.pages.len() {
            let mut above = self.pages[i].parent;
            let mut steps = 0;
            while let Some(id) = above {
                steps += 1;
                match self.get(id) {
                    Some(page) if steps <= self.pages.len() => above = page.parent,
                    _ => {
                        self.pages[i].parent = None;
                        break;
                    }
                }
            }
        }
    }

    /// Brings the places in line with the order of the list. Call it before saving.
    pub fn settle(&mut self) {
        let mut list: Vec<(&str, &mut i64)> =
            self.pages.iter_mut().map(|page| (page.uid.as_str(), &mut page.place)).collect();
        place::settle(&mut list);
    }

    // ---- for syncing ----

    /// Adds or changes a page the way another device has it. After the last one of a batch,
    /// call `have_put`.
    pub fn put(
        &mut self,
        uid: &str,
        title: String,
        icon: Option<String>,
        parent: Option<String>,
        trashed: bool,
        place: i64,
    ) {
        if !is_uid(uid) {
            return;
        }
        self.deleted.retain(|known| known != uid);
        let id = match self.by_uid(uid) {
            Some(id) => id,
            None => self.push(PageInfo { uid: uid.into(), ..Default::default() }),
        };
        if let Some(page) = self.get_mut(id) {
            (page.title, page.icon, page.trashed, page.place) = (title, icon, trashed, place);
            (page.parent, page.awaits) = (None, parent);
        }
    }

    pub fn have_put(&mut self) {
        self.pages.sort_by(|a, b| (a.place, &a.uid).cmp(&(b.place, &b.uid)));
        self.find_parents();
        self.break_loops();
    }

    /// For pages that were deleted for good on another device, in the Trash here or not.
    pub fn remove_gone(&mut self, uids: &[String]) -> Vec<PageInfo> {
        let ids: Vec<u32> = uids.iter().filter_map(|uid| self.by_uid(uid)).collect();
        self.take_off(&ids)
    }

    pub fn pages(&self) -> &[PageInfo] {
        &self.pages
    }

    pub fn get(&self, id: u32) -> Option<&PageInfo> {
        self.pages.iter().find(|page| page.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut PageInfo> {
        self.pages.iter_mut().find(|page| page.id == id)
    }

    pub fn by_uid(&self, uid: &str) -> Option<u32> {
        self.pages.iter().find(|page| page.uid == uid).map(|page| page.id)
    }

    /// Adds a page as the last one under `parent` and opens the parent, so that it shows.
    pub fn add(&mut self, title: &str, parent: Option<u32>) -> u32 {
        self.push(PageInfo { uid: new_uid(), title: title.into(), parent, ..Default::default() })
    }

    /// For a page file that is on disk but not in the list. `name` is the file's name without
    /// its ending. Does nothing if the name is known or cannot be a page.
    pub fn adopt(&mut self, name: &str, title: &str) {
        let title = title.to_string();
        if self.knows_file(name) {
            return;
        }
        if is_uid(name) {
            self.push(PageInfo { uid: name.into(), title, ..Default::default() });
        } else if let Some(old) = old_number(name) {
            self.push(PageInfo { uid: new_uid(), old: Some(old), title, ..Default::default() });
        }
    }

    /// Whether a page file belongs to a page in the list.
    pub fn knows_file(&self, name: &str) -> bool {
        let old = old_number(name);
        self.pages.iter().any(|page| page.uid == name || (old.is_some() && page.old == old))
    }

    /// Whether a page file belongs to a page that was deleted for good.
    pub fn was_deleted(&self, name: &str) -> bool {
        self.deleted.iter().any(|known| known == name)
    }

    /// Adds pages whose files are written already. Pages that are known are left as they are.
    /// They come closed: hundreds of open pages would bury the others.
    pub fn add_all(&mut self, pages: Vec<NewPage>) {
        let first = self.next_id;
        for page in pages {
            if is_uid(&page.uid) && self.by_uid(&page.uid).is_none() {
                let parent = page.parent.and_then(|uid| self.by_uid(&uid));
                self.push(PageInfo {
                    uid: page.uid,
                    title: page.title,
                    icon: page.icon,
                    parent,
                    ..Default::default()
                });
            }
        }
        for page in self.pages.iter_mut().filter(|page| page.id >= first) {
            page.open = false;
        }
    }

    fn push(&mut self, mut page: PageInfo) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        page.id = id;
        page.parent = page.parent.filter(|p| self.get(*p).is_some());
        if let Some(parent) = page.parent
            && let Some(above) = self.get_mut(parent)
        {
            above.open = true;
        }
        self.pages.push(page);
        id
    }

    /// The ids above a page, nearest first.
    pub fn ancestors(&self, id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut above = self.get(id).and_then(|page| page.parent);
        while let Some(id) = above {
            out.push(id);
            above = self.get(id).and_then(|page| page.parent);
        }
        out
    }

    /// In the Trash, by itself or along with a page above it.
    pub fn in_trash(&self, id: u32) -> bool {
        let marked = |id: &u32| self.get(*id).is_some_and(|page| page.trashed);
        marked(&id) || self.ancestors(id).iter().any(marked)
    }

    fn children(&self, parent: Option<u32>) -> impl Iterator<Item = &PageInfo> {
        self.pages.iter().filter(move |page| page.parent == parent && !page.trashed)
    }

    /// Those that the tree shows. Rows of a database are found in the database.
    fn shown(&self, parent: Option<u32>) -> impl Iterator<Item = &PageInfo> {
        self.children(parent).filter(|page| self.entries_shown || !page.entry)
    }

    /// `owners`: the pages that are rows of a database, each with the page that has the database.
    /// Only those below that page count: a page of its own that is also a row stays in the tree.
    /// Returns whether that changed anything.
    pub fn set_entries(&mut self, owners: &HashMap<String, String>) -> bool {
        let is_entry = |page: &PageInfo| {
            owners.get(&page.uid).is_some_and(|owner| {
                self.ancestors(page.id).iter().any(|id| self.get(*id).is_some_and(|above| above.uid == *owner))
            })
        };
        let entries: Vec<bool> = self.pages.iter().map(is_entry).collect();
        let mut changed = false;
        for (page, entry) in self.pages.iter_mut().zip(entries) {
            changed |= page.entry != entry;
            page.entry = entry;
        }
        changed
    }

    /// The page itself, or the one that has it as a row of a database if the tree leaves it out.
    pub fn stand_in(&self, id: u32) -> u32 {
        if self.entries_shown {
            return id;
        }
        let way: Vec<u32> = std::iter::once(id).chain(self.ancestors(id)).collect();
        let left_out = way.iter().rposition(|id| self.get(*id).is_some_and(|page| page.entry));
        left_out.and_then(|i| way.get(i + 1)).copied().unwrap_or(id)
    }

    /// The page tree as the sidebar shows it: nested pages only under open ones.
    pub fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        self.push_rows(None, 0, 0, &mut out);
        out
    }

    fn push_rows(&self, parent: Option<u32>, depth: usize, through: u32, out: &mut Vec<Row>) {
        let mut pages = self.shown(parent).peekable();
        while let Some(page) = pages.next() {
            let last = pages.peek().is_none();
            let has_children = self.shown(Some(page.id)).next().is_some();
            out.push(Row { id: page.id, depth, has_children, last, through });
            if has_children && page.open {
                // Pages on the top level have no line.
                let own = if depth > 0 && !last { 1u32.checked_shl(depth as u32 - 1).unwrap_or(0) } else { 0 };
                self.push_rows(Some(page.id), depth + 1, through | own, out);
            }
        }
    }

    /// Pages that were deleted themselves, newest last.
    pub fn trash(&self) -> Vec<&PageInfo> {
        self.pages.iter().filter(|page| page.trashed).collect()
    }

    /// Opens every page above, so that the page shows in the sidebar.
    pub fn reveal(&mut self, id: u32) {
        let way = self.ancestors(id);
        // Nothing moves if it shows already.
        if way.iter().all(|id| self.get(*id).is_some_and(|page| page.open)) {
            return;
        }
        self.open_way(&way);
    }

    /// Shows the pages in this one, or hides them.
    pub fn toggle(&mut self, id: u32) {
        let Some(page) = self.get_mut(id) else { return };
        if page.open {
            page.open = false;
            return;
        }
        let mut way = self.ancestors(id);
        way.push(id);
        self.open_way(&way);
    }

    fn open_way(&mut self, way: &[u32]) {
        for page in &mut self.pages {
            page.open = way.contains(&page.id) || page.open && !self.one_branch;
        }
    }

    /// Whether the tree shows any nested page.
    pub fn any_open(&self) -> bool {
        self.shown(None).any(|page| page.open && self.shown(Some(page.id)).next().is_some())
    }

    /// Only the pages of the top level are left in the tree.
    pub fn close_all(&mut self) {
        for page in &mut self.pages {
            page.open = false;
        }
    }

    /// Moves a page and everything nested in it to the Trash. Returns the page to show next if
    /// the current one went along, and `None` if no page is left.
    pub fn trash_page(&mut self, id: u32) -> Option<u32> {
        // Worked out while the page still has its place: the one above it, else the one below.
        let parent = self.get(id).and_then(|page| page.parent);
        let siblings: Vec<u32> = self.children(parent).map(|page| page.id).collect();
        let at = siblings.iter().position(|s| *s == id).unwrap_or(0);
        let above = at.checked_sub(1).and_then(|i| siblings.get(i)).copied();
        let next = above.or(parent).or(siblings.get(at + 1).copied());

        // To the end of the list, so that the Trash is in the order pages were deleted.
        if let Some(i) = self.pages.iter().position(|page| page.id == id) {
            let mut page = self.pages.remove(i);
            page.trashed = true;
            self.pages.push(page);
        }
        if !self.in_trash(self.current) {
            return Some(self.current);
        }
        next.or_else(|| self.children(None).next().map(|page| page.id))
    }

    /// Takes a page out of the Trash, back to where it was, or to the top level if the page it
    /// was nested in is in the Trash.
    pub fn restore(&mut self, id: u32) {
        let parent = self.get(id).and_then(|page| page.parent);
        let parent = parent.filter(|p| self.get(*p).is_some() && !self.in_trash(*p));
        if let Some(page) = self.get_mut(id) {
            page.trashed = false;
            page.parent = parent;
        }
        self.reveal(id);
    }

    // ---- moving ----

    pub fn parent(&self, id: u32) -> Option<u32> {
        self.get(id).and_then(|page| page.parent)
    }

    /// Where `moving` goes when it is let go on row `row` of `rows()`. `part` is how far down
    /// that row the pointer is, from 0 to 1. Behind the last page of a branch, `depth` picks how
    /// far out the page comes. `None` on itself and on its own nested pages.
    pub fn place_at(&self, moving: u32, row: usize, part: f32, depth: usize) -> Option<Place> {
        let rows = self.rows();
        let over = *rows.get(row)?;
        if over.id == moving || self.ancestors(over.id).contains(&moving) {
            return None;
        }
        let first_child = |id| self.shown(Some(id)).find(|page| page.id != moving);
        if part < 0.25 {
            let parent = self.parent(over.id);
            return Some(Place { parent, before: Some(over.id), depth: over.depth, inside: false });
        }
        if part <= 0.75 {
            let depth = over.depth + 1;
            return Some(Place { parent: Some(over.id), before: None, depth, inside: true });
        }
        if self.get(over.id).is_some_and(|page| page.open)
            && let Some(child) = first_child(over.id)
        {
            let depth = over.depth + 1;
            let before = Some(child.id);
            return Some(Place { parent: Some(over.id), before, depth, inside: false });
        }
        let next = |id: u32| {
            let mut after = self.shown(self.parent(id)).skip_while(|page| page.id != id).skip(1);
            after.find(|page| page.id != moving).map(|page| page.id)
        };
        let (mut above, mut at) = (over.id, over.depth);
        while at > depth && next(above).is_none() {
            let Some(parent) = self.parent(above) else { break };
            above = parent;
            at -= 1;
        }
        Some(Place { parent: self.parent(above), before: next(above), depth: at, inside: false })
    }

    /// Puts a page, with everything nested in it, somewhere else. Returns false if it is there
    /// already or cannot go there.
    pub fn move_page(&mut self, id: u32, parent: Option<u32>, before: Option<u32>) -> bool {
        let into_itself = parent.is_some_and(|p| p == id || self.ancestors(p).contains(&id));
        let hidden = |id: u32| self.get(id).is_none() || self.in_trash(id);
        let gone = hidden(id) || parent.is_some_and(hidden);
        let wrong = before.is_some_and(|b| b == id || hidden(b) || self.parent(b) != parent);
        let Some(from) = self.pages.iter().position(|page| page.id == id) else { return false };
        if into_itself || gone || wrong {
            return false;
        }
        let siblings: Vec<u32> = self.children(parent).map(|page| page.id).collect();
        if let Some(at) = siblings.iter().position(|s| *s == id)
            && siblings.get(at + 1).copied() == before
        {
            return false;
        }
        let mut page = self.pages.remove(from);
        page.parent = parent;
        page.awaits = None;
        let to = before.and_then(|b| self.pages.iter().position(|page| page.id == b));
        self.pages.insert(to.unwrap_or(self.pages.len()), page);
        if let Some(above) = parent.and_then(|p| self.get_mut(p)) {
            above.open = true;
        }
        true
    }

    // ---- favourites and recent pages ----

    pub fn is_favourite(&self, id: u32) -> bool {
        self.favourites.contains(&id)
    }

    pub fn toggle_favourite(&mut self, id: u32) {
        if self.is_favourite(id) {
            self.favourites.retain(|known| *known != id);
        } else if self.get(id).is_some() {
            self.favourites.push(id);
        }
    }

    /// Without those in the Trash, which come back when they are restored.
    pub fn favourites(&self) -> Vec<&PageInfo> {
        let shown = self.favourites.iter().filter(|id| !self.in_trash(**id));
        shown.filter_map(|id| self.get(*id)).collect()
    }

    pub fn opened(&mut self, id: u32) {
        self.recent.retain(|known| *known != id);
        self.recent.insert(0, id);
        self.recent.truncate(MOST_RECENT);
    }

    /// The pages that were opened last, the open one among them, newest first.
    pub fn recents(&self, most: usize) -> Vec<&PageInfo> {
        let shown = self.recent.iter().filter(|id| !self.in_trash(**id));
        shown.filter_map(|id| self.get(*id)).take(most).collect()
    }

    /// Every page outside the Trash for the switcher: the ones opened last first, then the
    /// others in their own order. The open page comes last, because one is there already.
    pub fn by_recent(&self) -> Vec<u32> {
        let mut out: Vec<u32> = Vec::with_capacity(self.pages.len());
        let mut seen = HashSet::from([self.current]);
        let all = self.recent.iter().copied().chain(self.pages.iter().map(|page| page.id));
        out.extend(all.filter(|id| seen.insert(*id)));
        out.push(self.current);
        out.retain(|id| self.get(*id).is_some() && !self.in_trash(*id));
        out
    }

    // ---- deleting for good ----

    /// The pages that go when this one is deleted for good: itself and what is nested in it.
    /// Nested pages that were put into the Trash by themselves have a row of their own there,
    /// and stay.
    pub fn with_nested(&self, id: u32) -> Vec<u32> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            out.extend(self.children(Some(out[i])).map(|page| page.id));
            i += 1;
        }
        out
    }

    /// Everything in the Trash.
    pub fn all_trashed(&self) -> Vec<u32> {
        self.pages.iter().map(|page| page.id).filter(|id| self.in_trash(*id)).collect()
    }

    /// Takes pages off the list for good and remembers that they are gone. Pages that are not
    /// in the Trash stay. Save the list before deleting files.
    pub fn forget(&mut self, ids: &[u32]) -> Vec<PageInfo> {
        let ids: Vec<u32> = ids.iter().copied().filter(|id| self.in_trash(*id)).collect();
        self.take_off(&ids)
    }

    fn take_off(&mut self, ids: &[u32]) -> Vec<PageInfo> {
        let (gone, kept): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.pages).into_iter().partition(|page| ids.contains(&page.id));
        self.pages = kept;
        for page in &mut self.pages {
            page.parent = page.parent.filter(|parent| !ids.contains(parent));
        }
        self.favourites.retain(|id| !ids.contains(id));
        self.recent.retain(|id| !ids.contains(id));
        for page in &gone {
            self.deleted.extend(page.file_names());
        }
        gone
    }
}

impl PageInfo {
    /// The names, without their ending, of the files this page can have.
    pub fn file_names(&self) -> impl Iterator<Item = String> {
        std::iter::once(self.uid.clone()).chain(self.old.map(|old| old.to_string()))
    }
}

fn old_number(name: &str) -> Option<u32> {
    // "007" is not a name this program ever wrote.
    name.parse::<u32>().ok().filter(|number| number.to_string() == name)
}

/// The pictures and files to delete along with pages: those that no other page uses. Each entry
/// is what `Doc::files` says about one page, or `None` for a page that could not be read. One of
/// those could use any file, so then nothing is deleted.
pub fn files_to_delete(
    gone: &[Option<Vec<String>>],
    kept: &[Option<Vec<String>>],
) -> Vec<String> {
    if gone.iter().chain(kept).any(Option::is_none) {
        return Vec::new();
    }
    // Windows does not tell upper and lower case apart.
    let used: HashSet<String> = kept.iter().flatten().flatten().map(|f| f.to_lowercase()).collect();
    let mut seen = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for file in gone.iter().flatten().flatten() {
        let low = file.to_lowercase();
        if !used.contains(&low) && seen.insert(low) {
            out.push(file.clone());
        }
    }
    out
}

/// One search result. `line` is empty when only the title matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub id: u32,
    pub line: String,
}

/// The text of a page, prepared for searching.
#[derive(Clone, Debug, Default)]
pub struct PageText {
    text: String,
    low: String,
}

impl PageText {
    pub fn new(text: String) -> Self {
        PageText { low: text.to_lowercase(), text }
    }
}

/// Finds pages by title and text, ignoring upper and lower case. Every word has to occur
/// somewhere in the page. Titles that start with the query come first, then other titles, then
/// text; inside each group the pages keep their order.
pub fn search<'a>(
    query: &str,
    pages: impl Iterator<Item = (u32, &'a str, Option<&'a PageText>)>,
) -> Vec<Hit> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let start = query.trim().to_lowercase();
    let mut first = Vec::new();
    let mut in_title = Vec::new();
    let mut in_text = Vec::new();
    for (id, title, text) in pages {
        let title = title.to_lowercase();
        if words.iter().all(|word| title.contains(word)) {
            let group = if title.starts_with(&start) { &mut first } else { &mut in_title };
            group.push(Hit { id, line: String::new() });
        } else if let Some(text) = text
            && words.iter().all(|word| title.contains(word) || text.low.contains(word))
        {
            let mut lines = text.text.lines();
            let line = lines.find_map(|line| words.iter().find_map(|word| around(line, word)));
            in_text.push(Hit { id, line: line.unwrap_or_default() });
        }
    }
    first.append(&mut in_title);
    first.append(&mut in_text);
    first
}

/// The part of a line around the first match, short enough to show in one row.
fn around(line: &str, word: &str) -> Option<String> {
    let low = line.to_lowercase();
    let at = low[..low.find(word)?].chars().count();
    // Lowercasing can change the number of characters in rare scripts; then this is a bit off.
    let start = at.saturating_sub(24);
    let part: String = line.chars().skip(start).take(120).collect();
    Some(if start > 0 { format!("…{}", part.trim_start()) } else { part })
}
