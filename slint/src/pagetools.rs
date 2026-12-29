//! Outline, links between pages, details, tags, comments, footnotes, find and templates: fills
//! the global `PageTools` of ui/pagetools.slint and does what is clicked there.
//!
//! What a page links to and its tags come from a `PageIndex`. A thread of its own reads every
//! page once after the start, and again the JSON of each page that is saved.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notes_model::database::compute;
use notes_model::find::{Found, How};
use notes_model::index::{self, Entry, PageIndex};
use notes_model::meta::{PropKind, clean_tag};
use notes_model::outline::Counts;
use notes_model::Sel;
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

use crate::cover;
use crate::editor::PageName;
use crate::shell::Shell;
use crate::store::{self, Changes};
use crate::unsplash;
use crate::ui::{
    App, Host, PageTools, ToolHeading, ToolLink, ToolMessage, ToolPicture, ToolProp, ToolTag,
};

/// The panel follows typing after this pause, so that no key waits for it.
const PAUSE: Duration = Duration::from_millis(200);
/// How fast people read, in words a minute.
const READING: usize = 200;
const MOST_CHOICES: usize = 6;
const PANEL_W: f32 = 320.0;

/// Rows that stay keep their element on the screen, and with it the keyboard.
struct Rows<T>(Rc<VecModel<T>>);

impl<T: Clone + PartialEq + 'static> Rows<T> {
    fn new() -> Self {
        Rows(Rc::default())
    }

    fn model(&self) -> ModelRc<T> {
        self.0.clone().into()
    }

    fn fill(&self, new: Vec<T>) {
        while self.0.row_count() > new.len() {
            self.0.remove(new.len());
        }
        for (i, row) in new.into_iter().enumerate() {
            match self.0.row_data(i) {
                Some(old) if old == row => {}
                Some(_) => self.0.set_row_data(i, row),
                None => self.0.push(row),
            }
        }
    }
}

struct Models {
    outline: Rows<ToolHeading>,
    links_in: Rows<ToolLink>,
    links_out: Rows<ToolLink>,
    tags: Rows<ToolTag>,
    choices: Rows<ToolTag>,
    props: Rows<ToolProp>,
    comments: Rows<ToolMessage>,
    templates: Rows<ToolLink>,
    tag_pages: Rows<ToolLink>,
    all_tags: Rows<ToolTag>,
}

#[derive(Default)]
struct Find {
    open: bool,
    replaces: bool,
    query: String,
    with: String,
    how: How,
    found: Vec<Found>,
    at: usize,
    /// The page and version it was looked for in.
    seen: (u32, u64),
}

struct State {
    models: Models,
    index: Arc<PageIndex>,
    jobs: Option<Sender<Job>>,
    find: Find,
    typed_tag: String,
    /// The tag whose page is open.
    tag: String,
    /// The selection that a comment is being written about, and the version of the page.
    draft: Option<(u32, u64, Sel)>,
    active: Option<String>,
    editing: Option<(String, usize)>,
    show_done: bool,
    template_at: usize,
    focus: i32,
    /// Pictures to choose a cover from. They stay until the program ends.
    own: Rc<VecModel<ToolPicture>>,
    own_busy: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        models: Models {
            outline: Rows::new(),
            links_in: Rows::new(),
            links_out: Rows::new(),
            tags: Rows::new(),
            choices: Rows::new(),
            props: Rows::new(),
            comments: Rows::new(),
            templates: Rows::new(),
            tag_pages: Rows::new(),
            all_tags: Rows::new(),
        },
        index: Arc::default(),
        jobs: None,
        find: Find::default(),
        typed_tag: String::new(),
        tag: String::new(),
        draft: None,
        active: None,
        editing: None,
        show_done: false,
        template_at: 0,
        focus: 0,
        own: Rc::default(),
        own_busy: false,
    });
    static TIMER: Timer = Timer::default();
    /// What to add to world time to get the time on the clock, in milliseconds.
    static CLOCK: Cell<Option<i64>> = const { Cell::new(None) };
}

/// Nothing may call back into this file while `f` runs.
fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(f)
}

// ---- time ----

/// Milliseconds since 1970.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

/// Days since 1970 to year, month and day.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year + year / 4 - year / 100);
    let part = (5 * day_of_year + 2) / 153;
    let month = if part < 10 { part + 3 } else { part - 9 };
    let day = day_of_year - (153 * part + 2) / 5 + 1;
    (year + era * 400 + i64::from(month <= 2), month, day)
}

pub fn clock_offset() -> i64 {
    if let Some(known) = CLOCK.get() {
        return known;
    }
    // SAFETY: neither has arguments or can fail.
    let (local, world) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let minutes = |day: u16, hour: u16, minute: u16| {
        i64::from(day) * 1440 + i64::from(hour) * 60 + i64::from(minute)
    };
    let mut apart = minutes(0, local.wHour, local.wMinute) - minutes(0, world.wHour, world.wMinute);
    if local.wDay != world.wDay {
        // One of them is a day ahead. It is the later one, and at a month's end day 1.
        let ahead = local.wDay == world.wDay + 1 || (local.wDay == 1 && world.wDay > 27);
        apart += if ahead { 1440 } else { -1440 };
    }
    // Zones differ by quarters of an hour; the two calls may lie on both sides of a minute.
    let offset = (apart as f64 / 15.0).round() as i64 * 15 * 60_000;
    CLOCK.set(Some(offset));
    offset
}

/// Such as "26 Dec 2026, 16:05".
fn date(time: u64) -> String {
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let minutes = (time as i64 + clock_offset()).div_euclid(60_000);
    let (year, month, day) = civil(minutes.div_euclid(1440));
    let minute = minutes.rem_euclid(1440);
    let name = MONTHS[(month - 1) as usize % 12];
    format!("{day} {name} {year}, {:02}:{:02}", minute / 60, minute % 60)
}

pub fn ago(time: u64) -> String {
    let count = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match now().saturating_sub(time) / 60_000 {
        0 => "Just now".into(),
        n @ 1..60 => count(n, "minute"),
        n @ 60..1440 => count(n / 60, "hour"),
        n @ 1440..10_080 => count(n / 1440, "day"),
        _ => date(time),
    }
}

// ---- the index ----

thread_local! {
    static SEEN_EPOCH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Whether every page had been read by then.
    static COMPLETE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

enum Job {
    /// The storage folder and the uids of the pages to read. `true`: these are all.
    Read(PathBuf, Vec<String>, bool),
    /// Uid and JSON.
    Put(Vec<(String, String)>),
    Gone(Vec<String>),
}

/// The databases of a page, for relations and formulas in other ones. They live on the thread of
/// the screen; only reading the JSON happens here.
fn hand_over(uid: &str, json: &str) {
    let page = if json.contains("\"database\"") {
        serde_json::from_str::<serde_json::Value>(json).unwrap_or_default()
    } else {
        serde_json::Value::Null
    };
    let uid = uid.to_string();
    let _ = slint::invoke_from_event_loop(move || compute::shelve_page(&uid, &page));
}

fn read_entry(folder: &Path, uid: &str) -> Option<Entry> {
    let json = store::read_page(folder, uid).ok()??;
    let mut entry = Entry::from_json(&json)?;
    if json.contains("\"database\"") {
        hand_over(uid, &json);
    }
    // Pages of older versions do not say when they were made.
    let file = std::fs::metadata(folder.join("pages").join(format!("{uid}.json"))).ok();
    let since = |time: std::io::Result<SystemTime>| {
        time.ok()?.duration_since(UNIX_EPOCH).ok().map(|time| time.as_millis() as u64)
    };
    if let Some(file) = file {
        if entry.edited == 0 {
            entry.edited = since(file.modified()).unwrap_or(0);
        }
        if entry.created == 0 {
            entry.created = since(file.created()).unwrap_or(0).min(entry.edited);
        }
    }
    Some(entry)
}

fn keep_index(jobs: &Receiver<Job>) {
    let mut index: Arc<PageIndex> = Arc::default();
    while let Ok(job) = jobs.recv() {
        let mut next = Some(job);
        let own = Arc::make_mut(&mut index);
        while let Some(job) = next {
            match job {
                Job::Read(folder, uids, all) => {
                    for uid in uids {
                        if let Some(entry) = read_entry(&folder, &uid) {
                            own.put(&uid, entry);
                        }
                    }
                    own.complete |= all;
                }
                Job::Put(pages) => {
                    for (uid, json) in pages {
                        if let Some(entry) = Entry::from_json(&json) {
                            own.put(&uid, entry);
                            hand_over(&uid, &json);
                        }
                    }
                }
                Job::Gone(uids) => {
                    for uid in uids {
                        own.remove(&uid);
                        hand_over(&uid, "");
                    }
                }
            }
            next = jobs.try_recv().ok();
        }
        let ready = index.clone();
        let _ = slint::invoke_from_event_loop(move || {
            state(|s| s.index = ready);
            // What is worked out from databases on other pages may have changed.
            let epoch = compute::epoch();
            // Before every page was read, a database could be missing.
            let complete = with_index(|index| index.complete);
            if SEEN_EPOCH.replace(epoch) != epoch || complete && !COMPLETE.replace(complete) {
                crate::with_shell(|shell| {
                    if complete {
                        shell.find_entries();
                    }
                    shell.editor.refresh();
                });
            }
            update();
            crate::workspace::list::refresh();
        });
    }
}

fn send(job: Job) {
    state(|s| {
        if let Some(jobs) = &s.jobs {
            let _ = jobs.send(job);
        }
    });
}

/// Links, tags and times of every page. Ask for `complete` before relying on a page not being
/// there. Do not call anything of this file in `f`.
#[allow(dead_code)] // For the list of all pages.
pub fn with_index<R>(f: impl FnOnce(&PageIndex) -> R) -> R {
    state(|s| f(&s.index))
}

/// For whoever wrote page files without the editor, such as syncing and importing.
#[allow(dead_code)]
pub fn pages_written(folder: PathBuf, uids: Vec<String>) {
    send(Job::Read(folder, uids, false));
}

/// Pages are on their way to the disk.
pub fn saving(changes: &Changes) {
    if !changes.pages.is_empty() {
        send(Job::Put(changes.pages.clone()));
    }
    if !changes.gone.is_empty() {
        send(Job::Gone(changes.gone.iter().map(|page| page.uid.clone()).collect()));
    }
}

/// 1 to 8, a place in `COLORS`.
pub fn tag_color(shell: &mut Shell, tag: &str) -> i32 {
    let own = shell.library().tag_colors.get(tag).copied();
    i32::from(own.filter(|color| (1..=8).contains(color)).unwrap_or_else(|| index::tag_color(tag)))
}

// ---- hooks ----

pub fn connect(app: &App) {
    crate::page_icon::connect(app);
    crate::entry::connect(app);
    let tools = app.global::<PageTools>();
    state(|s| {
        let m = &s.models;
        tools.set_outline(m.outline.model());
        tools.set_links_in(m.links_in.model());
        tools.set_links_out(m.links_out.model());
        tools.set_tags(m.tags.model());
        tools.set_tag_choices(m.choices.model());
        tools.set_props(m.props.model());
        tools.set_comments(m.comments.model());
        tools.set_templates(m.templates.model());
        tools.set_tag_page_rows(m.tag_pages.model());
        tools.set_all_tags(m.all_tags.model());
        tools.set_own_pictures(s.own.clone().into());
    });
    tools.on_act(|name, a, b, text| act(&name, a, b, &text));
}

/// Reads all pages in the background.
pub fn opened() {
    let start = crate::with_shell(|shell| {
        let folder = shell.folder()?;
        let uids = shell.library().pages().iter().map(|page| page.uid.clone()).collect();
        Some((folder, uids))
    });
    let (jobs, work) = channel();
    std::thread::spawn(move || keep_index(&work));
    state(|s| s.jobs = Some(jobs));
    if let Some((folder, uids)) = start.flatten() {
        send(Job::Read(folder, uids, true));
    }
}

pub fn page_shown(app: &App, shell: &mut Shell) {
    state(|s| {
        s.typed_tag.clear();
        s.draft = None;
        s.active = None;
        s.editing = None;
        s.find.seen = (0, 0);
    });
    shell.editor.open_note(None);
    shell.editor.set_active_comment(None);
    let tools = app.global::<PageTools>();
    tools.set_prop_problem("".into());
    tools.set_cover_open(false);
    fill(app, shell);
}

/// Runs with every key that changes the page.
pub fn changed(app: &App, shell: &mut Shell) {
    show_starters(app, shell);
    TIMER.with(|timer| timer.start(TimerMode::SingleShot, PAUSE, update));
}

/// Brings the interface in line with the page. Nothing may hold the shell.
fn update() {
    crate::with_app(|app| crate::with_shell(|shell| fill(app, shell)));
}

/// Templates to choose from, on a page without any text.
fn show_starters(app: &App, shell: &mut Shell) {
    let editor = &shell.editor;
    let blank = !editor.is_locked() && editor.doc().is_blank() && !editor.doc().is_template();
    app.global::<PageTools>().set_starters(blank);
}

// ---- filling in ----

fn link(page: &PageName, line: &str) -> ToolLink {
    ToolLink {
        id: page.id as i32,
        title: page.title.as_str().into(),
        icon: page.icon,
        line: line.into(),
    }
}

fn by_title(rows: &mut [ToolLink]) {
    rows.sort_by_key(|row| row.title.to_lowercase());
}

fn fill(app: &App, shell: &mut Shell) {
    crate::entry::fill(app, shell);
    let panel = app.global::<Host>().get_panel();
    let tools = app.global::<PageTools>();
    show_starters(app, shell);
    tools.set_page(shell.editor.open_id() as i32);
    tools.set_locked(shell.editor.is_locked());
    let look = shell.editor.page_look();
    tools.set_look_font(["", "serif", "mono"].iter().position(|f| *f == look.font).unwrap_or(0) as i32);
    tools.set_look_small(look.small);
    tools.set_look_full(look.full);
    state(|s| {
        fill_templates(s, app, shell);
        // For the panel, and for the rail of lines beside the page.
        let outline = shell.editor.doc().outline();
        // The highest heading in use starts at the left edge.
        let top = outline.iter().map(|heading| heading.level).min().unwrap_or(1);
        shell.editor.set_heads(outline.iter().map(|heading| heading.block).collect());
        let rows = outline.into_iter().map(|heading| ToolHeading {
            title: heading.text.into(),
            level: i32::from(heading.level - top + 1),
        });
        s.models.outline.fill(rows.collect());
        match panel.as_str() {
            "links" => fill_links(s, shell),
            "details" => fill_details(s, app, shell),
            "comments" => fill_comments(s, app, shell),
            _ => {}
        }
        if app.global::<Host>().get_view() == "tag" {
            fill_tag_page(s, app, shell);
        }
        if s.find.open {
            look_again(s, app, shell, false);
        }
    });
}

fn uid_of(shell: &mut Shell, id: u32) -> String {
    shell.library().get(id).map_or(String::new(), |page| page.uid.clone())
}

fn fill_links(s: &State, shell: &mut Shell) {
    let id = shell.editor.open_id();
    let uid = uid_of(shell, id);
    let names = shell.editor.names();
    let find = |uid: &str| names.iter().find(|page| page.uid == uid);
    let mut to_here: Vec<ToolLink> = Vec::new();
    for (from, lines) in s.index.backlinks(&uid) {
        if let Some(page) = find(from) {
            let line = lines.into_iter().find(|line| !line.is_empty()).unwrap_or("");
            to_here.push(link(page, line));
        }
    }
    by_title(&mut to_here);
    s.models.links_in.fill(to_here);
    let out = s.index.outgoing(&uid).into_iter().filter_map(find).map(|page| link(page, ""));
    s.models.links_out.fill(out.collect());
}

fn tag_row(shell: &mut Shell, name: &str, count: usize) -> ToolTag {
    ToolTag { name: name.into(), color: tag_color(shell, name), count: count as i32 }
}

/// The tags of all pages that are not in the Trash.
fn known_tags(s: &State, shell: &Shell) -> Vec<(String, usize)> {
    let shown: std::collections::HashSet<&str> =
        shell.editor.names().iter().map(|page| page.uid.as_str()).collect();
    s.index.tags(|uid| shown.contains(uid))
}

fn fill_details(s: &State, app: &App, shell: &mut Shell) {
    let tools = app.global::<PageTools>();
    let doc = shell.editor.doc();
    let (tags, props, counts) = (doc.tags(), doc.props(), doc.counts());
    let (template, created, edited) = (doc.is_template(), doc.time("created"), doc.time("edited"));
    let rows = tags.iter().map(|tag| tag_row(shell, tag, 0)).collect();
    s.models.tags.fill(rows);
    fill_choices(s, shell, &tags);
    s.models.props.fill(
        props
            .into_iter()
            .map(|prop| ToolProp {
                name: prop.name.into(),
                kind: match prop.kind {
                    PropKind::Text => 0,
                    PropKind::Number => 1,
                    PropKind::Date => 2,
                    PropKind::Checkbox => 3,
                },
                value: prop.value.into(),
            })
            .collect(),
    );
    let id = shell.editor.open_id();
    let uid = uid_of(shell, id);
    let file = s.index.get(&uid);
    let time = |own: Option<u64>, file: Option<u64>| {
        own.or(file).filter(|time| *time > 0).map_or("Not known".to_string(), date)
    };
    tools.set_created(time(created, file.map(|entry| entry.created)).into());
    tools.set_edited(time(edited, file.map(|entry| entry.edited)).into());
    tools.set_counts(length(counts).into());
    tools.set_template(template);
}

fn length(counts: Counts) -> String {
    match counts.words {
        0 => "Empty".into(),
        1 => "1 word".into(),
        words => format!("{words} words, {} min to read", words.div_ceil(READING)),
    }
}

/// Tags that exist and fit what is typed, most used first.
fn fill_choices(s: &State, shell: &mut Shell, own: &[String]) {
    let typed = clean_tag(&s.typed_tag).to_lowercase();
    let mut known = Vec::new();
    if !typed.is_empty() {
        known = known_tags(s, shell);
        known.retain(|(tag, _)| tag.to_lowercase().contains(&typed) && !own.contains(tag));
        known.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        known.truncate(MOST_CHOICES);
    }
    let rows = known.iter().map(|(tag, count)| tag_row(shell, tag, *count)).collect();
    s.models.choices.fill(rows);
}

fn fill_comments(s: &mut State, app: &App, shell: &mut Shell) {
    let tools = app.global::<PageTools>();
    let doc = shell.editor.doc();
    let here = (shell.editor.open_id(), doc.version());
    if s.draft.is_some_and(|(page, version, _)| (page, version) != here) {
        s.draft = None; // The text it was about has changed.
    }
    tools.set_drafting(s.draft.is_some());
    let threads = doc.threads();
    let done = threads.iter().filter(|thread| thread.done).count();
    let mut rows = Vec::new();
    for thread in threads.iter().filter(|thread| s.show_done || !thread.done) {
        let last = thread.messages.len() - 1;
        for (i, message) in thread.messages.iter().enumerate() {
            let quote = thread.quote.replace('\n', " ");
            let lost = if thread.place.is_none() { "Deleted text: " } else { "" };
            let editing = s.editing.as_ref();
            rows.push(ToolMessage {
                thread: thread.id.as_str().into(),
                message: i as i32,
                text: message.text.as_str().into(),
                time: ago(message.at).into(),
                quote: format!("{lost}{quote}").into(),
                end: i == last,
                done: thread.done,
                active: s.active.as_ref() == Some(&thread.id),
                editing: editing.is_some_and(|(id, at)| *id == thread.id && *at == i),
            });
        }
    }
    s.models.comments.fill(rows);
    tools.set_done_count(done as i32);
    tools.set_open_comments((threads.len() - done) as i32);
    tools.set_show_done(s.show_done);
}

fn fill_templates(s: &mut State, app: &App, shell: &Shell) {
    let templates = s.index.templates();
    let names = shell.editor.names().iter().filter(|page| templates.contains(&page.uid.as_str()));
    let mut rows: Vec<ToolLink> = names.map(|page| link(page, "")).collect();
    by_title(&mut rows);
    s.template_at = s.template_at.min(rows.len().saturating_sub(1));
    s.models.templates.fill(rows);
    app.global::<PageTools>().set_template_at(s.template_at as i32);
}

fn fill_tag_page(s: &mut State, app: &App, shell: &mut Shell) {
    let tools = app.global::<PageTools>();
    let known = known_tags(s, shell);
    if s.tag.is_empty()
        && let Some((first, _)) = known.first()
    {
        s.tag = first.clone();
    }
    let all = known.iter().map(|(tag, count)| tag_row(shell, tag, *count)).collect();
    s.models.all_tags.fill(all);
    let uids = s.index.with_tag(&s.tag);
    let names = shell.editor.names().iter().filter(|page| uids.contains(&page.uid.as_str()));
    let mut rows: Vec<ToolLink> = names
        .map(|page| {
            let edited = s.index.get(&page.uid).map_or(0, |entry| entry.edited);
            let line = if edited > 0 { format!("Edited {}", date(edited)) } else { " ".into() };
            link(page, &line)
        })
        .collect();
    by_title(&mut rows);
    s.models.tag_pages.fill(rows);
    tools.set_tag_page(s.tag.as_str().into());
    tools.set_tag_page_color(tag_color(shell, &s.tag));
}

// ---- find ----

/// Looks for the words in the page as it is now. `jump`: shows the match nearest to the caret.
fn look_again(s: &mut State, app: &App, shell: &mut Shell, jump: bool) {
    let doc = shell.editor.doc();
    let seen = (shell.editor.open_id(), doc.version());
    let find = &mut s.find;
    if find.seen != seen || jump {
        let caret = doc.sel().start();
        find.found = doc.find(&find.query, find.how);
        let start = |found: &Found| (found.block, found.range.as_ref().map_or(0, |r| r.start));
        let near = find.found.iter().position(|found| start(found) >= (caret.block, caret.off));
        find.at = near.unwrap_or(0);
        shell.editor.set_found(find.found.clone(), find.at, jump);
        // Showing it may have opened a toggle.
        find.seen = (seen.0, shell.editor.doc().version());
    }
    show_find(find, app);
}

fn show_find(find: &Find, app: &App) {
    let tools = app.global::<PageTools>();
    tools.set_find_open(find.open);
    tools.set_find_replaces(find.replaces);
    tools.set_find_case(find.how.case);
    tools.set_find_words(find.how.whole_words);
    tools.set_find_any(!find.found.is_empty());
    tools.set_find_status(match find.found.len() {
        0 => "Not found".into(),
        count => format!("{} of {count}", find.at + 1).into(),
    });
}

fn find_step(step: i32) {
    crate::with_app(|app| {
        crate::with_shell(|shell| {
            state(|s| {
                if s.find.query.is_empty() {
                    return;
                }
                look_again(s, app, shell, false);
                let count = s.find.found.len() as i32;
                if count > 0 {
                    s.find.at = (s.find.at as i32 + step).rem_euclid(count) as usize;
                    shell.editor.set_found(s.find.found.clone(), s.find.at, true);
                    s.find.seen.1 = shell.editor.doc().version();
                }
                show_find(&s.find, app);
            });
        });
    });
}

fn open_find(replaces: bool) {
    crate::with_app(|app| {
        crate::with_shell(|shell| {
            state(|s| {
                let doc = shell.editor.doc();
                let selected = doc.selected_text();
                if !selected.is_empty() && !selected.contains('\n') && selected.chars().count() < 80 {
                    s.find.query = selected;
                }
                s.find.open = true;
                s.find.replaces |= replaces;
                look_again(s, app, shell, true);
                s.focus += 1;
                let tools = app.global::<PageTools>();
                tools.set_find_query(s.find.query.as_str().into());
                tools.set_focus_find(s.focus);
            });
        });
    });
}

fn close_find() {
    crate::with_app(|app| {
        crate::with_shell(|shell| {
            state(|s| {
                s.find.open = false;
                s.find.replaces = false;
                shell.editor.set_found(Vec::new(), 0, false);
                show_find(&s.find, app);
            });
        });
    });
    crate::focus_page();
}

fn replace(all: bool) {
    let (found, with) = state(|s| {
        let one = s.find.found.get(s.find.at).cloned();
        let found = if all { s.find.found.clone() } else { one.into_iter().collect() };
        (found, s.find.with.clone())
    });
    let count = found.iter().filter(|found| found.range.is_some()).count();
    // What was found has to be about the page as it is.
    let fresh = |shell: &Shell| {
        state(|s| s.find.seen) == (shell.editor.open_id(), shell.editor.doc().version())
    };
    let done = crate::act(|shell| {
        fresh(shell) && shell.editor.edit_page(|doc| doc.replace_found(&found, &with))
    });
    if done != Some(true) {
        if !found.is_empty() && count == 0 {
            say("Text in tables, pictures and links is found, but not replaced");
        }
        return find_step(1);
    }
    if all {
        say(&format!("Replaced {count}"));
    }
    crate::with_app(|app| {
        crate::with_shell(|shell| state(|s| look_again(s, app, shell, !all)));
    });
}

// ---- what is clicked ----

fn say(text: &str) {
    crate::with_shell(|shell| shell.say(text, ""));
}

/// A change to the fields or the text of the open page, by the user.
fn edit(f: impl FnOnce(&mut notes_model::Doc) -> Option<notes_model::Change>) -> bool {
    let done = crate::act(|shell| shell.editor.edit_page(f)).unwrap_or(false);
    update();
    done
}

/// The same for the page that a text was typed on, which may no longer be the open one.
fn edit_on(page: i32, f: impl FnOnce(&mut notes_model::Doc) -> Option<notes_model::Change>) {
    crate::act(|shell| shell.editor.edit_fields(page as u32, f));
    update();
}

fn prop_at(doc: &notes_model::Doc, name: &str) -> Option<usize> {
    doc.props().iter().position(|prop| prop.name == name)
}

fn show_panel(name: &str) {
    crate::with_app(|app| app.global::<Host>().set_panel(name.into()));
    update();
}

/// The commands of extend.rs.
pub fn run(name: &str, page: u32) {
    // The menu of another page: go there first.
    if !matches!(name, "from-template" | "tags") {
        crate::act(|shell| shell.open_page(page as i32));
    }
    match name {
        "find" => open_find(false),
        "replace" => open_find(true),
        "find-next" => find_step(1),
        "find-previous" => find_step(-1),
        "comment" => act("comment-start", 0, 0, ""),
        "footnote" => act("note-add", 0, 0, ""),
        "cover" => act("cover", 0, 0, ""),
        "use-as-template" => act("template", 0, 0, ""),
        "from-template" => {
            state(|s| s.template_at = 0);
            update();
            crate::with_app(|app| app.global::<Host>().set_overlay("templates".into()));
        }
        "tags" => open_tag(""),
        "page-duplicate" => {
            crate::act(|shell| shell.duplicate_page(page));
            update();
        }
        "page-move" => {
            crate::with_app(|app| app.global::<PageTools>().set_move_open(true));
        }
        "page-look" => {
            update();
            crate::with_app(|app| app.global::<PageTools>().set_look_open(true));
        }
        "page-lock" => {
            let on = crate::act(|shell| shell.editor.switch_lock()).flatten();
            update();
            say(match on {
                Some(true) => "This page is locked. Unlock it in the same menu",
                Some(false) => "This page can be changed again",
                None => "This page could not be read",
            });
        }
        panel => {
            crate::with_app(|app| app.global::<Host>().invoke_toggle_panel(panel.into()));
            update();
        }
    }
}

/// "": the first one.
fn open_tag(tag: &str) {
    state(|s| s.tag = tag.into());
    crate::with_app(|app| {
        let host = app.global::<Host>();
        host.set_view_title("Tags".into());
        host.set_view("tag".into());
        app.global::<PageTools>().set_tag_page_problem("".into());
    });
    update();
}

/// Gives a tag another name on every page, or takes it away.
fn change_tag(new: Option<String>) {
    let tag = state(|s| s.tag.clone());
    let uids: Vec<String> =
        state(|s| s.index.with_tag(&tag).into_iter().map(str::to_string).collect());
    let failed = crate::act(|shell| {
        let mut failed = 0;
        for uid in &uids {
            let Some(id) = shell.library().by_uid(uid) else { continue };
            shell.load(id);
            let old = shell.editor.page_doc(id).tags();
            let changed = shell.editor.edit_fields(id, |doc| doc.change_tag(&tag, new.as_deref()));
            if !changed && old.contains(&tag) {
                failed += 1;
            }
            let tags = shell.editor.page_doc(id).tags();
            state(|s| Arc::make_mut(&mut s.index).set_tags(uid, tags));
        }
        let color = shell.library().tag_colors.remove(&tag);
        if let (Some(new), Some(color)) = (&new, color) {
            shell.library().tag_colors.insert(new.clone(), color);
        }
        shell.refresh();
        failed
    });
    if failed.unwrap_or(0) > 0 {
        say("Some pages could not be changed");
    }
    state(|s| s.tag = new.unwrap_or_default());
}

fn rename_tag(typed: &str) {
    let new = clean_tag(typed);
    let old = state(|s| s.tag.clone());
    let taken = state(|s| s.index.tags(|_| true).iter().any(|(tag, _)| *tag == new));
    let problem = if new.is_empty() {
        "A tag needs a name"
    } else if new != old && taken {
        "There is a tag with this name already"
    } else {
        ""
    };
    crate::with_app(|app| app.global::<PageTools>().set_tag_page_problem(problem.into()));
    if problem.is_empty() && new != old {
        change_tag(Some(new));
    }
    update();
}

/// After the tags of the open page changed, before it is saved.
fn index_tags() {
    crate::with_shell(|shell| {
        let id = shell.editor.open_id();
        let uid = uid_of(shell, id);
        let tags = shell.editor.doc().tags();
        state(|s| Arc::make_mut(&mut s.index).set_tags(&uid, tags));
    });
    update();
}

fn set_active(id: Option<String>) {
    crate::with_shell(|shell| {
        shell.editor.set_active_comment(id.as_deref());
        state(|s| {
            if s.active != id {
                s.editing = None;
            }
            s.active = id;
        });
    });
}

fn start_comment() {
    let started = crate::with_shell(|shell| {
        let doc = shell.editor.doc();
        if shell.editor.is_locked() || !doc.can_comment() {
            return None;
        }
        state(|s| s.draft = Some((shell.editor.open_id(), doc.version(), doc.sel())));
        Some(doc.selected_text().replace('\n', " "))
    });
    match started.flatten() {
        Some(quote) => {
            crate::with_app(|app| app.global::<PageTools>().set_draft_quote(quote.into()));
            show_panel("comments");
        }
        None => say("Select the text to comment on first"),
    }
}

fn add_comment(text: &str) {
    let Some((_, _, sel)) = state(|s| s.draft) else { return };
    let mut id = None;
    edit(|doc| {
        doc.set_sel(sel);
        let (new, change) = doc.add_comment(text, now())?;
        id = Some(new);
        Some(change)
    });
    if id.is_some() {
        state(|s| s.draft = None);
        set_active(id);
        update();
        crate::focus_page();
    }
}

/// Thread and text come in one string, the id on the first line.
fn split(text: &str) -> (&str, &str) {
    text.split_once('\n').unwrap_or((text, ""))
}

fn open_note(id: Option<&str>) {
    crate::with_shell(|shell| shell.editor.open_note(id));
}

pub fn page_now() -> u32 {
    crate::with_shell(|shell| shell.editor.open_id()).unwrap_or(0)
}

/// Everything that `PageTools.act` reports, and what the editor asks for.
pub fn act(name: &str, a: i32, b: i32, text: &str) {
    let at = usize::try_from(a).unwrap_or(0);
    match name {
        "panel" => update(),
        "leave" => crate::focus_page(),
        "open" => {
            crate::act(|shell| shell.open_page(a));
            crate::focus_page();
        }
        "heading" => {
            crate::with_shell(|shell| shell.editor.show_heading(at));
            crate::focus_page();
        }

        "tag-typed" => {
            state(|s| s.typed_tag = text.into());
            update();
        }
        "tag-add" => {
            state(|s| s.typed_tag.clear());
            // A tag that exists keeps its own spelling.
            let typed = clean_tag(text).to_lowercase();
            let known = state(|s| s.index.tags(|_| true));
            let same = known.iter().find(|(tag, _)| tag.to_lowercase() == typed);
            let tag = same.map_or(text, |(tag, _)| tag.as_str());
            edit(|doc| doc.add_tag(tag));
            index_tags();
        }
        "tag-remove" => {
            edit(|doc| doc.change_tag(text, None));
            index_tags();
        }
        "tag-open" => open_tag(text),
        "tag-close" => {
            crate::with_app(|app| app.global::<Host>().set_view("".into()));
            crate::focus_page();
        }
        "tag-rename" => rename_tag(text),
        "tag-color" => {
            crate::act(|shell| {
                let tag = state(|s| s.tag.clone());
                shell.library().tag_colors.insert(tag, a.clamp(1, 8) as u8);
                shell.refresh();
            });
            update();
        }
        "tag-delete" => {
            change_tag(None);
            update();
        }

        "prop-add" => {
            let kinds = [PropKind::Text, PropKind::Number, PropKind::Date, PropKind::Checkbox];
            let kind = kinds.get(at).copied().unwrap_or(PropKind::Text);
            edit(|doc| Some(doc.add_prop(text, kind)));
        }
        "prop-value" => {
            let (name, value) = split(text);
            let mut problem = "";
            edit_on(b, |doc| {
                let at = prop_at(doc, name)?;
                let kind = doc.props()[at].kind;
                if notes_model::meta::clean_value(kind, value).is_none() {
                    problem = if kind == PropKind::Date {
                        "Write a date like 2026-12-31"
                    } else {
                        "This has to be a number"
                    };
                }
                doc.set_prop(at, value)
            });
            crate::with_app(|app| app.global::<PageTools>().set_prop_problem(problem.into()));
        }
        "prop-name" => {
            let (name, new) = split(text);
            edit_on(b, |doc| doc.rename_prop(prop_at(doc, name)?, new));
        }
        "prop-remove" => {
            edit(|doc| doc.remove_prop(at));
        }
        "template" => {
            edit(|doc| Some(doc.set_template(!doc.is_template())));
            let on = crate::with_shell(|shell| shell.editor.doc().is_template());
            say(if on == Some(true) { "This page is a template now" } else { "No longer a template" });
        }
        "from-this" => new_from(page_now()),
        "new-from" => new_from(a as u32),
        "start-from" => start_from(a as u32),
        "templates-move" => {
            crate::with_app(|app| {
                state(|s| {
                    let count = s.models.templates.0.row_count() as i32;
                    if count > 0 {
                        s.template_at = (s.template_at as i32 + a).rem_euclid(count) as usize;
                        app.global::<PageTools>().set_template_at(s.template_at as i32);
                    }
                });
            });
        }
        "templates-pick" => {
            let id = state(|s| s.models.templates.0.row_data(s.template_at).map(|row| row.id));
            if let Some(id) = id {
                new_from(id as u32);
            }
        }

        "cover" => {
            let open = crate::with_shell(|shell| !shell.editor.is_locked()).unwrap_or(false);
            crate::with_app(|app| app.global::<PageTools>().set_cover_open(open));
        }
        // Where the open page could go: 0 is the top, the others are pages by id.
        "move-find" => {
            let wanted = text.trim().to_lowercase();
            let found = crate::with_shell(|shell| {
                let library = shell.library();
                let page = library.current;
                let own = library.with_nested(page);
                let now = library.parent(page);
                let mut found = Vec::new();
                if wanted.is_empty() && now.is_some() {
                    found.push((0, "The top of the sidebar".to_string()));
                }
                // Those opened last are the likely ones.
                let ids = library.by_recent().into_iter().chain(library.pages().iter().map(|page| page.id));
                let mut seen = std::collections::HashSet::new();
                for id in ids {
                    let Some(info) = library.get(id) else { continue };
                    let fits = info.title.to_lowercase().contains(&wanted);
                    if found.len() < 9 && fits && !own.contains(&id) && now != Some(id) && !library.in_trash(id) && seen.insert(id) {
                        let title = if info.title.is_empty() { "Untitled" } else { &info.title };
                        found.push((id as i32, title.to_string()));
                    }
                }
                found
            });
            crate::database::show_found(found.unwrap_or_default());
        }
        "move-to" => {
            crate::with_app(|app| app.global::<PageTools>().set_move_open(false));
            crate::act(|shell| shell.move_current(u32::try_from(a).ok().filter(|id| *id > 0)));
            update();
            crate::focus_page();
        }
        "move-close" => {
            crate::with_app(|app| app.global::<PageTools>().set_move_open(false));
            crate::focus_page();
        }
        "look-close" => {
            crate::with_app(|app| app.global::<PageTools>().set_look_open(false));
            crate::focus_page();
        }
        "look-font" => {
            let font = ["", "serif", "mono"][a.clamp(0, 2) as usize];
            edit(|doc| Some(doc.set_field("font", if font.is_empty() { json!(null) } else { json!(font) })));
        }
        "look-small" | "look-full" => {
            let key = &name[5..];
            edit(|doc| {
                let on = doc.meta().get(key).is_some_and(|value| value == true);
                Some(doc.set_field(key, if on { json!(null) } else { json!(true) }))
            });
        }
        "cover-close" => {
            crate::with_app(|app| app.global::<PageTools>().set_cover_open(false));
            crate::focus_page();
        }
        "cover-art" => {
            if let Some(name) = cover::name(a) {
                edit(|doc| Some(doc.set_field("cover", json!({ "gallery": name }))));
            }
        }
        "cover-file" => {
            edit(|doc| Some(doc.set_field("cover", json!({ "file": text, "name": text }))));
        }
        "cover-place" => {
            edit(|doc| {
                let field = cover::moved(doc.meta().get("cover")?, a);
                Some(doc.set_field("cover", field))
            });
        }
        "cover-own" => find_own_pictures(),
        "cover-remove" => {
            edit(|doc| Some(doc.set_field("cover", Value::Null)));
            act("cover-close", 0, 0, "");
        }
        "cover-choose" => choose_cover(),
        "photos" => unsplash::open(),
        "photos-search" => unsplash::search(text),
        "photos-more" => unsplash::more(),
        "photos-key" => unsplash::set_key(text),
        "photos-register" => unsplash::register(),
        "photos-pick" => unsplash::pick(at),
        "cover-by" => {
            let url = crate::with_shell(|shell| {
                let cover = shell.editor.doc().meta().get("cover")?;
                Some(cover.get("by-url")?.as_str()?.to_string())
            });
            if let Some(url) = url.flatten().filter(|url| url.starts_with("https://unsplash.com/")) {
                std::thread::spawn(move || crate::media::open_address(&url));
            }
        }

        "comment-start" => start_comment(),
        "comment-add" => add_comment(text),
        "comment-cancel" => {
            state(|s| s.draft = None);
            update();
            crate::focus_page();
        }
        "comment-show" => {
            set_active(Some(text.into()));
            crate::with_shell(|shell| {
                let threads = shell.editor.doc().threads();
                let place = threads.iter().find(|thread| thread.id == text).and_then(|t| t.place);
                if let Some(place) = place {
                    shell.editor.show_place(place.block, place.off, false);
                }
            });
            update();
        }
        "comment-focus" => {
            set_active((!text.is_empty()).then(|| text.to_string()));
            let open = crate::with_app(|app| app.global::<Host>().get_panel() != "").unwrap_or(true);
            let room = crate::with_shell(|shell| shell.editor.has_room(PANEL_W)).unwrap_or(false);
            if !text.is_empty() && (open || room) {
                show_panel("comments");
            } else {
                update();
            }
        }
        "comment-reply" => {
            let (id, text) = split(text);
            edit(|doc| doc.reply(id, text, now()));
        }
        "comment-edit" => {
            state(|s| s.editing = usize::try_from(a).ok().map(|at| (text.to_string(), at)));
            update();
        }
        "comment-write" => {
            let (id, text) = split(text);
            state(|s| {
                if s.editing.as_ref().is_some_and(|(open, i)| open == id && *i == at) {
                    s.editing = None;
                }
            });
            edit_on(b, |doc| doc.rewrite_comment(id, at, text));
        }
        "comment-done" => {
            edit(|doc| doc.resolve_comment(text, a == 1));
        }
        "comment-delete" => {
            edit(|doc| doc.delete_comment(text, at));
        }
        "comments-resolved" => {
            state(|s| s.show_done = !s.show_done);
            update();
        }

        "note-add" => {
            let mut id = None;
            edit(|doc| {
                let (new, change) = doc.add_note()?;
                id = Some(new);
                Some(change)
            });
            match id {
                Some(id) => open_note(Some(&id)),
                None => say("Put the caret in some text first"),
            }
        }
        "note-open" => open_note(Some(text)),
        "note-write" => {
            let (id, text) = split(text);
            edit_on(b, |doc| doc.set_note(id, text.trim()));
            // Another footnote may have been opened in the meantime.
            crate::with_shell(|shell| {
                if shell.editor.note() == Some(id) {
                    shell.editor.open_note(None);
                }
            });
            if a == 1 {
                crate::focus_page();
            }
        }
        "note-close" => {
            open_note(None);
            crate::focus_page();
        }
        "note-remove" => {
            let id = crate::with_shell(|shell| shell.editor.note().map(str::to_string)).flatten();
            if let Some(id) = id {
                open_note(None);
                edit(|doc| doc.remove_note(&id));
            }
            crate::focus_page();
        }
        "note-visit" => {
            let url = crate::with_app(|app| app.global::<PageTools>().get_note_text());
            if let Some(url) = url {
                std::thread::spawn(move || crate::media::open_address(&url));
            }
        }

        "find" => {
            crate::with_app(|app| {
                crate::with_shell(|shell| {
                    state(|s| {
                        s.find.query = text.into();
                        look_again(s, app, shell, true);
                    });
                });
            });
        }
        "find-step" => find_step(a),
        "find-close" => close_find(),
        "find-replaces" | "find-case" | "find-words" => {
            crate::with_app(|app| {
                crate::with_shell(|shell| {
                    state(|s| {
                        match name {
                            "find-case" => s.find.how.case = !s.find.how.case,
                            "find-words" => s.find.how.whole_words = !s.find.how.whole_words,
                            _ => s.find.replaces = !s.find.replaces,
                        }
                        look_again(s, app, shell, name != "find-replaces");
                    });
                });
            });
        }
        "replace-with" => state(|s| s.find.with = text.into()),
        "replace" => replace(false),
        "replace-all" => replace(true),
        _ => {}
    }
}

fn new_from(template: u32) {
    crate::with_app(|app| app.global::<Host>().set_overlay("".into()));
    crate::act(|shell| shell.new_from(template));
    crate::with_app(|app| app.invoke_focus_title());
}

/// Fills the empty page that is open.
fn start_from(template: u32) {
    let title = crate::act(|shell| {
        shell.load(template);
        let new = shell.editor.page_doc(template).from_template();
        shell.editor.edit_page(|doc| doc.use_template(&new));
        if shell.editor.doc().title.is_empty() {
            shell.set_title(-1, &new.title);
        }
        !new.title.is_empty()
    });
    update();
    if title == Some(true) {
        crate::with_app(|app| app.invoke_focus_title());
    } else {
        crate::focus_page();
    }
}

/// Small copies of the newest pictures in the notes' folder, one after the other.
fn find_own_pictures() {
    const MOST: usize = 60;
    const WIDE: u32 = 196;
    let Some(folder) = crate::files() else { return };
    let known: Vec<String> = state(|s| s.own.iter().map(|own| own.file.to_string()).collect());
    if state(|s| std::mem::replace(&mut s.own_busy, true)) {
        return;
    }
    crate::with_app(|app| app.global::<PageTools>().set_own_loading(known.is_empty()));
    std::thread::spawn(move || {
        let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| crate::media::is_picture(&entry.path()))
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .collect();
        files.sort_by(|a, b| b.cmp(a));
        files.truncate(MOST);
        for (_, path) in files {
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if known.contains(&file) {
                continue;
            }
            let Some((pixels, _)) = crate::media::read_picture(&path) else { continue };
            let Some(small) = image::RgbaImage::from_raw(pixels.w, pixels.h, pixels.bytes) else {
                continue;
            };
            let high = (WIDE * pixels.h / pixels.w.max(1)).clamp(1, WIDE * 3);
            let small = image::imageops::thumbnail(&small, WIDE, high);
            let _ = slint::invoke_from_event_loop(move || {
                let pixels = crate::media::Pixels { bytes: small.into_raw(), w: WIDE, h: high };
                let picture = ToolPicture { file: file.into(), picture: crate::to_image(&pixels) };
                state(|s| s.own.push(picture));
            });
        }
        let _ = slint::invoke_from_event_loop(|| {
            state(|s| s.own_busy = false);
            crate::with_app(|app| app.global::<PageTools>().set_own_loading(false));
        });
    });
}

fn choose_cover() {
    let Some(folder) = crate::files() else {
        return say("This session saves nothing, so it cannot keep files");
    };
    let page = page_now();
    let owner = crate::media::front_window();
    std::thread::spawn(move || {
        let Some(from) = crate::media::choose(owner, true) else { return };
        let tell = |text: &'static str| {
            let _ = slint::invoke_from_event_loop(move || say(text));
        };
        let Some((pixels, _)) = crate::media::read_picture(&from) else {
            return tell("This file is not a picture I can read");
        };
        let Ok(kept) = crate::media::keep(&from, &folder) else {
            return tell("The picture could not be copied");
        };
        let _ = slint::invoke_from_event_loop(move || {
            let image = crate::to_image(&pixels);
            let cover = json!({ "file": kept.file, "name": kept.name });
            use_cover(page, cover, kept.file, image);
        });
    });
}

/// `cover` for the page, whose picture is there already.
pub fn use_cover(page: u32, cover: Value, file: String, image: slint::Image) {
    crate::act(|shell| {
        shell.editor.edit_fields(page, |doc| Some(doc.set_field("cover", cover)));
        shell.editor.picture_ready(file, Some(image));
    });
    act("cover-close", 0, 0, "");
    update();
}
