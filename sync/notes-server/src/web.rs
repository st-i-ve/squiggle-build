//! The app for the browser: a folder of files that anybody in the private network may load. There
//! is nothing of the notes in them. Those need a token, as always.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::Response;
use notes_sync::files::hex;
use sha2::{Digest, Sha256};

/// Only our own code runs, and it talks to nobody but this server and the photos of Unsplash.
const RULES: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
    connect-src 'self' https://api.unsplash.com https://images.unsplash.com; img-src 'self' blob: data:; \
    media-src blob:; frame-src blob:; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

struct Page {
    bytes: Bytes,
    kind: &'static str,
    packed: bool,
    tag: String,
}

/// Every file, in memory, by its address. Files that are added later need a restart.
#[derive(Default)]
pub struct Site(HashMap<String, Page>);

fn kind(name: &str) -> Option<&'static str> {
    Some(match name.rsplit('.').next()? {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webmanifest" => "application/manifest+json",
        _ => return None,
    })
}

impl Site {
    /// `a.js.gz` is sent as `a.js`.
    pub fn read(folder: &Path) -> io::Result<Site> {
        let mut site = Site::default();
        let mut open = vec![(folder.to_path_buf(), String::new())];
        while let Some((folder, before)) = open.pop() {
            for entry in std::fs::read_dir(folder)? {
                let entry = entry?;
                let own = format!("{before}/{}", entry.file_name().to_string_lossy());
                if entry.file_type()?.is_dir() {
                    open.push((entry.path(), own));
                    continue;
                }
                let name = own.strip_suffix(".gz").unwrap_or(&own);
                let packed = name != own;
                let Some(kind) = kind(name) else { continue };
                if !packed && site.0.contains_key(name) {
                    continue;
                }
                let bytes = std::fs::read(entry.path())?;
                let tag = format!("\"{}\"", &hex(&Sha256::digest(&bytes))[..32]);
                site.0.insert(name.into(), Page { bytes: bytes.into(), kind, packed, tag });
            }
        }
        if !site.0.contains_key("/index.html") {
            return Err(io::Error::other("there is no index.html in it"));
        }
        Ok(site)
    }

    /// `None`: there is no such file.
    pub fn answer(&self, method: &Method, uri: &Uri, headers: &HeaderMap) -> Option<Response> {
        if method != Method::GET && method != Method::HEAD {
            return None;
        }
        let path = if uri.path() == "/" { "/index.html" } else { uri.path() };
        let page = self.0.get(path)?;
        let known = headers.get(header::IF_NONE_MATCH).is_some_and(|tag| tag.as_bytes() == page.tag.as_bytes());
        let mut response = Response::new(if known || method == Method::HEAD { Body::empty() } else { page.bytes.clone().into() });
        if known {
            *response.status_mut() = StatusCode::NOT_MODIFIED;
        }
        let all = response.headers_mut();
        let mut set = |name, value: &str| {
            if let Ok(value) = HeaderValue::from_str(value) {
                all.insert(name, value);
            }
        };
        set(header::CONTENT_TYPE, page.kind);
        set(header::ETAG, &page.tag);
        // Asked about every time, so that a new version is there at once.
        set(header::CACHE_CONTROL, "no-cache");
        set(header::CONTENT_SECURITY_POLICY, RULES);
        set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
        set(header::REFERRER_POLICY, "no-referrer");
        if page.packed {
            set(header::CONTENT_ENCODING, "gzip");
        }
        Some(response)
    }
}
