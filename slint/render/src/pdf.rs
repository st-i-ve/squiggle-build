//! PDF files, page by page. hayro reads and draws them on the CPU.
//!
//! Every open file has a thread that owns it and another one that watches the first.

#[cfg(not(target_family = "wasm"))]
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(not(target_family = "wasm"))]
use std::sync::mpsc::{Receiver, Sender, channel};
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

#[cfg(target_family = "wasm")]
use notes_model::os::fs;

#[cfg(not(target_family = "wasm"))]
use crate::work::STACK;
use crate::work::guarded;
use crate::{MOST_PIXELS, MOST_SIDE, Picture};

pub const MOST_BYTES: u64 = 300_000_000;
/// Pages after this one are not shown.
pub const MOST_PAGES: usize = 5000;
#[cfg(not(target_family = "wasm"))]
const PATIENCE: Duration = Duration::from_secs(20);
/// The letters and pictures kept for the next page are thrown away after this many pages.
const CLEAN_AFTER: usize = 24;

/// A page and the pixels for one of its points (1/72 inch), in thousandths.
pub type Wanted = (usize, u32);

pub enum News {
    /// The file can be read: the size of every page in points.
    Open(Vec<(f32, f32)>),
    Page(Wanted, Result<Picture, String>),
    /// Nothing more will come.
    Failed(String),
}

#[cfg(not(target_family = "wasm"))]
/// An open file. Closes it when dropped.
pub struct Reader {
    ask: Sender<Vec<Wanted>>,
}

#[cfg(not(target_family = "wasm"))]
impl Reader {
    /// `tell` runs on a thread of the reader.
    pub fn open(path: PathBuf, tell: impl Fn(News) + Send + 'static) -> Self {
        let (ask, asked) = channel();
        let _ = std::thread::Builder::new()
            .name("pdf watcher".into())
            .spawn(move || watch(path, &asked, tell));
        Reader { ask }
    }

    /// The pages to draw now, the most important first. Takes the place of what was asked before.
    pub fn want(&self, pages: Vec<Wanted>) {
        let _ = self.ask.send(pages);
    }
}

#[cfg(not(target_family = "wasm"))]
fn watch(path: PathBuf, asked: &Receiver<Vec<Wanted>>, tell: impl Fn(News)) {
    let (order, orders) = channel::<Wanted>();
    let (send, results) = channel::<News>();
    let reader = std::thread::Builder::new().name("pdf".into()).stack_size(STACK).spawn(move || {
        let told = send.clone();
        if let Err(error) = guarded(|| read(path, &orders, &told)) {
            let _ = send.send(News::Failed(error));
        }
    });
    if reader.is_err() {
        return tell(News::Failed("There is not enough memory to open this PDF".into()));
    }
    let late = || News::Failed("This PDF takes too long to read".to_string());
    match results.recv_timeout(PATIENCE) {
        Ok(news) => {
            let failed = matches!(news, News::Failed(_));
            tell(news);
            if failed {
                return;
            }
        }
        Err(_) => return tell(late()),
    }
    let mut pages: Vec<Wanted> = Vec::new();
    loop {
        // Only the last wish counts.
        if pages.is_empty() {
            let Ok(new) = asked.recv() else { return };
            pages = new;
        }
        while let Ok(new) = asked.try_recv() {
            pages = new;
        }
        if pages.is_empty() {
            continue;
        }
        let page = pages.remove(0);
        if order.send(page).is_err() {
            return tell(News::Failed("This PDF could not be read further".into()));
        }
        match results.recv_timeout(PATIENCE) {
            Ok(news) => tell(news),
            Err(_) => return tell(late()),
        }
    }
}

/// The file, and the size of each page that is shown.
fn open(path: &Path) -> Result<(Pdf, Vec<(f32, f32)>), String> {
    let gone = |_| "The copy of this file is gone".to_string();
    if fs::metadata(path).map_err(gone)?.len() > MOST_BYTES {
        return Err("This PDF is too large to show here".into());
    }
    let pdf = Pdf::new(fs::read(path).map_err(gone)?).map_err(|error| match error {
        LoadPdfError::Decryption(_) => "This PDF is locked with a password".to_string(),
        LoadPdfError::Invalid => "This file is damaged or not a PDF".to_string(),
    })?;
    let count = pdf.pages().len().min(MOST_PAGES);
    if count == 0 {
        return Err("This PDF has no pages".into());
    }
    let sizes = pdf.pages()[..count].iter().map(|page| sane(page.render_dimensions())).collect();
    Ok((pdf, sizes))
}

#[cfg(not(target_family = "wasm"))]
fn read(path: PathBuf, orders: &Receiver<Wanted>, told: &Sender<News>) -> Result<(), String> {
    let (pdf, sizes) = open(&path)?;
    let (pages, count) = (pdf.pages(), sizes.len());
    if told.send(News::Open(sizes)).is_err() {
        return Ok(());
    }
    let settings = InterpreterSettings::default();
    let mut cache = RenderCache::new();
    let mut drawn = 0;
    while let Ok(wanted) = orders.recv() {
        let Some(page) = pages[..count].get(wanted.0) else { continue };
        let result = draw(page, wanted, &cache, &settings);
        drawn += 1;
        // After a panic, what was kept may be half done.
        if drawn >= CLEAN_AFTER || result.is_err() {
            cache = RenderCache::new();
            drawn = 0;
        }
        if told.send(News::Page(wanted, result)).is_err() {
            break;
        }
    }
    Ok(())
}

fn draw(
    page: &Page<'_>,
    wanted: Wanted,
    cache: &RenderCache,
    settings: &InterpreterSettings,
) -> Result<Picture, String> {
    let (w, h) = page.render_dimensions();
    guarded(|| {
        let (pw, ph) = sane((w, h));
        if (pw, ph) != (w, h) {
            return Err("This page has a size that cannot be shown".into());
        }
        let scale = scale_for(w, h, wanted.1 as f32 / 1000.0);
        let how = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
        let map = hayro::render(page, cache, settings, &RenderSettings::default(), &how);
        let (pw, ph) = (u32::from(map.width()), u32::from(map.height()));
        let rgba = map.data_as_u8_slice().to_vec();
        Ok(Picture { rgba, w: pw, h: ph, wide: w, high: h, baseline: h })
    })
}

/// A PDF of our own, for the printer: no thread, and no doubt about what is in it.
pub struct Sheets {
    pdf: Pdf,
}

impl Sheets {
    pub fn open(bytes: Vec<u8>) -> Result<Sheets, String> {
        let pdf = Pdf::new(bytes).map_err(|_| "This file is damaged or not a PDF".to_string())?;
        Ok(Sheets { pdf })
    }

    pub fn count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// One sheet, `scale` pixels for each of its points.
    pub fn draw(&self, sheet: usize, scale: f32) -> Result<Picture, String> {
        let page = self.pdf.pages().get(sheet).ok_or("There is no such sheet")?;
        let (w, h) = sane(page.render_dimensions());
        guarded(|| {
            let scale = scale_for(w, h, scale);
            let how = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
            let settings = InterpreterSettings::default();
            let map = hayro::render(page, &RenderCache::new(), &settings, &RenderSettings::default(), &how);
            let (pw, ph) = (u32::from(map.width()), u32::from(map.height()));
            Ok(Picture { rgba: map.data_as_u8_slice().to_vec(), w: pw, h: ph, wide: w, high: h, baseline: h })
        })
    }
}

/// The size of a page, or that of a letter if the file says something impossible.
fn sane((w, h): (f32, f32)) -> (f32, f32) {
    let good = |v: f32| (4.0..=20_000.0).contains(&v);
    if good(w) && good(h) { (w, h) } else { (612.0, 792.0) }
}

/// The scale asked for, or less if the picture would get too large.
fn scale_for(w: f32, h: f32, scale: f32) -> f32 {
    let side = (MOST_SIDE as f32 / w).min(MOST_SIDE as f32 / h);
    let area = (MOST_PIXELS as f32 / (w * h)).sqrt();
    scale.min(side).min(area).max(1.5 / w.min(h))
}

/// The same for a browser, which has one thread: each page is drawn when there is a moment.
#[cfg(target_family = "wasm")]
pub use browser::Reader;

#[cfg(target_family = "wasm")]
mod browser {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    struct State {
        /// `None` until it is read, or if it cannot be.
        pdf: Option<Pdf>,
        pages: Vec<Wanted>,
        cache: RenderCache,
        drawn: usize,
        planned: bool,
    }

    /// An open file. Closes it when dropped.
    pub struct Reader {
        state: Rc<RefCell<State>>,
        tell: Rc<dyn Fn(News)>,
    }

    fn soon(work: impl FnOnce() + 'static) {
        gloo_timers::callback::Timeout::new(0, work).forget();
    }

    impl Reader {
        pub fn open(path: PathBuf, tell: impl Fn(News) + Send + 'static) -> Self {
            let state = State { pdf: None, pages: Vec::new(), cache: RenderCache::new(), drawn: 0, planned: false };
            let reader = Reader { state: Rc::new(RefCell::new(state)), tell: Rc::new(tell) };
            let (weak, tell) = (Rc::downgrade(&reader.state), reader.tell.clone());
            soon(move || {
                let Some(state) = weak.upgrade() else { return };
                match open(&path) {
                    Ok((pdf, sizes)) => {
                        state.borrow_mut().pdf = Some(pdf);
                        tell(News::Open(sizes));
                    }
                    Err(error) => tell(News::Failed(error)),
                }
            });
            reader
        }

        /// The pages to draw now, the most important first. Takes the place of what was asked before.
        pub fn want(&self, pages: Vec<Wanted>) {
            self.state.borrow_mut().pages = pages;
            plan(&self.state, &self.tell);
        }
    }

    fn plan(state: &Rc<RefCell<State>>, tell: &Rc<dyn Fn(News)>) {
        if std::mem::replace(&mut state.borrow_mut().planned, true) {
            return;
        }
        let (weak, tell) = (Rc::downgrade(state), tell.clone());
        soon(move || {
            let Some(state) = weak.upgrade() else { return };
            let news = {
                let mut state = state.borrow_mut();
                state.planned = false;
                if state.pages.is_empty() {
                    return;
                }
                let wanted = state.pages.remove(0);
                let page = state.pdf.as_ref().and_then(|pdf| pdf.pages().get(wanted.0));
                let Some(page) = page else { return };
                let result = draw(page, wanted, &state.cache, &InterpreterSettings::default());
                state.drawn += 1;
                if state.drawn % CLEAN_AFTER == 0 {
                    state.cache = RenderCache::new();
                }
                News::Page(wanted, result)
            };
            tell(news);
            plan(&state, &tell);
        });
    }
}
