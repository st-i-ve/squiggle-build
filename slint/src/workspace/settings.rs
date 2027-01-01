//! The settings: what is on the page (ui/settings.slint only draws it) and what each one does.
//!
//! **To add a section**: write a function that returns its lines and name it in `SECTIONS`.
//! A `toggle` keeps `true` or `false` under its name, a `choice` or `menu` keeps the number of the
//! chosen option. Read them anywhere with `settings::get(|s| s.on("your-name", true))`. A button
//! runs the command of that name in extend.rs. Only a setting that has to do something at once
//! needs a line in `change`.

use std::cell::RefCell;
use std::collections::HashMap;

use notes_model::settings::{PageWidth, Settings, TEXT_SIZE, Theme};
use slint::platform::WindowEvent;
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::editor::PageLook;
use crate::extend::COMMANDS;
use crate::ui::{Account, App, SettingKind, SettingRow, SettingSection, SettingsUi, SpaceItem, SpacesUi, Theme as Colors};
use crate::{layout, login, spaces, win, with_app, with_editor};

type Rows = Vec<SettingRow>;

/// Name, icon (a place in `ShellIcons.section`, or -1 for the user's picture), and what is in it.
type Section = (&'static str, i32, fn() -> Rows);

/// The heading of each group, and its sections.
const GROUPS: &[(&str, &[Section])] = &[
    ("Account", &[("Account", -1, account), ("Appearance", 0, appearance)]),
    (
        "Workspace",
        &[("General", 6, general), ("Sidebar", 11, sidebar), ("Import", 7, import), ("Storage", 3, storage)],
    ),
    ("Features", &[("Editor", 1, editor), ("Whiteboard", 10, whiteboard)]),
    ("Squiggle", &[("Shortcuts", 2, shortcuts), ("About", 5, about)]),
];
/// As high as they are in ui/settings.slint.
const GROUP_H: f32 = 32.0;
const SECTION_H: f32 = 34.0;
/// How many of the last pages the sidebar can show.
const RECENTS: [usize; 4] = [3, 5, 8, 12];

fn sections() -> impl Iterator<Item = &'static Section> {
    GROUPS.iter().flat_map(|(_, sections)| sections.iter())
}

const THEMES: [(&str, &str); 3] =
    [("system", crate::os::here("Same as Windows", "Same as the device")), ("light", "Light"), ("dark", "Dark")];
const WIDTHS: [(&str, &str); 3] = [("normal", "Normal"), ("wide", "Wide"), ("full", "Full")];
const SIZES: [(f64, &str); 5] =
    [(13.0, "Small"), (TEXT_SIZE, "Normal"), (17.0, "Large"), (19.0, "Larger"), (22.0, "Largest")];
/// Everything there is, from the menus to the pages, in percent.
const SCALES: [i32; 8] = [80, 90, 100, 110, 125, 150, 175, 200];
/// Of mind maps, the pen and the highlighter: kept by name. The first two are for maps and for all.
const COLORS: [(&str, &str); 11] = [
    ("", "One colour for each branch"), ("random", "Random colours"), ("gray", "Gray"), ("red", "Red"),
    ("orange", "Orange"), ("yellow", "Yellow"), ("green", "Green"), ("teal", "Teal"), ("blue", "Blue"),
    ("purple", "Purple"), ("ink", "Text colour"),
];
/// The colour of switches, ticks, today and the main button: name, label, the colour under white
/// words, and a lighter one for lines on black and on white. The first is black and white.
const ACCENTS: [(&str, &str, u32, u32); 10] = [
    ("mono", "Black and white", 0x1a1a1e, 0x71717a), ("green", "Green", 0x20744a, 0x2ea56e),
    ("teal", "Teal", 0x0f766e, 0x14a394), ("blue", "Blue", 0x2563eb, 0x4a84f5),
    ("violet", "Violet", 0x6d3fd6, 0x9168ee), ("pink", "Pink", 0xb8306f, 0xdf4f93),
    ("red", "Red", 0xb3302c, 0xe0564f), ("orange", "Orange", 0xb8480f, 0xe8702a),
    ("gold", "Gold", 0x8f6206, 0xc9931a), ("brown", "Brown", 0x7a5236, 0xb07a4f),
];
/// The narrowest window that everything fits in, at any size.
const LEAST_W: f32 = 720.0;
/// Offered if the PC has them. The first one is inside the app.
const FONTS: [&str; 11] = [
    "Inter", "Segoe UI", "Calibri", "Verdana", "Arial", "Georgia", "Cambria", "Times New Roman",
    "Palatino Linotype", "JetBrains Mono", "Consolas",
];

/// For headings only, offered if the PC has them.
const HEAD_FONTS: [&str; 6] =
    ["Georgia", "Segoe UI Variable Display", "Bahnschrift", "Constantia", "Trebuchet MS", "Palatino Linotype"];
const SAME: &str = "Same as the text";

thread_local! {
    static LOOK: RefCell<PageLook> = RefCell::default();
    static SETTINGS: RefCell<Settings> = RefCell::default();
    static SECTION: RefCell<usize> = const { RefCell::new(0) };
    /// What is looked for. While there is something, the page shows the lines with it.
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    /// What stands in the fields of the page: the names of the fields, and their text.
    static TYPED: RefCell<HashMap<String, String>> = RefCell::default();
    /// The fields for another password are there, and what went wrong with them.
    static PASSWORD: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The same for the account on the server.
    #[cfg(not(target_family = "wasm"))]
    static ONLINE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Reads a setting.
pub fn get<R>(read: impl FnOnce(&Settings) -> R) -> R {
    SETTINGS.with_borrow(read)
}

/// Before the window is made, so that it never shows the wrong colours. The bench always has the
/// settings of a new user on a dark PC.
pub fn start(bench: bool) {
    let mut settings = Settings::default();
    if bench {
        settings.set("theme", "dark");
    } else if let Ok(home) = spaces::home() {
        if let Ok(json) = crate::os::fs::read_to_string(home.join("settings.json")) {
            settings = Settings::from_json(json.trim_start_matches('\u{feff}'));
        }
    }
    SETTINGS.set(settings);
}

fn scale() -> i32 {
    let kept = get(|settings| settings.number("scale", 100.0)) as i32;
    SCALES.into_iter().min_by_key(|known| (known - kept).abs()).unwrap_or(100)
}

/// Sees to it before every frame that everything has the size the user chose: Windows sets its own
/// when the window is made, and when it comes to another screen.
pub fn keep_scale(app: &App) {
    let window = app.window();
    let wanted = window.with_winit_window(|own| {
        let most = own.current_monitor().map_or(f32::MAX, |screen| screen.size().width as f32 / LEAST_W);
        let screen = own.scale_factor() as f32;
        // Never less than Windows asks for because of a narrow screen, only less than chosen.
        (screen * scale() as f32 / 100.0).min(most.max(screen))
    });
    let Some(factor) = wanted.filter(|factor| (factor - window.scale_factor()).abs() > 0.001) else { return };
    let size = window.size().to_logical(factor);
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: factor });
    window.dispatch_event(WindowEvent::Resized { size });
}

/// `by` steps through the sizes. 0: back to the normal one.
fn change_scale(by: i32) {
    let at = SCALES.iter().position(|known| *known == scale()).unwrap_or(2) as i32;
    let new = if by == 0 { 100 } else { SCALES[(at + by).clamp(0, SCALES.len() as i32 - 1) as usize] };
    set("scale", new);
    with_app(|app| {
        app.set_toast_text(format!("Everything at {new} %").into());
        app.set_toast_button("".into());
        app.invoke_show_toast();
        app.window().request_redraw();
    });
}

fn is_dark() -> bool {
    match get(Settings::theme) {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => win::dark_mode(),
    }
}

/// The colour of the title bar. `None`: Windows decides, and tells us when it changes.
pub fn title_bar() -> Option<winit::window::Theme> {
    match get(Settings::theme) {
        Theme::Dark => Some(winit::window::Theme::Dark),
        Theme::Light => Some(winit::window::Theme::Light),
        Theme::System => None,
    }
}

/// The widest the column of text gets.
pub fn page_width() -> f32 {
    get(Settings::page_width).most()
}

/// Windows was switched to its other theme.
pub fn windows_changed() {
    if get(Settings::theme) == Theme::System {
        show_look();
    }
}

/// The open page has a look of its own, or another one than the page before.
pub fn follow_page(app: &App, look: &PageLook) {
    LOOK.with(|now| now.replace(look.clone()));
    paint(app);
    // A page beside it is drawn with the same font.
    let _ = slint::invoke_from_event_loop(super::panes::restyle);
}

fn paint(app: &App) {
    let look = LOOK.with(|look| look.borrow().clone());
    let named = |names: &[&str]| layout::known_fonts(names).into_iter().next();
    let font = match look.font.as_str() {
        "serif" => named(&["Georgia", "Cambria", "Times New Roman"]),
        "mono" => named(&["JetBrains Mono", "Consolas"]),
        _ => None,
    };
    // A page with a font of its own has it in its headings too.
    let head = if font.is_some() { None } else { head_font() };
    let (dark, font) = (is_dark(), font.unwrap_or_else(|| get(Settings::font)));
    let head = head.unwrap_or_else(|| font.clone());
    let track = match head.as_str() {
        layout::HEAD_FONT => layout::HEAD_TRACK,
        "Inter" => -0.018,
        _ => 0.0,
    };
    let zoom = get(Settings::text_size) / TEXT_SIZE as f32 * if look.small { 0.875 } else { 1.0 };
    layout::choose_style(dark, zoom, &font, (&head, track));
    let colors = app.global::<Colors>();
    colors.set_dark(dark);
    colors.set_page_font(font.into());
    colors.set_head_font(head.into());
    colors.set_head_track(track);
    let (name, _, accent, mark) = ACCENTS[accent()];
    colors.set_plain(name == "mono");
    colors.set_accent_base(solid(accent));
    colors.set_mark_base(solid(mark));
    colors.set_doodles(get(|settings| settings.on("doodles", true)));
    colors.set_text_scale(zoom);
}

fn solid(rgb: u32) -> slint::Color {
    slint::Color::from_argb_encoded(0xff00_0000 | rgb)
}

/// The place of the chosen colour in `ACCENTS`.
fn accent() -> usize {
    let kept = get(|settings| settings.text("accent", "mono"));
    ACCENTS.iter().position(|(name, ..)| *name == kept).unwrap_or(0)
}

/// The font of titles and headings. `None`: the same as the text.
fn head_font() -> Option<String> {
    let chosen = get(|settings| settings.text("head-font", layout::HEAD_FONT));
    layout::known_fonts(&[&chosen]).into_iter().next()
}

/// What the menu for headings offers: our own, "Same as the text", and what the PC has.
fn head_fonts() -> Vec<String> {
    let mut all = vec![layout::HEAD_FONT.to_string(), SAME.to_string()];
    all.extend(layout::known_fonts(&HEAD_FONTS));
    all
}

/// Everything changes in one frame, without a transition.
fn show_look() {
    with_app(|app| {
        paint(app);
        app.window().with_winit_window(|window| window.set_theme(title_bar()));
    });
    with_editor(|editor| editor.restyle());
    super::panes::restyle();
}

pub fn connect(app: &App) {
    paint(app);
    let ui = app.global::<SettingsUi>();
    let mut list = Vec::new();
    let mut y = 0.0;
    for (group, sections) in GROUPS {
        for (i, (label, icon, _)) in sections.iter().enumerate() {
            let group = if i == 0 { *group } else { "" };
            y += if i == 0 { GROUP_H } else { 0.0 };
            list.push(SettingSection { label: (*label).into(), icon: *icon, group: group.into(), y });
            y += SECTION_H;
        }
    }
    ui.set_sections(list.as_slice().into());
    ui.set_sections_h(y);
    ui.on_pick_section(|index| {
        SECTION.set((index.max(0) as usize).min(sections().count() - 1));
        QUERY.take();
        forget_typed();
        show();
    });
    ui.on_search(|text| {
        QUERY.set(text.trim().to_lowercase());
        show();
    });
    ui.on_typed(|name, text| {
        TYPED.with_borrow_mut(|typed| typed.insert(name.into(), text.into()));
    });
    ui.on_entered(|name, text| {
        entered(&name, &text);
    });
    ui.on_change(|name, index| {
        change(&name, index);
        show();
    });
    ui.on_press(|name| {
        if pressed(&name) {
            return;
        }
        if name != "show-folder" {
            with_app(|app| app.global::<crate::ui::Host>().invoke_close_overlay());
        }
        with_app(|app| app.global::<crate::ui::Host>().invoke_command(name, -1));
    });
}

pub fn run(name: &str) -> bool {
    match name {
        "settings" => open("Appearance"),
        "about" => open("About"),
        "account" => open("Account"),
        "workspace" => open("General"),
        "theme" => {
            set("theme", if is_dark() { "light" } else { "dark" });
            show_look();
        }
        "bigger" => change_scale(1),
        "smaller" => change_scale(-1),
        "normal-size" => change_scale(0),
        "show-folder" => {
            if let Some(dir) = super::folder() {
                crate::os::thread::spawn(move || {
                    let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                });
            }
        }
        _ => return false,
    }
    true
}

/// Opens the settings at a section.
pub fn open(section: &str) {
    let index = sections().position(|(label, ..)| *label == section).unwrap_or(0);
    SECTION.set(index);
    QUERY.take();
    forget_typed();
    with_app(|app| app.global::<SettingsUi>().invoke_clear_search());
    show();
    super::open_overlay("settings");
}

/// Whether this section is the one on the page.
pub fn shows(section: &str) -> bool {
    let index = SECTION.with_borrow(|index| *index);
    QUERY.with_borrow(String::is_empty) && sections().nth(index).is_some_and(|(label, ..)| *label == section)
}

/// Something that the page shows was changed elsewhere.
pub fn refresh() {
    let open = with_app(|app| app.global::<crate::ui::Host>().get_overlay() == "settings");
    if open == Some(true) {
        show();
    }
}

fn forget_typed() {
    TYPED.take();
    PASSWORD.take();
    #[cfg(not(target_family = "wasm"))]
    ONLINE.take();
}

/// The lines of all sections that have every word of the query, each section under its name.
fn found(query: &str) -> Rows {
    let mut out = Rows::new();
    for (label, _, rows) in sections() {
        let mut heading = Some(title(label));
        let whole = label.to_lowercase();
        for row in rows() {
            // These are only about the lines around them.
            if matches!(row.kind, SettingKind::Title | SettingKind::Sample | SettingKind::Slint) {
                continue;
            }
            let text = format!("{whole} {} {} {}", row.label, row.note, row.value).to_lowercase();
            if query.split_whitespace().all(|word| text.contains(word)) {
                out.extend(heading.take());
                out.push(row);
            }
        }
    }
    if out.is_empty() {
        out.push(note("Nothing in the settings has this."));
    }
    out
}

/// Fills the page. While the section is the same only what is different changes: a new model would
/// make every line again, and a switch would jump to its place instead of sliding.
fn show() {
    let query = QUERY.with_borrow(String::clone);
    let index = SECTION.with_borrow(|index| *index);
    let Some((_, _, rows)) = sections().nth(index) else { return };
    let rows = if query.is_empty() { rows() } else { found(&query) };
    // No section is lit while lines from all of them are there.
    let index = if query.is_empty() { index as i32 } else { -1 };
    with_app(|app| {
        let ui = app.global::<SettingsUi>();
        let model = ui.get_rows();
        let kept = model.as_any().downcast_ref::<VecModel<SettingRow>>();
        match kept.filter(|model| ui.get_section() == index && same_lines(model, &rows)) {
            Some(model) => {
                for (i, mut row) in rows.into_iter().enumerate() {
                    let Some(old) = model.row_data(i) else { continue };
                    if old.options.iter().eq(row.options.iter()) {
                        row.options = old.options.clone();
                    }
                    if old.colors.iter().eq(row.colors.iter()) {
                        row.colors = old.colors.clone();
                    }
                    if old != row {
                        model.set_row_data(i, row);
                    }
                }
            }
            None => {
                ui.set_section(index);
                ui.set_rows(ModelRc::new(VecModel::from(rows)));
            }
        }
    });
}

fn same_lines(model: &VecModel<SettingRow>, rows: &[SettingRow]) -> bool {
    model.row_count() == rows.len()
        && model.iter().zip(rows).all(|(old, new)| old.kind == new.kind && old.name == new.name)
}

fn change(name: &str, index: i32) {
    let at = index.max(0) as usize;
    match name {
        "theme" => set(name, THEMES[at.min(2)].0),
        "accent" => set(name, ACCENTS[at.min(ACCENTS.len() - 1)].0),
        "page-width" => set(name, WIDTHS[at.min(2)].0),
        "text-size" => set(name, SIZES[at.min(4)].0),
        "scale" => {
            set(name, SCALES[at.min(SCALES.len() - 1)]);
            with_app(|app| app.window().request_redraw());
        }
        "font" => {
            if let Some(font) = layout::known_fonts(&FONTS).get(at) {
                set(name, font.as_str());
            }
        }
        "head-font" => {
            if let Some(font) = head_fonts().get(at) {
                set(name, font.as_str());
            }
        }
        "map-colors" | "pen-color" | "marker-color" => {
            // Only maps have branches.
            let at = if name == "map-colors" { at } else { at + 1 };
            set(name, COLORS[at.min(COLORS.len() - 1)].0);
            crate::canvas::colors_changed();
        }
        // A toggle or a choice that needs nothing else.
        _ => {
            let toggle = sections().flat_map(|(_, _, rows)| rows()).any(|row| {
                row.name == name && row.kind == SettingKind::Toggle
            });
            if toggle { set(name, index != 0) } else { set(name, index) }
        }
    }
    if ["theme", "accent", "page-width", "text-size", "font", "head-font", "doodles"].contains(&name) {
        show_look();
    }
    if name.starts_with("recents") || name.starts_with("tree-") {
        crate::with_shell(crate::shell::Shell::show_sidebar);
    }
}

/// How many of the last pages the sidebar shows, if it shows them.
pub fn recents(settings: &Settings) -> usize {
    RECENTS[(settings.number("recents-count", 1.0).max(0.0) as usize).min(RECENTS.len() - 1)]
}

// ---- what is typed, and buttons that stay on the page ----

/// Enter was pressed in a field, or it lost the keyboard.
fn entered(name: &str, text: &str) {
    match name {
        "person-name" => {
            let Some(home) = account_folder() else { return };
            let same = matches!(login::start(&home), login::Start::Locked { name } if name == text.trim());
            if !same && !text.trim().is_empty() {
                match login::rename(&home, text) {
                    Ok(()) => crate::welcome::show_account(),
                    Err(error) => super::say(&error),
                }
            }
        }
        "space-name" => spaces::rename(text),
        _ => {}
    }
    show();
}

/// Returns false if the button runs a command.
fn pressed(name: &str) -> bool {
    let (what, id) = name.split_once(':').unwrap_or((name, ""));
    match what {
        "picture" => return with_choice(id, spaces::choose_picture),
        "no-picture" => return with_choice(id, |person| spaces::set_picture(person, "")),
        "space-open" => {
            with_app(|app| app.global::<SpacesUi>().invoke_open(id.into()));
        }
        "space-remove" => spaces::set_removed(id, true),
        "space-back" => spaces::set_removed(id, false),
        "space-delete" => spaces::ask_delete(id),
        "password" => PASSWORD.set(Some(String::new())),
        "password-save" => change_password(),
        #[cfg(not(target_family = "wasm"))]
        "online" => ONLINE.set(Some(String::new())),
        #[cfg(not(target_family = "wasm"))]
        "online-save" => share_account(),
        crate::update::BUTTON => crate::update::pressed(),
        _ => return false,
    }
    show();
    true
}

fn with_choice(id: &str, f: impl FnOnce(bool)) -> bool {
    f(id == "person");
    true
}

fn account_folder() -> Option<std::path::PathBuf> {
    super::folder().and_then(|_| spaces::home().ok())
}

/// The same account is on the server: the password changes there first, or nowhere.
#[cfg(not(target_family = "wasm"))]
fn on_the_server(home: &std::path::Path, folder: Option<std::path::PathBuf>, old: &str, new: &str) -> Result<(), String> {
    let (Some(email), Some(folder)) = (login::email(home), folder) else { return Ok(()) };
    if new.is_empty() || !login::check(home, old)? {
        return Ok(()); // `login::change` says what is wrong.
    }
    crate::sync::change_password(&folder, &email, old, new)
}

#[cfg(target_family = "wasm")]
fn on_the_server(_: &std::path::Path, _: Option<std::path::PathBuf>, _: &str, _: &str) -> Result<(), String> {
    Ok(())
}

/// Makes this account the one of the server, so that other devices can log in with it.
#[cfg(not(target_family = "wasm"))]
fn share_account() {
    let (Some(home), Some(folder)) = (account_folder(), super::folder()) else { return };
    let login::Start::Locked { name } = login::start(&home) else { return };
    let typed = |name: &str| TYPED.with_borrow(|typed| typed.get(name).cloned().unwrap_or_default());
    let (email, password) = (typed("online-email"), typed("online-password"));
    ONLINE.set(Some("Asking your server".into()));
    crate::os::thread::spawn(move || {
        let result = login::check(&home, &password).and_then(|right| match right {
            true => crate::sync::share_account(&folder, &name, &email, &password),
            false => Err("This is not the password of this app".into()),
        });
        let result = result.and_then(|email| login::set_email(&home, &email));
        let _ = slint::invoke_from_event_loop(move || {
            match result {
                Ok(()) => {
                    forget_typed();
                    super::say("Your other devices can log in now");
                }
                Err(error) => ONLINE.set(Some(error)),
            }
            show();
        });
    });
}

#[cfg(not(target_family = "wasm"))]
fn other_devices(home: &std::path::Path) -> Rows {
    let mut rows = vec![title("Your other devices")];
    if let Some(email) = login::email(home) {
        rows.push(note(&format!(
            "Log in with {email} and this password, in a browser or on another PC. The password stays where it is \
             typed: your server never gets it. If you change it here, it changes for all.",
        )));
    } else if !super::folder().is_some_and(|folder| crate::sync::is_joined(&folder)) {
        rows.push(button("sync", "Connect to your server first", "Then other devices can log in with this account.", "Connect"));
    } else {
        match ONLINE.with_borrow(Option::clone) {
            None => rows.push(button(
                "online",
                "Use this account everywhere",
                "One email and password for this PC, the browser and new devices.",
                "Set up",
            )),
            Some(problem) => {
                rows.push(field("online-email", "Email, only to log in with", false));
                rows.push(field("online-password", "The password you have now", true));
                let row = button("online-save", "Use this account everywhere", &problem, "Save");
                rows.push(SettingRow { danger: !problem.is_empty(), ..row });
            }
        }
    }
    rows
}

fn change_password() {
    let Some(home) = account_folder() else { return };
    let typed = |name: &str| TYPED.with_borrow(|typed| typed.get(name).cloned().unwrap_or_default());
    let (old, new, again) = (typed("password-old"), typed("password-new"), typed("password-again"));
    if new != again {
        return PASSWORD.set(Some("The new password is not the same in both fields".into()));
    }
    // The check is slow on purpose. Here it would stop the picture.
    let folder = super::folder();
    crate::os::thread::spawn(move || {
        let result = on_the_server(&home, folder, &old, &new).and_then(|()| login::change(&home, &old, &new));
        let _ = slint::invoke_from_event_loop(move || {
            match result {
                Ok(()) => {
                    forget_typed();
                    super::say("The new password is set");
                }
                Err(error) => PASSWORD.set(Some(error)),
            }
            show();
        });
    });
}

/// Changes a setting and keeps it.
pub fn set(name: &str, value: impl Into<serde_json::Value>) {
    if SETTINGS.with_borrow_mut(|settings| settings.set(name, value)) {
        // One file for all workspaces, but none if this session saves nothing.
        super::keep(account_folder(), "settings.json", get(Settings::to_json));
    }
}

// ---- lines ----

pub fn title(label: &str) -> SettingRow {
    SettingRow { kind: SettingKind::Title, label: label.into(), ..Default::default() }
}

pub fn note(text: &str) -> SettingRow {
    SettingRow { kind: SettingKind::Note, note: text.into(), ..Default::default() }
}

pub fn toggle(name: &str, label: &str, note: &str, default: bool) -> SettingRow {
    SettingRow {
        kind: SettingKind::Toggle,
        name: name.into(),
        label: label.into(),
        note: note.into(),
        on: get(|settings| settings.on(name, default)),
        ..Default::default()
    }
}

/// Up to four options side by side; more go into a menu.
pub fn choice(name: &str, label: &str, note: &str, options: &[&str], index: usize) -> SettingRow {
    let options: Vec<slint::SharedString> = options.iter().map(|text| (*text).into()).collect();
    SettingRow {
        kind: if options.len() > 4 { SettingKind::Menu } else { SettingKind::Choice },
        name: name.into(),
        label: label.into(),
        note: note.into(),
        index: index.min(options.len().saturating_sub(1)) as i32,
        options: options.as_slice().into(),
        ..Default::default()
    }
}

/// `name` is a command in extend.rs.
pub fn button(name: &str, label: &str, note: &str, button: &str) -> SettingRow {
    SettingRow {
        kind: SettingKind::Button,
        name: name.into(),
        label: label.into(),
        note: note.into(),
        value: button.into(),
        ..Default::default()
    }
}

fn keys(label: &str, keys: &str) -> SettingRow {
    SettingRow {
        kind: SettingKind::Keys,
        label: label.into(),
        value: keys.into(),
        ..Default::default()
    }
}

/// A line to type in. `secret`: a password.
fn field(name: &str, label: &str, secret: bool) -> SettingRow {
    SettingRow {
        kind: SettingKind::Field,
        name: name.into(),
        label: label.into(),
        on: secret,
        ..Default::default()
    }
}

// ---- sections ----

/// The workspace of this window, and all others.
fn general() -> Rows {
    if super::folder().is_none() {
        return vec![note("This session saves nothing: the notes are open in another window.")];
    }
    let (shown, removed) = spaces::items();
    let row = |item: SpaceItem, value: &str, more: &str| {
        let pages = match spaces::pages(&item.id) {
            Some(1) => "1 page".to_string(),
            Some(count) => format!("{count} pages"),
            None => String::new(),
        };
        SettingRow {
            kind: SettingKind::Space,
            name: item.id,
            label: item.name,
            note: pages.into(),
            value: value.into(),
            more: more.into(),
            letter: item.letter,
            picture: item.picture,
            pictured: item.pictured,
            on: item.current,
            ..Default::default()
        }
    };
    let mut rows = Rows::new();
    if let Some(own) = shown.iter().find(|item| item.current) {
        rows.push(SettingRow {
            kind: SettingKind::Person,
            name: "space".into(),
            label: "Name of this workspace".into(),
            value: own.name.clone(),
            letter: own.letter.clone(),
            picture: own.picture.clone(),
            pictured: own.pictured,
            on: true,
            ..Default::default()
        });
    }
    rows.push(title("All workspaces"));
    for item in shown {
        let more = if item.current || item.id == notes_model::spaces::HOME { "" } else { "Remove" };
        let value = if item.current { "" } else { "Open" };
        rows.push(row(item, value, more));
    }
    rows.push(button(
        "new-space",
        "Another one",
        "With its own pages, sticky notes, collections and Trash. The account and these settings are the same in all.",
        "New workspace",
    ));
    if !removed.is_empty() {
        rows.push(title("Removed"));
        rows.push(note(crate::os::here(
            "Not in the menu any more. Their notes are still on this PC.",
            "Not in the menu any more. Their notes are still in this browser.",
        )));
        rows.extend(removed.into_iter().map(|item| row(item, "Put back", "Delete for good")));
    }
    rows
}

fn sidebar() -> Rows {
    let counts = RECENTS.map(|count| count.to_string());
    let at = get(|settings| settings.number("recents-count", 1.0)).max(0.0) as usize;
    vec![
        toggle("recents", "Recents", "The pages you opened last, at the top of the sidebar.", true),
        choice("recents-count", "How many", "", &counts.each_ref().map(String::as_str), at),
        toggle("tree-one-branch", "One branch at a time", "Opening the pages inside a page closes the ones you opened elsewhere.", true),
        toggle("tree-entries", "Database entries under Pages", "Rows of a table or board that have a page. When this is off, you find them in their database.", false),
    ]
}

fn import() -> Rows {
    if super::folder().is_none() {
        return vec![note("This session saves nothing, so there is no place for new pages.")];
    }
    vec![
        note("Bring in pages from other apps and files. You see what is in a file before anything is added."),
        SettingRow { kind: SettingKind::Imports, label: "Import".into(), note: "Notion Markdown HTML Obsidian Bear Word".into(), ..Default::default() },
    ]
}

fn appearance() -> Rows {
    let theme = get(|settings| settings.text("theme", "system"));
    let theme = THEMES.iter().position(|(name, _)| *name == theme).unwrap_or(0);
    let width = match get(Settings::page_width) {
        PageWidth::Normal => 0,
        PageWidth::Wide => 1,
        PageWidth::Full => 2,
    };
    let size = f64::from(get(Settings::text_size));
    let size = SIZES.iter().position(|(known, _)| *known >= size).unwrap_or(SIZES.len() - 1);
    let scale = SCALES.iter().position(|known| *known == scale()).unwrap_or(2);
    let scales = SCALES.map(|percent| format!("{percent} %"));
    let scales = scales.each_ref().map(String::as_str);
    let fonts = layout::known_fonts(&FONTS);
    let font = get(Settings::font);
    let font = fonts.iter().position(|known| *known == font).unwrap_or(0);
    let known: Vec<&str> = fonts.iter().map(String::as_str).collect();
    let heads = head_fonts();
    let head = get(|settings| settings.text("head-font", layout::HEAD_FONT));
    let head = heads.iter().position(|known| *known == head).unwrap_or(0);
    let heads: Vec<&str> = heads.iter().map(String::as_str).collect();
    let fonts = |row: SettingRow, fonts: i32| SettingRow { kind: SettingKind::Menu, fonts, ..row };
    let (label, spots) = (ACCENTS[accent()].1, ACCENTS.map(|(_, _, color, _)| solid(color)));
    let accents = SettingRow {
        kind: SettingKind::Colors,
        colors: spots.as_slice().into(),
        ..choice("accent", "Accent colour", &format!("{label}. Also on the login page."),
            &ACCENTS.map(|(_, label, ..)| label), accent())
    };
    vec![
        choice("theme", "Theme", "", &THEMES.map(|(_, label)| label), theme),
        choice("scale", "Size of everything", "Menus, sidebar and pages together. Ctrl and + or - change it too.", &scales, scale),
        accents,
        title("Pages"),
        fonts(choice("font", "Font", "For the text of pages. Tables and menus stay in Inter.", &known, font), 1),
        fonts(choice("head-font", "Headings", "For the title of a page and the headings in it.", &heads, head), 2),
        SettingRow { kind: SettingKind::Sample, ..Default::default() },
        choice("text-size", "Text size", "", &SIZES.map(|(_, label)| label), size),
        choice("page-width", "Page width", "", &WIDTHS.map(|(_, label)| label), width),
        toggle("doodles", "Drawings behind the page", "Faint notes and scribbles, behind the pages and on the login page.", true),
    ]
}

fn editor() -> Rows {
    vec![toggle(
        "spelling",
        "Check spelling",
        crate::os::here(
            "With the checker of Windows, on this PC. Right-click a word for better ones.",
            "With a list of English words, in this browser. Right-click a word for better ones.",
        ),
        true,
    ), toggle(
        "reopen-tabs",
        "Open the last tabs at the start",
        "Otherwise only the page that was open last.",
        true,
    ), choice(
        "week-start",
        "Weeks start on",
        "In the journal's calendar.",
        &["Monday", "Sunday"],
        get(|settings| settings.number("week-start", 0.0)) as usize,
    )]
}

fn whiteboard() -> Rows {
    let color = |name: &str, label: &str, note: &str, usual: &str| {
        let offered = if name == "map-colors" { &COLORS[..] } else { &COLORS[1..] };
        let kept = get(|settings| settings.text(name, usual));
        let at = offered.iter().position(|(known, _)| *known == kept).unwrap_or(0);
        let labels: Vec<&str> = offered.iter().map(|(_, label)| *label).collect();
        choice(name, label, note, &labels, at)
    };
    vec![
        title("Colours"),
        color("map-colors", "Mind maps", "For new maps. The bar above a map changes that one.", ""),
        color("pen-color", "Pen", "Random colours: every line gets another one.", "ink"),
        color("marker-color", "Highlighter", "The same for the highlighter.", "yellow"),
    ]
}

fn shortcuts() -> Rows {
    const PAGE: &[(&str, &str)] = &[
        ("Search and commands", "Ctrl+K"),
        ("New page", "Ctrl+N"),
        ("Show or hide the sidebar", "Ctrl+\\"),
        ("Save now", "Ctrl+S"),
        ("Undo", "Ctrl+Z"),
        ("Redo", "Ctrl+Y"),
    ];
    const TEXT: &[(&str, &str)] = &[
        ("Bold", "Ctrl+B"),
        ("Italic", "Ctrl+I"),
        ("Underline", "Ctrl+U"),
        ("Strikethrough", "Ctrl+Shift+S"),
        ("Code", "Ctrl+E"),
    ];
    const BLOCKS: &[(&str, &str)] = &[
        ("Add a block", "/"),
        ("Select the block", "Esc"),
        ("Move the block", "Alt+Up, Alt+Down"),
        ("Copy the block below", "Ctrl+D"),
        ("Nest", "Tab"),
        ("Un-nest", "Shift+Tab"),
        ("Line break", "Shift+Enter"),
        ("New paragraph below", "Ctrl+Enter"),
        ("Open a link in the text", "Ctrl+Click"),
    ];
    let list = |name: &str, lines: &[(&str, &str)]| {
        let lines = lines.iter().map(|(label, value)| keys(label, value));
        std::iter::once(title(name)).chain(lines).collect::<Rows>()
    };
    let mut rows = list("Pages", PAGE);
    let commands = COMMANDS.iter().filter(|command| !command.keys.is_empty());
    rows.extend(commands.map(|command| keys(command.label, command.keys)));
    rows.extend(list("Text", TEXT));
    rows.extend(list("Blocks", BLOCKS));
    rows
}

fn storage() -> Rows {
    let Some(dir) = super::folder() else {
        return vec![note("This session saves nothing: the notes are open in another window.")];
    };
    let place = if crate::win::in_browser() {
        note(
            "Your notes are in this browser. Clearing its data deletes them here, so connect to your \
             server under Sync, or make a backup.",
        )
    } else {
        button("show-folder", "Your notes are on this PC", &dir.to_string_lossy(), "Show folder")
    };
    vec![place,
    title("Backup"),
    button("backup", "Put this workspace into one .zip file", "All its pages, pictures and files.", "Back up"),
    button("restore", "Get pages back from a backup", "You choose which. Nothing here is replaced.", "Restore"),
    ]
}

fn account() -> Rows {
    let Some(home) = account_folder() else {
        return vec![note("This session saves nothing, so it cannot be locked.")];
    };
    let start = login::start(&home);
    let server = matches!(start, login::Start::In { .. });
    let name = match start {
        login::Start::Locked { name } => Some(name),
        _ => None,
    };
    let own = with_app(|app| {
        let account = app.global::<Account>();
        (account.get_picture(), account.get_pictured(), account.get_letter())
    });
    let (picture, pictured, letter) = own.unwrap_or_default();
    let mut rows = vec![SettingRow {
        kind: SettingKind::Person,
        name: "person".into(),
        label: "Preferred name".into(),
        // Without an account there is no name yet, only a picture.
        on: name.is_some(),
        value: name.clone().unwrap_or_default().into(),
        picture,
        pictured,
        letter,
        ..Default::default()
    }];
    if let login::Start::In { name } = login::start(&home) {
        rows.push(button(
            "lock",
            &format!("Logged in as {name}"),
            "Your notes are on your server. Logging out removes them from this browser.",
            "Log out",
        ));
    } else if name.is_some() {
        rows.push(title("Password"));
        match PASSWORD.with_borrow(Option::clone) {
            None => rows.push(button("password", "Password", "Squiggle asks for it at the start.", "Change")),
            Some(problem) => {
                rows.push(field("password-old", "The password you have now", true));
                rows.push(field("password-new", "New password", true));
                rows.push(field("password-again", "New password again", true));
                let row = button("password-save", "Change the password", &problem, "Save");
                rows.push(SettingRow { danger: !problem.is_empty(), ..row });
            }
        }
        #[cfg(not(target_family = "wasm"))]
        rows.extend(other_devices(&home));
        rows.push(button("lock", "Log out", "The notes ask for the password again.", "Log out"));
    } else {
        rows.push(button("lock", "No account yet", "With one, the app asks for a password when it starts.", "Create an account"));
    }
    let shared = account_folder().is_some_and(|home| login::email(&home).is_some());
    rows.extend((shared && !server).then(|| {
        note(
            "The password locks the app, not the files: anyone who can use your Windows account can open \
             them. It is the same account in all workspaces.",
        )
    }));
    rows.extend((!shared && !server).then(|| {
        note(crate::os::here(
            "The account is only on this PC. The password locks the app, not the files: anyone who \
             can use your Windows account can open them. It is the same account in all workspaces.",
            "The account is only in this browser. The password locks the app, not the notes: anyone who \
             can use this browser can get at them. It is the same account in all workspaces.",
        ))
    }));
    rows
}

fn about() -> Rows {
    let mut rows = crate::update::rows().to_vec();
    rows.extend([
        note(
            "Look after Paseo (Apache 2.0). Icons by Lucide (ISC) and Penwobble (MIT). Fonts: Inter, Plus \
             Jakarta Sans and JetBrains Mono (OFL).",
        ),
        SettingRow { kind: SettingKind::Slint, ..Default::default() },
    ]);
    rows
}
