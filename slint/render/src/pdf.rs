//! PDF files, page by page. hayro reads and draws them on the CPU.
//!
//! Every open file has a thread that owns it and another one that watches the first.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use crate::work::{STACK, guarded};
use crate::{MOST_PIXELS, MOST_SIDE, Picture};

pub const MOST_BYTES: u64 = 300_000_000;
/// Pages after this one are not shown.
pub const MOST_PAGES: usize = 5000;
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

/// An open file. Closes it when dropped.
pub struct Reader {
    ask: Sender<Vec<Wanted>>,
}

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

fn read(path: PathBuf, orders: &Receiver<Wanted>, told: &Sender<News>) -> Result<(), String> {
    let gone = |_| "The copy of this file is gone".to_string();
    if std::fs::metadata(&path).map_err(gone)?.len() > MOST_BYTES {
        return Err("This PDF is too large to show here".into());
    }
    let pdf = Pdf::new(std::fs::read(&path).map_err(gone)?).map_err(|error| match error {
        LoadPdfError::Decryption(_) => "This PDF is locked with a password".to_string(),
        LoadPdfError::Invalid => "This file is damaged or not a PDF".to_string(),
    })?;
    let pages = pdf.pages();
    let count = pages.len().min(MOST_PAGES);
    if count == 0 {
        return Err("This PDF has no pages".into());
    }
    let sizes = pages[..count].iter().map(|page| sane(page.render_dimensions())).collect();
    if told.send(News::Open(sizes)).is_err() {
        return Ok(());
    }
    let settings = InterpreterSettings::default();
    let mut cache = RenderCache::new();
    let mut drawn = 0;
    while let Ok(wanted) = orders.recv() {
        let Some(page) = pages[..count].get(wanted.0) else { continue };
        let (w, h) = page.render_dimensions();
        let result = guarded(|| {
            let (pw, ph) = sane((w, h));
            if (pw, ph) != (w, h) {
                return Err("This page has a size that cannot be shown".into());
            }
            let scale = scale_for(w, h, wanted.1 as f32 / 1000.0);
            let how = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
            let map = hayro::render(page, &cache, &settings, &RenderSettings::default(), &how);
            let (pw, ph) = (u32::from(map.width()), u32::from(map.height()));
            let rgba = map.data_as_u8_slice().to_vec();
            Ok(Picture { rgba, w: pw, h: ph, wide: w, high: h, baseline: h })
        });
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
