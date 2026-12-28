//! What is served besides the app: the pages agents made, and the files a save offers.
//!
//! An agent's page is hostile. It comes from the app's own host, so the `sandbox` of its
//! policy is the only wall between its scripts and a server that runs commands on every
//! machine of its owner: every answer for one carries it, and none knows of a cookie.

use crate::{Web, login::SessionId, pages, serve::Peer};
use axum::{
    Extension, Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, Uri, header},
    middleware,
    response::{IntoResponse, Response},
    routing::get,
};
use beep_app::{
    agents::artifacts::{Pages, Route, read_sibling, route},
    fleet::Fleet,
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::runtime::Handle;
use tokio_util::io::ReaderStream;

/// How long a saved file that nothing downloads stays, and its address works: a save can end
/// while its page has no connection.
const KEPT: Duration = Duration::from_secs(10 * 60);
const EMBEDS: HeaderName = HeaderName::from_static("cross-origin-resource-policy");

/// The saved files that wait to be downloaded, each by the token in its address.
#[derive(Clone)]
pub(crate) struct Downloads {
    /// Where saves are written. Only what is in it is offered, and it is deleted from it.
    saves: Arc<FsPath>,
    offered: Arc<Mutex<HashMap<String, Offered>>>,
    runtime: Handle,
}

struct Offered {
    session: SessionId,
    path: PathBuf,
}

impl Downloads {
    /// Runs inside a Tokio runtime.
    pub(crate) fn new(saves: PathBuf) -> Self {
        Self {
            saves: saves.into(),
            offered: Arc::default(),
            runtime: Handle::current(),
        }
    }

    fn offered(&self) -> MutexGuard<'_, HashMap<String, Offered>> {
        // Each change is one insert or remove, so a panic leaves nothing half done.
        self.offered.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `path` as it really is, when it is a file in the saves folder.
    fn saved(&self, path: &FsPath) -> Option<PathBuf> {
        let real = path.canonicalize().ok()?;
        let saves = self.saves.canonicalize().ok()?;

        (real.starts_with(saves) && real.is_file()).then_some(real)
    }

    /// A token with which `session` downloads `path` once, `None` for what is not a file
    /// that was saved.
    pub(crate) fn offer(&self, session: SessionId, path: &FsPath) -> Option<String> {
        let path = self.saved(path)?;
        let token = hex::encode(rand::random::<[u8; 32]>());
        let left = path.clone();
        self.offered()
            .insert(token.clone(), Offered { session, path });

        let (downloads, spent) = (self.clone(), token.clone());
        self.runtime.spawn(async move {
            tokio::time::sleep(KEPT).await;
            // A token that is gone took its file along.
            if downloads.offered().remove(&spent).is_some() {
                downloads.remove(&left);
            }
        });

        Some(token)
    }

    /// Deletes a saved file that no page will download.
    pub(crate) fn discard(&self, path: &FsPath) {
        if let Some(path) = self.saved(path) {
            self.remove(&path);
        }
    }

    /// Removes the saved file, and the folders the save made for it.
    fn remove(&self, path: &FsPath) {
        if let Err(e) = std::fs::remove_file(path) {
            log::warn!("removing a saved file: {e}");
        }

        let Ok(saves) = self.saves.canonicalize() else {
            return;
        };
        for folder in path.ancestors().skip(1) {
            // One that still holds something stays.
            if folder == saves || std::fs::remove_dir(folder).is_err() {
                return;
            }
        }
    }

    /// The file `token` names, once, for the session it was offered to.
    fn take(&self, token: &str, session: SessionId) -> Option<PathBuf> {
        let mut offered = self.offered();
        if offered.get(token)?.session != session {
            return None;
        }

        offered.remove(token).map(|found| found.path)
    }
}

pub(crate) fn router(web: Web) -> Router {
    Router::new()
        .route("/preview", get(preview))
        .route("/preview/", get(preview))
        .route("/preview/{*path}", get(preview))
        .route("/download/{token}", get(download))
        .layer(middleware::map_response(closed))
        .with_state(web)
}

/// What every answer here has, those the framework makes itself too. A handler's own policy
/// stands, and must sandbox.
async fn closed(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.remove(header::SET_COOKIE);
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static("sandbox; default-src 'none'"));
    headers
        .entry(EMBEDS)
        .or_insert(HeaderValue::from_static("same-origin"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("microphone=(), camera=(), geolocation=(), display-capture=()"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

    response
}

/// The page `request` asks for, while the page that made it is still there.
async fn kept(web: &Web, request: Request<Vec<u8>>) -> Option<axum::http::Response<Vec<u8>>> {
    let pages = web.app.try_state::<Pages>()?;
    let label = pages.made_by(&request)?;
    web.hub.session_of(label).await?;

    Some(match route(&pages, &request) {
        Route::Done(response) => response,
        Route::Read(file) => {
            let fleet = web.app.try_state::<Arc<Fleet>>()?.inner().clone();
            file.serve(|at| async move { read_sibling(&fleet, at).await })
                .await
        }
    })
}

/// No cookie counts here: a sandboxed page's requests have none, and the token alone names
/// what is read.
async fn preview(State(web): State<Web>, headers: HeaderMap, uri: Uri) -> Response {
    let Some(site) = pages::site(&web, &headers) else {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    };
    // The app's `script-src` takes any script of its host, so a page of the app's own gets what
    // is here in a frame alone. A previewed page has an opaque origin: its requests are foreign.
    let own = headers
        .get("sec-fetch-site")
        .is_some_and(|from| from == "same-origin");
    if own
        && headers
            .get("sec-fetch-dest")
            .is_none_or(|to| to != "iframe")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let request = Request::builder()
        .uri(format!("{}{}", site.origin, uri.path()))
        .body(Vec::new());
    let Ok(request) = request else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(mut response) = kept(&web, request).await else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let Some(policy) = response
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|policy| policy.to_str().ok())
        .and_then(|policy| {
            HeaderValue::from_str(&format!("{policy}; frame-ancestors 'self'")).ok()
        })
    else {
        return response.map(Body::from).into_response();
    };
    // The page's origin is opaque, so what it loads from beside it is cross-origin to it.
    let document = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|mime| mime.as_bytes().starts_with(b"text/html"));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    if !document {
        headers.insert(EMBEDS, HeaderValue::from_static("cross-origin"));
    }

    response.map(Body::from).into_response()
}

/// `name` as an attachment's header gives it (RFC 6266): plain for what reads nothing else,
/// and whole.
fn attachment(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            '"' | '\\' => '_',
            ' ' => ' ',
            c if c.is_ascii_graphic() => c,
            _ => '_',
        })
        .collect();
    let whole = utf8_percent_encode(name, NON_ALPHANUMERIC);

    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{whole}")
}

/// Streams the file, and deletes it: its token works once.
async fn file(downloads: &Downloads, path: PathBuf) -> std::io::Result<Response> {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let file = tokio::fs::File::open(&path).await?;
    let length = file.metadata().await?.len();
    // The open file still reads.
    downloads.remove(&path);

    let mut response = Body::from_stream(ReaderStream::new(file)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_LENGTH, length.into());
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox"),
    );
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(disposition) = HeaderValue::from_str(&attachment(&name)) {
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }

    Ok(response)
}

async fn download(
    State(web): State<Web>,
    method: Method,
    Path(token): Path<String>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    let Some(site) = pages::site(&web, &headers) else {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    };
    if pages::foreign(&headers, &site) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // A look at the headers must not spend the token.
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let session = match pages::logged_in(&web, &peer, &headers).await {
        Ok(session) => session,
        Err(response) => return *response,
    };
    let Some(path) = web.downloads.take(&token, session) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    file(&web.downloads, path).await.unwrap_or_else(|e| {
        log::warn!("a download: {e}");
        StatusCode::NOT_FOUND.into_response()
    })
}

#[cfg(test)]
#[path = "tests/previews.rs"]
mod tests;
