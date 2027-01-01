//! Where features plug in: see EXTENDING.md. Each branch adds lines in its own part of a list.

use slint::{ComponentHandle, ModelRc};

use crate::icon;
use crate::shell::Shell;
use crate::ui::{App, Host, MenuCommand};

/// The menu that lists a command. Ctrl+K finds all of them.
#[derive(Clone, Copy, PartialEq)]
#[allow(dead_code)]
pub enum Place {
    /// The menu of a page.
    Page,
    /// The menu at the bottom of the sidebar.
    App,
    /// Only Ctrl+K and its own keys.
    Hidden,
}

pub struct Command {
    pub name: &'static str,
    pub label: &'static str,
    /// Such as "Ctrl+Shift+F", "Alt+1" or "F11". "": none.
    pub keys: &'static str,
    pub icon: i32,
    pub place: Place,
}

pub const COMMANDS: &[Command] = &[
    // ---- core ----
    Command { name: "lock", label: "Log out", keys: "", icon: icon::LOCK, place: Place::Hidden },
    Command { name: "account", label: "Account", keys: "", icon: icon::LOCK, place: Place::Hidden },
    Command { name: "close-tree", label: "Close all nested pages", keys: "", icon: icon::LIBRARY, place: Place::Hidden },
    // ---- shell ----
    Command { name: "open-tab", label: "Open in new tab", keys: "", icon: icon::EXTERNAL_LINK, place: Place::Page },
    Command { name: "today", label: "Today's journal page", keys: "Ctrl+J", icon: icon::CALENDAR, place: Place::App },
    Command { name: "calendar", label: "Journal calendar", keys: "Ctrl+Shift+J", icon: icon::CALENDAR, place: Place::App },
    Command { name: "all-pages", label: "All pages", keys: "Ctrl+Shift+A", icon: icon::LIBRARY, place: Place::App },
    Command { name: "stickies", label: "Sticky notes", keys: "Ctrl+Shift+Y", icon: icon::STICKY, place: Place::App },
    Command { name: "new-sticky", label: "New sticky note", keys: "Ctrl+Alt+Y", icon: icon::STICKY, place: Place::Hidden },
    Command { name: "new-collection", label: "New collection", keys: "", icon: icon::LIBRARY, place: Place::Hidden },
    Command { name: "collect", label: "Collections", keys: "", icon: icon::LIBRARY, place: Place::Page },
    Command { name: "backup", label: "Back up everything", keys: "", icon: icon::DOWNLOAD, place: Place::Hidden },
    Command { name: "restore", label: "Restore from a backup", keys: "", icon: icon::HISTORY, place: Place::Hidden },
    Command { name: "open-side", label: "Open side by side", keys: "F7", icon: icon::COLUMNS, place: Place::Page },
    Command { name: "peek", label: "Peek", keys: "", icon: icon::SEARCH, place: Place::Page },
    Command { name: "swap", label: "Go to the page on the other side", keys: "F6", icon: icon::COLUMNS, place: Place::Hidden },
    Command { name: "settings", label: "Settings", keys: "Ctrl+,", icon: icon::SETTINGS, place: Place::App },
    Command { name: "new-space", label: "New workspace", keys: "", icon: icon::LIBRARY, place: Place::Hidden },
    Command { name: "bigger", label: "Make everything bigger", keys: "Ctrl++", icon: icon::THEME, place: Place::Hidden },
    Command { name: "smaller", label: "Make everything smaller", keys: "Ctrl+-", icon: icon::THEME, place: Place::Hidden },
    Command { name: "normal-size", label: "Everything at its normal size", keys: "Ctrl+0", icon: icon::THEME, place: Place::Hidden },
    Command { name: "theme", label: "Switch between light and dark", keys: "", icon: icon::THEME, place: Place::App },
    Command { name: "new-tab", label: "New tab", keys: "Ctrl+T", icon: icon::COPY, place: Place::Hidden },
    Command { name: "close-tab", label: "Close tab", keys: "Ctrl+W", icon: icon::COPY, place: Place::Hidden },
    Command { name: "reopen-tab", label: "Open the closed tab again", keys: "Ctrl+Shift+T", icon: icon::HISTORY, place: Place::Hidden },
    Command { name: "close-other-tabs", label: "Close the other tabs", keys: "", icon: icon::COPY, place: Place::Hidden },
    Command { name: "next-tab", label: "Next tab", keys: "Ctrl+Tab", icon: icon::COPY, place: Place::Hidden },
    Command { name: "previous-tab", label: "Previous tab", keys: "Ctrl+Shift+Tab", icon: icon::COPY, place: Place::Hidden },

    Command { name: "page-duplicate", label: "Duplicate", keys: "", icon: icon::COPY, place: Place::Page },
    Command { name: "page-move", label: "Move to", keys: "Ctrl+Shift+P", icon: icon::LIBRARY, place: Place::Page },
    Command { name: "page-look", label: "Font and width", keys: "", icon: icon::ALIGN_LEFT, place: Place::Page },
    Command { name: "page-lock", label: "Lock or unlock", keys: "", icon: icon::LOCK, place: Place::Page },

    // ---- canvas ----
    Command { name: "whiteboard", label: "New whiteboard in this page", keys: "Alt+S", icon: icon::SHAPES, place: Place::Page },

    Command { name: "new-board", label: "New whiteboard", keys: "", icon: icon::SHAPES, place: Place::App },

    // ---- board ----
    Command { name: "board-back", label: "Back from the whiteboard to its page", keys: "", icon: icon::LIBRARY, place: Place::Hidden },
    Command { name: "board-present", label: "Present the frames of the whiteboard", keys: "", icon: icon::PRESENT, place: Place::Hidden },
    Command { name: "board-templates", label: "Whiteboard templates", keys: "", icon: icon::TEMPLATE, place: Place::Hidden },
    Command { name: "board-export", label: "Save the whiteboard as a picture", keys: "", icon: icon::DOWNLOAD, place: Place::Hidden },
    Command { name: "board-map", label: "Small map of the whiteboard", keys: "", icon: icon::SHAPES, place: Place::Hidden },

    Command { name: "board-sticky", label: "Put a sticky note on the whiteboard", keys: "", icon: icon::STICKY, place: Place::Hidden },

    // ---- pagetools ----
    Command { name: "find", label: "Find in this page", keys: "Ctrl+F", icon: icon::SEARCH, place: Place::Page },
    Command { name: "replace", label: "Find and replace", keys: "Ctrl+H", icon: icon::SEARCH, place: Place::Hidden },
    Command { name: "find-next", label: "Next match", keys: "F3", icon: icon::SEARCH, place: Place::Hidden },
    Command { name: "find-previous", label: "Previous match", keys: "Shift+F3", icon: icon::SEARCH, place: Place::Hidden },
    Command { name: "outline", label: "Outline", keys: "Ctrl+Shift+O", icon: icon::OUTLINE, place: Place::Page },
    Command { name: "links", label: "Links to this page", keys: "Ctrl+Shift+L", icon: icon::EXTERNAL_LINK, place: Place::Hidden },
    Command { name: "details", label: "Tags and details", keys: "Ctrl+Shift+I", icon: icon::INFO, place: Place::Page },
    Command { name: "comments", label: "Comments", keys: "", icon: icon::MESSAGE, place: Place::Page },
    Command { name: "comment", label: "Comment on the selected text", keys: "Ctrl+Shift+M", icon: icon::MESSAGE, place: Place::Hidden },
    Command { name: "footnote", label: "Add a footnote", keys: "Ctrl+Shift+F", icon: icon::HASH, place: Place::Hidden },
    Command { name: "use-as-template", label: "Use as a template, or stop", keys: "", icon: icon::TEMPLATE, place: Place::Hidden },
    Command { name: "from-template", label: "New page from a template", keys: "Ctrl+Shift+N", icon: icon::TEMPLATE, place: Place::App },
    Command { name: "cover", label: "Add or change the cover", keys: "", icon: 15, place: Place::Page },
    Command { name: "tags", label: "Tags", keys: "", icon: icon::TAG, place: Place::App },

    // ---- import ----
    Command { name: "import", label: "Import", keys: "", icon: icon::DOWNLOAD, place: Place::App },
    Command { name: "export-all-markdown", label: "Export all notes as Markdown", keys: "", icon: icon::UPLOAD, place: Place::App },
    Command { name: "export-all-html", label: "Export all notes as HTML", keys: "", icon: icon::UPLOAD, place: Place::Hidden },
    Command { name: "export-markdown", label: "Export as Markdown", keys: "", icon: icon::UPLOAD, place: Place::Page },
    Command { name: "export-html", label: "Export as HTML", keys: "", icon: icon::UPLOAD, place: Place::Page },
    Command { name: "export-print", label: "Print", keys: "Ctrl+P", icon: icon::UPLOAD, place: Place::Page },
    Command { name: "export-pdf", label: "Export as PDF", keys: "", icon: icon::UPLOAD, place: Place::Page },
    Command { name: "export-picture", label: "Export as a picture", keys: "", icon: icon::UPLOAD, place: Place::Page },

    // ---- sync ----
    Command { name: "sync", label: "Sync", keys: "", icon: icon::SYNC, place: Place::App },
    Command { name: "sync-now", label: "Sync now", keys: "", icon: icon::SYNC, place: Place::Hidden },
    Command { name: "history", label: "Earlier versions", keys: "", icon: icon::HISTORY, place: Place::Page },

    // ---- rich ----

    // ---- data ----
];

/// Runs a command. Nothing holds the shell here: use `with_shell`, `act` and `with_app`.
/// `page` is the page whose menu it was, or else the open one.
pub fn run(name: &str, page: u32) {
    let _ = page;
    match name {
        // ---- core ----
        "lock" => crate::lock_app(),
        "close-tree" => drop(crate::act(|shell| shell.close_tree())),
        // ---- shell ----
        name if crate::workspace::run(name, page) => {}

        // ---- canvas ----
        "whiteboard" => drop(crate::act(|shell| shell.new_board(Some(page)))),
        "new-board" => drop(crate::act(|shell| shell.new_board(None))),

        "board-back" => {
            if crate::act(|shell| shell.leave_board()) == Some(false) {
                run("all-pages", page);
            }
        }
        "board-sticky" => crate::workspace::stickies::pick_for_board(),
        // ---- board ----
        "board-present" | "board-templates" | "board-export" | "board-map" => crate::boards::run(name),

        // ---- pagetools ----
        "find" | "replace" | "find-next" | "find-previous" | "outline" | "links" | "details"
        | "comments" | "comment" | "footnote" | "use-as-template" | "from-template" | "tags" | "cover"
        | "page-duplicate" | "page-move" | "page-look" | "page-lock" => {
            crate::pagetools::run(name, page);
        }

        // ---- import ----
        "import" => crate::import::show(),
        // Its text would be an empty page.
        "export-picture" if crate::with_shell(|shell| shell.is_board(page)) == Some(true) => {
            crate::act(|shell| shell.open_page(page as i32));
            crate::boards::run("board-export");
        }
        name if name.starts_with("export-") => crate::export::run(name, page),

        // ---- sync ----
        "sync" | "sync-now" | "history" => crate::sync::run(name, page),

        // ---- rich ----

        // ---- data ----
        _ => {}
    }
}

/// They work on the text of a page, which a whiteboard does not have.
const TEXT_ONLY: [&str; 9] = [
    "page-look", "find", "outline", "comments", "cover", "export-markdown", "export-html", "export-print",
    "export-pdf",
];

/// Once, before the window shows: set callbacks here.
pub fn connect(app: &App) {
    let list = |place: Place, board: bool| {
        let rows = COMMANDS.iter().filter(move |command| command.place == place);
        let rows = rows.filter(move |command| !board || !TEXT_ONLY.contains(&command.name));
        let rows: Vec<MenuCommand> = rows
            .map(|command| MenuCommand {
                name: command.name.into(),
                label: command.label.into(),
                keys: command.keys.into(),
                icon: command.icon,
            })
            .collect();
        ModelRc::from(rows.as_slice())
    };
    let host = app.global::<Host>();
    host.set_page_commands(list(Place::Page, false));
    host.set_app_commands(list(Place::App, false));
    host.on_menu_for(move |page| {
        let board = crate::with_shell(|shell| shell.is_board(shell.real(page))).unwrap_or(false);
        crate::with_app(|app| app.global::<Host>().set_page_commands(list(Place::Page, board)));
    });
    // ---- shell ----
    crate::workspace::connect(app);

    // ---- canvas ----
    crate::canvas::connect(app);

    // ---- board ----
    crate::boards::connect(app);

    // ---- pagetools ----
    crate::pagetools::connect(app);

    // ---- import ----
    crate::import::connect(app);

    // ---- sync ----
    crate::sync::connect(app);

    // ---- rich ----
    crate::player::connect(app);

    // ---- data ----
    crate::database::start(app);
}

/// The notes are on the screen, after the password if there is one. Not in the bench.
pub fn opened() {
    // ---- pagetools ----
    crate::pagetools::opened();

    // ---- shell ----
    crate::workspace::opened();

    // ---- sync ----
    crate::sync::opened();
}

/// A page was opened, or came back after another one.
pub fn page_shown(app: &App, shell: &mut Shell, page: u32) {
    let _ = page;
    crate::database::forget_faces();
    // ---- shell ----
    crate::workspace::tabs::page_shown(app, shell, page);

    // ---- canvas ----
    crate::canvas::page_shown(app, shell);

    // ---- pagetools ----
    crate::pagetools::page_shown(app, shell);
}

/// After every edit of a page or of the page list. It also runs while typing: be quick.
pub fn changed(app: &App, shell: &mut Shell) {
    // ---- shell ----
    crate::workspace::tabs::changed(app, shell);
    crate::workspace::list::changed(app, shell);

    // ---- canvas ----

    // ---- pagetools ----
    crate::pagetools::changed(app, shell);

    // ---- sync ----
}

/// Everything is on the disk.
pub fn saved() {
    // ---- sync ----
    crate::sync::saved();
}

/// The command with these keys.
pub fn find_keys(text: &str, control: bool, shift: bool, alt: bool) -> Option<&'static str> {
    // On most keyboards "+" is Shift with "=", and nobody presses Shift for this.
    if control && !alt && matches!(text, "+" | "=") {
        return Some("bigger");
    }
    let command = COMMANDS.iter().find(|command| {
        let mut parts: Vec<&str> = command.keys.split('+').collect();
        let key = parts.pop().unwrap_or("");
        !key.is_empty()
            && parts.contains(&"Ctrl") == control
            && parts.contains(&"Shift") == shift
            && parts.contains(&"Alt") == alt
            && is_key(key, text)
    })?;
    Some(command.name)
}

/// Slint reports F1 to F24 as the characters from U+F704 on.
fn is_key(key: &str, text: &str) -> bool {
    if let Some(number) = key.strip_prefix('F').and_then(|number| number.parse::<u32>().ok()) {
        return text.chars().next().map(u32::from) == Some(0xF703 + number);
    }
    // Slint reports Shift+Tab as a character of its own.
    if key == "Tab" {
        return text == "\t" || text == "\u{19}";
    }
    text.to_lowercase() == key.to_lowercase()
}
