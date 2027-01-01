//! The requests. Every one needs a token but `/health`, the app itself and those of the account.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::Response;
use axum::routing::{get, post, put};
use http_body_util::BodyExt;
use notes_sync::client::is_private;
use notes_sync::files::hex;
use notes_sync::proto::{Key, Kind, LoginReady, Problem, Put, Sent, Wanted};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio_util::io::ReaderStream;

use crate::store::{Bad, Device, Store, not_a_file};
use crate::web::Site;

type App = Arc<Mutex<Store>>;

/// How long to wait for the next piece of an upload.
const PATIENCE: Duration = Duration::from_secs(60);

/// Whether the server may listen here.
pub fn check_address(address: SocketAddr, allow_public: bool) -> Result<(), String> {
    if allow_public || is_private(address.ip()) {
        return Ok(());
    }
    Err(format!(
        "{} is not a private address, so other people could reach the notes. Use this machine's \
         NetBird address, or say --allow-public if you are sure.",
        address.ip()
    ))
}

pub fn router(store: Store, site: Site) -> Router {
    let site = Arc::new(site);
    // Room for the few words around the page.
    let most = usize::try_from(store.limits.page).unwrap_or(usize::MAX).saturating_add(64 * 1024);
    Router::new()
        .route("/health", get(health))
        .route("/v1/login", get(has_login))
        .route("/v1/login/start", post(start_login))
        .route("/v1/login/finish", post(finish_login))
        .route("/v1/account/start", post(start_account))
        .route("/v1/account/finish", post(finish_account))
        .route("/v1/logout", post(log_out))
        .route("/v1/hello", get(hello))
        .route("/v1/changes", get(changes))
        .route("/v1/pages", get(pages))
        .route("/v1/search", get(search))
        .route("/v1/item/{kind}/{id}", get(get_item).put(put_item))
        .route("/v1/items", put(put_items))
        .route("/v1/items/wanted", put(wanted))
        .route("/v1/history/{kind}/{id}", get(history))
        .route("/v1/files/missing", put(missing))
        .route("/v1/file/{name}", get(get_file).put(put_file))
        .fallback(move |method: Method, uri: Uri, headers: HeaderMap| async move {
            site.answer(&method, &uri, &headers).unwrap_or_else(|| answer::<()>(Err(Bad::Missing)))
        })
        .layer(DefaultBodyLimit::max(most))
        .with_state(Arc::new(Mutex::new(store)))
}

pub async fn serve(
    listener: TcpListener,
    store: Store,
    site: Site,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router(store, site)).with_graceful_shutdown(stop).await
}

fn answer<T: Serialize>(result: Result<T, Bad>) -> Response {
    let (status, body) = match result {
        Ok(value) => (StatusCode::OK, serde_json::to_vec(&value)),
        Err(bad) => {
            let status = match bad {
                Bad::Token | Bad::Login => StatusCode::UNAUTHORIZED,
                Bad::Wait(_) => StatusCode::TOO_MANY_REQUESTS,
                Bad::ReadOnly => StatusCode::FORBIDDEN,
                Bad::Missing => StatusCode::NOT_FOUND,
                Bad::OtherServer => StatusCode::PRECONDITION_FAILED,
                Bad::TooBig(_) => StatusCode::PAYLOAD_TOO_LARGE,
                Bad::Request(_) => StatusCode::BAD_REQUEST,
                Bad::Broken(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            if let Bad::Broken(why) = &bad {
                eprintln!("error: {why}");
            }
            (status, serde_json::to_vec(&Problem { error: bad.to_string() }))
        }
    };
    let mut response = Response::new(Body::from(body.unwrap_or_default()));
    *response.status_mut() = status;
    let json = header::HeaderValue::from_static("application/json");
    response.headers_mut().insert(header::CONTENT_TYPE, json);
    response
}

/// Checks the token and does the work on a thread that may wait for the disk.
async fn with_store<T: Send + 'static>(
    app: &App,
    headers: &HeaderMap,
    work: impl FnOnce(&mut Store, &Device) -> Result<T, Bad> + Send + 'static,
) -> Result<T, Bad> {
    let sent = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
    let token = sent.and_then(|value| value.strip_prefix("Bearer ")).ok_or(Bad::Token)?.to_string();
    let app = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        let mut store = app.lock().unwrap_or_else(PoisonError::into_inner);
        let device = store.device(&token)?;
        work(&mut store, &device)
    });
    done.await.unwrap_or_else(|error| Err(Bad::Broken(error.to_string())))
}

fn key(kind: &str, id: String) -> Result<Key, Bad> {
    Ok(Key { kind: Kind::from_name(kind).ok_or(Bad::Missing)?, id })
}

async fn health(State(app): State<App>) -> Response {
    let check = move || app.lock().unwrap_or_else(PoisonError::into_inner).check();
    let result = tokio::task::spawn_blocking(check).await;
    let result = result.unwrap_or_else(|error| Err(Bad::Broken(error.to_string())));
    answer(result.map(|()| serde_json::json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") })))
}

async fn hello(State(app): State<App>, headers: HeaderMap) -> Response {
    answer(with_store(&app, &headers, |store, device| Ok(store.hello(device))).await)
}

/// For those who have no token yet.
async fn without_token<T: Send + 'static>(
    app: App,
    work: impl FnOnce(&mut Store) -> Result<T, Bad> + Send + 'static,
) -> Result<T, Bad> {
    let done = tokio::task::spawn_blocking(move || {
        work(&mut app.lock().unwrap_or_else(PoisonError::into_inner))
    });
    done.await.unwrap_or_else(|error| Err(Bad::Broken(error.to_string())))
}

async fn has_login(State(app): State<App>) -> Response {
    let email = without_token(app, |store| store.account_email()).await;
    answer(email.map(|email| LoginReady { ready: email.is_some(), handshake: true }))
}

/// For the account. `work` gets the token, or "".
async fn account<A: for<'a> serde::Deserialize<'a> + Send + 'static, T: Serialize + Send + 'static>(
    app: App,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
    work: impl FnOnce(&mut Store, &str, &A) -> Result<T, Bad> + Send + 'static,
) -> Response {
    // Another website can make a browser send something here, but not with this header.
    let json = headers.get(header::CONTENT_TYPE).is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    let sent = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
    let token = sent.and_then(|value| value.strip_prefix("Bearer ")).unwrap_or_default().to_string();
    answer(match read::<A>(body) {
        Ok(asked) if json => without_token(app, move |store| work(store, &token, &asked)).await,
        Ok(_) => Err(Bad::Request("Not understood".into())),
        Err(bad) => Err(bad),
    })
}

type Sending = Result<Bytes, BytesRejection>;

async fn start_login(State(app): State<App>, headers: HeaderMap, body: Sending) -> Response {
    account(app, &headers, body, |store, _, asked| store.start_login(asked)).await
}

async fn finish_login(State(app): State<App>, headers: HeaderMap, body: Sending) -> Response {
    account(app, &headers, body, |store, _, asked| store.finish_login(asked)).await
}

async fn start_account(State(app): State<App>, headers: HeaderMap, body: Sending) -> Response {
    account(app, &headers, body, |store, token, asked| store.start_account(token, asked)).await
}

async fn finish_account(State(app): State<App>, headers: HeaderMap, body: Sending) -> Response {
    account(app, &headers, body, |store, token, asked| store.finish_account(token, asked)).await
}

/// The token is good for nothing after this.
async fn log_out(State(app): State<App>, headers: HeaderMap) -> Response {
    answer(with_store(&app, &headers, |store, device| store.revoke(&device.name)).await)
}

type Questions = Query<HashMap<String, String>>;

async fn changes(State(app): State<App>, headers: HeaderMap, asked: Questions) -> Response {
    let after = asked.get("after").and_then(|after| after.parse().ok()).unwrap_or(0);
    answer(with_store(&app, &headers, move |store, _| store.changes(after)).await)
}

async fn pages(State(app): State<App>, headers: HeaderMap) -> Response {
    answer(with_store(&app, &headers, |store, _| store.pages()).await)
}

async fn search(State(app): State<App>, headers: HeaderMap, Query(asked): Questions) -> Response {
    let words = asked.get("q").cloned().unwrap_or_default();
    answer(with_store(&app, &headers, move |store, _| store.search(&words)).await)
}

async fn get_item(
    State(app): State<App>,
    headers: HeaderMap,
    Path((kind, id)): Path<(String, String)>,
    Query(asked): Questions,
) -> Response {
    let version = asked.get("version").and_then(|version| version.parse().ok());
    let work = move |store: &mut Store, _: &Device| store.get(&key(&kind, id)?, version);
    answer(with_store(&app, &headers, work).await)
}

async fn history(
    State(app): State<App>,
    headers: HeaderMap,
    Path((kind, id)): Path<(String, String)>,
) -> Response {
    let work = move |store: &mut Store, _: &Device| store.history(&key(&kind, id)?);
    answer(with_store(&app, &headers, work).await)
}

fn read<T: for<'a> serde::Deserialize<'a>>(body: Result<Bytes, BytesRejection>) -> Result<T, Bad> {
    let body = body.map_err(|error| match error.status() {
        StatusCode::PAYLOAD_TOO_LARGE => Bad::TooBig("This is too big for the server".into()),
        _ => Bad::Request("The request broke off".into()),
    })?;
    serde_json::from_slice(&body).map_err(|error| Bad::Request(format!("Not understood: {error}")))
}

async fn put_item(
    State(app): State<App>,
    headers: HeaderMap,
    Path((kind, id)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let work = move |store: &mut Store, device: &Device| {
        store.put(device, &key(&kind, id)?, &read::<Put>(body)?)
    };
    answer(with_store(&app, &headers, work).await)
}

async fn put_items(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let work = move |store: &mut Store, device: &Device| {
        store.put_all(device, &read::<Vec<Sent>>(body)?)
    };
    answer(with_store(&app, &headers, work).await)
}

async fn wanted(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let work = move |store: &mut Store, _: &Device| store.get_all(&read::<Vec<Wanted>>(body)?);
    answer(with_store(&app, &headers, work).await)
}

async fn missing(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let work = move |store: &mut Store, _: &Device| store.missing(&read::<Vec<String>>(body)?);
    answer(with_store(&app, &headers, work).await)
}

async fn get_file(
    State(app): State<App>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let work = move |store: &mut Store, _: &Device| store.file_path(&name).ok_or_else(not_a_file);
    let path = match with_store(&app, &headers, work).await {
        Ok(path) => path,
        Err(bad) => return answer::<()>(Err(bad)),
    };
    match tokio::fs::File::open(path).await {
        Ok(file) => {
            let size = file.metadata().await.map(|about| about.len());
            let mut response = Response::new(Body::from_stream(ReaderStream::new(file)));
            let kind = header::HeaderValue::from_static("application/octet-stream");
            response.headers_mut().insert(header::CONTENT_TYPE, kind);
            if let Ok(size) = size {
                response.headers_mut().insert(header::CONTENT_LENGTH, size.into());
            }
            response
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            answer::<()>(Err(Bad::Missing))
        }
        Err(error) => answer::<()>(Err(error.into())),
    }
}

async fn put_file(
    State(app): State<App>,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Body,
) -> Response {
    answer(take_file(&app, &headers, name, body).await)
}

async fn take_file(
    app: &App,
    headers: &HeaderMap,
    name: String,
    mut body: Body,
) -> Result<(), Bad> {
    let length = headers.get(header::CONTENT_LENGTH).and_then(|value| value.to_str().ok());
    let length = length.and_then(|value| value.parse::<u64>().ok()).unwrap_or(0);
    let wanted = name.clone();
    let (part, most) = with_store(app, headers, move |store, device| {
        if device.read_only {
            return Err(Bad::ReadOnly);
        }
        store.file_path(&wanted).ok_or_else(not_a_file)?;
        store.room_for(length)?;
        Ok((store.part_path(), store.limits.file))
    })
    .await?;

    let mut file = tokio::fs::File::create(&part).await?;
    let mut take = async || -> Result<u64, Bad> {
        let mut hash = Sha256::new();
        let mut size = 0;
        loop {
            let broken = |_| Bad::Request("The upload broke off".into());
            let next = tokio::time::timeout(PATIENCE, body.frame()).await.map_err(broken)?;
            let Some(frame) = next else { break };
            let frame = frame.map_err(|_| Bad::Request("The upload broke off".into()))?;
            let Ok(data) = frame.into_data() else { continue };
            size += data.len() as u64;
            if size > most {
                return Err(Bad::TooBig("This file is too big for the server".into()));
            }
            hash.update(&data);
            file.write_all(&data).await?;
        }
        file.sync_all().await?;
        if !name.starts_with(&hex(&hash.finalize())) {
            return Err(Bad::Request("The file arrived damaged".into()));
        }
        Ok(size)
    };
    let taken = take().await;
    let result = match taken {
        Ok(size) => {
            let part = part.clone();
            with_store(app, headers, move |store, _| store.add_file(&name, &part, size)).await
        }
        Err(bad) => Err(bad),
    };
    if result.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    result
}
