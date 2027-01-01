//! Saves pages as Markdown, HTML, PDF or a picture where the user wants them.
//!
//! The pages are read and written on a thread. An export only becomes the chosen file when it is
//! complete: until then it has another name next to it.

use std::collections::HashMap;
use crate::os::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use notes_model::Doc;
use notes_model::database::compute;
use notes_model::export::{self, Entry, Format};
use parley::fontique::Collection;

use crate::{dialogs, media, paper, store};

static RUNNING: AtomicBool = AtomicBool::new(false);

/// All that an export needs, taken from the shell in one go.
struct Job {
    folder: PathBuf,
    pages: Vec<Entry>,
    /// Of any page. Pages that the editor has, which can be newer than their files.
    open: HashMap<String, String>,
    /// Of all pages.
    titles: HashMap<String, String>,
}

impl Job {
    fn json(&self, uid: &str) -> Result<String, String> {
        Ok(match self.open.get(uid) {
            Some(json) => json.clone(),
            None => store::read_page(&self.folder, uid)
                .map_err(|error| error.to_string())?
                .ok_or("there is no file for this page")?,
        })
    }

    /// Linked databases and relations show what is in databases on other pages. Each thread has a
    /// shelf of its own for them, so this one has to fill its shelf first.
    fn fetch_databases(&self) {
        let looks_elsewhere = |json: String| json.contains("\"source\"") || json.contains("\"relation\"");
        if !self.pages.iter().any(|page| self.json(&page.uid).is_ok_and(looks_elsewhere)) {
            return;
        }
        for uid in self.titles.keys() {
            let Some(json) = self.json(uid).ok().filter(|json| json.contains("\"database\"")) else { continue };
            if let Ok(page) = serde_json::from_str(&json) {
                compute::shelve_page(uid, &page);
            }
        }
    }

    fn read(&self, uid: &str) -> Result<Doc, String> {
        let json = self.json(uid)?;
        let mut doc = notes_model::from_json(&json)?;
        // The list of pages has the title that counts.
        if let Some(page) = self.pages.iter().find(|page| page.uid == uid) {
            doc.title = page.title.clone();
        }
        Ok(doc)
    }

    fn file(&self, file: &str) -> io::Result<Box<dyn Read>> {
        let path = media::kept_path(&self.folder.join("files"), file);
        let path = path.ok_or_else(|| io::Error::other("this is not the name of a kept file"))?;
        Ok(Box::new(File::open(path)?))
    }

    fn picture(&self, file: &str) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        self.file(file).ok()?.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }
}

/// Only this page, as a PDF or a PNG.
fn on_paper(owner: usize, job: &Job, fonts: Collection, ending: &str) -> Result<Option<String>, String> {
    let doc = job.read(&job.pages[0].uid)?;
    if ending == "print" {
        let files = job.folder.join("files");
        let mut read = |file: &str| Some(media::read_picture(&media::kept_path(&files, file)?)?.0);
        let title = |uid: &str| job.titles.get(uid).cloned();
        let pdf = paper::lay_out(&doc, fonts, &mut read, &title).pdf(&doc.title)?;
        return crate::printing::print(owner, &doc.title, pdf);
    }
    let label = if ending == "pdf" { "PDF" } else { "Picture" };
    let name = export::clean_name(&doc.title);
    let Some(path) = dialogs::save(owner, &name, label, ending) else { return Ok(None) };
    let files = job.folder.join("files");
    let mut read = |file: &str| Some(media::read_picture(&media::kept_path(&files, file)?)?.0);
    let title = |uid: &str| job.titles.get(uid).cloned();
    let paper = paper::lay_out(&doc, fonts, &mut read, &title);
    let bytes = if ending == "pdf" { paper.pdf(&doc.title)? } else { paper.png()? };
    write(&path, &mut |out| out.write_all(&bytes))?;
    Ok(Some(format!("Exported to {}", shown(&path))))
}

fn tell(text: String) {
    let _ = slint::invoke_from_event_loop(move || {
        crate::with_shell(|shell| shell.say(&text, ""));
    });
}

/// `page`: that one with all pages nested in it. `None`: all notes.
fn job(page: Option<u32>) -> Option<Job> {
    crate::with_shell(|shell| {
        let folder = shell.folder()?;
        let library = shell.library();
        let ids: Vec<u32> = match page {
            Some(page) => library.with_nested(page),
            None => library
                .pages()
                .iter()
                .filter(|page| page.parent.is_none())
                .map(|page| page.id)
                .collect::<Vec<_>>()
                .into_iter()
                .flat_map(|id| library.with_nested(id))
                .collect(),
        };
        // Parents first, however the list is sorted.
        let mut pages: Vec<(usize, Entry)> = ids
            .iter()
            .filter(|id| Some(**id) == page || !library.in_trash(**id))
            .filter_map(|id| {
                let info = library.get(*id)?;
                let parent = info.parent.filter(|_| Some(*id) != page);
                let parent = parent.and_then(|id| Some(library.get(id)?.uid.clone()));
                let title = info.title.clone();
                Some((library.ancestors(*id).len(), Entry { uid: info.uid.clone(), parent, title }))
            })
            .collect();
        pages.sort_by_key(|(depth, _)| *depth);
        let pages: Vec<Entry> = pages.into_iter().map(|(_, page)| page).collect();
        let titles: HashMap<String, String> =
            shell.library().pages().iter().map(|p| (p.uid.clone(), p.title.clone())).collect();
        let open = titles.keys().filter_map(|uid| Some((uid.clone(), shell.page_json(uid)?))).collect();
        Some(Job { folder, pages, open, titles })
    })
    .flatten()
}

/// The commands in extend.rs.
pub fn run(name: &str, page: u32) {
    let format = if name.ends_with("html") { Format::Html } else { Format::Markdown };
    let all = name.starts_with("export-all");
    let Some(job) = job((!all).then_some(page)) else {
        return tell("This session saves nothing, so there is nothing to export".into());
    };
    if job.pages.is_empty() {
        return tell("There are no pages to export".into());
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return tell("Another export is still running".into());
    }
    let owner = media::front_window();
    let paper = match name {
        "export-pdf" => Some("pdf"),
        "export-print" => Some("print"),
        "export-picture" => Some("png"),
        _ => None,
    };
    // Slint's own list, which has the fonts of this app. It belongs to the window's thread.
    let fonts = slint::fontique_012::shared_collection();
    let started = crate::os::thread::Builder::new().name("export".into()).stack_size(8 << 20).spawn(move || {
        let work = std::panic::AssertUnwindSafe(|| {
            job.fetch_databases();
            match paper {
                Some(ending) => on_paper(owner, &job, fonts, ending),
                None => export(owner, &job, format, all),
            }
        });
        let result = std::panic::catch_unwind(work);
        RUNNING.store(false, Ordering::SeqCst);
        match result {
            Ok(Ok(Some(text))) => tell(text),
            Ok(Ok(None)) => {}
            Ok(Err(error)) => tell(format!("Nothing was exported: {error}")),
            Err(_) => tell("Something in this page broke the export".into()),
        }
    });
    if started.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        tell("Windows did not let the export start".into());
    }
}

/// What to say afterwards. `None`: the user changed their mind.
fn export(owner: usize, job: &Job, format: Format, all: bool) -> Result<Option<String>, String> {
    let label = match format {
        Format::Markdown => "Markdown",
        Format::Html => "HTML",
    };
    let first = job.read(&job.pages[0].uid);
    let single = !all && job.pages.len() == 1;
    if single && !export::needs_zip(first.as_ref().map_err(String::clone)?, format) {
        let doc = first?;
        let name = export::clean_name(&doc.title);
        let Some(path) = dialogs::save(owner, &name, label, format.ending()) else { return Ok(None) };
        let text = export::page(&doc, format, &mut |file| job.picture(file));
        write(&path, &mut |out| out.write_all(text.as_bytes()))?;
        return Ok(Some(format!("Exported to {}", shown(&path))));
    }
    let name = if all { "Notes".into() } else { export::clean_name(&job.pages[0].title) };
    let Some(path) = dialogs::save(owner, &name, &format!("{label} in a .zip"), "zip") else { return Ok(None) };
    let mut missing = Vec::new();
    write(&path, &mut |out| {
        missing = export::write_zip(
            out,
            &job.pages,
            format,
            &mut |uid| job.read(uid),
            &mut |file| job.file(file),
            &mut |_| true,
        )?;
        Ok(())
    })?;
    let count = job.pages.len();
    let pages = if count == 1 { "1 page".to_string() } else { format!("{count} pages") };
    Ok(Some(if missing.is_empty() {
        format!("Exported {pages} to {}", shown(&path))
    } else {
        format!("Exported to {}, but {} things are missing: see Missing.txt in it", shown(&path), missing.len())
    }))
}

fn shown(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Gives the file its name once everything is in it.
pub fn write(
    path: &Path,
    fill: &mut dyn FnMut(&mut BufWriter<File>) -> io::Result<()>,
) -> Result<(), String> {
    let mut half = path.as_os_str().to_os_string();
    half.push(format!(".{}.tmp", crate::os::process_id()));
    let half = PathBuf::from(half);
    let result = File::create_new(&half).and_then(|file| {
        let mut out = BufWriter::new(file);
        fill(&mut out)?;
        out.into_inner().map_err(|error| error.into_error())?.sync_all()?;
        fs::rename(&half, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(&half); // Our own half file.
    }
    result.map_err(|error| error.to_string())
}
