//! Photos from unsplash.com, to choose a cover from. Nothing is asked of Unsplash before the user
//! opens that tab with a key of their own, and what is sent is the key and the words searched for.
//! The chosen photo is copied into the notes' folder like any other picture.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
#[cfg(not(target_family = "wasm"))]
use std::sync::OnceLock;
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

use serde_json::{Value, json};
use slint::{ComponentHandle, Model, VecModel};
#[cfg(not(target_family = "wasm"))]
use ureq::Agent;
#[cfg(not(target_family = "wasm"))]
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::media::{self, Pixels};
use crate::ui::{PageTools, ToolPhoto};
use crate::workspace::settings;
use crate::{pagetools, say, to_image, with_app};

const API: &str = "https://api.unsplash.com/";
const PICTURES: &str = "https://images.unsplash.com/";
/// Unsplash asks for these at the end of links to it.
const FROM: &str = "utm_source=squiggle&utm_medium=referral";
const KEY: &str = "unsplash-key";
const PAGE: usize = 24;
const MOST_ANSWER: u64 = 4_000_000;
const MOST_PICTURE: u64 = 40_000_000;

#[derive(Clone)]
struct Photo {
    /// The address of the picture, with options still to be added.
    raw: String,
    /// Tells Unsplash that the photo is used, which is what its photographers are shown.
    used: String,
    by: String,
    by_url: String,
    label: String,
}

thread_local! {
    static SHOWN: Rc<VecModel<ToolPhoto>> = Rc::default();
    static PHOTOS: RefCell<Vec<Photo>> = const { RefCell::new(Vec::new()) };
    /// The search on the screen: its number, its words and the pages that were read.
    static SEARCH: Cell<u32> = const { Cell::new(0) };
    static WORDS: RefCell<String> = const { RefCell::new(String::new()) };
    static PAGES: Cell<usize> = const { Cell::new(0) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

#[cfg(not(target_family = "wasm"))]
/// The certificates that Windows trusts, checked by Windows.
pub fn tls() -> TlsConfig {
    TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build()
}

#[cfg(not(target_family = "wasm"))]
fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        Agent::config_builder()
            .https_only(true)
            .timeout_global(Some(Duration::from_secs(40)))
            .tls_config(tls())
            .user_agent("squiggle")
            .build()
            .into()
    })
}

fn key() -> String {
    settings::get(|s| s.text(KEY, ""))
}

fn show(problem: &str) {
    with_app(|app| {
        let tools = app.global::<PageTools>();
        tools.set_photos(SHOWN.with(|shown| shown.clone().into()));
        tools.set_photos_key(!key().is_empty());
        tools.set_photos_busy(BUSY.get());
        tools.set_photos_problem(problem.into());
    });
}

/// The tab was opened.
pub fn open() {
    show("");
    if !key().is_empty() && PAGES.get() == 0 && !BUSY.get() {
        search(&WORDS.take());
    }
}

pub fn set_key(typed: &str) {
    let typed = typed.trim();
    if !typed.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
        return show("This is not an access key. It is one word of letters and numbers.");
    }
    settings::set(KEY, typed);
    PAGES.set(0);
    if typed.is_empty() {
        PHOTOS.take();
        SHOWN.with(|shown| shown.set_vec(Vec::new()));
        return show("");
    }
    search("");
}

pub fn register() {
    crate::os::thread::spawn(|| media::open_address("https://unsplash.com/oauth/applications"));
}

/// Without words: the photos Unsplash shows on its first page.
pub fn search(words: &str) {
    WORDS.replace(words.trim().to_string());
    SEARCH.set(SEARCH.get() + 1);
    PAGES.set(0);
    PHOTOS.take();
    SHOWN.with(|shown| shown.set_vec(Vec::new()));
    BUSY.set(false);
    more();
}

pub fn more() {
    if BUSY.replace(true) || key().is_empty() {
        return;
    }
    show("");
    let (number, page, key) = (SEARCH.get(), PAGES.get() + 1, key());
    let words = WORDS.with_borrow(Clone::clone);
    let address = if words.is_empty() {
        format!("{API}photos?per_page={PAGE}&page={page}")
    } else {
        let words = escape(&words);
        format!("{API}search/photos?query={words}&orientation=landscape&per_page={PAGE}&page={page}")
    };
    aside!({
        let found = answer!(ask(&address, &key)).map(|answer| photos(&answer));
        let _ = slint::invoke_from_event_loop(move || arrived(number, page, found));
    });
}

fn arrived(number: u32, page: usize, found: Result<Vec<Photo>, String>) {
    if number != SEARCH.get() {
        return; // Something else is searched for by now.
    }
    BUSY.set(false);
    let new = match found {
        Ok(new) => new,
        Err(problem) => return show(&problem),
    };
    PAGES.set(page);
    let start = PHOTOS.with_borrow(Vec::len);
    if new.is_empty() {
        return show(if start == 0 { "Nothing found" } else { "" });
    }
    SHOWN.with(|shown| {
        shown.extend(new.iter().map(|photo| ToolPhoto {
            picture: slint::Image::default(),
            by: photo.by.as_str().into(),
            label: photo.label.as_str().into(),
        }));
    });
    let small: Vec<String> = new.iter().map(|photo| sized(&photo.raw, 320, 70)).collect();
    PHOTOS.with_borrow_mut(|photos| photos.extend(new));
    show("");
    // A few at a time, so that the first ones are there soon.
    const LINES: usize = 4;
    for line in 0..LINES {
        let small: Vec<(usize, String)> =
            small.iter().cloned().enumerate().skip(line).step_by(LINES).collect();
        aside!({
            for (at, address) in small {
                let Some(pixels) = answer!(fetch_small(&address)) else { continue };
                let _ = slint::invoke_from_event_loop(move || {
                    if number != SEARCH.get() {
                        return;
                    }
                    SHOWN.with(|shown| {
                        if let Some(mut row) = shown.row_data(start + at) {
                            row.picture = to_image(&pixels);
                            shown.set_row_data(start + at, row);
                        }
                    });
                });
            }
        });
    }
}

/// Copies the photo into the notes' folder and makes it the cover of the open page.
pub fn pick(at: usize) {
    let Some(photo) = PHOTOS.with_borrow(|photos| photos.get(at).cloned()) else { return };
    let Some(folder) = crate::files() else {
        return say("This session saves nothing, so it cannot keep files");
    };
    if BUSY.replace(true) {
        return;
    }
    show("");
    let (key, page) = (key(), pagetools::page_now());
    aside!({
        let kept = answer!(keep(&photo, &folder));
        if kept.is_ok() && photo.used.starts_with(API) {
            let _ = answer!(ask(&photo.used, &key));
        }
        let _ = slint::invoke_from_event_loop(move || {
            BUSY.set(false);
            match kept {
                Ok((file, pixels)) => {
                    let cover = json!({
                        "file": file, "name": photo.label, "by": photo.by, "by-url": photo.by_url,
                    });
                    show("");
                    pagetools::use_cover(page, cover, file, to_image(&pixels));
                }
                Err(problem) => show(&problem),
            }
        });
    });
}

/// Keeps the bytes of a photo like those of any other picture.
fn keep_photo(mut bytes: &[u8], folder: &std::path::Path) -> Result<(String, Pixels), String> {
    let failed = |_| "The photo could not be saved".to_string();
    let kept = media::keep_from("photo.jpg", &mut bytes, folder).map_err(failed)?;
    let path = media::kept_path(folder, &kept.file).ok_or("The photo could not be saved")?;
    match media::read_picture(&path) {
        Some((pixels, _)) => Ok((kept.file, pixels)),
        None => Err("This photo cannot be read".into()),
    }
}

fn understand(text: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(text).map_err(|_| "Unsplash answered something unexpected".into())
}

fn refusal(status: u16) -> String {
    match status {
        401 => "Unsplash does not know this access key".into(),
        403 | 429 => "The key's searches for this hour are used up. Try again later.".into(),
        0 => "Unsplash cannot be reached".into(),
        status => format!("Unsplash answered with error {status}"),
    }
}

fn small_picture(bytes: &[u8]) -> Option<Pixels> {
    let picture = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = picture.dimensions();
    Some(Pixels { bytes: picture.into_raw(), w, h })
}

#[cfg(not(target_family = "wasm"))]
mod asking {
    use super::*;

    fn why(error: ureq::Error) -> String {
        refusal(if let ureq::Error::StatusCode(code) = error { code } else { 0 })
    }

    pub fn keep(photo: &Photo, folder: &std::path::Path) -> Result<(String, Pixels), String> {
        let mut answer = agent().get(sized(&photo.raw, 2400, 82)).call().map_err(why)?;
        let bytes = answer.body_mut().with_config().limit(MOST_PICTURE).read_to_vec().map_err(why)?;
        keep_photo(&bytes, folder)
    }

    pub fn ask(address: &str, key: &str) -> Result<Value, String> {
        let mut answer = agent()
            .get(address)
            .header("Accept-Version", "v1")
            .header("Authorization", format!("Client-ID {key}"))
            .call()
            .map_err(why)?;
        understand(&answer.body_mut().with_config().limit(MOST_ANSWER).read_to_vec().map_err(why)?)
    }

    pub fn fetch_small(address: &str) -> Option<Pixels> {
        let mut answer = agent().get(address).call().ok()?;
        small_picture(&answer.body_mut().with_config().limit(MOST_ANSWER).read_to_vec().ok()?)
    }
}

#[cfg(target_family = "wasm")]
mod asking {
    use super::*;

    async fn get(address: &str, headers: &[(&str, &str)], most: u64) -> Result<Vec<u8>, String> {
        match crate::io::fetch(address, headers).await {
            Some((200..300, bytes)) if bytes.len() as u64 <= most => Ok(bytes),
            Some((200..300, _)) => Err("This photo is too large".into()),
            other => Err(refusal(other.map_or(0, |(status, _)| status))),
        }
    }

    pub async fn keep(photo: &Photo, folder: &std::path::Path) -> Result<(String, Pixels), String> {
        keep_photo(&get(&sized(&photo.raw, 2400, 82), &[], MOST_PICTURE).await?, folder)
    }

    pub async fn ask(address: &str, key: &str) -> Result<Value, String> {
        let key = format!("Client-ID {key}");
        understand(&get(address, &[("Accept-Version", "v1"), ("Authorization", &key)], MOST_ANSWER).await?)
    }

    pub async fn fetch_small(address: &str) -> Option<Pixels> {
        small_picture(&get(address, &[], MOST_ANSWER).await.ok()?)
    }
}

use asking::{ask, fetch_small, keep};

fn sized(raw: &str, width: u32, quality: u32) -> String {
    let and = if raw.contains('?') { '&' } else { '?' };
    format!("{raw}{and}w={width}&q={quality}&fm=jpg&fit=max")
}

/// A search has its photos in "results", the first page is only a list.
fn photos(answer: &Value) -> Vec<Photo> {
    let list = answer["results"].as_array().or(answer.as_array());
    let read = |photo: &Value| {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let raw = text(&photo["urls"]["raw"]);
        let by_url = text(&photo["user"]["links"]["html"]);
        let known = by_url.starts_with("https://unsplash.com/");
        // Others are for paying members only.
        raw.starts_with(PICTURES).then(|| Photo {
            raw,
            used: text(&photo["links"]["download_location"]),
            by: text(&photo["user"]["name"]),
            by_url: if known { format!("{by_url}?{FROM}") } else { String::new() },
            label: photo["alt_description"].as_str().unwrap_or("Photo").to_string(),
        })
    };
    list.into_iter().flatten().filter_map(read).collect()
}

fn escape(words: &str) -> String {
    let mut out = String::new();
    for byte in words.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
