//! What is around the pages: settings, tabs, two pages side by side, the journal, the list of all
//! pages, collections and backups. Plugged in through extend.rs.
//!
//! Its own files are in the notes' folder: `settings.json`, `tabs.json`, `collections.json`,
//! `stickies.json`.

pub mod backup;
pub mod journal;
pub mod list;
pub mod panes;
pub mod settings;
pub mod stickies;
pub mod tabs;

use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};

use crate::ui::App;
use crate::{act, with_app, with_shell};

/// Returns false if the command is not one of ours.
pub fn run(name: &str, page: u32) -> bool {
    settings::run(name) || tabs::run(name, page) || panes::run(name, page)
        || journal::run(name) || backup::run(name) || list::run(name, page) || stickies::run(name)
        || crate::spaces::run(name)
}

pub fn connect(app: &App) {
    settings::connect(app);
    tabs::connect(app);
    panes::connect(app);
    journal::connect(app);
    list::connect(app);
    backup::connect(app);
    stickies::connect(app);
    crate::spaces::connect(app);
}

pub fn opened() {
    list::load();
    stickies::load();
    act(tabs::restore);
}

/// The notes' folder. `None` if this session saves nothing.
pub fn folder() -> Option<PathBuf> {
    with_shell(|shell| shell.folder()).flatten()
}

/// A file and its text, or whom to tell that all before it are written.
enum Job {
    Write(PathBuf, String),
    Tell(Sender<()>),
}

/// Writes one of our small files, on a thread, in the order of the calls.
fn keep(dir: Option<PathBuf>, name: &str, text: String) {
    let Some(path) = dir.map(|dir| dir.join(name)) else { return };
    hand_over(Job::Write(path, text));
}

/// Waits until everything that was handed to `keep` is on the disk.
pub fn settle() {
    let (tell, told) = channel();
    hand_over(Job::Tell(tell));
    let _ = told.recv_timeout(std::time::Duration::from_secs(5));
}

fn hand_over(job: Job) {
    static WRITER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (jobs, work) = channel::<Job>();
        std::thread::spawn(move || {
            while let Ok(first) = work.recv() {
                // While a name is typed each letter asks for a new file. Only the last one counts.
                let mut newest: Vec<(PathBuf, String)> = Vec::new();
                let mut waiting = Vec::new();
                for job in std::iter::once(first).chain(work.try_iter()) {
                    match job {
                        Job::Write(path, text) => {
                            newest.retain(|(old, _)| *old != path);
                            newest.push((path, text));
                        }
                        Job::Tell(who) => waiting.push(who),
                    }
                }
                for (path, text) in newest {
                    if let Err(error) = crate::store::write(&path, &text) {
                        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let _ = slint::invoke_from_event_loop(move || {
                            say(&format!("{name} could not be saved: {error}"));
                        });
                    }
                }
                for who in waiting {
                    let _ = who.send(());
                }
            }
        });
        Mutex::new(jobs)
    });
    if let Ok(jobs) = writer.lock() {
        let _ = jobs.send(job);
    }
}

/// A short message at the bottom of the window.
fn say(text: &str) {
    with_shell(|shell| shell.say(text, ""));
}

pub fn open_overlay(name: &str) {
    use slint::ComponentHandle;
    with_app(|app| app.global::<crate::ui::Host>().set_overlay(name.into()));
}
