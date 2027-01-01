//! Tabs. Opening a page always changes the tab in front: see `page_shown`. A tab only remembers
//! which page it shows. The page, with its undo history, its place and its unsaved changes, stays
//! in the editor, so the same page in two tabs is one page, and closing a tab loses nothing.

use std::cell::{Cell, RefCell};

use notes_model::tabs::{Tab, Tabs, View};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::shell::{Shell, name};
use crate::ui::{App, TabItem, TabsUi};
use crate::{act, focus_page};

const FILE: &str = "tabs.json";

thread_local! {
    static TABS: RefCell<Tabs> = RefCell::new(Tabs::new(View::Page(0)));
    /// The first page is shown before the tabs of the last time are read. Saving then would lose them.
    static READ: Cell<bool> = const { Cell::new(false) };
}

/// The open tabs. Do not call anything that opens a page in here.
fn with<R>(f: impl FnOnce(&mut Tabs) -> R) -> R {
    TABS.with_borrow_mut(f)
}

pub fn connect(app: &App) {
    let ui = app.global::<TabsUi>();
    ui.set_tabs(ModelRc::from(std::rc::Rc::new(VecModel::<TabItem>::default())));
    ui.on_pick(|index| go(|tabs| tabs.pick(index as usize)));
    ui.on_close(|index| go(|tabs| tabs.close(index as usize)));
    ui.on_move(|from, to| go(|tabs| tabs.move_tab(from as usize, to as usize)));
    ui.on_new_tab(|| {
        run("new-tab", 0);
    });
}

pub fn run(name: &str, page: u32) -> bool {
    match name {
        "open-tab" => open_page(page),
        "new-tab" => {
            // An empty page would be left behind in the notes if nothing is written in it, so the
            // new tab starts with the same page and the switcher.
            go(|tabs| {
                let view = tabs.current().view;
                tabs.open(view, true);
                true
            });
            crate::with_app(|app| app.invoke_show_search());
        }
        "close-tab" => go(|tabs| tabs.close(tabs.active())),
        "close-other-tabs" => go(|tabs| {
            tabs.close_others(tabs.active());
            true
        }),
        "reopen-tab" => go(Tabs::reopen),
        "next-tab" => go(|tabs| tabs.step(1)),
        "previous-tab" => go(|tabs| tabs.step(-1)),
        _ => return false,
    }
    true
}

/// Opens a page in a tab of its own, in front.
pub fn open_page(page: u32) {
    go(|tabs| {
        tabs.open(View::Page(page), true);
        true
    });
}

/// What the tab in front shows.
pub fn current() -> Tab {
    with(|tabs| tabs.current())
}

/// Changes the tabs and then shows the one in front.
pub fn go(change: impl FnOnce(&mut Tabs) -> bool) {
    if with(change) {
        act(show);
        focus_page();
    }
}

/// Puts what the tab in front has on the screen.
fn show(shell: &mut Shell) {
    let view = with(|tabs| tabs.current().view);
    if !matches!(view, View::Page(_)) {
        crate::with_app(|app| {
            super::panes::show_side(app, shell, with(|tabs| tabs.current()));
            if view == View::Stickies {
                super::stickies::show(app, shell);
            } else {
                super::list::show(app, shell, view);
            }
            draw(app, shell);
        });
    } else if let View::Page(id) = view
        && shell.library().get(id).is_some()
    {
        shell.library().reveal(id);
        // Ends in `page_shown`. Also when the page is the same: a view may lie over it.
        shell.show(id);
    }
    save(shell);
}

/// Hook of extend.rs: whatever opened the page, it is now in the tab in front.
pub fn page_shown(app: &App, shell: &mut Shell, page: u32) {
    with(|tabs| tabs.go(View::Page(page)));
    draw(app, shell);
    super::panes::show_side(app, shell, with(|tabs| tabs.current()));
    save(shell);
}

/// Hook of extend.rs: titles and icons may be new, and pages may be gone.
pub fn changed(app: &App, shell: &mut Shell) {
    let current = shell.real(-1);
    let library = shell.library();
    let lost = |view: View| match view {
        // The open page may lie in the Trash: it is looked at there.
        View::Page(id) => id != current && (library.get(id).is_none() || library.in_trash(id)),
        View::Collection(id) => super::list::uid(id).is_none(),
        View::AllPages | View::Stickies => false,
    };
    let any = with(|tabs| {
        let mut shown = tabs.list().iter().flat_map(|tab| {
            [Some(tab.view), tab.side.map(View::Page)].into_iter().flatten()
        });
        shown.any(&lost)
    });
    if any {
        with(|tabs| tabs.forget(lost, View::Page(current)));
        super::panes::show_side(app, shell, with(|tabs| tabs.current()));
        save(shell);
    }
    draw(app, shell);
}

/// Fills the row of tabs. Runs while typing, so it touches only what is different.
pub fn draw(app: &App, shell: &mut Shell) {
    let (list, active) = with(|tabs| (tabs.list().to_vec(), tabs.active()));
    let ui = app.global::<TabsUi>();
    let model = ui.get_tabs();
    let Some(model) = model.as_any().downcast_ref::<VecModel<TabItem>>() else { return };
    while model.row_count() > list.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, tab) in list.iter().enumerate() {
        let (title, icon) = match tab.view {
            View::Page(id) => (name(shell.title(id)).to_string(), shell.icon(id)),
            View::AllPages => ("All pages".to_string(), -1),
            View::Stickies => ("Sticky notes".to_string(), -3),
            View::Collection(id) => (super::list::title(id).unwrap_or_default(), -2),
        };
        let side = tab.side.map_or(String::new(), |id| name(shell.title(id)).to_string());
        let item = TabItem { title: title.into(), icon, side: side.into() };
        match model.row_data(i) {
            Some(old) if old == item => {}
            Some(_) => model.set_row_data(i, item),
            None => model.push(item),
        }
    }
    ui.set_active(active as i32);
}

// ---- on disk ----

fn save(shell: &mut Shell) {
    if !READ.get() {
        return;
    }
    let library = shell.library();
    let value = with(|tabs| {
        tabs.to_value(|view| match view {
            View::Page(id) => library.get(id).map(|page| page.uid.clone()),
            View::Collection(id) => super::list::uid(id),
            View::AllPages | View::Stickies => None,
        })
    });
    super::keep(shell.folder(), FILE, value.to_string());
}

/// The tabs of the last time, once the notes are open. The page that was open last is already on
/// the screen; if the tabs are missing or damaged, it stays the only one.
pub fn restore(shell: &mut Shell) {
    READ.set(true);
    if !super::settings::get(|settings| settings.on("reopen-tabs", true)) {
        return;
    }
    let file = shell.folder().and_then(|dir| crate::os::fs::read_to_string(dir.join(FILE)).ok());
    let Some(value) = file.and_then(|json| serde_json::from_str(&json).ok()) else { return };
    let library = shell.library();
    let page = |uid: &str| library.by_uid(uid).filter(|id| !library.in_trash(*id));
    if let Some(tabs) = Tabs::from_value(&value, page, super::list::by_uid) {
        with(|old| *old = tabs);
        show(shell);
    }
}
