//! Talks to the server. Only ever to a private address: see DESIGN.md, "Security".

use std::fs::{self, File};
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use ureq::http::{Response, Uri};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, Body, Error};

use crate::files;
use crate::proto::{Changes, Found, Hello, Item, Key, PageMeta, Past, Problem, Put, PutReply};

/// No answer of the server is longer than this, attachments aside.
const MOST_JSON: u64 = 256 * 1024 * 1024;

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
        let request = self
            .agent
            .put(self.url(path))
            .header("authorization", self.sign())
            .header("content-type", "application/json");
        read(request.send(&body).map_err(offline)?)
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
        let local = |error: io::Error| Fail::Other(format!("{name} could not be read: {error}"));
        let file = File::open(from).map_err(local)?;
        let size = file.metadata().map_err(local)?.len();
        if size > self.hello()?.max_file {
            return Err(Fail::TooBig);
        }
        let request = self
            .agent
            .put(self.url(&format!("/v1/file/{name}")))
            .header("authorization", self.sign());
        let response = request.send(&file).map_err(offline)?;
        check(response).map(|_| ())
    }

    fn fetch_file(&mut self, name: &str, to: &Path) -> Result<bool, Fail> {
        let request = self
            .agent
            .get(self.url(&format!("/v1/file/{name}")))
            .header("authorization", self.sign());
        let response = request.call().map_err(offline)?;
        if response.status().as_u16() == 404 {
            return Ok(false);
        }
        let response = check(response)?;
        let limit = self.hello()?.max_file;
        let mut body = response.into_body().into_with_config().limit(limit).reader();
        let local = |error: io::Error| Fail::Other(format!("{name} could not be saved: {error}"));
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder).map_err(local)?;
        }
        let part = to.with_extension("sync-tmp");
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
