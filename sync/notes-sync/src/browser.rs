//! Talks to the server from a browser: only ever to the one that the page itself came from.

use std::io;
use std::path::{Path, PathBuf};

use js_sys::{Array, Promise, Uint8Array};
use notes_model::os::fs::{self, File};
use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::files;
use crate::proto::{Changes, Hello, Item, Key, LoggedIn, Login, LoginReady, Past, Put, PutReply, Taken, Wanted};
pub use crate::remote::{Fail, Slow};
use crate::remote::{bundle, refusal, taken, understand};

#[wasm_bindgen(inline_js = r#"
export async function ask_server(method, path, token, body) {
  const headers = { authorization: "Bearer " + token };
  if (body && !path.startsWith("/v1/file/")) headers["content-type"] = "application/json";
  const answer = await fetch(path, {
    method, headers, body, cache: "no-store", credentials: "omit", redirect: "error",
    signal: AbortSignal.timeout(120000),
  });
  return [answer.status, new Uint8Array(await answer.arrayBuffer())];
}
"#)]
extern "C" {
    fn ask_server(method: &str, path: &str, token: &str, body: Option<Uint8Array>) -> Promise;
}

async fn ask(method: &str, path: &str, token: &str, body: Option<&[u8]>) -> Result<(u16, Vec<u8>), Fail> {
    let answer = JsFuture::from(ask_server(method, path, token, body.map(Uint8Array::from))).await;
    let answer = Array::from(&answer.map_err(|_| Fail::Offline("it did not answer".into()))?);
    Ok((answer.get(0).as_f64().unwrap_or(0.0) as u16, Uint8Array::new(&answer.get(1)).to_vec()))
}

/// Whether the page came from a server that knows a name and a password.
pub async fn has_login() -> bool {
    let answer = ask("GET", "/v1/login", "", None).await;
    answer.is_ok_and(|(status, text)| status == 200 && understand::<LoginReady>(&text).is_ok_and(|it| it.ready))
}

/// `Fail::Denied`: the name or the password is wrong.
pub async fn log_in(login: &Login) -> Result<LoggedIn, Fail> {
    let body = serde_json::to_vec(login).map_err(|error| Fail::Other(error.to_string()))?;
    let (status, text) = ask("POST", "/v1/login", "", Some(&body)).await?;
    if status == 200 { understand(&text) } else { Err(refusal(status, &text)) }
}

pub struct Client {
    token: String,
    hello: Option<Hello>,
}

impl Client {
    /// The address is always that of the page.
    pub fn new(_: &str, token: &str) -> Result<Client, String> {
        let token = token.trim();
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        if token.is_empty() || !token.bytes().all(plain) {
            return Err("This is not a token".into());
        }
        Ok(Client { token: token.into(), hello: None })
    }

    async fn ask(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<(u16, Vec<u8>), Fail> {
        ask(method, path, &self.token, body).await
    }

    async fn json<T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<T, Fail> {
        let (status, text) = self.ask(method, path, body).await?;
        if (200..300).contains(&status) { understand(&text) } else { Err(refusal(status, &text)) }
    }

    async fn put_json<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Fail> {
        let body = serde_json::to_vec(body).map_err(|error| Fail::Other(error.to_string()))?;
        self.json("PUT", path, Some(&body)).await
    }

    /// Who we are to the server, and its limits. Asked once.
    pub async fn hello(&mut self) -> Result<Hello, Fail> {
        if self.hello.is_none() {
            self.hello = Some(self.json("GET", "/v1/hello", None).await?);
        }
        self.hello.clone().ok_or(Fail::TooBig)
    }

    /// The token is good for nothing after this.
    pub async fn log_out(&self) -> Result<(), Fail> {
        self.json::<()>("POST", "/v1/logout", None).await
    }

    pub async fn history(&self, key: &Key) -> Result<Vec<Past>, Fail> {
        self.json("GET", &format!("/v1/history/{}/{}", key.kind.name(), key.id), None).await
    }

    pub async fn past(&self, key: &Key, version: u64) -> Result<Option<Item>, Fail> {
        self.json("GET", &format!("{}?version={version}", item_path(key)), None).await
    }

    async fn put(&self, key: &Key, put: &Put, limit: u64) -> Result<PutReply, Fail> {
        if serde_json::to_vec(&put.value).map_or(0, |bytes| bytes.len() as u64) > limit {
            return Err(Fail::TooBig);
        }
        self.put_json(&item_path(key), put).await
    }

    async fn send_one(&self, name: &str, from: &Path, limit: u64) -> Result<(), Fail> {
        let bytes = fs::read(from).map_err(|error| Fail::Other(format!("{name} could not be read: {error}")))?;
        if bytes.len() as u64 > limit {
            return Err(Fail::TooBig);
        }
        let (status, text) = self.ask("PUT", &format!("/v1/file/{name}"), Some(&bytes)).await?;
        if (200..300).contains(&status) { Ok(()) } else { Err(refusal(status, &text)) }
    }

    async fn fetch_one(&self, name: &str, to: &Path, limit: u64) -> Result<bool, Fail> {
        let (status, bytes) = self.ask("GET", &format!("/v1/file/{name}"), None).await?;
        match status {
            404 => return Ok(false),
            200..300 if bytes.len() as u64 > limit => return Err(Fail::TooBig),
            200..300 => {}
            _ => return Err(refusal(status, &bytes)),
        }
        let keep = || -> io::Result<bool> {
            if let Some(folder) = to.parent() {
                fs::create_dir_all(folder)?;
            }
            let part = to.with_file_name(format!("{name}.sync-tmp"));
            let hash = files::copy(&mut bytes.as_slice(), &mut File::create(&part)?)?;
            if !name.starts_with(&hash) {
                let _ = fs::remove_file(&part);
                return Ok(false);
            }
            fs::rename(&part, to)?;
            Ok(true)
        };
        match keep() {
            Ok(true) => Ok(true),
            Ok(false) => Err(Fail::Other(format!("{name} arrived damaged"))),
            Err(error) => Err(Fail::Other(format!("{name} could not be saved: {error}"))),
        }
    }
}

fn item_path(key: &Key) -> String {
    format!("/v1/item/{}/{}", key.kind.name(), key.id)
}

/// One after the other, until something stops all.
macro_rules! in_turn {
    ($jobs:expr, $job:pat => $work:expr) => {{
        let mut stop: Option<Fail> = None;
        let mut out = Vec::new();
        for $job in $jobs {
            let result = match &stop {
                Some(fail) => Err(fail.clone()),
                None => $work.await,
            };
            if let Err(fail) = &result
                && fail.stops_all()
            {
                stop = Some(fail.clone());
            }
            out.push(result);
        }
        out
    }};
}

impl Slow for Client {
    async fn changes(&mut self, after: u64) -> Result<Changes, Fail> {
        self.json("GET", &format!("/v1/changes?after={after}"), None).await
    }

    async fn missing(&mut self, names: &[String]) -> Result<Vec<String>, Fail> {
        self.put_json("/v1/files/missing", &names).await
    }

    async fn put_all(&mut self, puts: &[(Key, Put)]) -> Vec<Result<PutReply, Fail>> {
        // Asked before sending: a server that stops reading halfway looks like a lost connection.
        let hello = match self.hello().await {
            Ok(hello) => hello,
            Err(fail) => return vec![Err(fail); puts.len()],
        };
        let mut out: Vec<Result<PutReply, Fail>> = Vec::with_capacity(puts.len());
        while out.len() < puts.len() {
            let left = &puts[out.len()..];
            let bundle = bundle(left, hello.batch, hello.max_page);
            let result = if bundle.len() < 2 {
                // Large, or the last one. It also says when a page is too big.
                Ok(vec![self.put(&left[0].0, &left[0].1, hello.max_page).await])
            } else {
                let body = format!("[{}]", bundle.join(","));
                let all = self.json::<Vec<Taken>>("PUT", "/v1/items", Some(body.as_bytes())).await;
                all.and_then(|all| taken(all, bundle.len()))
            };
            match result {
                Ok(each) => out.extend(each),
                // Nothing is known about any of them. They are sent again as they are.
                Err(fail) => out.push(Err(if fail.stops_all() { fail } else { Fail::Offline(fail.to_string()) })),
            }
            if let Some(Err(fail)) = out.last()
                && fail.stops_all()
            {
                let fail = fail.clone();
                out.resize(puts.len(), Err(fail));
            }
        }
        out
    }

    async fn get_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Fail>> {
        let batch = match self.hello().await {
            Ok(hello) => hello.batch,
            Err(fail) => return vec![Err(fail); keys.len()],
        };
        if batch == 0 || keys.len() < 2 {
            return in_turn!(keys, key => self.json("GET", &item_path(key), None));
        }
        let wanted = keys.iter().take(batch).map(|key| Wanted { kind: key.kind, id: key.id.clone() });
        let wanted: Vec<Wanted> = wanted.collect();
        match self.put_json::<Vec<Option<Item>>>("/v1/items/wanted", &wanted).await {
            Ok(items) => items.into_iter().take(wanted.len()).map(Ok).collect(),
            Err(fail) => vec![Err(fail); keys.len()],
        }
    }

    async fn send_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<(), Fail>> {
        let limit = match self.hello().await {
            Ok(hello) => hello.max_file,
            Err(fail) => return files.iter().map(|_| Err(fail.clone())).collect(),
        };
        in_turn!(files, (name, from) => self.send_one(name, from, limit))
    }

    async fn fetch_files(&mut self, files: &[(String, PathBuf)]) -> Vec<Result<bool, Fail>> {
        let limit = match self.hello().await {
            Ok(hello) => hello.max_file,
            Err(fail) => return files.iter().map(|_| Err(fail.clone())).collect(),
        };
        in_turn!(files, (name, to) => self.fetch_one(name, to, limit))
    }
}
