//! Talks to the server. Only ever to a private address: see DESIGN.md, "Security".

use std::fs::{self, File};
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use ureq::http::{Response, Uri};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, Body, Error};

use crate::files;
use crate::proto::{
    Changes, Found, Hello, Item, Key, PageMeta, Past, Problem, Put, PutReply, Sent, Taken, Wanted,
};

/// No answer of the server is longer than this, attachments aside.
const MOST_JSON: u64 = 256 * 1024 * 1024;
/// So much is sent in one request, unless a single page is larger.
const BUNDLE: usize = 1024 * 1024;
/// So many attachments travel at the same time, each over a connection of its own.
const SIDE_BY_SIDE: usize = 6;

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

fn in_turn<T, R>(jobs: &[T], mut work: impl FnMut(&T) -> Result<R, Fail>) -> Vec<Result<R, Fail>> {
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

/// The same on several threads.
fn side_by_side<T: Sync, R: Send>(
    jobs: &[T],
    work: impl Fn(&T) -> Result<R, Fail> + Sync,
) -> Vec<Result<R, Fail>> {
    if jobs.len() < 2 {
        return in_turn(jobs, work);
    }
    let next = AtomicUsize::new(0);
    let stop: Mutex<Option<Fail>> = Mutex::new(None);
    let done: Mutex<Vec<Option<Result<R, Fail>>>> = Mutex::new(jobs.iter().map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..SIDE_BY_SIDE.min(jobs.len()) {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some(job) = jobs.get(at) else { break };
                    let stopped = stop.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    let result = match stopped {
                        Some(fail) => Err(fail),
                        None => work(job),
                    };
                    if let Err(fail) = &result
                        && fail.stops_all()
                    {
                        *stop.lock().unwrap_or_else(PoisonError::into_inner) = Some(fail.clone());
                    }
                    done.lock().unwrap_or_else(PoisonError::into_inner)[at] = Some(result);
                }
            });
        }
    });
    let done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    let lost = || Err(Fail::Offline("it broke off".into()));
    done.into_iter().map(|result| result.unwrap_or_else(lost)).collect()
}

/// Whether an address belongs to a private network: this machine, a home or office network, or
/// the range that NetBird and similar networks use (100.64.0.0/10).
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => is_private(IpAddr::V4(ip)),
            None => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        },
    }
}

/// Looks names up as usual and drops every address that is not private.
#[derive(Debug)]
struct PrivateOnly;

impl Resolver for PrivateOnly {
    fn resolve(
        &self,
        uri: &Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let all = DefaultResolver::default().resolve(uri, config, timeout)?;
        let mut good = self.empty();
        for address in all.iter().filter(|address| is_private(address.ip())) {
            good.push(*address);
        }
        if good.is_empty() {
            let why = "this address is not in a private network, so nothing was sent";
            return Err(Error::Io(io::Error::other(why)));
        }
        Ok(good)
    }
}

/// `myserver:8484`, `http://100.80.1.2:8484/` and so on, as `http://host:port`.
pub fn clean_address(typed: &str) -> Result<String, String> {
    let typed = typed.trim().trim_end_matches('/');
    if typed.to_ascii_lowercase().starts_with("https://") {
        return Err("Use http:// here. NetBird already encrypts the connection.".into());
    }
    let host = match typed.get(..7) {
        Some(start) if start.eq_ignore_ascii_case("http://") => &typed[7..],
        _ => typed,
    };
    let good = |c: char| c.is_ascii_alphanumeric() || ".-:[]".contains(c);
    if host.is_empty() || !host.chars().all(good) {
        return Err("This is not an address. It looks like 100.80.1.2:8484".into());
    }
    let has_port = host.rsplit_once(':').is_some_and(|(before, port)| {
        port.parse::<u16>().is_ok() && (!before.contains(':') || before.ends_with(']'))
    });
    let address = if has_port { host.to_string() } else { format!("{host}:{DEFAULT_PORT}") };
    let full = format!("http://{address}");
    full.parse::<Uri>().map_err(|_| "This is not an address".to_string())?;
    Ok(full)
}

pub const DEFAULT_PORT: u16 = 8484;

pub struct Client {
    agent: Agent,
    address: String,
    token: String,
    hello: Option<Hello>,
}

impl Client {
    pub fn new(address: &str, token: &str) -> Result<Client, String> {
        let token = token.trim();
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        if token.is_empty() || !token.bytes().all(plain) {
            return Err("This is not a token".into());
        }
        let config = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .user_agent("notes-sync")
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .timeout_per_write(Some(Duration::from_secs(60)))
            .max_idle_connections_per_host(SIDE_BY_SIDE)
            .build();
        Ok(Client {
            agent: Agent::with_parts(config, DefaultConnector::default(), PrivateOnly),
            address: clean_address(address)?,
            token: token.into(),
            hello: None,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.address)
    }

    fn sign(&self) -> String {
        format!("Bearer {}", self.token)
    }

    fn get_json<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T, Fail> {
        let request = self.agent.get(self.url(path)).header("authorization", self.sign());
        let request = query.iter().fold(request, |request, (key, value)| request.query(*key, *value));
        read(request.call().map_err(offline)?)
    }

    fn put_json<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Fail> {
        let body = serde_json::to_vec(body).map_err(|error| Fail::Other(error.to_string()))?;
        self.put_bytes(path, &body)
    }

    fn put_bytes<T: DeserializeOwned>(&self, path: &str, body: &[u8]) -> Result<T, Fail> {
        let request = self
            .agent
            .put(self.url(path))
            .header("authorization", self.sign())
            .header("content-type", "application/json");
        read(request.send(body).map_err(offline)?)
    }

    /// Who we are to the server, and its limits. Asked once.
    pub fn hello(&mut self) -> Result<Hello, Fail> {
        if self.hello.is_none() {
            self.hello = Some(self.get_json("/v1/hello", &[])?);
        }
        self.hello.clone().ok_or(Fail::TooBig)
    }

    pub fn pages(&self) -> Result<Vec<PageMeta>, Fail> {
        self.get_json("/v1/pages", &[])
    }

    pub fn search(&self, words: &str) -> Result<Vec<Found>, Fail> {
        self.get_json("/v1/search", &[("q", words)])
    }

    pub fn history(&self, key: &Key) -> Result<Vec<Past>, Fail> {
        self.get_json(&format!("/v1/history/{}/{}", key.kind.name(), key.id), &[])
    }

    pub fn past(&self, key: &Key, version: u64) -> Result<Option<Item>, Fail> {
        self.get_json(&item_path(key), &[("version", &version.to_string())])
    }
}

impl Client {
    /// One request for all of these, which together are not too much for one.
    fn send_bundle(&self, bundle: &[String]) -> Result<Vec<Result<PutReply, Fail>>, Fail> {
        let body = format!("[{}]", bundle.join(","));
        let taken: Vec<Taken> = self.put_bytes("/v1/items", body.as_bytes())?;
        if taken.len() != bundle.len() {
            return Err(Fail::Offline("its answer was not complete".into()));
        }
        let each = taken.into_iter().map(|taken| match taken {
            Taken::Accepted(version) => Ok(PutReply::Accepted(version)),
            Taken::Stale(version) => Ok(PutReply::Stale(version)),
            Taken::Refused(why) => Err(Fail::Other(why)),
        });
        Ok(each.collect())
    }

    fn send_one(&self, name: &str, from: &Path, limit: u64) -> Result<(), Fail> {
        let local = |error: io::Error| Fail::Other(format!("{name} could not be read: {error}"));
        let file = File::open(from).map_err(local)?;
        let size = file.metadata().map_err(local)?.len();
        if size > limit {
            return Err(Fail::TooBig);
        }
        let request = self
            .agent
            .put(self.url(&format!("/v1/file/{name}")))
            .header("authorization", self.sign());
        let response = request.send(&file).map_err(offline)?;
        check(response).map(|_| ())
    }

    fn fetch_one(&self, name: &str, to: &Path, limit: u64) -> Result<bool, Fail> {
        let request = self
            .agent
            .get(self.url(&format!("/v1/file/{name}")))
            .header("authorization", self.sign());
        let response = request.call().map_err(offline)?;
        if response.status().as_u16() == 404 {
            return Ok(false);
        }
        let response = check(response)?;
        let mut body = response.into_body().into_with_config().limit(limit).reader();
        let local = |error: io::Error| Fail::Other(format!("{name} could not be saved: {error}"));
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder).map_err(local)?;
        }
        // The whole name: the same picture can be there with two endings, and both can be on
        // their way.
        let part = to.with_file_name(format!("{name}.sync-tmp"));
        let mut file = File::create(&part).map_err(local)?;
        let hash = files::copy(&mut body, &mut file).map_err(|e| Fail::Offline(e.to_string()))?;
        file.sync_all().map_err(local)?;
        drop(file);
        if !name.starts_with(&hash) {
            let _ = fs::remove_file(&part);
            return Err(Fail::Other(format!("{name} arrived damaged")));
        }
        fs::rename(&part, to).map_err(local)?;
        Ok(true)
    }
}

fn item_path(key: &Key) -> String {
    format!("/v1/item/{}/{}", key.kind.name(), key.id)
}

fn offline(error: Error) -> Fail {
    Fail::Offline(match error {
        Error::Io(error) => error.to_string(),
        Error::HostNotFound => "there is no such name in the network".into(),
        Error::Timeout(_) => "it did not answer in time".into(),
        other => other.to_string(),
    })
}

fn read<T: DeserializeOwned>(response: Response<Body>) -> Result<T, Fail> {
    let mut response = check(response)?;
    let text = response.body_mut().with_config().limit(MOST_JSON).read_to_vec();
    serde_json::from_slice(&text.map_err(offline)?)
        .map_err(|_| Fail::Other("The server's answer makes no sense. Is this the right address?".into()))
}

/// Turns every answer but a good one into an error.
fn check(mut response: Response<Body>) -> Result<Response<Body>, Fail> {
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(response);
    }
    let text = response.body_mut().with_config().limit(64 * 1024).read_to_vec().unwrap_or_default();
    let said = serde_json::from_slice::<Problem>(&text)
        .map_or_else(|_| format!("The server answered with error {status}"), |p| p.error);
    Err(match status {
        401 | 403 => Fail::Denied(said),
        412 => Fail::OtherServer,
        413 => Fail::TooBig,
        500.. => Fail::Offline(said),
        _ => Fail::Other(said),
    })
}

impl Remote for Client {
    fn changes(&mut self, after: u64) -> Result<Changes, Fail> {
        self.get_json("/v1/changes", &[("after", &after.to_string())])
    }

    fn get(&mut self, key: &Key) -> Result<Option<Item>, Fail> {
        self.get_json(&item_path(key), &[])
    }

    fn put(&mut self, key: &Key, put: &Put) -> Result<PutReply, Fail> {
        // Asked before sending: a server that stops reading halfway looks like a lost connection.
        let limit = self.hello()?.max_page;
        if serde_json::to_vec(&put.value).map_or(0, |bytes| bytes.len() as u64) > limit {
            return Err(Fail::TooBig);
        }
        self.put_json(&item_path(key), put)
    }

    fn missing(&mut self, names: &[String]) -> Result<Vec<String>, Fail> {
        self.put_json("/v1/files/missing", &names)
    }

    fn send_file(&mut self, name: &str, from: &Path) -> Result<(), Fail> {
        let limit = self.hello()?.max_file;
        self.send_one(name, from, limit)
    }

    fn fetch_file(&mut self, name: &str, to: &Path) -> Result<bool, Fail> {
        let limit = self.hello()?.max_file;
        self.fetch_one(name, to, limit)
    }

    fn put_all(&mut self, puts: &[(Key, Put)]) -> Vec<Result<PutReply, Fail>> {
        let hello = match self.hello() {
            Ok(hello) => hello,
            Err(fail) => return vec![Err(fail); puts.len()],
        };
        if hello.batch == 0 || puts.len() < 2 {
            return in_turn(puts, |(key, put)| self.put(key, put));
        }
        let most = BUNDLE.min(usize::try_from(hello.max_page).unwrap_or(usize::MAX));
        let mut out: Vec<Result<PutReply, Fail>> = Vec::with_capacity(puts.len());
        let mut at = 0;
        while at < puts.len() {
            let mut bundle: Vec<String> = Vec::new();
            let mut size = 0;
            for (key, put) in puts[at..].iter().take(hello.batch) {
                let sent = Sent { kind: key.kind, id: key.id.clone(), put: put.clone() };
                let Ok(text) = serde_json::to_string(&sent) else { break };
                if size + text.len() > most {
                    break;
                }
                size += text.len() + 1;
                bundle.push(text);
            }
            let result = if bundle.len() < 2 {
                // Large, or the last one. It also says when a page is too big.
                let (key, put) = &puts[at];
                Ok(vec![self.put(key, put)])
            } else {
                self.send_bundle(&bundle)
            };
            match result {
                Ok(each) => {
                    at += each.len();
                    out.extend(each);
                }
                Err(fail) => {
                    // Nothing is known about any of them. They are sent again as they are.
                    let fail = if fail.stops_all() { fail } else { Fail::Offline(fail.to_string()) };
                    out.push(Err(fail));
                }
            }
            if let Some(Err(fail)) = out.last()
                && fail.stops_all()
            {
                let fail = fail.clone();
                out.resize(puts.len(), Err(fail));
                break;
            }
        }
        out
    }

    fn get_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Fail>> {
        let batch = match self.hello() {
            Ok(hello) => hello.batch,
            Err(fail) => return vec![Err(fail); keys.len()],
        };
        if batch == 0 || keys.len() < 2 {
            return in_turn(keys, |key| self.get(key));
        }
        let wanted = keys.iter().take(batch).map(|key| Wanted { kind: key.kind, id: key.id.clone() });
        let wanted: Vec<Wanted> = wanted.collect();
        match self.put_json::<Vec<Option<Item>>>("/v1/items/wanted", &wanted) {
            Ok(items) => items.into_iter().take(wanted.len()).map(Ok).collect(),
            Err(fail) => vec![Err(fail); keys.len()],
        }
    }

    fn send_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<(), Fail>> {
        let limit = match self.hello() {
            Ok(hello) => hello.max_file,
            Err(fail) => return files.iter().map(|_| Err(fail.clone())).collect(),
        };
        side_by_side(files, |(name, from)| self.send_one(name, from, limit))
    }

    fn fetch_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<bool, Fail>> {
        let limit = match self.hello() {
            Ok(hello) => hello.max_file,
            Err(fail) => return files.iter().map(|_| Err(fail.clone())).collect(),
        };
        side_by_side(files, |(name, to)| self.fetch_one(name, to, limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses() {
        let private = |text: &str| is_private(text.parse().unwrap());
        for good in ["127.0.0.1", "10.1.2.3", "192.168.1.1", "172.20.0.1", "100.64.0.1",
            "100.127.255.1", "::1", "fd00::1", "::ffff:10.0.0.1"] {
            assert!(private(good), "{good}");
        }
        for bad in ["0.0.0.0", "8.8.8.8", "100.128.0.1", "100.63.0.1", "172.32.0.1", "::",
            "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!private(bad), "{bad}");
        }
    }

    #[test]
    fn addresses() {
        assert_eq!(clean_address(" myserver ").unwrap(), "http://myserver:8484");
        assert_eq!(clean_address("http://100.80.1.2:99/").unwrap(), "http://100.80.1.2:99");
        assert_eq!(clean_address("[fd00::1]").unwrap(), "http://[fd00::1]:8484");
        assert!(clean_address("https://notes.example").is_err());
        assert!(clean_address("a b").is_err());
        assert!(clean_address("user@host").is_err());
    }

    #[test]
    fn never_talks_to_a_public_address() {
        let client = Client::new("8.8.8.8:80", "abc").unwrap();
        let error = client.pages().unwrap_err();
        assert!(matches!(error, Fail::Offline(why) if why.contains("private")));
    }
}
