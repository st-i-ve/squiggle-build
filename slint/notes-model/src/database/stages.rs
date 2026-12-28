//! Stages of tasks: the options of a status, or of a choice that is used like one. Every project
//! has its own, as many as it wants, and each belongs to one of three levels: to do, in progress
//! or done. The level tells a program what a name of the user's own means.

use super::{Choice, Database, Kind, Property, Step, TINTS, View, ViewKind, act, read_view};
use serde_json::{Value, json};

pub const LEVELS: [&str; 3] = ["To do", "In progress", "Done"];
pub const DONE: i32 = 3;
const MOST_CARDS: i32 = 999;

/// Ready-made stages, from few to many: name, and stages with their level and colour.
pub const PRESETS: [(&str, &[(&str, i32, i32)]); 5] = [
    ("Simple", &[("Not started", 1, 1), ("In progress", 2, 7), ("Done", 3, 5)]),
    (
        "Kanban",
        &[
            ("Backlog", 1, 1), ("To do", 1, 4), ("In progress", 2, 7), ("Waiting", 2, 3),
            ("Review", 2, 8), ("Done", 3, 5),
        ],
    ),
    (
        "Software",
        &[
            ("Idea", 1, 1), ("Planned", 1, 4), ("Building", 2, 7), ("Code review", 2, 8),
            ("Testing", 2, 3), ("Ready to release", 2, 6), ("Released", 3, 5), ("Dropped", 3, 2),
        ],
    ),
    (
        "Design and 3D",
        &[
            ("Idea", 1, 1), ("References", 1, 4), ("Modelling", 2, 7), ("Texturing", 2, 6),
            ("Lighting", 2, 3), ("Rendering", 2, 8), ("Feedback", 2, 2), ("Published", 3, 5),
        ],
    ),
    (
        "Study",
        &[
            ("To read", 1, 1), ("Assignment given", 1, 4), ("Working on it", 2, 7), ("To revise", 2, 3),
            ("Handed in", 3, 6), ("Marked", 3, 5),
        ],
    ),
];

const NAMES: [&str; 7] = ["status", "state", "stat", "stage", "stages", "progress", "phase"];

/// Whether a column of this name most likely holds stages.
pub fn is_stage_name(name: &str) -> bool {
    let name = name.to_lowercase();
    name.split(|c: char| !c.is_alphanumeric()).any(|word| NAMES.contains(&word))
}

/// The level that a name most likely means, for stages from before they had one.
pub fn guess_level(name: &str) -> i32 {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    let words = |all: &[&str]| name.split(|c: char| !c.is_alphanumeric()).any(|word| all.contains(&word));
    if has(&["not started", "to do", "todo", "to-do", "backlog", "pending", "plan", "not done", "upcoming"])
        || words(&["idea", "ideas", "new", "open", "later", "next", "inbox", "someday"])
    {
        1
    } else if has(&["complete", "finish", "archive", "cancel", "publish", "deliver", "dropped", "abandon"])
        || words(&["done", "closed", "shipped", "released", "sent", "paid", "submitted"])
    {
        DONE
    } else {
        2
    }
}

/// A line of the stage editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Line<'a> {
    Level(i32),
    Stage(&'a Choice),
}

impl Property {
    pub fn level(&self, option: &Choice) -> i32 {
        if option.level > 0 { option.level } else { guess_level(&option.name) }
    }

    /// The three levels, each with its stages under it.
    pub fn stage_lines(&self) -> Vec<Line<'_>> {
        let mut lines = Vec::new();
        for level in 1..=DONE {
            lines.push(Line::Level(level));
            lines.extend(self.options.iter().filter(|o| self.level(o) == level).map(Line::Stage));
        }
        lines
    }

    /// Writes down the level of every stage, and puts them in the order of the levels.
    fn settle_levels(&mut self) {
        let levels: Vec<i32> = self.options.iter().map(|o| self.level(o)).collect();
        for (option, level) in self.options.iter_mut().zip(levels) {
            option.level = level;
        }
        self.options.sort_by_key(|option| option.level);
    }
}

impl View {
    /// Tasks that are done are not shown.
    pub fn hides_done(&self) -> bool {
        self.rest.get("hide-done") == Some(&Value::Bool(true))
    }

    pub fn shows_only_done(&self) -> bool {
        self.rest.get("only-done") == Some(&Value::Bool(true))
    }
}

impl Database {
    /// The property with the stages: the one that makes the groups, or the first that fits.
    pub fn stage_property(&self) -> Option<&Property> {
        let fits = |p: &&Property| matches!(p.kind, Kind::Select | Kind::Status);
        let status = || self.properties.iter().find(|p| p.kind == Kind::Status);
        let named = || self.properties.iter().filter(fits).find(|p| is_stage_name(&p.name));
        self.group_property().filter(fits).or_else(status).or_else(named)
    }

    /// How many rows are in a stage, shown or not.
    pub fn count_in(&self, property: &Property, option: i32) -> usize {
        self.rows.iter().filter(|row| !row.is_draft() && row.is_in(property, option)).count()
    }

    /// Whether the stage of a row says that it is done.
    pub fn is_finished(&self, row: &super::Row) -> bool {
        self.stage_property().is_some_and(|property| is_done_in(row, property))
    }
}

pub(super) fn is_done_in(row: &super::Row, property: &Property) -> bool {
    row.choices(property).iter().any(|option| property.level(option) == DONE)
}

fn stages(db: &mut Database, property: i32) -> Option<&mut Property> {
    let property = db.property_mut(property).filter(|p| p.kind.has_options())?;
    property.settle_levels();
    Some(property)
}

/// Adds what is missing for tasks, and one view of each kind that shows them.
fn add_task_views(db: &mut Database) -> Option<()> {
    if db.stage_property().is_none() {
        act(db, "property-add", Kind::Status as i32, 0, "")?;
    }
    if !db.properties.iter().any(|p| p.kind == Kind::Date) {
        act(db, "property-add", Kind::Date as i32, 0, "")?;
        db.properties.last_mut()?.name = "Due".into();
    }
    let stage = db.stage_property()?.id;
    let date = db.date_property().filter(|p| p.kind == Kind::Date).map(|p| p.id);
    let date = date.or_else(|| db.properties.iter().find(|p| p.kind == Kind::Date).map(|p| p.id))?;
    let wanted = [
        ("Stages", ViewKind::Board, json!({ "group": stage })),
        ("Open tasks", ViewKind::List, json!({ "group": stage, "hide-done": true })),
        ("By date", ViewKind::List, json!({ "hide-done": true, "sorts": [{ "property": date, "down": false }] })),
        ("Calendar", ViewKind::Calendar, json!({ "date": date })),
        ("Timeline", ViewKind::Timeline, json!({ "group": stage, "date": date })),
        ("Finished", ViewKind::List, json!({ "rules": [], "only-done": true })),
    ];
    let mut first = None;
    for (name, kind, view) in wanted {
        let known = db.views.iter().position(|v| v.kind == kind && v.name == name);
        let at = known.unwrap_or_else(|| {
            let mut view = read_view(&view, kind, &db.properties);
            view.id = db.claim();
            view.name = name.into();
            db.views.push(view);
            db.views.len() - 1
        });
        first.get_or_insert(at);
    }
    db.active = first?;
    Some(())
}

/// Actions on stages. `b` is the property, unless said otherwise.
///
/// | name | a | text |
/// | --- | --- | --- |
/// | `stage-add` | level | name |
/// | `stage-drop` | option | its new place among `stage_lines` |
/// | `stage-before` | option | the option it goes before, or 0 for the end |
/// | `stage-most` | option | most cards at a time, 0 for any |
/// | `stage-preset` | place in `PRESETS` | |
/// | `task-views` | | |
/// | `hide-done` | | |
pub(super) fn change(db: &mut Database, name: &str, a: i32, b: i32, text: &str) -> Option<Step> {
    match name {
        "stage-add" => {
            let level = a.clamp(1, DONE);
            let id = db.claim();
            let property = stages(db, b)?;
            let wanted = if text.trim().is_empty() { "New stage" } else { text.trim() };
            let taken = |name: &str| property.options.iter().any(|o| o.name.eq_ignore_ascii_case(name));
            let mut name = wanted.to_string();
            let mut count = 1;
            while taken(&name) {
                count += 1;
                name = format!("{wanted} {count}");
            }
            let tint = property.options.len() as i32 % TINTS + 1;
            property.options.push(Choice { id, name, tint, level, most: 0 });
            property.settle_levels();
        }
        "stage-drop" => {
            let to: usize = text.parse().ok()?;
            let property = stages(db, b)?;
            let mut lines: Vec<(i32, Option<Choice>)> = property
                .stage_lines()
                .into_iter()
                .map(|line| match line {
                    Line::Level(level) => (level, None),
                    Line::Stage(option) => (0, Some(option.clone())),
                })
                .collect();
            let from = lines.iter().position(|(_, o)| o.as_ref().is_some_and(|o| o.id == a))?;
            // The first line is the name of the first level.
            let to = to.clamp(1, lines.len());
            let line = lines.remove(from);
            lines.insert(if to > from { to - 1 } else { to }, line);
            let mut level = 1;
            property.options.clear();
            for (head, option) in lines {
                match option {
                    None => level = head,
                    Some(option) => property.options.push(Choice { level, ..option }),
                }
            }
        }
        "stage-before" => {
            let before: i32 = text.parse().ok()?;
            let property = stages(db, b)?;
            let from = property.options.iter().position(|o| o.id == a)?;
            if before == a {
                return None;
            }
            let mut option = property.options.remove(from);
            let to = property.options.iter().position(|o| o.id == before);
            // It takes the level of the stage it has come past.
            let to = to.unwrap_or(property.options.len());
            let beside = if to > from { to.checked_sub(1) } else { Some(to) };
            if let Some(beside) = beside.and_then(|at| property.options.get(at)) {
                option.level = beside.level;
            }
            property.options.insert(to, option);
        }
        "stage-most" => {
            let most = text.parse::<i32>().ok()?.clamp(0, MOST_CARDS);
            super::option_mut(db, b, a)?.most = most;
        }
        "stage-preset" => {
            let (_, wanted) = PRESETS.get(usize::try_from(a).ok()?)?;
            let property = db.property(b).filter(|p| p.kind.has_options())?.clone();
            let used: Vec<i32> =
                property.options.iter().map(|o| o.id).filter(|id| db.count_in(&property, *id) > 0).collect();
            let ids: Vec<i32> = wanted.iter().map(|_| db.claim()).collect();
            let property = stages(db, b)?;
            let mut old = std::mem::take(&mut property.options);
            for ((name, level, tint), id) in wanted.iter().zip(ids) {
                let known = old.iter().position(|o| o.name.eq_ignore_ascii_case(name));
                let mut option = match known {
                    Some(at) => old.remove(at),
                    None => Choice { id, name: name.to_string(), tint: *tint, level: *level, most: 0 },
                };
                option.level = *level;
                property.options.push(option);
            }
            // Stages with tasks in them stay, so that no task loses its place.
            property.options.extend(old.into_iter().filter(|o| used.contains(&o.id)));
            property.options.sort_by_key(|option| option.level);
        }
        "task-views" => add_task_views(db)?,
        "hide-done" => {
            let hide = !db.view().hides_done();
            db.view_mut().rest.remove("hide-done");
            db.view_mut().rest.remove("only-done");
            if hide {
                db.view_mut().rest.insert("hide-done".into(), json!(true));
            }
        }
        _ => return None,
    }
    Some(Step::Whole)
}

/// What "/tasks" inserts: a project with stages of its own, and a view for every way to look at it.
pub fn new_tasks() -> Value {
    let mut db = Database::read(&Value::Null);
    db.name = "Tasks".into();
    let _ = act(&mut db, "property-add", Kind::Status as i32, 0, "");
    let stage = db.properties.last().map_or(0, |p| p.id);
    if let Some(property) = db.property_mut(stage) {
        property.name = "Stage".into();
    }
    let _ = change(&mut db, "stage-preset", 1, stage, "");
    let _ = act(&mut db, "property-add", Kind::Date as i32, 0, "");
    if let Some(property) = db.properties.last_mut() {
        property.name = "Due".into();
    }
    let _ = act(&mut db, "property-add", Kind::Select as i32, 0, "");
    if let Some(property) = db.properties.last_mut() {
        property.name = "Priority".into();
    }
    let priority = db.properties.last().map_or(0, |p| p.id);
    for (name, tint) in [("High", 2), ("Medium", 4), ("Low", 1)] {
        if let Some(id) = db.option_named(priority, name)
            && let Some(option) = super::option_mut(&mut db, priority, id)
        {
            option.tint = tint;
        }
    }
    let _ = act(&mut db, "property-add", Kind::Person as i32, 0, "");
    let _ = add_task_views(&mut db);
    // The table that every database starts with goes to the end.
    let table = db.views.remove(0);
    db.views.push(table);
    db.active = 0;
    let first = db.property(stage).and_then(|p| p.options.get(1)).map(|o| o.id);
    let id = db.claim();
    let mut row = super::Row { id, ..super::Row::default() };
    row.set(stage, json!(first));
    db.rows.push(std::rc::Rc::new(row));
    db.to_value()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::apply;

    fn names(db: &Database, property: i32) -> Vec<String> {
        let property = db.property(property).unwrap();
        property.stage_lines().iter().map(|line| match line {
            Line::Level(level) => format!("#{level}"),
            Line::Stage(option) => option.name.clone(),
        }).collect()
    }

    #[test]
    fn levels_from_names() {
        for (name, level) in [
            ("Not started", 1), ("To do", 1), ("planed", 1), ("Backlog", 1), ("In progress", 2), ("waiting", 2),
            ("75%", 2), ("Done", 3), ("Archived", 3), ("Complete", 3), ("Not done", 1),
        ] {
            assert_eq!(guess_level(name), level, "{name}");
        }
        assert!(is_stage_name("Status 1") && is_stage_name("Project stage") && !is_stage_name("Statement"));
    }

    #[test]
    fn stages_of_a_project() {
        let mut data = new_tasks();
        let db = Database::read(&data);
        let stage = db.stage_property().unwrap().id;
        assert_eq!(db.stage_property().unwrap().name, "Stage");
        assert_eq!(names(&db, stage), ["#1", "Backlog", "To do", "#2", "In progress", "Waiting", "Review", "#3", "Done"]);
        assert_eq!((db.view().kind, db.view().name.as_str(), db.rows.len()), (ViewKind::Board, "Stages", 1));
        assert_eq!(db.views.last().unwrap().kind, ViewKind::Table);
        let mut run = |name: &str, a: i32, text: &str| {
            data = apply(&data, name, a, stage, text).unwrap().data;
            Database::read(&data)
        };
        let db = run("stage-add", 2, "Testing");
        assert_eq!(names(&db, stage)[4..8], ["In progress", "Waiting", "Review", "Testing"]);
        let db = run("stage-add", 2, "testing");
        assert_eq!(names(&db, stage)[8], "testing 2");
        let id = |db: &Database, name: &str| {
            db.property(stage).unwrap().options.iter().find(|o| o.name == name).unwrap().id
        };
        // Under the name of the first level, and to the very end.
        let db = run("stage-drop", id(&db, "Testing"), "1");
        assert_eq!(names(&db, stage)[..3], ["#1", "Testing", "Backlog"]);
        let db = run("stage-drop", id(&db, "Testing"), "99");
        assert_eq!(names(&db, stage).last().unwrap(), "Testing");
        let option = |db: &Database, name: &str| {
            db.property(stage).unwrap().options.iter().find(|o| o.name == name).unwrap().clone()
        };
        assert_eq!(option(&db, "Testing").level, DONE);
        // Columns of the board: before another one, whose level it takes.
        let db = run("stage-before", id(&db, "Testing"), &id(&db, "Waiting").to_string());
        assert_eq!(names(&db, stage)[4..7], ["In progress", "Testing", "Waiting"]);
        let db = run("stage-before", id(&db, "Backlog"), "0");
        assert_eq!(names(&db, stage).last().unwrap(), "Backlog");
        let db = run("stage-most", id(&db, "Testing"), "3");
        assert_eq!(option(&db, "Testing").most, 3);
        // The task is in "To do", so that stays.
        let db = run("stage-preset", 3, "");
        assert_eq!(db.property(stage).unwrap().options.len(), 9);
        assert!(names(&db, stage).contains(&"To do".into()) && names(&db, stage)[1] == "Idea");
        assert_eq!(db.count_in(db.property(stage).unwrap(), id(&db, "To do")), 1);
    }

    #[test]
    fn done_tasks_can_be_hidden() {
        let data = new_tasks();
        let db = Database::read(&data);
        let stage = db.stage_property().unwrap();
        let done = stage.options.iter().find(|o| o.name == "Done").unwrap().id;
        let data = apply(&data, "pick", db.rows[0].id, stage.id, &done.to_string()).unwrap().data;
        let shown = |data: &Value, view: &str| {
            let at = Database::read(data).views.iter().position(|v| v.name == view).unwrap();
            let data = apply(data, "view", at as i32, 0, "").map_or(data.clone(), |change| change.data);
            Database::read(&data).shown_rows().len()
        };
        assert_eq!((shown(&data, "Stages"), shown(&data, "Open tasks"), shown(&data, "Finished")), (1, 0, 1));
        let db = Database::read(&data);
        assert!(db.is_finished(&db.rows[0]));
        let hidden = apply(&data, "hide-done", 0, 0, "").unwrap().data;
        assert_eq!(shown(&hidden, "Stages"), 0);
        assert_eq!(shown(&apply(&hidden, "hide-done", 0, 0, "").unwrap().data, "Stages"), 1);
    }

    #[test]
    fn views_are_added_once() {
        let data = apply(&crate::database::new_data(), "task-views", 0, 0, "").unwrap().data;
        let count = Database::read(&data).views.len();
        assert_eq!(count, 2 + 6);
        let again = apply(&data, "view", 0, 0, "").unwrap().data;
        assert_eq!(Database::read(&apply(&again, "task-views", 0, 0, "").unwrap().data).views.len(), count);
    }
}
