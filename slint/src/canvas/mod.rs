//! The whiteboard on the screen: connects ui/board.slint with `notes_model::canvas`.
//! draw.rs turns items into pixels, tiles.rs decides which part is painted when.

pub mod draw;
mod gear;
mod tiles;

use crate::os::OnDisk;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::os::Instant;

use notes_model::canvas::nodes::{self, Spot};
use notes_model::canvas::path::text_area;
use notes_model::canvas::{
    Align, Ask, Board, Body, Canvas, Color, Dash, Form, Id, Keys, NODE_TEXT, Note, Point, Rect, Tool, View, hooks,
    links, pt,
};
use notes_model::canvas::mindmap::Colors;
use notes_model::address;
use notes_model::clip::blocks_from_json;
use slint::{ComponentHandle, Model, ModelRc, Timer, VecModel};

use crate::clipboard::{self, Clip};
use crate::shell::Shell;
use crate::ui::{App, BoardField, BoardMark, BoardOffer, BoardPath, BoardPick, Host, Theme, Whiteboard};
use crate::workspace::settings;
use crate::{Source, media};
use draw::{Artist, NOTE_PAD, NOTE_SIZE, Palette, Picture, Rgba};
use tiles::{Done, Lifted, Tiles};

/// The name of the view in views.slint and of the page's kind in its file.
const VIEW: &str = "whiteboard";
/// Where the interface has the number of a colour: another one each time.
const ANY: i32 = 11;
/// The mouse can report more often than any screen shows.
const MOVES: Duration = Duration::from_millis(4);

pub struct Stage {
    pub board: Board,
    pub artist: Rc<RefCell<Artist>>,
    page: u32,
    tiles: Tiles,
    /// Where the user was on each page.
    views: HashMap<u32, View>,
    dpr: f32,
    /// The view of a page that has not been seen yet waits for the size of the window.
    new_view: bool,
    /// The view that shows the whole board, as long as the user has not moved it: then it follows
    /// the size of the window, which is still small when the program starts.
    whole: Option<View>,
    paths: Rc<VecModel<BoardPath>>,
    /// The text that is open in the field.
    writing: Option<Id>,
    /// Which text of it, if it is a node.
    writing_spot: Spot,
    /// What was typed into the open list, and which list the screen shows.
    sought: String,
    asked: Option<Ask>,
    /// The last change of the board that a save was planned for.
    saved: u64,
    /// Where lines cross, and the page and the change of the board that this was looked up for.
    crossings: Vec<links::Crossing>,
    crossed: Option<(u32, u64)>,
    marks: Rc<VecModel<BoardMark>>,
    ports: Rc<VecModel<BoardMark>>,
    /// The dots behind the board, and what they were painted for.
    dots: Option<(f32, f32, f32, f32, Rgba)>,
}

thread_local! {
    static STAGE: RefCell<Option<Stage>> = const { RefCell::new(None) };
    /// The last place of the mouse, if the board does not know it yet.
    static MOVE: RefCell<(Option<(Point, Keys)>, Option<Instant>)> = const { RefCell::new((None, None)) };
    /// `refresh` will run again anyway.
    static SOON: Cell<bool> = const { Cell::new(false) };
}

pub fn connect(app: &App) {
    let ui = app.global::<Whiteboard>();
    ui.on_resized(|w, h| {
        if w > 0.0 && h > 0.0 {
            with_board(|stage, canvas| {
                stage.board.size = (w, h);
                if std::mem::take(&mut stage.new_view) || stage.whole == Some(stage.board.view) {
                    stage.show_whole(canvas);
                }
            });
        }
    });
    ui.on_press(|x, y, shift, control, alt, middle| {
        flush();
        with_board(|stage, canvas| {
            let held = stage.board.space;
            stage.board.space |= middle;
            stage.board.press(canvas, pt(x, y), Keys { shift, control, alt });
            if stage.board.editing.is_some() {
                // The second click of two: the field gets its focus back.
                stage.writing = None;
            }
            stage.board.space = held;
        });
    });
    ui.on_moved(|x, y, shift, control, alt| {
        let wait = MOVE.with_borrow_mut(|(place, last)| {
            let waits = place.is_some();
            *place = Some((pt(x, y), Keys { shift, control, alt }));
            let since = last.map_or(MOVES, |last| last.elapsed());
            if waits { None } else { Some(MOVES.saturating_sub(since)) }
        });
        match wait {
            None => {}
            Some(Duration::ZERO) => flush(),
            Some(wait) => Timer::single_shot(wait, flush),
        }
    });
    ui.on_released(|| {
        flush();
        with_board(|stage, canvas| stage.board.release(canvas));
    });
    ui.on_double_press(|x, y| {
        let url = with_board(|stage, canvas| {
            let at = stage.board.view.to_board(pt(x, y));
            let on = stage.board.item_at(canvas, at).and_then(|id| canvas.get(id)).cloned();
            if let Some(Body::Link(link)) = on.as_ref().map(|item| &item.body) {
                return address(&link.url);
            }
            stage.board.double_press(canvas, pt(x, y));
            None
        });
        if let Some(url) = url.flatten() {
            crate::os::thread::spawn(move || media::open_address(&url));
        }
    });
    ui.on_wheel(|dx, dy, x, y, control, shift| {
        with_board(|stage, _| {
            let board = &mut stage.board;
            if control {
                board.zoom_at(board.view.zoom * (dy / 300.0).exp(), pt(x, y));
            } else if shift && dx == 0.0 {
                board.pan(pt(dy, 0.0));
            } else {
                board.pan(pt(dx, dy));
            }
        });
    });
    ui.on_key(|text, control, shift, alt| key(&text, Keys { shift, control, alt }));
    ui.on_space(|down| {
        with_board(|stage, _| stage.board.space = down);
    });
    ui.on_typed(|text| {
        with_board(|stage, canvas| stage.board.typed(canvas, &text));
    });
    ui.on_field_key(|name, shift| {
        with_board(|stage, canvas| stage.board.key_in_text(canvas, &name, shift)).unwrap_or(false)
    });
    ui.on_finish_text(|| {
        with_board(|stage, canvas| stage.board.finish_text(canvas));
    });
    ui.on_command(|name| {
        with_board(|stage, canvas| stage.board.command(canvas, &name));
    });
    ui.on_look(|name, value| {
        with_board(|stage, canvas| stage.board.set_look(canvas, &name, &value));
        keep_colors();
    });
    ui.on_set_tool(|name| {
        let tool = TOOLS.iter().find(|(_, known)| name == *known).map_or(Tool::Select, |t| t.0);
        with_board(|stage, canvas| stage.board.set_tool(canvas, tool));
    });
    ui.on_join(|index| {
        with_board(|stage, canvas| {
            if let Some(crossing) = stage.crossings.get(index.max(0) as usize).cloned() {
                stage.board.add_knot(canvas, &crossing);
            }
        });
    });
    ui.on_offer(|name| {
        with_board(|stage, canvas| stage.board.answer(canvas, (!name.is_empty()).then_some(name.as_str())));
    });
    ui.on_seek_offer(|text| {
        crate::with_app(|app| {
            with_board(|stage, canvas| {
                stage.sought = text.to_string();
                stage.fill_offers(&app.global(), canvas);
            });
        });
    });
    ui.on_add_picture(|| {
        media::chosen(true, |path| {
            let _ = slint::invoke_from_event_loop(|| add_pictures(|| Some(vec![Source::File(path)])));
        });
    });
    ui.on_cut_copy_paste(|name| match name.as_str() {
        "paste" => paste(),
        name => {
            copy(name == "cut");
        }
    });
}

const TOOLS: [(Tool, &str); 15] = [
    (Tool::Select, "select"),
    (Tool::Hand, "hand"),
    (Tool::Shape(Form::Rect), "rect"),
    (Tool::Shape(Form::Rounded), "rounded"),
    (Tool::Shape(Form::Ellipse), "ellipse"),
    (Tool::Shape(Form::Diamond), "diamond"),
    (Tool::Shape(Form::Triangle), "triangle"),
    (Tool::Pen, "pen"),
    (Tool::Marker, "marker"),
    (Tool::Eraser, "eraser"),
    (Tool::Text, "text"),
    (Tool::Note, "note"),
    (Tool::Connector, "connector"),
    (Tool::Frame, "frame"),
    (Tool::MindMap, "mindmap"),
];

// ---- the switch between page and whiteboard ----

/// Another page is on the screen, or this one came back.
pub fn page_shown(app: &App, shell: &mut Shell) {
    let is_board = shell.editor.doc().is_board_page();
    leave(shell);
    let on = is_board && shell.editor.board().is_some();
    show(app, shell, on);
}

/// Closes an open text and remembers the view of the page before.
fn leave(shell: &mut Shell) {
    STAGE.with_borrow_mut(|stage| {
        let Some(stage) = stage else { return };
        stage.views.insert(stage.page, stage.board.view);
        let page = stage.page;
        let mut changed = false;
        if let Some(canvas) = shell.editor.board_of(page) {
            let before = canvas.rev();
            stage.board.cancel(canvas);
            stage.board.finish_text(canvas);
            changed = canvas.rev() != before || canvas.rev() != stage.saved;
            stage.saved = canvas.rev();
        }
        if changed {
            shell.editor.mark_edited(page);
        }
    });
}

fn show(app: &App, shell: &mut Shell, on: bool) {
    let host = app.global::<Host>();
    if !on {
        if host.get_view() == VIEW {
            host.set_view("".into());
        }
        return;
    }
    let Some((page, canvas)) = shell.editor.board() else { return };
    STAGE.with_borrow_mut(|stage| {
        let stage = stage.get_or_insert_with(|| Stage::new(app));
        stage.enter(page, canvas);
    });
    // Not the name of a list that was here before.
    host.set_view_title("".into());
    host.set_view(VIEW.into());
    // The shell is busy here.
    refresh_soon(Duration::ZERO);
}

// ---- input ----

/// Runs `f` on the whiteboard of the open page and shows what came of it, if the board is on the
/// screen. `None` if the page cannot be edited. Must not be called while the shell or another
/// board is in use.
/// The colours of mind maps, the pen and the highlighter, as the settings have them.
fn choose_colors(board: &mut Board) {
    let kept = |name| settings::get(|settings| settings.text(name, ""));
    let looks = &mut board.defaults;
    looks.map = kept("map-colors");
    for (i, name) in ["pen-color", "marker-color"].into_iter().enumerate() {
        let color = kept(name);
        looks.any_ink[i] = color == "random";
        let ink = if i == 0 { &mut looks.pen } else { &mut looks.marker };
        ink.0 = Color::from_name(&color).filter(|color| *color != Color::NONE).unwrap_or(ink.0);
    }
}

/// They were changed in the settings.
pub fn colors_changed() {
    with_board(|stage, _| choose_colors(&mut stage.board));
}

/// They were changed on the whiteboard: the next start has them too.
fn keep_colors() {
    let looks = with_board(|stage, _| stage.board.defaults.clone());
    let Some(looks) = looks else { return };
    let ink = |any: bool, color: Color| if any { "random" } else { color.name() };
    settings::set("map-colors", looks.map.as_str());
    settings::set("pen-color", ink(looks.any_ink[0], looks.pen.0));
    settings::set("marker-color", ink(looks.any_ink[1], looks.marker.0));
}

pub fn with_board<R>(f: impl FnOnce(&mut Stage, &mut Canvas) -> R) -> Option<R> {
    let shown = crate::with_app(|app| {
        STAGE.with_borrow_mut(|stage| {
            stage.get_or_insert_with(|| Stage::new(app));
        });
        app.global::<Host>().get_view() == VIEW
    })?;
    let (result, page, edited) = crate::with_shell(|shell| {
        STAGE.with_borrow_mut(|stage| {
            let stage = stage.as_mut()?;
            let (page, canvas) = shell.editor.board()?;
            if page != stage.page {
                stage.enter(page, canvas);
            }
            let result = f(stage, canvas);
            if shown {
                stage.refresh(canvas);
            }
            // While the mouse is still dragging, there is nothing worth saving yet.
            let edited = canvas.rev() != stage.saved && !stage.board.is_busy();
            if edited {
                stage.saved = canvas.rev();
            }
            Some((result, page, edited))
        })
    })
    .flatten()?;
    if edited {
        crate::act(|shell| shell.editor.mark_edited(page));
    }
    crate::next_frame();
    Some(result)
}

/// Tells the board where the mouse is by now.
fn flush() {
    let place = MOVE.with_borrow_mut(|(place, last)| {
        *last = Some(Instant::now());
        place.take()
    });
    if let Some((at, keys)) = place {
        with_board(|stage, canvas| stage.board.moved(canvas, at, keys));
    }
}

fn refresh_soon(wait: Duration) {
    if SOON.replace(true) {
        return;
    }
    Timer::single_shot(wait, || {
        SOON.set(false);
        with_board(|_, _| ());
    });
}

/// The threads have painted something.
fn painted(done: Done) {
    let mut done = Some(done);
    with_board(|stage, _| {
        if let Some(done) = done.take() {
            stage.tiles.finished(done);
        }
    });
    if let Some(done) = done {
        // The whiteboard is not on the screen any more.
        STAGE.with_borrow_mut(|stage| {
            if let Some(stage) = stage {
                stage.tiles.finished(done);
                stage.tiles.clear();
            }
        });
    }
}

/// Our names for keys that Slint writes as special characters.
fn key_name(text: &str, control: bool) -> &str {
    match text {
        // Windows can report Ctrl with [ and ] as these control characters.
        "\u{1b}" if control => "[",
        "\u{1d}" => "]",
        "\u{1b}" => "escape",
        "\n" | "\r" => "enter",
        "\u{8}" | "\u{7f}" => "delete",
        "\t" | "\u{19}" => "tab",
        "\u{f700}" => "up",
        "\u{f701}" => "down",
        "\u{f702}" => "left",
        "\u{f703}" => "right",
        "\u{f705}" => "f2",
        text => text,
    }
}

fn key(text: &str, keys: Keys) -> bool {
    if keys.control && !keys.alt {
        match text.to_lowercase().as_str() {
            "c" => return copy(false),
            "x" => return copy(true),
            "v" => {
                paste();
                return true;
            }
            _ => {}
        }
    }
    let name = key_name(text, keys.control);
    with_board(|stage, canvas| stage.board.key(canvas, name, keys)).unwrap_or(false)
}

/// Text for other programs, and the items for this one.
fn copy(cut: bool) -> bool {
    let copied = with_board(|stage, canvas| {
        let json = stage.board.copy(canvas)?;
        let ids = canvas.with_children(stage.board.selected.iter().copied());
        let mut text = Vec::new();
        for item in canvas.items().filter(|item| ids.contains(&item.id)) {
            match &item.body {
                Body::Note(note) => text.push(notes_model::canvas::edit::note_text(&note.blocks)),
                Body::Link(link) => text.push(link.url.clone()),
                Body::Frame(frame) => text.push(frame.title.clone()),
                Body::Node(node) => text.push(node.words()),
                _ => text.extend(item.text().map(|text| text.as_str().to_string())),
            }
        }
        text.retain(|text| !text.is_empty());
        Some((json, text.join("\n")))
    });
    let Some((json, text)) = copied.flatten() else { return false };
    if !clipboard::write(&text, "", &json) {
        crate::say("Another program is using the clipboard");
        return true;
    }
    if cut {
        with_board(|stage, canvas| stage.board.delete(canvas));
    }
    true
}

fn paste() {
    match clipboard::read(false) {
        Some(Clip::Blocks(json)) if json.starts_with("{\"whiteboard\"") => {
            with_board(|stage, canvas| stage.board.paste(canvas, &json));
        }
        Some(Clip::Blocks(json)) => {
            let mut blocks = blocks_from_json(&json);
            if blocks.is_empty() {
                return;
            }
            notes_model::canvas::edit::name_blocks(&mut blocks);
            with_board(|stage, canvas| {
                let h = (stage.board.measure_note)(&blocks, 400.0);
                let note = Note { blocks, fill: stage.board.defaults.note };
                stage.board.add(canvas, 400.0, h, Body::Note(note));
            });
        }
        Some(Clip::Files(paths)) => add_pictures(move || {
            Some(paths.into_iter().filter(|path| path.is_a_file()).map(Source::File).collect())
        }),
        Some(Clip::Picture(bytes)) => add_pictures(move || Some(vec![Source::Picture(bytes)])),
        Some(Clip::Html(_, text) | Clip::Text(text)) => {
            with_board(|stage, canvas| stage.board.paste(canvas, &text));
        }
        None => {}
    }
}

/// Copies pictures into the notes' folder and puts them on the board. `find` runs on a thread
/// of its own.
fn add_pictures(find: impl FnOnce() -> Option<Vec<Source>> + Send + 'static) {
    let Some(folder) = crate::files() else {
        return crate::say("This session saves nothing, so it cannot keep files");
    };
    crate::os::thread::spawn(move || {
        for source in find().unwrap_or_default() {
            let kept = crate::keep_source(&source, &folder);
            let kept = kept.map(|(kept, read)| {
                let read = read.and_then(|(pixels, size)| {
                    Some((Arc::new(Picture::new(pixels.bytes, pixels.w, pixels.h)?), size))
                });
                (kept, read)
            });
            let _ = slint::invoke_from_event_loop(move || match kept {
                Ok((kept, Some((picture, (w, h))))) => {
                    with_board(|stage, canvas| {
                        stage.artist.borrow_mut().pictures.insert(kept.file.clone(), Some(picture));
                        stage.board.add_picture(canvas, &kept.file, &kept.name, w as f32, h as f32);
                    });
                }
                Ok(_) => crate::say("Only pictures can go on a whiteboard"),
                Err(error) => crate::say(&format!("The file could not be copied: {error}")),
            });
        }
    });
}

fn load_picture(file: String) {
    // The shell is busy when this is asked for.
    Timer::single_shot(Duration::ZERO, move || {
        let path = crate::files().and_then(|folder| media::kept_path(&folder, &file));
        crate::os::thread::spawn(move || {
            let read = path.and_then(|path| media::read_picture(&path));
            let picture = read.and_then(|(pixels, _)| Picture::new(pixels.bytes, pixels.w, pixels.h));
            let Some(picture) = picture.map(Arc::new) else { return };
            let _ = slint::invoke_from_event_loop(move || {
                with_board(|stage, canvas| {
                    for item in canvas.items() {
                        if matches!(&item.body, Body::Picture(picture) if picture.file == file) {
                            stage.tiles.repaint_item(item);
                        }
                    }
                    stage.artist.borrow_mut().pictures.insert(file, Some(picture));
                });
            });
        });
    });
}

// ---- output ----

/// How far apart the dots behind the board are, at 100 %.
const DOTS: f32 = 22.0;

/// A picture of nothing but dots, `gap` apart, with the first in its corner.
fn dots(gap: f32, wide: f32, high: f32, dpr: f32, color: Rgba) -> slint::Image {
    let (w, h) = ((wide * dpr).ceil().max(1.0) as u32, (high * dpr).ceil().max(1.0) as u32);
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    let all = pixels.make_mut_slice();
    all.fill(slint::Rgba8Pixel::new(color[0], color[1], color[2], 0));
    let (gap, radius) = (gap * dpr, 1.1 * dpr);
    let reach = radius.ceil() as i32 + 1;
    for down in 0..=(h as f32 / gap) as i32 {
        for across in 0..=(w as f32 / gap) as i32 {
            let (cx, cy) = (across as f32 * gap, down as f32 * gap);
            for y in (cy as i32 - reach).max(0)..(cy as i32 + reach + 1).min(h as i32) {
                for x in (cx as i32 - reach).max(0)..(cx as i32 + reach + 1).min(w as i32) {
                    let away = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                    let cover = (radius + 0.5 - away).clamp(0.0, 1.0);
                    if cover > 0.0 {
                        all[(y as u32 * w + x as u32) as usize].a = (cover * 92.0) as u8;
                    }
                }
            }
        }
    }
    slint::Image::from_rgba8(pixels)
}

fn rgba(color: slint::Color) -> Rgba {
    [color.red(), color.green(), color.blue(), color.alpha()]
}

pub fn palette(app: &App) -> Palette {
    let theme = app.global::<Theme>();
    Palette {
        paper: rgba(theme.get_page()),
        ink: rgba(theme.get_text()),
        muted: rgba(theme.get_muted()),
        card: rgba(theme.get_popover()),
        border: rgba(theme.get_border_strong()),
        tints: [
            rgba(theme.get_tint_1()),
            rgba(theme.get_tint_2()),
            rgba(theme.get_tint_3()),
            rgba(theme.get_tint_4()),
            rgba(theme.get_tint_5()),
            rgba(theme.get_tint_6()),
            rgba(theme.get_tint_7()),
            rgba(theme.get_tint_8()),
        ],
    }
}

fn slint_color(color: Rgba) -> slint::Color {
    slint::Color::from_argb_u8(color[3], color[0], color[1], color[2])
}

impl Stage {
    fn show_whole(&mut self, canvas: &Canvas) {
        self.board.show_all(canvas);
        self.whole = Some(self.board.view);
    }

    /// Turns to the board of another page.
    fn enter(&mut self, page: u32, canvas: &mut Canvas) {
        self.board.reset();
        self.page = page;
        self.saved = canvas.rev();
        self.writing = None;
        self.tiles.clear();
        self.whole = None;
        match self.views.get(&page) {
            Some(view) => self.board.view = *view,
            None if self.board.size.0 > 1.0 => self.show_whole(canvas),
            None => self.new_view = true,
        }
    }

    fn new(app: &App) -> Stage {
        let artist = Rc::new(RefCell::new(Artist::new(palette(app))));
        let (one, two) = (artist.clone(), artist.clone());
        let mut board = Board::default();
        board.measure =
            Box::new(move |text, look, width| one.borrow_mut().measure(text, look, width));
        board.measure_note =
            Box::new(move |blocks, width| two.borrow_mut().note_height(blocks, width));
        choose_colors(&mut board);
        let stage = Stage {
            board,
            artist,
            page: 0,
            tiles: Tiles::new(),
            views: HashMap::new(),
            dpr: 1.0,
            new_view: false,
            whole: None,
            paths: Rc::default(),
            writing: None,
            writing_spot: Spot::Title,
            sought: String::new(),
            asked: None,
            saved: 0,
            crossings: Vec::new(),
            crossed: None,
            marks: Rc::default(),
            ports: Rc::new(VecModel::from(vec![BoardMark::default(); 4])),
            dots: None,
        };
        let ui = app.global::<Whiteboard>();
        ui.set_tiles(stage.tiles.model());
        ui.set_lifted(stage.tiles.layer_model());
        ui.set_paths(ModelRc::from(stage.paths.clone()));
        ui.set_crossings(ModelRc::from(stage.marks.clone()));
        ui.set_ports(ModelRc::from(stage.ports.clone()));
        stage
    }

    /// Brings the screen up to date. Cheap if nothing changed.
    fn refresh(&mut self, canvas: &mut Canvas) {
        crate::with_app(|app| {
            let ui = app.global::<Whiteboard>();
            self.dpr = app.window().scale_factor();
            let palette = palette(app);
            if self.artist.borrow().palette != palette {
                self.artist.borrow_mut().palette = palette;
                self.tiles.repaint();
            }
            self.show_field(&ui, canvas);
            self.paint(canvas);
            let view = self.board.view;
            let (at, stretch) = self.tiles.place(view);
            ui.set_tiles_x(at.x);
            ui.set_tiles_y(at.y);
            ui.set_tiles_scale(stretch);
            self.tiles.show_layers(view);
            self.show_paths(canvas);
            self.show_frame(&ui, canvas);
            self.show_dots(&ui);
            self.show_ports(&ui, canvas);
            self.show_crossings(&ui, canvas);

            let tool = TOOLS.iter().find(|(tool, _)| *tool == self.board.tool);
            ui.set_tool(tool.map_or("select", |tool| tool.1).into());
            ui.set_cursor(self.board.cursor(canvas).into());
            ui.set_zoom((view.zoom * 100.0).round() as i32);
            ui.set_empty(canvas.len() == 0);
            let marker = self.board.tool == Tool::Marker;
            let (color, width) = self.board.ink(marker);
            ui.set_pen_color(if self.board.defaults.any_ink[usize::from(marker)] { ANY } else { color.0.into() });
            self.show_offers(&ui, canvas);
            ui.set_pen_width(width);
            crate::boards::seen(&app.global(), self.board.visible(), canvas.rev());
        });
    }

    /// The dots behind everything. They are painted anew for another zoom or window; moving the
    /// view only moves the picture.
    fn show_dots(&mut self, ui: &Whiteboard) {
        let view = self.board.view;
        let mut gap = DOTS * view.zoom;
        while gap < 14.0 {
            gap *= 2.0;
        }
        while gap > 44.0 {
            gap /= 2.0;
        }
        let (w, h) = self.board.size;
        let color = self.artist.borrow().palette.muted;
        let now = (gap, w, h, self.dpr, color);
        if self.dots != Some(now) {
            self.dots = Some(now);
            let (wide, high) = (w + gap, h + gap);
            ui.set_dots(dots(gap, wide, high, self.dpr, color));
            ui.set_dots_w((wide * self.dpr).ceil() / self.dpr);
            ui.set_dots_h((high * self.dpr).ceil() / self.dpr);
        }
        // On whole pixels, so that the dots stay sharp.
        let place = |at: f32| {
            let off = (-at * view.zoom).rem_euclid(gap) - gap;
            (off * self.dpr).round() / self.dpr
        };
        ui.set_dots_x(place(view.at.x));
        ui.set_dots_y(place(view.at.y));
    }

    /// The list of nodes to add, or of the options of a line in a node.
    fn show_offers(&mut self, ui: &Whiteboard, canvas: &Canvas) {
        let ask = self.board.ask;
        let Some(place) = self.board.ask_place(canvas) else {
            self.asked = None;
            ui.set_offers_shown(false);
            return;
        };
        let new = self.asked != ask;
        if new {
            self.asked = ask;
            self.sought.clear();
            self.fill_offers(ui, canvas);
        }
        let view = self.board.view;
        let at = view.to_screen(pt(place.x, place.y));
        ui.set_offers_x(at.x);
        ui.set_offers_y(at.y);
        ui.set_offers_under(place.h * view.zoom);
        ui.set_offers_search(matches!(ask, Some(Ask::Add { .. })));
        if new {
            // The keyboard goes into the list, also if it is still there from another one.
            ui.set_offers_count(ui.get_offers_count() + 1);
        }
        ui.set_offers_shown(true);
    }

    fn fill_offers(&self, ui: &Whiteboard, canvas: &Canvas) {
        let sought = self.sought.trim().to_lowercase();
        let mut rows: Vec<BoardOffer> = Vec::new();
        for offer in self.board.offers(canvas) {
            let fits = |text: &str| text.to_lowercase().contains(&sought);
            if !fits(offer.label) && !fits(offer.about) && !fits(offer.group) {
                continue;
            }
            let heads = !offer.group.is_empty() && rows.last().is_none_or(|last| last.group != offer.group);
            let above = rows.last().map_or(0, |last| last.above) + i32::from(heads);
            rows.push(BoardOffer {
                name: offer.name.into(),
                label: offer.label.into(),
                about: offer.about.into(),
                heads,
                above,
                group: offer.group.into(),
                color: offer.color.0.into(),
                chosen: offer.chosen,
            });
        }
        ui.set_offers(ModelRc::new(VecModel::from(rows)));
    }

    /// The four dots of the box under the mouse, to pull a line from.
    fn show_ports(&self, ui: &Whiteboard, canvas: &Canvas) {
        let ports = self.board.ports(canvas);
        ui.set_ports_shown(ports.is_some());
        // They fade out where they were.
        let Some(ports) = ports else { return };
        for (i, at) in ports.at.iter().enumerate() {
            let mark = BoardMark { x: at.x, y: at.y, hot: ports.hot == Some(i), side: i as i32 };
            if self.ports.row_data(i).as_ref() != Some(&mark) {
                self.ports.set_row_data(i, mark);
            }
        }
    }

    fn show_crossings(&mut self, ui: &Whiteboard, canvas: &Canvas) {
        let offered = self.board.offers_crossings();
        ui.set_crossings_shown(offered);
        if !offered {
            return;
        }
        let now = Some((self.page, canvas.rev()));
        if self.crossed != now {
            self.crossed = now;
            self.crossings = links::crossings(canvas);
        }
        let view = self.board.view;
        let mark = |crossing: &links::Crossing| {
            let at = view.to_screen(crossing.at);
            BoardMark { x: at.x, y: at.y, hot: false, side: crossing.lines.len() as i32 }
        };
        while self.marks.row_count() > self.crossings.len() {
            self.marks.remove(self.marks.row_count() - 1);
        }
        for (i, crossing) in self.crossings.iter().enumerate() {
            let mark = mark(crossing);
            if i >= self.marks.row_count() {
                self.marks.push(mark);
            } else if self.marks.row_data(i).as_ref() != Some(&mark) {
                self.marks.set_row_data(i, mark);
            }
        }
    }

    fn paint(&mut self, canvas: &mut Canvas) {
        let visible = self.board.visible();
        // Pictures that came near the screen.
        for item in canvas.items() {
            if let Body::Picture(picture) = &item.body
                && item.covers().touches(&visible)
                && !self.artist.borrow().pictures.contains_key(&picture.file)
            {
                self.artist.borrow_mut().pictures.insert(picture.file.clone(), None);
                load_picture(picture.file.clone());
            }
        }
        let mut lifted = Lifted::default();
        if self.board.is_busy() && canvas.is_open() {
            lifted.all = canvas.touched().into_iter().filter(|id| canvas.get(*id).is_some()).collect();
            if let Some((ids, by)) = self.board.moving() {
                let whole = |id: &&_| {
                    canvas.get(**id).is_some_and(|item| {
                        !matches!(item.body, Body::Connector(_) | Body::MindMap(_))
                            && item.node.is_null()
                    })
                };
                lifted.rigid = ids.iter().filter(whole).copied().collect();
                lifted.rigid.retain(|id| lifted.all.contains(id));
                lifted.by = by;
            }
        }
        self.tiles.trim(visible);
        let mut artist = self.artist.borrow_mut();
        let (view, writing) = (self.board.view, self.writing);
        let more =
            self.tiles.update(canvas, &mut artist, view, visible, self.dpr, lifted, writing, painted);
        if more {
            refresh_soon(Duration::from_millis(1));
        }
    }

    fn show_paths(&self, canvas: &Canvas) {
        let view = self.board.view;
        let palette = self.artist.borrow().palette.clone();
        let rows: Vec<BoardPath> = self
            .board
            .overlay(canvas)
            .into_iter()
            .map(|over| {
                let color = |color: Color, alpha: u8| {
                    let mut color = palette.strong(color);
                    color[3] = color[3].min(alpha);
                    slint_color(color)
                };
                BoardPath {
                    commands: over.path.map(|p| view.to_screen(p)).commands().into(),
                    stroke: color(over.stroke, if over.see_through && over.scaled { 90 } else { 255 }),
                    fill: color(over.fill, if over.see_through { 30 } else { 255 }),
                    width: if over.scaled { over.width * view.zoom } else { over.width },
                }
            })
            .collect();
        while self.paths.row_count() > rows.len() {
            self.paths.remove(self.paths.row_count() - 1);
        }
        for (i, row) in rows.into_iter().enumerate() {
            if i >= self.paths.row_count() {
                self.paths.push(row);
            } else if self.paths.row_data(i).as_ref() != Some(&row) {
                self.paths.set_row_data(i, row);
            }
        }
    }

    fn show_frame(&self, ui: &Whiteboard, canvas: &Canvas) {
        let board = &self.board;
        let frame = board.frame(canvas).filter(|_| board.editing.is_none());
        ui.set_frame_shown(frame.is_some());
        let (corners, sides) = board.handles(canvas);
        ui.set_corners(corners);
        ui.set_sides(sides);
        let Some((rect, turn)) = frame else {
            ui.set_bar_shown(false);
            ui.set_pick(BoardPick::default());
            return;
        };
        let at = board.view.to_screen(pt(rect.x, rect.y));
        let (w, h) = (rect.w * board.view.zoom, rect.h * board.view.zoom);
        ui.set_frame_x(at.x);
        ui.set_frame_y(at.y);
        ui.set_frame_w(w);
        ui.set_frame_h(h);
        ui.set_frame_turn(turn);

        let turned = Rect::new(at.x, at.y, w, h).turned(turn);
        ui.set_bar_shown(!board.is_busy() && board.tool == Tool::Select);
        ui.set_bar_x(turned.center().x);
        // Above, or below if there is no room, but always on the screen.
        let above = turned.y - 88.0;
        let y = if above > 8.0 { above } else { turned.bottom() + 16.0 };
        ui.set_bar_y(y.clamp(8.0, (board.size.1 - 150.0).max(8.0)));
        ui.set_pick(self.pick(canvas));
    }

    /// What the bar above the selection offers: whatever at least one item has.
    fn pick(&self, canvas: &Canvas) -> BoardPick {
        let mut pick =
            BoardPick { count: self.board.selected.len() as i32, ..BoardPick::default() };
        let map = self.board.selected_map(canvas);
        pick.map = map.is_some();
        pick.map_alone = self.board.defaults.alone;
        if let Some(Body::MindMap(map)) = map.and_then(|map| canvas.get(map)).map(|item| &item.body) {
            pick.map_color = match Colors::from_name(&map.colors) {
                Colors::One(color) => color.0.into(),
                _ => ANY,
            };
        }
        let one = |id: &Id| canvas.get(*id).is_some_and(|item| matches!(item.body, Body::Note(_)));
        pick.note = pick.count == 1 && self.board.selected.iter().all(one);
        for id in &self.board.selected {
            let Some(item) = canvas.get(*id) else { continue };
            pick.locked |= item.locked;
            let (mut fill, mut line, mut look) = (None, None, None);
            match &item.body {
                Body::Shape(shape) => {
                    pick.form = true;
                    (fill, line, look) = (Some(shape.fill), Some(shape.line), Some(shape.look));
                }
                Body::Connector(connector) => {
                    pick.connector = true;
                    (line, look) = (Some(connector.line), Some(connector.look));
                }
                Body::Pen(pen) => {
                    let dash = Dash::Solid;
                    line = Some(notes_model::canvas::Line { color: pen.color, width: pen.width, dash });
                }
                Body::Text(free) => look = Some(free.look),
                Body::Note(note) => fill = Some(note.fill),
                Body::Frame(frame) => fill = Some(frame.fill),
                Body::Node(node) => {
                    pick.node = true;
                    fill = Some(node.color);
                }
                Body::Group(_) => pick.group = true,
                _ => {}
            }
            if let Some(color) = fill {
                pick.fill = true;
                pick.fill_color = color.0.into();
            }
            if let Some(line) = line {
                pick.line = true;
                pick.line_color = if line.dash == Dash::None { 0 } else { line.color.0.into() };
                pick.line_width = line.width;
                pick.dashed = line.dash == Dash::Dashed;
            }
            if let Some(look) = look {
                pick.text = true;
                pick.text_color = look.color.0.into();
            }
        }
        pick
    }

    /// The field for writing lies exactly over the text it stands for.
    fn show_field(&mut self, ui: &Whiteboard, canvas: &Canvas) {
        let editing = self.board.editing;
        let spot = self.board.editing_spot;
        if editing != self.writing || editing.is_some() && spot != self.writing_spot {
            for id in [editing, self.writing].into_iter().flatten() {
                if let Some(item) = canvas.get(id) {
                    self.tiles.repaint_item(item);
                }
            }
            self.writing = editing;
            self.writing_spot = spot;
            self.artist.borrow_mut().writing = spot;
            ui.set_field_text(self.board.edited_text(canvas).unwrap_or_default().into());
            // The field may still be there from another item.
            ui.set_field_count(ui.get_field_count() + 1);
        }
        let Some(item) = editing.and_then(|id| canvas.get(id)) else {
            ui.set_writing(false);
            return;
        };
        let zoom = self.board.view.zoom;
        let palette = self.artist.borrow().palette.clone();
        let (mut size, mut ink, mut align) = (NOTE_SIZE, palette.ink, Align::Left);
        let (mut middle, mut wraps) = (false, true);
        let area = match &item.body {
            Body::Shape(shape) => {
                (size, align, middle) = (shape.look.size, shape.look.align, true);
                ink = palette.strong(shape.look.color);
                text_area(shape.form, item.rect)
            }
            Body::Text(free) => {
                (size, align, wraps) = (free.look.size, free.look.align, free.wraps);
                ink = palette.strong(free.look.color);
                item.rect
            }
            Body::Connector(line) => {
                (size, align, middle, wraps) = (line.look.size, Align::Center, true, false);
                ink = palette.strong(line.look.color);
                self.board.label_place(canvas, item.id).unwrap_or(item.rect)
            }
            Body::Frame(_) => {
                (size, wraps, ink) = (14.0, false, palette.muted);
                Rect::new(item.rect.x, item.rect.y - hooks::TITLE + 2.0, item.rect.w.max(120.0), 20.0)
            }
            Body::Node(node) => {
                size = NODE_TEXT;
                let places = nodes::places(node, item.rect.w, item.rect.h);
                let place = |row: usize| places.iter().find(|(i, _)| *i == row).map(|(_, place)| *place);
                let area = match spot {
                    Spot::Row(row) => place(row).map(|place| {
                        let row = &node.rows()[row];
                        middle = row.field != nodes::Field::Long;
                        wraps = !middle;
                        if row.field == nodes::Field::Number {
                            align = Align::Right;
                        }
                        nodes::text_area(row, place)
                    }),
                    _ => None,
                };
                let area = area.unwrap_or_else(|| {
                    (middle, wraps) = (true, false);
                    nodes::title_area(item.rect.w)
                });
                area.moved(pt(item.rect.x, item.rect.y))
            }
            _ => {
                let inside = item.rect.grown(-NOTE_PAD);
                Rect { w: inside.w.max(20.0), h: inside.h.max(20.0), ..inside }
            }
        };
        // Turns around its own middle, which has to be where the item's turning puts it.
        let center = area.center().turned(item.rect.center(), item.turn);
        let at = self.board.view.to_screen(center);
        let (w, h) = (area.w * zoom, area.h * zoom);
        ui.set_field(BoardField {
            x: at.x - w / 2.0,
            y: at.y - h / 2.0,
            w,
            h,
            turn: item.turn,
            size: size * zoom,
            ink: slint_color(ink),
            align: match align {
                Align::Left => 0,
                Align::Center => 1,
                Align::Right => 2,
            },
            middle,
            wraps,
        });
        ui.set_writing(true);
    }
}
