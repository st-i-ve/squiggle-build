//! Threads and clocks. In a browser there is one thread, and the clock is the browser's own.

#[cfg(target_family = "wasm")]
pub mod disk;

#[cfg(not(target_family = "wasm"))]
mod own {
    use std::sync::mpsc::{Sender, channel};

    pub use std::fs;
    pub use std::process::id as process_id;
    pub use std::thread;
    pub use std::time::{Instant, SystemTime};

    /// Takes work, which is done in its order on a thread of its own. Ends with its last job.
    pub struct Line<T>(Sender<T>);

    /// `work` gets everything that has come since it was last called.
    pub fn line<T: Send + 'static>(mut work: impl FnMut(Vec<T>) + Send + 'static) -> Line<T> {
        let (send, jobs) = channel();
        thread::spawn(move || {
            while let Ok(first) = jobs.recv() {
                let all = std::iter::once(first).chain(jobs.try_iter()).collect();
                work(all);
            }
        });
        Line(send)
    }

    impl<T> Line<T> {
        pub fn send(&self, job: T) {
            let _ = self.0.send(job);
        }
    }
}

#[cfg(target_family = "wasm")]
mod own {
    use std::sync::{Mutex, PoisonError};

    pub use super::disk as fs;
    pub use web_time::{Instant, SystemTime};

    pub fn process_id() -> u32 {
        0
    }

    /// As much of `std::thread` as is used here. What is spawned runs as soon as the browser has
    /// a moment.
    pub mod thread {
        use std::io;
        use std::time::Duration;

        pub struct JoinHandle;

        impl JoinHandle {
            pub fn join(self) -> Result<(), ()> {
                Err(())
            }
        }

        pub fn spawn<R>(work: impl FnOnce() -> R + Send + 'static) -> JoinHandle {
            gloo_timers::callback::Timeout::new(0, move || drop(work())).forget();
            JoinHandle
        }

        #[derive(Default)]
        pub struct Builder;

        impl Builder {
            pub fn new() -> Builder {
                Builder
            }

            pub fn name(self, _: String) -> Builder {
                self
            }

            pub fn stack_size(self, _: usize) -> Builder {
                self
            }

            pub fn spawn<R>(self, work: impl FnOnce() -> R + Send + 'static) -> io::Result<JoinHandle> {
                Ok(spawn(work))
            }
        }

        /// Nothing can wait in a browser.
        pub fn sleep(_: Duration) {}
    }

    type Work<T> = Box<dyn FnMut(Vec<T>) + Send>;

    /// Does the work at once.
    pub struct Line<T> {
        jobs: Mutex<Vec<T>>,
        /// Not there while it works: then the one who works sees the new job, too.
        work: Mutex<Option<Work<T>>>,
    }

    pub fn line<T: Send + 'static>(work: impl FnMut(Vec<T>) + Send + 'static) -> Line<T> {
        Line { jobs: Mutex::default(), work: Mutex::new(Some(Box::new(work))) }
    }

    fn hold<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        what.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl<T> Line<T> {
        pub fn send(&self, job: T) {
            hold(&self.jobs).push(job);
            let Some(mut work) = hold(&self.work).take() else { return };
            loop {
                let all = std::mem::take(&mut *hold(&self.jobs));
                if all.is_empty() {
                    break;
                }
                work(all);
            }
            *hold(&self.work) = Some(work);
        }
    }
}

pub use own::*;

/// What `Path` can say about the disk itself, but not in a browser.
pub trait OnDisk {
    fn on_disk(&self) -> bool;
    fn is_a_file(&self) -> bool;
    fn is_a_folder(&self) -> bool;
}

impl OnDisk for std::path::Path {
    fn on_disk(&self) -> bool {
        fs::metadata(self).is_ok()
    }

    fn is_a_file(&self) -> bool {
        fs::metadata(self).is_ok_and(|about| about.is_file())
    }

    fn is_a_folder(&self) -> bool {
        fs::metadata(self).is_ok_and(|about| about.is_dir())
    }
}

/// Where programs keep their data. An error says why there is no such place.
pub fn app_data() -> Result<std::path::PathBuf, String> {
    #[cfg(target_family = "wasm")]
    return disk::refuses().map_or_else(|| Ok("/".into()), Err);
    #[cfg(not(target_family = "wasm"))]
    std::env::var_os("APPDATA").map(Into::into).ok_or_else(|| "Windows gave no folder for app data".into())
}

/// What the app says about the place that it runs in: on Windows, or in a browser.
pub const fn here(pc: &'static str, browser: &'static str) -> &'static str {
    if cfg!(target_family = "wasm") { browser } else { pc }
}

/// The time since the start of 1970.
pub fn since_1970() -> std::time::Duration {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default()
}
