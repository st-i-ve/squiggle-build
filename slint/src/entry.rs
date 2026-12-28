//! The fields of a page that belongs to a database entry, between its title and its text, as in
//! Notion. What is drawn is in ui/entry.slint; the data stays in the database, on its own page.

use std::cell::RefCell;
use std::rc::Rc;

use notes_model::database::{Database, compute};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::database;
use crate::shell::Shell;
use crate::ui::{App, DbCell, DbProp, EntryUi};

/// The height of one field, as in ui/entry.slint.
const LINE: f32 = 34.0;
/// Below the last one, with the line that ends them.
const REST: f32 = 24.0;
/// More fields than `MOST` are folded, and `FEW` of them stay.
const MOST: usize = 8;
const FEW: usize = 6;

thread_local! {
    /// The page whose fields are all shown.
    static UNFOLDED: RefCell<String> = const { RefCell::new(String::new()) };
    static PROPS: Rc<VecModel<DbProp>> = Rc::default();
    static CELLS: Rc<VecModel<DbCell>> = Rc::default();
}

/// How many fields the page shows, and how many there are.
fn count(page: &str, db: &Database) -> (usize, usize) {
    let all = db.properties.len().saturating_sub(1);
    let folded = all > MOST && UNFOLDED.with_borrow(|open| open != page);
    (if folded { FEW } else { all }, all)
}

/// The room that the fields of this page take. 0: it is a page like any other.
pub fn height(page: &str) -> f32 {
    let Some((db, _)) = compute::entry_of(page) else { return 0.0 };
    match count(page, &db) {
        (_, 0) => 0.0,
        (shown, all) => shown as f32 * LINE + if all > MOST { LINE } else { 0.0 } + REST,
    }
}

fn open_page(shell: &mut Shell) -> String {
    let id = shell.editor.open_id();
    shell.library().get(id).map_or(String::new(), |page| page.uid.clone())
}

pub fn connect(app: &App) {
    let ui = app.global::<EntryUi>();
    PROPS.with(|props| ui.set_props(ModelRc::from(props.clone())));
    CELLS.with(|cells| ui.set_cells(ModelRc::from(cells.clone())));
    ui.on_act(|name, property, text| {
        let done = crate::with_shell(|shell| {
            let page = open_page(shell);
            if name == "fold" {
                UNFOLDED.with_borrow_mut(|open| {
                    *open = if *open == page { String::new() } else { page };
                });
                return true;
            }
            let Some((db, row)) = compute::entry_of(&page) else { return true };
            // "option-tint 12" is about an option, everything else about the entry.
            let (name, about) = match name.split_once(' ') {
                Some((name, option)) => (name, option.parse().unwrap_or(0)),
                None => (name.as_str(), row),
            };
            shell.act_on_database(db.identity(), name, about, property, &text)
        });
        crate::with_app(|app| {
            if done == Some(false) {
                app.set_toast_text("The page with the database is locked".into());
                app.set_toast_button("".into());
                app.invoke_show_toast();
            }
            crate::with_shell(|shell| fill(app, shell));
        });
    });
    ui.on_ask(|name, at, text| {
        let entry = crate::with_shell(|shell| compute::entry_of(&open_page(shell))).flatten();
        entry.and_then(|(db, _)| database::look_up(&db, &name, at as f32, &text)).unwrap_or(-1)
    });
}

/// Brings the fields in line with the database. Rows that stay keep their element, and with it the
/// keyboard.
pub fn fill(app: &App, shell: &mut Shell) {
    let page = open_page(shell);
    let ui = app.global::<EntryUi>();
    let room = height(&page);
    shell.editor.set_entry_h(room);
    ui.set_room(room);
    let Some((db, id)) = compute::entry_of(&page) else {
        ui.set_shown(false);
        return;
    };
    let Some(row) = db.row_at(id).map(|at| db.rows[at].clone()) else { return };
    let (shown, all) = count(&page, &db);
    let fields: Vec<_> = db.properties.iter().skip(1).take(shown).collect();
    PROPS.with(|props| {
        put(props, fields.iter().enumerate().map(|(i, field)| {
            database::make_prop(&db, field, props.row_data(i).as_ref())
        }));
    });
    CELLS.with(|cells| {
        put(cells, fields.iter().enumerate().map(|(i, field)| {
            database::make_cell(&row, field, cells.row_data(i))
        }));
    });
    ui.set_row(id);
    ui.set_today(database::today());
    ui.set_more((all - shown) as i32);
    ui.set_foldable(all > MOST);
    ui.set_shown(shown > 0);
}

fn put<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: impl Iterator<Item = T>) {
    let new: Vec<T> = new.collect();
    while model.row_count() > new.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, one) in new.into_iter().enumerate() {
        match model.row_data(i) {
            Some(old) if old == one => {}
            Some(_) => model.set_row_data(i, one),
            None => model.push(one),
        }
    }
}
