//! Equations, diagrams, code options, link cards, media files and the PDF viewer.
//!
//! The crate notes-render draws on threads of its own. This side says what is needed for the
//! blocks on the screen, keeps the finished pictures, and works out what a block shows meanwhile:
//! the last picture that was good, or the source text.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Once;
use std::time::Duration;

use crate::os::Instant;

use notes_model::boardpage::board_card;
use notes_model::cards::{FileKind, Service, card, file_kind};
use notes_model::highlight::Language;
use notes_model::{ATOM, Block, Kind, Pos, Text, math_of};
use notes_render::pdf::{News, Reader, Wanted};
use notes_render::{Order, Picture, Studio, What};
use serde_json::{Value, json};
use slint::platform::Key;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use super::{AskFor, Editor, MenuKind, Request, file_size};
use crate::icon;
use crate::layout::{CONTENTS_LINE, Laid, palette};
use crate::menu::{self, Entry};
use crate::ui::{BlockView, Frag, PdfPage, PdfView, Pic};

/// Pictures nobody looks at any more go when all of them take more than this.
const MOST_BYTES: usize = 96 * 1024 * 1024;
const PDF_HIGH: f32 = 600.0;
const PDF_BAR: f32 = 40.0;
const PDF_GAP: f32 = 12.0;
const PDF_SIDE: f32 = 20.0;
/// After the page was scrolled for the last time, a viewer under the pointer waits this long
/// before it takes the wheel.
const LATCH: Duration = Duration::from_millis(350);


// ---- what a block looks like ----

pub enum Shown {
    Picture(Image),
    /// The LaTeX itself, and whether something is wrong with it.
    Source(String, bool),
}

/// An equation in a line of text. Logical pixels.
pub struct Math {
    /// Where its letter is in the text.
    pub at: usize,
    pub wide: f32,
    /// Over and under the line that letters stand on.
    pub above: f32,
    pub below: f32,
    pub baseline: f32,
    /// Between the letter's edge and the picture.
    pub space: f32,
    pub pic_wide: f32,
    pub pic_high: f32,
    pub shown: Shown,
}

impl Math {
    /// The size of a dash in Inter that reaches further up than down by the right amount: its
    /// line height is spread evenly around the middle between its ascent and descent.
    pub fn letter_size(&self) -> f32 {
        ((self.above - self.below) / (0.96875 - 0.24121)).max(1.0)
    }
}

pub enum Art {
    Picture { image: Image, wide: f32, high: f32 },
    Note { text: String, wrong: bool },
}

/// How the layout should build a block just now.
pub struct Form {
    /// Another number whenever the same text has to be laid out in another way.
    pub key: usize,
    pub source: bool,
    pub wrap: bool,
    pub numbers: bool,
    pub shift: f32,
    pub math: Vec<Math>,
    /// Below the source, or in its place.
    pub art: Option<Art>,
    /// The lines of a table of contents: how far in, and the text.
    pub rows: Vec<(u8, String)>,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            key: 0,
            source: true,
            wrap: true,
            numbers: false,
            shift: 0.0,
            math: Vec::new(),
            art: None,
            rows: Vec::new(),
        }
    }
}

impl Form {
    fn art_size(&self, width: f32) -> Option<(f32, f32)> {
        let Some(Art::Picture { wide, high, .. }) = &self.art else { return None };
        let fit = ((width - 24.0) / wide).min(1.0);
        Some((wide * fit, high * fit))
    }

    pub fn place_rows(&self, width: f32, frags: &mut Vec<Frag>) {
        for (i, (depth, text)) in self.rows.iter().enumerate() {
            let x = f32::from(*depth) * 22.0;
            let most = ((width - x) / 7.2).max(8.0) as usize;
            let text = match text.char_indices().nth(most) {
                Some((end, _)) => format!("{}…", &text[..end]),
                None => text.clone(),
            };
            frags.push(Frag {
                x,
                y: i as f32 * CONTENTS_LINE + 3.0,
                w: width - x,
                h: 22.0,
                text: text.into(),
                size: 14.0,
                weight: 400,
                italic: false,
                mono: false,
                head: false,
                ink: palette().muted,
            });
        }
    }

    pub fn art_height(&self, width: f32) -> f32 {
        match &self.art {
            None => 0.0,
            Some(Art::Note { .. }) => 32.0,
            Some(Art::Picture { .. }) => self.art_size(width).map_or(0.0, |size| size.1) + 12.0,
        }
    }

    pub fn place_art(
        &self,
        width: f32,
        y: f32,
        snap: impl Fn(f32) -> f32,
        pics: &mut Vec<Pic>,
        frags: &mut Vec<Frag>,
    ) {
        match &self.art {
            None => {}
            Some(Art::Picture { image, .. }) => {
                let (w, h) = self.art_size(width).unwrap_or_default();
                let x = snap((width - w) / 2.0);
                pics.push(Pic { x, y, w, h, image: image.clone() });
            }
            Some(Art::Note { text, wrong }) => {
                let most = ((width - 28.0) / 6.6).max(8.0) as usize;
                let text = match text.char_indices().nth(most) {
                    Some((end, _)) => format!("{}...", &text[..end]),
                    None => text.clone(),
                };
                frags.push(Frag {
                    x: 14.0,
                    y: y + 4.0,
                    w: width - 20.0,
                    h: 20.0,
                    text: text.into(),
                    size: 13.0,
                    weight: 400,
                    italic: false,
                    mono: false,
                    head: false,
                    ink: if *wrong { palette().tints[1] } else { palette().muted },
                });
            }
        }
    }
}

/// Whether a file block shows the pages of its PDF.
fn shows_pdf(block: &Block) -> bool {
    block.kind == Kind::File
        && block.data_str("view") != "card"
        && file_kind(block.data_str("file")) == FileKind::Pdf
}

pub fn file_height(block: &Block) -> f32 {
    if !shows_pdf(block) {
        return 46.0;
    }
    let high = block.data.get("h").and_then(Value::as_f64).unwrap_or(f64::from(PDF_HIGH));
    (high as f32).clamp(240.0, 2000.0)
}

/// What can be drawn from code in this language.
fn preview(block: &Block) -> Option<What> {
    match Language::from_name(block.data_str("lang")) {
        Language::Mermaid => Some(What::Mermaid),
        Language::Latex => Some(What::Equation),
        _ => None,
    }
}

fn is_on(block: &Block, key: &str) -> bool {
    // All of these are on until someone turns them off.
    block.data.get(key).and_then(Value::as_bool).unwrap_or(true)
}

// ---- the pictures ----

#[derive(Clone)]
struct Shot {
    image: Image,
    wide: f32,
    high: f32,
    baseline: f32,
}

#[derive(Clone)]
enum Drawn {
    Waiting,
    Ready(Shot),
    Wrong(String),
}

struct Kept {
    drawn: Drawn,
    bytes: usize,
    /// When it was last on the screen, in `Rich::clock`.
    used: u64,
}

pub struct Rich {
    studio: Option<Studio>,
    kept: HashMap<Order, Kept>,
    /// The last order of each block that gave a picture.
    last: HashMap<u32, Order>,
    clock: u64,
    /// Goes up with every finished picture.
    epoch: usize,
    dark: bool,
    /// Code without line wrap: how far each block is scrolled sideways.
    shifts: HashMap<u32, f32>,
    viewers: HashMap<u32, Viewer>,
    /// Tells the news of an old viewer from those of a new one.
    opened: u64,
    moved: Option<Instant>,
}

impl Default for Rich {
    fn default() -> Self {
        Rich {
            studio: None,
            kept: HashMap::new(),
            last: HashMap::new(),
            clock: 0,
            epoch: 0,
            dark: true,
            shifts: HashMap::new(),
            viewers: HashMap::new(),
            opened: 0,
            moved: None,
        }
    }
}

fn to_image(picture: &Picture) -> Image {
    Image::from_rgba8_premultiplied(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &picture.rgba,
        picture.w,
        picture.h,
    ))
}

fn new_studio() -> Studio {
    static FONTS: Once = Once::new();
    FONTS.call_once(|| {
        notes_render::mermaid::use_fonts(&[
            include_bytes!("../../ui/fonts/Inter-Regular.ttf"),
            include_bytes!("../../ui/fonts/Inter-Bold.ttf"),
        ]);
    });
    Studio::new(|order, result| {
        let _ = slint::invoke_from_event_loop(move || {
            crate::with_editor(|e| e.art_ready(order, result));
        });
    })
}

impl Rich {
    /// Every page counts its blocks from 1, so nothing kept by block may stay.
    pub fn leave_page(&mut self) {
        self.last.clear();
        self.shifts.clear();
        self.viewers.clear();
    }

    /// The page was scrolled with the wheel.
    pub fn page_moved(&mut self) {
        self.moved = Some(Instant::now());
    }

    fn drawn(&mut self, slot: u32, order: Order) -> Drawn {
        self.clock += 1;
        if let Some(kept) = self.kept.get_mut(&order) {
            kept.used = self.clock;
            return kept.drawn.clone();
        }
        let studio = self.studio.get_or_insert_with(new_studio);
        for dropped in studio.ask(slot, order.clone()) {
            self.kept.remove(&dropped); // Asked for again if it is ever shown.
        }
        let kept = Kept { drawn: Drawn::Waiting, bytes: 0, used: self.clock };
        self.kept.insert(order, kept);
        Drawn::Waiting
    }

    /// Like `drawn`, but shows the block's last good picture while a new one is on its way.
    fn drawn_for(&mut self, block: u32, order: Order) -> Drawn {
        match self.drawn(block, order.clone()) {
            Drawn::Waiting => {
                let last = self.last.get(&block).and_then(|last| self.kept.get(last));
                last.map_or(Drawn::Waiting, |kept| kept.drawn.clone())
            }
            Drawn::Ready(shot) => {
                self.last.insert(block, order);
                Drawn::Ready(shot)
            }
            wrong => wrong,
        }
    }

    fn tidy(&mut self) {
        let mut all: usize = self.kept.values().map(|kept| kept.bytes).sum();
        if all <= MOST_BYTES && self.kept.len() <= 2000 {
            return;
        }
        let mut old: Vec<(u64, Order)> = self
            .kept
            .iter()
            .filter(|(_, kept)| !matches!(kept.drawn, Drawn::Waiting))
            .map(|(order, kept)| (kept.used, order.clone()))
            .collect();
        old.sort_by_key(|(used, _)| *used);
        let half = old.len() / 2;
        for (_, order) in old.into_iter().take(half) {
            if let Some(kept) = self.kept.remove(&order) {
                all -= kept.bytes;
            }
            if all <= MOST_BYTES / 2 {
                break;
            }
        }
    }
}

impl Editor {
    /// Part of `restyle`: equations and diagrams are pictures in the colours of the theme.
    pub(super) fn follow_theme(&mut self) {
        if self.rich.dark != crate::layout::is_dark() {
            self.rich.dark = !self.rich.dark;
            self.rich.last.clear();
        }
    }

    fn art_ready(&mut self, order: Order, result: Result<Picture, String>) {
        let (drawn, bytes) = match result {
            Ok(picture) => {
                let bytes = picture.rgba.len();
                let Picture { wide, high, baseline, .. } = picture;
                (Drawn::Ready(Shot { image: to_image(&picture), wide, high, baseline }), bytes)
            }
            Err(error) => (Drawn::Wrong(error), 0),
        };
        let used = self.rich.clock;
        self.rich.kept.insert(order, Kept { drawn, bytes, used });
        self.rich.epoch += 1;
        self.rich.tidy();
        self.refresh();
    }

    fn order(&self, what: What, source: String, size: f32) -> Order {
        let scale = (self.scale * 100.0).round().clamp(50.0, 800.0) as u32;
        let size = size * crate::layout::zoom();
        Order { what, source, size: (size * 100.0) as u32, scale, dark: crate::layout::is_dark() }
    }

    /// How a block should be laid out now. Cheap for text without equations.
    pub(super) fn form(&mut self, index: usize) -> Form {
        let doc = &self.pages[&self.current].doc;
        let block = &doc.blocks()[index];
        if block.kind == Kind::Database {
            // Relations and formulas can change with another database.
            return Form { key: 1 + notes_model::database::compute::epoch() as usize, ..Form::default() };
        }
        if matches!(block.kind, Kind::Contents | Kind::Crumbs) {
            let rows = if block.kind == Kind::Crumbs {
                vec![(0, self.extras.crumbs.clone())]
            } else {
                let all = doc.outline();
                let top = all.iter().map(|heading| heading.level).min().unwrap_or(1);
                let line = |h: &notes_model::outline::Heading| ((h.level - top) as u8, h.text.clone());
                all.iter().map(line).collect()
            };
            let rows = if rows.is_empty() { vec![(0, "No headings yet".to_string())] } else { rows };
            let mut hasher = DefaultHasher::new();
            rows.hash(&mut hasher);
            return Form { key: hasher.finish() as usize & 0xffff_ffff | 1, rows, ..Form::default() };
        }
        let source = block.kind.is_source();
        if !source && (!block.text.has_atoms() || !block.kind.has_text()) {
            return Form::default();
        }
        let id = block.id;
        let open = doc.sel().focus.block == index && self.picked.is_none();
        let key = 1 + self.rich.epoch * 2 + usize::from(open);
        if !source {
            return Form { key, math: self.math_in(index), ..Form::default() };
        }

        let code = block.kind == Kind::Code;
        let mut form = Form::default();
        let mut what = Some(What::Equation);
        if code {
            form.numbers = is_on(block, "lines");
            form.wrap = is_on(block, "wrap");
            form.shift = self.rich.shifts.get(&id).copied().unwrap_or(0.0);
            what = preview(block).filter(|_| is_on(block, "preview"));
        }
        let Some(what) = what else { return form };
        form.key = key;
        let text = block.text.as_str().to_string();
        if text.trim().is_empty() {
            form.source = open || code;
            if !form.source {
                let text = "Click to type an equation".to_string();
                form.art = Some(Art::Note { text, wrong: false });
            }
            return form;
        }
        let size = if what == What::Mermaid { 14.0 } else { 18.0 };
        let order = self.order(what, text, size);
        match self.rich.drawn_for(id, order) {
            Drawn::Ready(Shot { image, wide, high, .. }) => {
                form.source = open;
                form.art = Some(Art::Picture { image, wide, high });
            }
            Drawn::Wrong(text) => form.art = Some(Art::Note { text, wrong: true }),
            Drawn::Waiting => {}
        }
        form
    }

    /// The equations in the lines of a block, with their pictures as far as they are ready.
    fn math_in(&mut self, index: usize) -> Vec<Math> {
        let block = &self.doc().blocks()[index];
        let size = match block.kind {
            Kind::H1 => 26.0,
            Kind::H2 => 22.0,
            Kind::H3 => 18.0,
            Kind::H4 => 16.0,
            _ => 15.0,
        } * 1.12; // KaTeX's letters are smaller than Inter's at the same size.
        let most = (self.width(index) - 60.0).max(40.0);
        let mut places = Vec::new();
        for (range, style) in block.text.runs() {
            if let Some(tex) = math_of(style) {
                places.extend(range.step_by(ATOM.len_utf8()).map(|at| (at, tex.clone())));
            }
        }
        let mut all = Vec::new();
        for (at, tex) in places {
            let order = self.order(What::Inline, tex.clone(), size);
            let space = 2.0;
            all.push(match self.rich.drawn(0, order) {
                Drawn::Ready(shot) => {
                    let fit = (most / shot.wide).min(1.0);
                    let (w, h) = (shot.wide * fit, shot.high * fit);
                    let baseline = shot.baseline * fit;
                    Math {
                        at,
                        wide: w + 2.0 * space,
                        above: baseline,
                        below: h - baseline,
                        baseline,
                        space,
                        pic_wide: w,
                        pic_high: h,
                        shown: Shown::Picture(shot.image),
                    }
                }
                other => {
                    let wrong = matches!(other, Drawn::Wrong(_));
                    let chars = (most / 7.8) as usize;
                    let mut text = tex.replace('\n', " ");
                    if let Some((end, _)) = text.char_indices().nth(chars.max(8)) {
                        text.truncate(end);
                    }
                    let w = text.chars().count().max(1) as f32 * 7.8;
                    Math {
                        at,
                        wide: w + 2.0 * space,
                        above: 15.0,
                        below: 5.0,
                        baseline: 15.0,
                        space,
                        pic_wide: w,
                        pic_high: 20.0,
                        shown: Shown::Source(text, wrong),
                    }
                }
            });
        }
        all
    }

    /// The parts of a view that belong to this file. Runs after `Editor::dress`.
    pub(super) fn dress_rich(&mut self, index: usize, laid: &Laid, view: &mut BlockView) {
        let kind = self.doc().blocks()[index].kind;
        if kind.has_text() {
            view.rich.pics = laid.pics.clone();
            view.rich.numbers = laid.numbers.clone();
        }
        match kind {
            Kind::Code => {
                let block = &self.doc().blocks()[index];
                view.rich.lines = is_on(block, "lines");
                view.rich.wrap = is_on(block, "wrap");
                let on = is_on(block, "preview");
                view.rich.preview = preview(block).map_or(0, |_| if on { 2 } else { 1 });
                if let Some((x, w)) = laid.window {
                    view.rich.clip = true;
                    (view.rich.clip_x, view.rich.clip_w) = (x, w);
                    view.rich.shift = laid.shift.get();
                    view.rich.frags = std::mem::take(&mut view.frags);
                    view.rich.marks = std::mem::take(&mut view.marks);
                }
            }
            Kind::Bookmark => {
                let block = &self.doc().blocks()[index];
                if let Some(card) = card(block.data_str("url")) {
                    let host = card.service == Service::Web;
                    if !host {
                        view.title = card.title.into();
                        view.note = card.kind.into();
                        view.rich.address = block.data_str("url").into();
                    }
                    view.rich.service = service_number(card.service);
                }
            }
            Kind::File => {
                let block = self.doc().blocks()[index].clone();
                let what = match file_kind(block.data_str("file")) {
                    FileKind::Audio => "Audio",
                    FileKind::Video => "Video",
                    FileKind::Pdf => "PDF",
                    FileKind::Other => "",
                };
                if !what.is_empty() {
                    let size = block.data.get("size").and_then(Value::as_u64).unwrap_or(0);
                    view.note = format!("{what}, {}", file_size(size)).into();
                }
                view.rich.media = match what {
                    "Audio" => 1,
                    "Video" => 2,
                    "PDF" => 3,
                    _ => 0,
                };
                if shows_pdf(&block) {
                    view.rich.pdf = self.pdf_view(&block, view.w, laid.height);
                }
            }
            _ => {}
        }
    }

    // ---- code without line wrap ----

    fn set_shift(&mut self, index: usize, to: f32) -> bool {
        let laid = self.laid(index);
        let to = to.clamp(0.0, laid.most_shift).round();
        let moved = to != laid.shift.get();
        laid.shift.set(to);
        let id = self.doc().blocks()[index].id;
        self.rich.shifts.insert(id, to);
        moved
    }

    /// Keeps the caret in sight in a long line of code.
    pub(super) fn follow_sideways(&mut self) {
        let Pos { block, off } = self.doc().sel().focus;
        let laid = self.laid(block);
        let Some((left, width)) = laid.window else { return };
        let x = laid.caret_box(off, self.affinity).x;
        let room = 24.0_f32.min(width / 4.0);
        let shift = laid.shift.get();
        if x < left + 2.0 {
            self.set_shift(block, shift + x - left - room);
        } else if x > left + width - room {
            self.set_shift(block, shift + x - (left + width - room));
        }
    }

    /// The wheel moved sideways, or with Shift. Returns false if nothing here can move.
    pub fn wheel_sideways(&mut self, x: f32, y: f32, delta: f32) -> bool {
        let (x, y) = self.to_content(x, y);
        let index = self.block_at(x, y);
        if self.doc().blocks()[index].kind != Kind::Code || y > self.bottom(index) {
            return false;
        }
        let laid = self.laid(index);
        if laid.most_shift <= 0.0 {
            return false;
        }
        if self.set_shift(index, laid.shift.get() - delta) {
            self.refresh();
        }
        true
    }

    // ---- equations in the line ----

    /// A click on an equation in the text opens it. The place is in the column.
    pub(super) fn press_math(&mut self, block: usize, x: f32, y: f32) -> bool {
        let x = x - self.left(block);
        let atoms: Vec<usize> =
            self.doc().blocks()[block].text.as_str().match_indices(ATOM).map(|(at, _)| at).collect();
        if atoms.is_empty() || self.page().held() {
            return false;
        }
        let laid = self.laid(block);
        let y = y - self.tops[block];
        let hit = atoms.into_iter().find(|at| {
            let start = laid.caret_box(*at, parley::Affinity::Downstream);
            let end = laid.caret_box(at + ATOM.len_utf8(), parley::Affinity::Upstream);
            (start.x..end.x).contains(&x) && (start.y..start.y + start.h).contains(&y)
        });
        let Some(at) = hit else { return false };
        self.place_caret(block, at + ATOM.len_utf8());
        self.ask_math(Some((block, at)));
        true
    }

    fn ask_math(&mut self, place: Option<(usize, usize)>) {
        let old = place.and_then(|(block, off)| self.doc().math_near(block, off));
        self.open_ask(AskFor::Math(place));
        if let Some(ui) = self.ui.upgrade() {
            ui.set_ask_label(r"Type LaTeX, such as \frac{a}{b}".into());
            ui.set_ask_text(old.map_or(String::new(), |(_, tex)| tex).into());
        }
    }

    /// Ctrl+Shift+E: the selected text becomes an equation, one beside the caret opens, and else
    /// a new one is asked for.
    pub(super) fn math_here(&mut self) {
        let sel = self.doc().sel();
        let Pos { block, off } = sel.focus;
        let kind = self.doc().blocks()[block].kind;
        if !kind.has_text() || kind.is_source() {
            return;
        }
        if !sel.is_caret() {
            if sel.anchor.block == sel.focus.block {
                let tex = self.doc().selected_text();
                let tex = tex.trim().trim_matches('$').to_string();
                if let Some(change) = self.page().doc.insert_math(&tex) {
                    self.changed(change);
                }
            }
            return;
        }
        let place = self.doc().math_near(block, off).map(|(at, _)| (block, at));
        self.ask_math(place);
    }

    pub(super) fn math_done(&mut self, place: Option<(usize, usize)>, tex: &str) {
        self.ask = None;
        let doc = &mut self.page().doc;
        let change = match place {
            Some((block, off)) => doc.set_math(block, off, tex),
            None => doc.insert_math(tex),
        };
        self.requests.push(Request::FocusPage);
        match change {
            Some(change) => self.changed(change),
            None => self.refresh(),
        }
    }

    // ---- menus and buttons ----

    /// Rows for the "/" menu that need more than another kind.
    pub(super) fn rich_slash(&mut self, typed: Range<usize>, name: &str) {
        let block = self.doc().sel().focus.block;
        let heading = match name {
            "toggle-h1" => Some(Kind::H1),
            "toggle-h2" => Some(Kind::H2),
            "toggle-h3" => Some(Kind::H3),
            _ => None,
        };
        if let Some(kind) = heading {
            let change = self.page().doc.apply_slash(typed, kind);
            self.changed(change);
            let change = self.page().doc.set_data_key(block, "toggle", json!(true));
            return self.changed_in_place(change);
        }
        if name == "linked-db" {
            let data = json!({ "source": "" });
            return self.insert_cells(typed, Block::with_data(Kind::Database, data));
        }
        if name == "button" {
            let change = self.page().doc.apply_slash(typed, Kind::Toggle);
            self.changed(change);
            let change = self.page().doc.make_button(block);
            return self.changed(change);
        }
        if name == "board-here" {
            self.requests.push(Request::NewBoard { typed });
            return self.refresh();
        }
        if name == "synced" {
            let change = self.page().doc.apply_slash(typed, Kind::P);
            self.changed(change);
            if let Some(change) = self.page().doc.make_synced(block..block + 1) {
                self.changed(change);
            }
            return;
        }
        if name == "diagram" {
            let start = "flowchart LR\n  A[Start] --> B[End]";
            let new = Block {
                text: Text::new(start, 0),
                data: Rc::new(json!({ "lang": "mermaid" })),
                ..Block::new(Kind::Code, Text::default())
            };
            let change = self.page().doc.apply_slash_block(typed, new);
            self.changed(change);
            // Into the new block, which is above the caret.
            if let Some(at) = self.doc().sel().focus.block.checked_sub(1) {
                self.place_caret(at, start.len());
            }
            return;
        }
        let change = self.page().doc.delete_in_block(block, typed);
        self.changed(change);
        self.ask_math(None);
    }

    /// Rows for the menu of this block.
    pub(super) fn rich_rows(&self, index: usize) -> Vec<Entry> {
        let block = &self.doc().blocks()[index];
        let mut rows = Vec::new();
        match block.kind {
            Kind::Code => {
                if preview(block).is_some() {
                    let on = is_on(block, "preview");
                    let title = if on { "Show only the code" } else { "Show the picture" };
                    rows.push(menu::rich(title, 15, "preview"));
                }
                let title = if is_on(block, "wrap") { "Do not wrap lines" } else { "Wrap lines" };
                rows.push(menu::rich(title, icon::ALIGN_LEFT, "wrap"));
                let title =
                    if is_on(block, "lines") { "Hide line numbers" } else { "Show line numbers" };
                rows.push(menu::rich(title, icon::HASH, "lines"));
            }
            Kind::File => {
                rows.push(menu::rich("Open", icon::EXTERNAL_LINK, "file-open"));
                if file_kind(block.data_str("file")) == FileKind::Pdf {
                    let title = if shows_pdf(block) { "Show as a card" } else { "Show the pages" };
                    rows.push(menu::rich(title, icon::FILE_TYPE, "pdf-switch"));
                }
            }
            Kind::Image if block.is_board() => {
                rows.push(menu::rich("Open the whiteboard", icon::SHAPES, "board-open"));
                rows.push(menu::rich("Show as a link", icon::EXTERNAL_LINK, "board-link"));
            }
            Kind::Page if self.linked_page(block).is_some_and(|page| page.board) => {
                rows.push(menu::rich("Show the whiteboard", icon::SHAPES, "board-card"));
            }
            Kind::Bookmark => rows.push(menu::rich("Open", icon::EXTERNAL_LINK, "link-open")),
            Kind::Toggle if block.is_button() => {
                let title = if block.closed { "Change what it adds" } else { "Hide what it adds" };
                rows.push(menu::rich(title, icon::PENCIL, "unfold"));
            }
            Kind::Toggle if block.sync_key().is_some() => {
                rows.push(menu::rich("Stop syncing it here", icon::SYNC, "sync-stop"));
            }
            kind if kind.is_heading() => {
                let title = if block.folds() { "Do not fold" } else { "Fold what is below" };
                rows.push(menu::rich(title, 10, "toggle"));
            }
            _ => {}
        }
        if block.kind.has_text() && !block.kind.is_source() {
            rows.push(menu::rich("Colour behind it", icon::THEME, "backs"));
        }
        if block.sync_key().is_none() {
            rows.push(menu::rich("Use in several pages", icon::SYNC, "sync"));
        }
        rows
    }

    pub(super) fn rich_act(&mut self, index: usize, name: &str) {
        let block = self.doc().blocks()[index].clone();
        match name {
            "preview" | "wrap" | "lines" if block.kind == Kind::Code => {
                self.rich.shifts.remove(&block.id);
                let on = !is_on(&block, name);
                let change = self.page().doc.set_data_key(index, name, json!(on));
                self.changed_in_place(change);
            }
            "toggle" if block.kind.is_heading() => {
                let change = self.page().doc.set_folding(index, !block.folds());
                self.changed_in_place(change);
            }
            "unfold" => {
                let change = self.page().doc.set_closed(index, !block.closed);
                self.changed_in_place(change);
            }
            "sync-stop" => {
                let change = self.page().doc.stop_syncing(index);
                self.changed_in_place(change);
            }
            "backs" => {
                let range = index..self.doc().subtree_end(index);
                let top = self.tops[index] - self.pages[&self.current].scroll;
                let left = self.column_x() + self.left(index);
                self.picked = Some(range.clone());
                self.open_menu(MenuKind::Block(range), menu::backs(), (left, top, top + 24.0));
            }
            _ if name.starts_with("back-") => {
                let at = name[5..].parse::<usize>().unwrap_or(0);
                let color = at.checked_sub(1).and_then(|at| notes_model::COLORS.get(at));
                let change = self.page().doc.set_data_key(index, "back", json!(color));
                self.changed_in_place(change);
            }
            "pdf-switch" if block.kind == Kind::File => {
                self.rich.viewers.remove(&block.id);
                let to = if shows_pdf(&block) { "card" } else { "pages" };
                let change = self.page().doc.set_data_key(index, "view", json!(to));
                self.changed_in_place(change);
            }
            "file-open" => {
                self.requests.push(Request::OpenFile(block.data_str("file").into()));
                self.refresh();
            }
            "board-open" => {
                if let Some(id) = self.linked_page(&block).map(|page| page.id) {
                    self.requests.push(Request::OpenPage(id));
                }
                self.refresh();
            }
            "board-link" | "board-card" => {
                let Some(uid) = self.linked_page(&block).map(|page| page.uid.clone()) else { return };
                let new = if name == "board-link" {
                    Block::with_data(Kind::Page, json!({ "page": uid }))
                } else {
                    board_card(&uid)
                };
                let change = self.page().doc.swap_block(index, new);
                self.changed(change);
            }
            "link-open" => {
                self.requests.push(Request::OpenAddress(block.data_str("url").into()));
                self.refresh();
            }
            "pdf-pick" => {
                self.pick(index..index + 1);
                self.requests.push(Request::FocusPage);
            }
            _ => self.refresh(),
        }
    }
}

/// A place in `Services` in ui/rich.slint. 0 is any other site.
fn service_number(service: Service) -> i32 {
    match service {
        Service::Web => 0,
        Service::YouTube => 1,
        Service::GitHub => 2,
        Service::Figma => 3,
        Service::Loom => 4,
        Service::GoogleDrive => 5,
        Service::Vimeo => 6,
        Service::Spotify => 7,
        Service::Notion => 8,
        Service::Miro => 9,
        Service::Reddit => 10,
        Service::Wikipedia => 11,
        Service::X => 12,
        Service::StackOverflow => 13,
        Service::GitLab => 14,
    }
}

// ---- PDF ----

struct Viewer {
    number: u64,
    reader: Option<Reader>,
    /// Of every page, in points. Empty until the file has been read.
    sizes: Vec<(f32, f32)>,
    problem: String,
    /// 1 fills the width.
    zoom: f32,
    x: f32,
    y: f32,
    pages: HashMap<usize, Sheet>,
    asked: Vec<Wanted>,
}

/// A drawn page.
struct Sheet {
    scale: u32,
    drawn: Result<Image, String>,
}

/// Where the pages are, in logical pixels from the top left of the area below the bar.
struct Places {
    /// Logical pixels for a point.
    k: f32,
    tops: Vec<f32>,
    wide: f32,
    high: f32,
}

impl Viewer {
    fn places(&self, width: f32) -> Places {
        let widest = self.sizes.iter().map(|size| size.0).fold(1.0, f32::max);
        let k = (width - 2.0 * PDF_SIDE).max(60.0) / widest * self.zoom;
        let mut tops = Vec::with_capacity(self.sizes.len() + 1);
        let mut top = PDF_GAP;
        for size in &self.sizes {
            tops.push(top);
            top += size.1 * k + PDF_GAP;
        }
        tops.push(top);
        Places { k, tops, wide: widest * k + 2.0 * PDF_SIDE, high: top }
    }

    fn keep_inside(&mut self, places: &Places, width: f32, high: f32) {
        self.x = self.x.clamp(0.0, (places.wide - width).max(0.0));
        self.y = self.y.clamp(0.0, (places.high - high).max(0.0));
    }
}

impl Places {
    /// The page that takes up the middle of the screen.
    fn page_at(&self, y: f32) -> usize {
        self.tops.partition_point(|top| *top <= y).saturating_sub(1).min(self.tops.len().max(2) - 2)
    }
}

impl Editor {
    fn pdf_view(&mut self, block: &Block, width: f32, height: f32) -> PdfView {
        let id = block.id;
        if !self.rich.viewers.contains_key(&id) {
            self.rich.opened += 1;
            let viewer = Viewer {
                number: self.rich.opened,
                reader: None,
                sizes: Vec::new(),
                problem: String::new(),
                zoom: 1.0,
                x: 0.0,
                y: 0.0,
                pages: HashMap::new(),
                asked: Vec::new(),
            };
            self.rich.viewers.insert(id, viewer);
            self.requests.push(Request::OpenPdf { block: id, file: block.data_str("file").into() });
        }
        let screen = self.scale;
        let mut view = PdfView { on: true, ..Default::default() };
        let Some(viewer) = self.rich.viewers.get_mut(&id) else { return view };
        if viewer.sizes.is_empty() {
            view.problem = if viewer.problem.is_empty() {
                "Reading the PDF".into()
            } else {
                viewer.problem.as_str().into()
            };
            return view;
        }
        let high = height - PDF_BAR;
        let places = viewer.places(width);
        viewer.keep_inside(&places, width, high);
        let snap = |v: f32| (v * screen).round() / screen;
        let first = places.page_at(viewer.y);
        let last = places.page_at(viewer.y + high);
        let scale = (places.k * screen * 1000.0).round().max(1.0) as u32;

        let mut pages = Vec::new();
        for i in first..=last {
            let size = viewer.sizes[i];
            let (w, h) = (size.0 * places.k, size.1 * places.k);
            let x = if places.wide > width {
                (places.wide - w) / 2.0 - viewer.x
            } else {
                (width - w) / 2.0
            };
            let mut page = PdfPage {
                x: snap(x),
                y: snap(places.tops[i] - viewer.y),
                w: snap(w),
                h: snap(h),
                ..Default::default()
            };
            match viewer.pages.get(&i).map(|sheet| (&sheet.drawn, sheet.scale)) {
                Some((Ok(image), at)) => {
                    if at == scale {
                        // One pixel of the picture on one of the screen.
                        let size = image.size();
                        page.w = size.width as f32 / screen;
                        page.h = size.height as f32 / screen;
                    }
                    page.image = image.clone();
                }
                Some((Err(error), _)) => page.note = error.as_str().into(),
                None => {}
            }
            pages.push(page);
        }

        // The pages in sight, then the ones beside them.
        let beside = [last + 1, first.wrapping_sub(1)];
        let near: Vec<usize> =
            (first..=last).chain(beside).filter(|i| *i < viewer.sizes.len()).collect();
        let fresh = |i: &usize| viewer.pages.get(i).is_some_and(|sheet| sheet.scale == scale);
        let wanted: Vec<Wanted> =
            near.iter().filter(|i| !fresh(i)).map(|i| (*i, scale)).collect();
        viewer.pages.retain(|i, _| near.contains(i));
        if wanted != viewer.asked
            && let Some(reader) = &viewer.reader
        {
            reader.want(wanted.clone());
            viewer.asked = wanted;
        }

        let now = places.page_at(viewer.y + high / 3.0) + 1;
        view.pages = pages.as_slice().into();
        view.place = format!("{now} / {}", viewer.sizes.len()).into();
        view.zoom = format!("{} %", (viewer.zoom * 100.0).round()).into();
        view.scroll = viewer.y;
        view.content_h = places.high;
        view.content_w = places.wide;
        view
    }

    /// The answer to `Request::OpenPdf`.
    pub fn open_pdf(&mut self, block: u32, path: Option<PathBuf>) {
        let page = self.current;
        let Some(viewer) = self.rich.viewers.get_mut(&block) else { return };
        let number = viewer.number;
        match path {
            Some(path) => {
                viewer.reader = Some(Reader::open(path, move |news| {
                    let _ = slint::invoke_from_event_loop(move || {
                        crate::with_editor(|e| e.pdf_news(page, block, number, news));
                    });
                }));
            }
            None => {
                viewer.problem = "The copy of this file is gone".into();
                self.refresh();
            }
        }
    }

    fn pdf_news(&mut self, page: u32, block: u32, number: u64, news: News) {
        if page != self.current {
            return;
        }
        let Some(viewer) = self.rich.viewers.get_mut(&block) else { return };
        if viewer.number != number {
            return;
        }
        match news {
            News::Open(sizes) => viewer.sizes = sizes,
            News::Page((page, scale), result) => {
                viewer.asked.retain(|wanted| *wanted != (page, scale));
                let drawn = result.map(|picture| to_image(&picture));
                viewer.pages.insert(page, Sheet { scale, drawn });
            }
            News::Failed(problem) => {
                viewer.problem = problem;
                viewer.sizes.clear();
                viewer.reader = None;
            }
        }
        self.refresh();
    }

    /// Mouse and wheel in a viewer. `None` if this is not about one.
    pub(super) fn rich_ask(&mut self, id: i32, name: &str, a: f32, b: f32, text: &str) -> Option<i32> {
        let name = name.strip_prefix("pdf-")?;
        let Some(index) = self.index_of(id) else { return Some(0) };
        if name == "wheel" && self.rich.moved.is_some_and(|at| at.elapsed() < LATCH) {
            return Some(0); // The page is being scrolled and only passes over it.
        }
        Some(i32::from(match (name, text) {
            ("wheel", "zoom") => self.pdf_zoom(index, if b > 0.0 { 1.15 } else { 1.0 / 1.15 }),
            ("wheel" | "drag", _) => self.pdf_move(index, -a, -b),
            ("zoom", _) => self.pdf_zoom(index, if a > 0.0 { 1.25 } else { 0.8 }),
            ("fit", _) => self.pdf_zoom(index, 0.0),
            ("page", _) => self.pdf_page(index, a as i32),
            ("scroll", _) => self.pdf_scroll(index, a),
            _ => false,
        }))
    }

    /// Runs `f` on the viewer of a block with its places, width and height.
    fn with_viewer(&mut self, index: usize, f: impl FnOnce(&mut Viewer, &Places, f32, f32)) -> bool {
        let block = &self.doc().blocks()[index];
        let width = self.width(index);
        let (id, high) = (block.id, file_height(block) - PDF_BAR);
        let Some(viewer) = self.rich.viewers.get_mut(&id) else { return false };
        if viewer.sizes.is_empty() {
            return false;
        }
        let places = viewer.places(width);
        let old = (viewer.x, viewer.y, viewer.zoom);
        f(viewer, &places, width, high);
        let places = viewer.places(width);
        viewer.keep_inside(&places, width, high);
        let moved = old != (viewer.x, viewer.y, viewer.zoom);
        if moved {
            self.refresh();
        }
        moved
    }

    fn pdf_move(&mut self, index: usize, x: f32, y: f32) -> bool {
        self.with_viewer(index, |viewer, _, _, _| {
            viewer.x += x;
            viewer.y += y;
        })
    }

    /// 0 goes back to the full width.
    fn pdf_zoom(&mut self, index: usize, by: f32) -> bool {
        self.with_viewer(index, |viewer, _, width, high| {
            let old = viewer.zoom;
            viewer.zoom = if by == 0.0 { 1.0 } else { (old * by).clamp(0.25, 5.0) };
            if (viewer.zoom - 1.0).abs() < 0.04 {
                viewer.zoom = 1.0;
            }
            // What is in the middle stays there.
            let ratio = viewer.zoom / old;
            viewer.x = (viewer.x + width / 2.0) * ratio - width / 2.0;
            viewer.y = (viewer.y + high / 2.0) * ratio - high / 2.0;
        })
    }

    fn pdf_page(&mut self, index: usize, by: i32) -> bool {
        self.with_viewer(index, |viewer, places, _, high| {
            let now = places.page_at(viewer.y + high / 3.0);
            let to = now.saturating_add_signed(by as isize).min(viewer.sizes.len() - 1);
            viewer.y = places.tops[to] - PDF_GAP;
        })
    }

    /// The scroll bar: 0 is the start, 1 the end.
    fn pdf_scroll(&mut self, index: usize, to: f32) -> bool {
        self.with_viewer(index, |viewer, places, _, high| {
            viewer.y = to.clamp(0.0, 1.0) * (places.high - high).max(0.0);
        })
    }

    /// Keys while a viewer is selected. Arrows and the rest work as with any block.
    pub(super) fn pdf_key(&mut self, index: usize, key: char) -> bool {
        if !shows_pdf(&self.doc().blocks()[index]) {
            return false;
        }
        let is = |k: Key| key == char::from(k);
        let page = file_height(&self.doc().blocks()[index]) - PDF_BAR - 40.0;
        if is(Key::PageDown) || key == ' ' {
            self.pdf_move(index, 0.0, page);
        } else if is(Key::PageUp) {
            self.pdf_move(index, 0.0, -page);
        } else if is(Key::Home) {
            self.pdf_scroll(index, 0.0);
        } else if is(Key::End) {
            self.pdf_scroll(index, 1.0);
        } else if matches!(key, '+' | '=') {
            self.pdf_zoom(index, 1.25);
        } else if key == '-' {
            self.pdf_zoom(index, 0.8);
        } else if key == '0' {
            self.pdf_zoom(index, 0.0);
        } else {
            return false;
        }
        true
    }
}
