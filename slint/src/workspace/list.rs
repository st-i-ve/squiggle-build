//! The list of all pages and the collections: ui/pagelist.slint shows both, one at a time. What
//! fits and in which order is decided in notes-model/src/collections.rs.
//!
//! `STATE` is only borrowed for a moment: `act` in main.rs ends in `changed`, which borrows it too.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use notes_model::collections::{
    Clock, Collection, DAYS, FIELDS, Facts, Needs, Rule, Sort, fits_all, from_json, to_json,
};
use notes_model::day::Day;
use notes_model::library::new_uid;
use notes_model::tabs::View;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{settings, tabs};
use crate::shell::{Shell, name};
use crate::ui::{App, CollectLine, Host, ListRow, ListRule, ListTag, ListUi};
use crate::{act, pagetools, with_app, with_shell};

const FILE: &str = "collections.json";

#[derive(Default)]
struct State {
    /// With their number in this session, which tabs use.
    collections: Vec<(u32, Collection)>,
    next: u32,
    /// The file could not be read, so it must not be written over.
    locked: bool,
    /// The one that is shown. `None`: all pages.
    open: Option<u32>,
    query: String,
    /// The filters of the list of all pages.
    rules: Vec<Rule>,
    any: bool,
    /// Clicks put pages into the collection.
    adding: bool,
    /// Just deleted, with its place.
    deleted: Option<(usize, Collection)>,
    /// The pages of the rows.
    shown: Vec<(u32, String)>,
    /// The page that is being put into collections.
    collecting: String,
}

impl State {
    fn current(&mut self) -> Option<&mut Collection> {
        let open = self.open?;
        self.collections.iter_mut().find(|(id, _)| *id == open).map(|(_, c)| c)
    }

    fn rules(&mut self) -> &mut Vec<Rule> {
        // Asked twice because of the borrow checker.
        if self.current().is_some() {
            return &mut self.current().expect("it is there").rules;
        }
        &mut self.rules
    }

    fn add(&mut self, at: usize, collection: Collection) -> u32 {
        self.next += 1;
        self.collections.insert(at.min(self.collections.len()), (self.next, collection));
        self.next
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(f)
}

// ---- for the tabs ----

pub fn title(id: u32) -> Option<String> {
    let title = |c: &Collection| if c.title.is_empty() { "Collection" } else { c.title.as_str() }.to_string();
    state(|s| s.collections.iter().find(|(known, _)| *known == id).map(|(_, c)| title(c)))
}

pub fn uid(id: u32) -> Option<String> {
    state(|s| s.collections.iter().find(|(known, _)| *known == id).map(|(_, c)| c.uid.clone()))
}

pub fn by_uid(uid: &str) -> Option<u32> {
    state(|s| s.collections.iter().find(|(_, c)| c.uid == uid).map(|(id, _)| *id))
}

// ---- on disk ----

/// Before the tabs, which can show a collection.
pub fn load() {
    let file = super::folder().map(|dir| crate::os::fs::read(dir.join(FILE)));
    let list = match file {
        None => return,
        Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => return,
        Some(Err(_)) => None,
        Some(Ok(bytes)) => {
            let text = String::from_utf8(bytes).unwrap_or_default();
            from_json(text.trim_start_matches('\u{feff}'))
        }
    };
    let Some(list) = list else {
        state(|s| s.locked = true);
        super::say("collections.json could not be read, so changes to collections are not saved");
        return;
    };
    state(|s| {
        for collection in list {
            s.add(usize::MAX, collection);
        }
    });
}

fn save() {
    let json = state(|s| {
        let list: Vec<Collection> = s.collections.iter().map(|(_, c)| c.clone()).collect();
        (!s.locked).then(|| to_json(&list))
    });
    if let Some(json) = json {
        super::keep(super::folder(), FILE, json);
    }
}

// ---- what is shown ----

/// For a tab that shows a list. The caller has the shell.
pub fn show(app: &App, shell: &mut Shell, view: View) {
    let open = if let View::Collection(id) = view { Some(id) } else { None };
    state(|s| {
        if s.open != open {
            s.query.clear();
            s.adding = false;
        }
        s.open = open;
    });
    let host = app.global::<Host>();
    let title = open.and_then(title).unwrap_or_else(|| "All pages".into());
    host.set_view_title(title.into());
    host.set_view("pages".into());
    let ui = app.global::<ListUi>();
    ui.set_current(0);
    ui.set_wish(ui.get_wish().wrapping_add(1));
    fill(app, shell);
}

/// Hook of extend.rs.
pub fn changed(app: &App, shell: &mut Shell) {
    if app.global::<Host>().get_view() == "pages" {
        fill(app, shell);
    }
}

/// Tags and times of pages came in from their files.
pub fn refresh() {
    with_app(|app| with_shell(|shell| changed(app, shell)));
}

pub fn clock() -> Clock {
    let offset = pagetools::clock_offset();
    let clock = Clock { today: Day::from_number(0), offset };
    Clock { today: clock.day(pagetools::now()), ..clock }
}

/// Every page that is not in the Trash.
fn facts(shell: &mut Shell) -> (HashMap<String, u32>, Vec<Facts>) {
    let library = shell.library();
    let mut ids = HashMap::new();
    let mut pages: Vec<Facts> = Vec::new();
    for page in library.pages().iter().filter(|page| !library.in_trash(page.id)) {
        ids.insert(page.uid.clone(), page.id);
        pages.push(Facts {
            uid: page.uid.clone(),
            title: page.title.clone(),
            favourite: library.is_favourite(page.id),
            ..Default::default()
        });
    }
    pagetools::with_index(|index| {
        for page in &mut pages {
            match index.get(&page.uid) {
                Some(entry) => {
                    page.tags = entry.tags.clone();
                    page.created = entry.created;
                    page.edited = entry.edited;
                    page.journal = entry.journal.is_some();
                }
                // Made a moment ago and not saved yet.
                None if index.complete => {
                    page.created = pagetools::now();
                    page.edited = page.created;
                }
                None => {}
            }
        }
    });
    (ids, pages)
}

fn list_of(items: Vec<SharedString>) -> ModelRc<SharedString> {
    ModelRc::from(items.as_slice())
}

fn fill(app: &App, shell: &mut Shell) {
    let clock = clock();
    let sort = Sort::from_name(&settings::get(|s| s.text("pages-sort", "edited").to_string()));
    let turned = settings::get(|s| s.on("pages-turned", false));
    let (ids, mut pages) = facts(shell);
    let all = pages.len();
    let (collection, adding) = state(|s| {
        let words = s.query.trim().to_lowercase();
        let (rules, any) = (s.rules.clone(), s.any);
        let adding = s.adding;
        let collection = s.current().cloned();
        pages.retain(|page| {
            let inside = match &collection {
                Some(_) if adding => true,
                Some(collection) => collection.has(page, &clock),
                None => fits_all(&rules, any, page, &clock).unwrap_or(true),
            };
            inside && (words.is_empty() || page.title.to_lowercase().contains(&words))
        });
        (collection, adding)
    });
    sort.order(&mut pages, turned);

    let mut colors: HashMap<String, i32> = HashMap::new();
    let mut rows = Vec::with_capacity(pages.len());
    for page in &pages {
        let mut tags = Vec::new();
        for tag in page.tags.iter().take(3) {
            let color =
                *colors.entry(tag.clone()).or_insert_with(|| pagetools::tag_color(shell, tag));
            tags.push(ListTag { name: tag.into(), color });
        }
        let id = ids[&page.uid];
        let time = if sort == Sort::Created { page.created } else { page.edited };
        let by_hand = collection.as_ref().is_some_and(|c| c.pages.contains(&page.uid));
        rows.push(ListRow {
            id: id as i32,
            title: name(&page.title).into(),
            icon: shell.icon(id),
            when: if time == 0 { String::new() } else { pagetools::ago(time) }.into(),
            tags: tags.as_slice().into(),
            favourite: page.favourite,
            by_hand,
        });
    }

    let ui = app.global::<ListUi>();
    let count = match (rows.len(), all) {
        (1, 1) => "1 page".to_string(),
        (shown, all) if shown == all => format!("{all} pages"),
        (shown, all) => format!("{shown} of {all} pages"),
    };
    let rules = state(|s| {
        s.shown = pages.iter().map(|page| (ids[&page.uid], page.uid.clone())).collect();
        ui.set_chips(list_of(
            s.collections
                .iter()
                .map(|(_, c)| if c.title.is_empty() { "Untitled" } else { c.title.as_str() }.into())
                .collect(),
        ));
        let at = s.collections.iter().position(|(id, _)| Some(*id) == s.open);
        ui.set_chip(at.map_or(-1, |at| at as i32));
        ui.set_can_undo(s.deleted.is_some());
        ui.set_query(s.query.as_str().into());
        ui.set_any(collection.as_ref().map_or(s.any, |c| c.any));
        s.rules().clone()
    });
    ui.set_title(collection.as_ref().map_or("", |c| c.title.as_str()).into());
    ui.set_collection(collection.is_some());
    ui.set_adding(adding);
    ui.set_count(count.into());
    ui.set_sort(sort.words().into());
    ui.set_turned(turned);
    let rules: Vec<ListRule> = rules
        .iter()
        .map(|rule| {
            let days = DAYS.iter().find(|(days, _)| *days == rule.value);
            ListRule {
                field: rule.field_words().into(),
                op: rule.op_words().into(),
                value: match rule.needs() {
                    Some(Needs::Days) => {
                        days.map_or_else(|| format!("{} days", rule.value), |d| d.1.to_string())
                    }
                    _ => rule.value.clone(),
                }
                .into(),
                needs: match rule.needs() {
                    Some(Needs::Text) => 1,
                    Some(Needs::Tag | Needs::Days) => 2,
                    Some(Needs::Date) => 3,
                    Some(Needs::Nothing) | None => 0,
                },
                known: rule.needs().is_some(),
                bad: rule.needs() == Some(Needs::Date)
                    && !rule.value.trim().is_empty()
                    && Day::parse(&rule.value).is_none(),
            }
        })
        .collect();
    // The same model, so that a field that is being typed in stays.
    RULES.with(|model| {
        if model.iter().ne(rules.iter().cloned()) {
            if model.row_count() == rules.len() {
                for (i, rule) in rules.into_iter().enumerate() {
                    model.set_row_data(i, rule);
                }
            } else {
                model.set_vec(rules);
            }
        }
        ui.set_rules(model.clone().into());
    });
    ui.set_current(ui.get_current().min(rows.len() as i32 - 1).max(0));
    ui.set_rows(rows.as_slice().into());
}

thread_local! {
    static RULES: Rc<VecModel<ListRule>> = Rc::default();
}

// ---- what the user does ----

pub fn connect(app: &App) {
    let ui = app.global::<ListUi>();
    ui.on_pick_chip(|index| {
        let id = state(|s| s.collections.get(index as usize).map(|(id, _)| *id));
        go(id.map_or(View::AllPages, View::Collection));
    });
    ui.on_act(|name, index, text| edit(&name, index, &text));
    ui.on_menu(menu);
    ui.on_pick(|name, index, option| pick(&name, index as usize, option as usize));
    ui.on_collect(|index| {
        state(|s| {
            let uid = s.collecting.clone();
            if let Some((_, collection)) = s.collections.get_mut(index as usize) {
                collection.toggle(&uid);
            }
        });
        save();
        show_collecting();
        refresh();
    });
    ui.on_collect_new(|title| {
        state(|s| {
            let mut collection = Collection::new(new_uid(), title.trim());
            collection.pages.push(s.collecting.clone());
            s.add(usize::MAX, collection);
        });
        save();
        show_collecting();
        refresh();
    });
}

pub fn run(name: &str, page: u32) -> bool {
    match name {
        "all-pages" => go(View::AllPages),
        "new-collection" => {
            let id = state(|s| s.add(usize::MAX, Collection::new(new_uid(), "")));
            save();
            go(View::Collection(id));
            with_app(|app| {
                let ui = app.global::<ListUi>();
                ui.set_name_wish(ui.get_name_wish().wrapping_add(1));
            });
        }
        "collect" => {
            let uid = with_shell(|shell| shell.library().get(page).map(|page| page.uid.clone()));
            let Some(uid) = uid.flatten() else { return true };
            state(|s| s.collecting = uid);
            show_collecting();
            super::open_overlay("collect");
        }
        _ => return false,
    }
    true
}

fn go(view: View) {
    tabs::go(|tabs| {
        tabs.go(view);
        true
    });
}

fn show_collecting() {
    let lines: Vec<CollectLine> = state(|s| {
        let line = |c: &Collection| CollectLine {
            title: if c.title.is_empty() { "Untitled" } else { c.title.as_str() }.into(),
            on: c.pages.contains(&s.collecting),
        };
        s.collections.iter().map(|(_, c)| line(c)).collect()
    });
    with_app(|app| app.global::<ListUi>().set_collect_lines(lines.as_slice().into()));
}

fn edit(name: &str, index: i32, text: &str) {
    let at = index.max(0) as usize;
    let row = state(|s| s.shown.get(at).cloned());
    match name {
        "open" | "open-tab" | "open-side" | "peek" => {
            let Some((id, _)) = row else { return };
            if name == "open" {
                act(|shell| shell.open_page(id as i32));
                crate::focus_page();
            } else {
                crate::extend::run(name, id);
            }
        }
        "star" => {
            if let Some((id, _)) = row {
                act(|shell| shell.toggle_favourite(id as i32));
            }
        }
        "mark" => {
            let done = state(|s| {
                let uid = row.map(|(_, uid)| uid);
                s.current().zip(uid).map(|(c, uid)| c.toggle(&uid)).is_some()
            });
            finish(done);
        }
        "adding" => {
            state(|s| s.adding = !s.adding);
            refresh();
        }
        "search" => {
            state(|s| s.query = text.into());
            with_app(|app| app.global::<ListUi>().set_current(0));
            refresh();
        }
        "rename" => {
            let done = state(|s| s.current().map(|c| c.title = text.into()).is_some());
            finish(done);
            with_app(|app| {
                let title = if text.is_empty() { "Collection" } else { text };
                app.global::<Host>().set_view_title(title.into());
                with_shell(|shell| tabs::draw(app, shell));
            });
        }
        "any" => {
            let done = state(|s| match s.current() {
                Some(collection) => {
                    collection.any = !collection.any;
                    true
                }
                None => {
                    s.any = !s.any;
                    false
                }
            });
            finish(done);
        }
        "turn" => {
            settings::set("pages-turned", !settings::get(|s| s.on("pages-turned", false)));
            refresh();
        }
        "rule-text" => {
            let done = state(|s| {
                if let Some(rule) = s.rules().get_mut(at) {
                    rule.value = text.into();
                }
                s.open.is_some()
            });
            finish(done);
        }
        "rule-remove" => {
            let done = state(|s| {
                if at < s.rules().len() {
                    s.rules().remove(at);
                }
                s.open.is_some()
            });
            finish(done);
        }
        // The filters of the list of all pages become a collection.
        "keep" => {
            let id = state(|s| {
                let mut collection = Collection::new(new_uid(), "");
                collection.rules = std::mem::take(&mut s.rules);
                collection.any = std::mem::take(&mut s.any);
                s.add(usize::MAX, collection)
            });
            save();
            go(View::Collection(id));
            with_app(|app| {
                let ui = app.global::<ListUi>();
                ui.set_name_wish(ui.get_name_wish().wrapping_add(1));
            });
        }
        "delete" => {
            let id = state(|s| {
                let at = s.collections.iter().position(|(id, _)| Some(*id) == s.open)?;
                let (id, collection) = s.collections.remove(at);
                s.deleted = Some((at, collection));
                Some(id)
            });
            let Some(id) = id else { return };
            save();
            tabs::go(|tabs| {
                tabs.go(View::AllPages);
                tabs.forget(|view| view == View::Collection(id), View::AllPages);
                true
            });
        }
        "undo" => {
            let id = state(|s| s.deleted.take().map(|(at, collection)| s.add(at, collection)));
            save();
            if let Some(id) = id {
                go(View::Collection(id));
            }
        }
        _ => {}
    }
}

/// `keep`: a collection was changed, not just what is shown.
fn finish(keep: bool) {
    if keep {
        save();
    }
    refresh();
}

/// What a menu offers, just before it opens.
fn menu(name: SharedString, index: i32) {
    let at = index.max(0) as usize;
    let rule = state(|s| s.rules().get(at).cloned());
    let (items, on): (Vec<SharedString>, Option<usize>) = match (name.as_str(), rule) {
        ("add-rule", _) => (FIELDS.iter().map(|(_, words, _)| (*words).into()).collect(), None),
        ("sort", _) => {
            let now = settings::get(|s| s.text("pages-sort", "edited").to_string());
            let on = Sort::ALL.iter().position(|(_, name, _)| *name == now);
            (Sort::ALL.iter().map(|(.., words)| (*words).into()).collect(), on)
        }
        ("rule-op", Some(rule)) => {
            let on = rule.ops().iter().position(|(name, ..)| *name == rule.op);
            (rule.ops().iter().map(|(_, words, _)| (*words).into()).collect(), on)
        }
        ("rule-value", Some(rule)) if rule.needs() == Some(Needs::Days) => {
            let on = DAYS.iter().position(|(days, _)| *days == rule.value);
            (DAYS.iter().map(|(_, words)| (*words).into()).collect(), on)
        }
        ("rule-value", Some(rule)) => {
            let tags = tags();
            let on = tags.iter().position(|tag| *tag == rule.value);
            (tags.iter().map(SharedString::from).collect(), on)
        }
        _ => return,
    };
    with_app(|app| {
        let ui = app.global::<ListUi>();
        ui.set_menu_items(list_of(items));
        ui.set_menu_on(on.map_or(-1, |on| on as i32));
    });
}

fn tags() -> Vec<String> {
    pagetools::with_index(|index| index.tags(|_| true)).into_iter().map(|(tag, _)| tag).collect()
}

fn pick(name: &str, at: usize, option: usize) {
    if name == "sort" {
        settings::set("pages-sort", Sort::ALL[option.min(2)].1);
        return refresh();
    }
    let tags = tags();
    let done = state(|s| {
        if name == "add-rule" {
            s.rules().push(Rule::new(option));
        } else if let Some(rule) = s.rules().get_mut(at) {
            if name == "rule-op" {
                if let Some((op, ..)) = rule.ops().get(option) {
                    rule.set_op(op);
                }
            } else if rule.needs() == Some(Needs::Days) {
                rule.value = DAYS[option.min(DAYS.len() - 1)].0.into();
            } else if let Some(tag) = tags.get(option) {
                rule.value = tag.clone();
            }
        }
        s.open.is_some()
    });
    finish(done);
}

/// The collections of a backup, if there are none here. `names`: the pages that came back, with
/// the names they have now.
pub fn bring_back(collections: Vec<Collection>, names: &HashMap<String, String>) {
    let any = state(|s| {
        let any = s.collections.is_empty() && !s.locked && !collections.is_empty();
        for mut collection in collections.into_iter().filter(|_| any) {
            for page in &mut collection.pages {
                if let Some(new) = names.get(page) {
                    page.clone_from(new);
                }
            }
            s.add(usize::MAX, collection);
        }
        any
    });
    finish(any);
}
