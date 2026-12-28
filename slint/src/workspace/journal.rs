//! The journal: one page for each day. Which day a page is about is in its data (`journal`), so
//! it can have any title and lie anywhere.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use notes_model::Doc;
use notes_model::day::Day;
use slint::{ComponentHandle, Timer};

use super::{list, settings};
use crate::shell::Shell;
use crate::ui::{App, CalendarDay, JournalUi};
use crate::{act, focus_page, pagetools, with_app, with_shell};

thread_local! {
    /// The pages made in this session: the index knows them only once they are saved.
    static MADE: RefCell<HashMap<Day, String>> = RefCell::default();
    /// The day the keyboard is on in the calendar.
    static PICKED: RefCell<Option<Day>> = const { RefCell::new(None) };
}

fn today() -> Day {
    list::clock().today
}

/// The page of a day that is not in the Trash. The oldest, if two devices each made one.
fn page_of(shell: &mut Shell, day: Day) -> Option<u32> {
    let text = day.to_string();
    let library = shell.library();
    let here = |uid: &str| library.by_uid(uid).filter(|id| !library.in_trash(*id));
    let found = pagetools::with_index(|index| {
        let days = library.pages().iter().filter_map(|page| Some((page, index.get(&page.uid)?)));
        days.filter(|(page, entry)| {
            entry.journal.as_deref() == Some(&text) && !library.in_trash(page.id)
        })
        .min_by_key(|(page, entry)| (entry.created, page.uid.clone()))
        .map(|(page, _)| page.id)
    });
    found.or_else(|| MADE.with_borrow(|made| here(made.get(&day)?)))
}

/// Where new days go: beside the last one, or into a page called Journal.
fn parent(shell: &mut Shell) -> Option<u32> {
    let library = shell.library();
    let latest = pagetools::with_index(|index| {
        let days = library.pages().iter().filter_map(|page| {
            let day = index.get(&page.uid)?.journal.clone()?;
            (!library.in_trash(page.id)).then_some((day, page.parent))
        });
        days.max_by(|a, b| a.0.cmp(&b.0))
    });
    if let Some((_, parent)) = latest {
        return parent;
    }
    let made = MADE.with_borrow(|made| {
        made.values().filter_map(|uid| library.by_uid(uid)).find(|id| !library.in_trash(*id))
    });
    if let Some(page) = made.and_then(|id| library.get(id)) {
        return page.parent;
    }
    Some(shell.add_page(None, Some("calendar"), Doc::new("Journal".into(), Vec::new())))
}

fn show(shell: &mut Shell, day: Day) {
    let id = page_of(shell, day).unwrap_or_else(|| {
        let mut doc = Doc::new(day.short(), Vec::new());
        let mut meta = (**doc.meta()).clone();
        if !meta.is_object() {
            meta = serde_json::json!({});
        }
        meta["journal"] = day.to_string().into();
        doc.set_meta(meta);
        let parent = parent(shell);
        let id = shell.add_page(parent, None, doc);
        if let Some(page) = shell.library().get(id) {
            MADE.with_borrow_mut(|made| made.insert(day, page.uid.clone()));
        }
        id
    });
    shell.library().reveal(id);
    shell.show(id);
}

/// Opens the page of a day, and makes it if there is none. All pages have to be known before
/// that, or a day would get a second page.
fn open(day: Day, tries: u32) {
    let ready = pagetools::with_index(|index| index.complete)
        || with_shell(|shell| !shell.saves()).unwrap_or(false);
    if ready {
        act(|shell| show(shell, day));
        focus_page();
    } else if tries > 0 {
        Timer::single_shot(Duration::from_millis(100), move || open(day, tries - 1));
    } else {
        super::say("Your pages are still being read. Try again in a moment.");
    }
}

/// The day of the open page, if it is one of the journal.
fn open_day() -> Option<Day> {
    with_shell(|shell| {
        let meta = shell.editor.doc().meta().clone();
        Day::parse(meta.get("journal")?.as_str()?)
    })
    .flatten()
}

pub fn run(name: &str) -> bool {
    match name {
        "today" => open(today(), 100),
        "calendar" => {
            PICKED.set(Some(open_day().unwrap_or_else(today)));
            fill();
            super::open_overlay("calendar");
        }
        _ => return false,
    }
    true
}

pub fn connect(app: &App) {
    let ui = app.global::<JournalUi>();
    ui.on_step(|days, months| {
        PICKED.with_borrow_mut(|day| {
            let from = day.unwrap_or_else(today);
            *day = Some(if months == 0 { from.plus(days.into()) } else { from.plus_months(months) });
        });
        fill();
    });
    ui.on_open_today(|| {
        with_app(|app| app.global::<crate::ui::Host>().invoke_close_overlay());
        open(today(), 100);
    });
    ui.on_open(|date| {
        let day = if date.is_empty() { PICKED.with_borrow(|day| *day) } else { Day::parse(&date) };
        with_app(|app| app.global::<crate::ui::Host>().invoke_close_overlay());
        if let Some(day) = day {
            open(day, 100);
        }
    });
}

fn fill() {
    let (today, monday) = (today(), settings::get(|s| s.number("week-start", 0.0)) == 0.0);
    let picked = PICKED.with_borrow(|day| day.unwrap_or(today));
    let grid = picked.month_grid(monday);
    let days: Vec<CalendarDay> = with_shell(|shell| {
        // One look at the index for all days.
        let library = shell.library();
        let mut known: Vec<String> = pagetools::with_index(|index| {
            let pages = library.pages().iter().filter(|page| !library.in_trash(page.id));
            pages.filter_map(|page| index.get(&page.uid)?.journal.clone()).collect()
        });
        MADE.with_borrow(|made| {
            let here = |uid: &String| library.by_uid(uid).is_some_and(|id| !library.in_trash(id));
            known.extend(made.iter().filter(|(_, uid)| here(uid)).map(|(day, _)| day.to_string()));
        });
        let day = |day: &Day| CalendarDay {
            date: day.to_string().into(),
            title: day.title().into(),
            number: day.day,
            inside: day.month == picked.month,
            today: *day == today,
            picked: *day == picked,
            page: known.contains(&day.to_string()),
        };
        grid.iter().map(day).collect()
    })
    .unwrap_or_default();
    with_app(|app| {
        let ui = app.global::<JournalUi>();
        ui.set_month(picked.month_title().into());
        ui.set_monday(monday);
        ui.set_days(days.as_slice().into());
    });
}
