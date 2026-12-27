//! What is served besides the app: the pages agents made, and the files a save offers.
//!
//! An agent's page is hostile. It comes from the app's own host, so the `sandbox` of its
//! policy is the only wall between its scripts and a server that runs commands on every
//! machine of its owner: every answer for one carries it, and none knows of a cookie.

use crate::{Web, login::SessionId, pages};
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Method, Request, StatusCode, Uri, header},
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
use tokio::{runtime::Handle, time::Instant};
use tokio_util::io::ReaderStream;

/// How long a download's address works.
const DOWNLOAD_LIFE: Duration = Duration::from_secs(60);
/// How long a saved file that nothing downloads stays.
const KEPT: Duration = Duration::from_secs(10 * 60);

/// The saved files that wait to be downloaded, each by the token in its address.
#[derive(Clone)]
pub(crate) struct Downloads {
    /// Where saves are written. Only what is in it is offered, and it is deleted from it.
    saves: Arc<FsPath>,
    offered: Arc<Mutex<HashMap<String, Offered>>>,
    runtime: Handle,
}

pub(crate) struct Offered {
    session: SessionId,
    path: PathBuf,
    until: Instant,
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

    /// A token with which `session` downloads `path` once, `None` for what is not a file
    /// that was saved.
    pub(crate) fn offer(&self, session: SessionId, path: PathBuf) -> Option<String> {
        if !path.starts_with(&*self.saves) || !path.is_file() {
            return None;
        }

        let token = hex::encode(rand::random::<[u8; 32]>());
        let until = Instant::now() + DOWNLOAD_LIFE;
        let left = path.clone();
        self.offered().insert(
            token.clone(),
            Offered {
                session,
                path,
                until,
            },
        );

        let (downloads, spent) = (self.clone(), token.clone());
        self.runtime.spawn(async move {
            tokio::time::sleep(KEPT).await;
            // A token that is gone took its file along, and the name may be another's now.
            if downloads.offered().remove(&spent).is_some() {
                remove(&left).await;
            }
        });

        Some(token)
    }

    /// The file `token` names, once, for the session it was offered to.
    fn take(&self, token: &str, session: SessionId) -> Option<PathBuf> {
        let mut offered = self.offered();
        let found = offered.get(token)?;
        if found.session != session || found.until <= Instant::now() {
            return None;
        }

        offered.remove(token).map(|found| found.path)
    }
}

async fn remove(path: &FsPath) {
    if let Err(e) = tokio::fs::remove_file(path).await {
        log::warn!("removing a saved file: {e}");
    }
}

pub(crate) fn router(web: Web) -> Router {
    Router::new()
        .route("/preview/{*path}", get(preview))
        .route("/download/{token}", get(download))
        .with_state(web)
}

/// `response` with what every answer here has. `policy` must sandbox it.
fn closed(mut response: Response, policy: &str, embeds: &'static str) -> Response {
    let headers = response.headers_mut();
    let policy = HeaderValue::from_str(policy).unwrap_or(HeaderValue::from_static("sandbox"));
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static(embeds),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

    response
}

fn refused(status: StatusCode) -> Response {
    closed(
        status.into_response(),
        "sandbox; default-src 'none'",
        "same-origin",
    )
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
        return refused(StatusCode::MISDIRECTED_REQUEST);
    };
    let request = Request::builder()
        .uri(format!("{}{}", site.origin, uri.path()))
        .body(Vec::new());
    let Ok(request) = request else {
        return refused(StatusCode::NOT_FOUND);
    };
    let Some(response) = kept(&web, request).await else {
        return refused(StatusCode::NOT_FOUND);
    };

    let Some(policy) = response
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|policy| policy.to_str().ok())
    else {
        return refused(response.status());
    };
    let policy = format!("{policy}; frame-ancestors 'self'");
    // The page's origin is opaque, so what it loads from beside it is cross-origin to it.
    let document = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|mime| mime.as_bytes().starts_with(b"text/html"));
    let embeds = if document {
        "same-origin"
    } else {
        "cross-origin"
    };

    closed(response.map(Body::from).into_response(), &policy, embeds)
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
async fn file(path: PathBuf) -> std::io::Result<Response> {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let file = tokio::fs::File::open(&path).await?;
    let length = file.metadata().await?.len();
    // The open file still reads.
    remove(&path).await;

    let mut response = Body::from_stream(ReaderStream::new(file)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_LENGTH, length.into());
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
    headers: HeaderMap,
) -> Response {
    let Some(site) = pages::site(&web, &headers) else {
        return refused(StatusCode::MISDIRECTED_REQUEST);
    };
    if pages::foreign(&headers, &site) {
        return refused(StatusCode::FORBIDDEN);
    }
    // A look at the headers must not spend the token.
    if method != Method::GET {
        return refused(StatusCode::METHOD_NOT_ALLOWED);
    }
    let session = match pages::session(&web, &headers).await {
        Ok(session) => session,
        Err(response) => return closed(*response, "sandbox", "same-origin"),
    };
    let Some(path) = web.downloads.take(&token, session) else {
        return refused(StatusCode::NOT_FOUND);
    };

    match file(path).await {
        Ok(response) => closed(response, "sandbox", "same-origin"),
        Err(e) => {
            log::warn!("a download: {e}");
            refused(StatusCode::NOT_FOUND)
        }
    }
}

#[cfg(test)]
#[path = "tests/previews.rs"]
mod tests;
