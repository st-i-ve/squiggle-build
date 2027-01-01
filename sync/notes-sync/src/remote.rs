//! What the sync steps need from a server, whoever talks to it.

use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use serde::de::DeserializeOwned;

use crate::proto::{Changes, Item, Key, Problem, Put, PutReply, Sent, Taken};

/// Why a request did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// No connection. Try again later.
    Offline(String),
    /// The token is wrong, revoked or read-only.
    Denied(String),
    /// More than the server takes.
    TooBig,
    /// The server's data was replaced: ask for the changes from the start.
    OtherServer,
    Other(String),
}

impl Fail {
    /// Nothing else will work now either.
    pub fn stops_all(&self) -> bool {
        matches!(self, Fail::Offline(_) | Fail::Denied(_) | Fail::OtherServer)
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Offline(why) => write!(f, "The server cannot be reached: {why}"),
            Fail::Denied(why) | Fail::Other(why) => f.write_str(why),
            Fail::TooBig => f.write_str("Too big for the server"),
            Fail::OtherServer => f.write_str("The server's data was replaced"),
        }
    }
}

impl std::error::Error for Fail {}

/// What the sync steps need from a server.
pub trait Remote {
    fn changes(&mut self, after: u64) -> Result<Changes, Fail>;
    fn get(&mut self, key: &Key) -> Result<Option<Item>, Fail>;
    fn put(&mut self, key: &Key, put: &Put) -> Result<PutReply, Fail>;
    /// Which of these attachments the server does not have.
    fn missing(&mut self, names: &[String]) -> Result<Vec<String>, Fail>;
    fn send_file(&mut self, name: &str, from: &Path) -> Result<(), Fail>;
    /// False: the server does not have it either.
    fn fetch_file(&mut self, name: &str, to: &Path) -> Result<bool, Fail>;

    // Many at once. Whoever can do better than one after the other does. Every answer is for the
    // job in the same place. After a failure that stops all, the rest is not tried.

    /// In this order: a page before the ones inside it.
    fn put_all(&mut self, puts: &[(Key, Put)]) -> Vec<Result<PutReply, Fail>> {
        in_turn(puts, |(key, put)| self.put(key, put))
    }

    /// May answer only the first ones, but at least one.
    fn get_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Fail>> {
        in_turn(keys, |key| self.get(key))
    }

    fn send_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<(), Fail>> {
        in_turn(files, |(name, from)| self.send_file(name, from))
    }

    fn fetch_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<bool, Fail>> {
        in_turn(files, |(name, to)| self.fetch_file(name, to))
    }
}

pub(crate) fn in_turn<T, R>(jobs: &[T], mut work: impl FnMut(&T) -> Result<R, Fail>) -> Vec<Result<R, Fail>> {
    let mut stop: Option<Fail> = None;
    let mut out = Vec::with_capacity(jobs.len());
    for job in jobs {
        let result = match &stop {
            Some(fail) => Err(fail.clone()),
            None => work(job),
        };
        if let Err(fail) = &result
            && fail.stops_all()
        {
            stop = Some(fail.clone());
        }
        out.push(result);
    }
    out
}

/// The same, for who cannot wait: a browser asks, and goes on with something else until the answer
/// is there.
#[allow(async_fn_in_trait)] // Everything stays on one thread.
pub trait Slow {
    async fn changes(&mut self, after: u64) -> Result<Changes, Fail>;
    async fn missing(&mut self, names: &[String]) -> Result<Vec<String>, Fail>;
    async fn put_all(&mut self, puts: &[(Key, Put)]) -> Vec<Result<PutReply, Fail>>;
    async fn get_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Fail>>;
    async fn send_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<(), Fail>>;
    async fn fetch_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<bool, Fail>>;
}

/// A `Remote` has its answer at once.
pub(crate) struct Quick<'a>(pub &'a mut dyn Remote);

impl Slow for Quick<'_> {
    async fn changes(&mut self, after: u64) -> Result<Changes, Fail> {
        self.0.changes(after)
    }

    async fn missing(&mut self, names: &[String]) -> Result<Vec<String>, Fail> {
        self.0.missing(names)
    }

    async fn put_all(&mut self, puts: &[(Key, Put)]) -> Vec<Result<PutReply, Fail>> {
        self.0.put_all(puts)
    }

    async fn get_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Fail>> {
        self.0.get_all(keys)
    }

    async fn send_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<(), Fail>> {
        self.0.send_files(files)
    }

    async fn fetch_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<bool, Fail>> {
        self.0.fetch_files(files)
    }
}

/// Runs something that never has to wait, such as anything with a `Quick`.
pub(crate) fn at_once<T>(work: impl Future<Output = T>) -> T {
    match pin!(work).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(done) => done,
        Poll::Pending => unreachable!("a `Quick` never waits"),
    }
}

/// What an answer means that is not a good one.
pub(crate) fn refusal(status: u16, text: &[u8]) -> Fail {
    let said = serde_json::from_slice::<Problem>(text)
        .map_or_else(|_| format!("The server answered with error {status}"), |p| p.error);
    match status {
        401 | 403 => Fail::Denied(said),
        412 => Fail::OtherServer,
        413 => Fail::TooBig,
        500.. => Fail::Offline(said),
        _ => Fail::Other(said),
    }
}

pub(crate) fn understand<T: DeserializeOwned>(text: &[u8]) -> Result<T, Fail> {
    serde_json::from_slice(text)
        .map_err(|_| Fail::Other("The server's answer makes no sense. Is this the right address?".into()))
}

/// So much is sent in one request, unless a single page is larger.
const BUNDLE: usize = 1024 * 1024;

/// The first of these, as JSON, that go into one request together.
pub(crate) fn bundle(puts: &[(Key, Put)], batch: usize, max_page: u64) -> Vec<String> {
    let most = BUNDLE.min(usize::try_from(max_page).unwrap_or(usize::MAX));
    let mut bundle: Vec<String> = Vec::new();
    let mut size = 0;
    for (key, put) in puts.iter().take(batch) {
        let sent = Sent { kind: key.kind, id: key.id.clone(), put: put.clone() };
        let Ok(text) = serde_json::to_string(&sent) else { break };
        if size + text.len() > most {
            break;
        }
        size += text.len() + 1;
        bundle.push(text);
    }
    bundle
}

/// What the server said to a bundle of this many.
pub(crate) fn taken(all: Vec<Taken>, sent: usize) -> Result<Vec<Result<PutReply, Fail>>, Fail> {
    if all.len() != sent {
        return Err(Fail::Offline("its answer was not complete".into()));
    }
    let each = all.into_iter().map(|taken| match taken {
        Taken::Accepted(version) => Ok(PutReply::Accepted(version)),
        Taken::Stale(version) => Ok(PutReply::Stale(version)),
        Taken::Refused(why) => Err(Fail::Other(why)),
    });
    Ok(each.collect())
}
