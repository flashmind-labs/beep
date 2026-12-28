//! The HTTP side: who may ask, the headers of every answer, the pages and their files, and
//! the login's routes.

use crate::{
    Web,
    config::Site,
    login::{
        Attempt, DEVICE_LIFE, Granted, MIN_PASSWORD, Refusal, SESSION_LIFE, SessionId, SessionRow,
        SetupStep,
    },
    serve::Peer,
    socket,
};
use axum::{
    Extension, Json, Router,
    body::{Body, to_bytes},
    extract::{Path, Request, State, WebSocketUpgrade},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{delete, get, post},
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::time::timeout;
use tower_http::services::ServeDir;

const SESSION: &str = "beep_session";
const DEVICE: &str = "beep_device";
/// The most bytes of a request to `/api`.
const API_LIMIT: usize = 8 * 1024;
/// The most of a tool call, as the companion takes one on its standard input.
const CALL_LIMIT: usize = 1024 * 1024;
/// How long its body has to arrive, whole.
const BODY_WITHIN: Duration = Duration::from_secs(10);

/// `tauri.conf.json`'s policy, with `'self'` where the app names its own origins.
const POLICY: &str = "default-src 'self'; connect-src 'self'; \
    script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: https: blob:; \
    media-src 'self' blob: https://storage.googleapis.com https://*.elevenlabs.io; \
    frame-src 'self' blob:; object-src 'self' blob:; base-uri 'none'; form-action 'self'; \
    frame-ancestors ";

const WRONG_HOST: &str = "<!doctype html><title>Beep</title><h1>This address is not set up</h1>\
    <p>Set <code>BEEP_WEB_URL</code> to the address you use, for example \
    <code>https://beep.example.com</code>. For plain HTTP on your own network, set \
    <code>BEEP_WEB_ALLOW_HTTP=1</code>.</p>";

/// The pages' routes, with `more` of them inside the same guard.
pub(crate) fn router(web: Web, more: Router<Web>) -> Router {
    let api = Router::new()
        .route("/api/setup", post(setup))
        .route("/api/login", get(login_state).post(login))
        .route("/api/logout", post(logout))
        .route("/api/sessions", get(sessions))
        .route("/api/sessions/{id}", delete(end_session))
        .merge(more)
        .layer(middleware::from_fn(whole_body));

    Router::new()
        .route("/", get(app_page))
        .route("/login", get(login_page))
        .route("/socket", get(connect))
        .merge(api)
        .fallback_service(ServeDir::new(&web.config.assets))
        .layer(middleware::from_fn_with_state(web.clone(), guard))
        .with_state(web)
}

/// The one value of header `name`.
pub(crate) fn single(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;

    values.next().is_none().then_some(value)
}

/// How the request reached the server, `None` when its host is refused.
pub(crate) fn site(web: &Web, headers: &HeaderMap) -> Option<Site> {
    single(headers, header::HOST).and_then(|host| web.config.site(host))
}

/// Whether a browser says that something other than the server's own pages asks. A page an
/// agent made is such a thing, on this host as it is, and WebKit sends it the cookie.
pub(crate) fn foreign(headers: &HeaderMap, site: &Site) -> bool {
    let other = headers
        .get("sec-fetch-site")
        .is_some_and(|from| from != "same-origin" && from != "none");

    other
        || headers
            .get(header::ORIGIN)
            .is_some_and(|origin| origin != site.origin.as_str())
}

/// Refuses a host the server does not answer for, and an origin other than its own where a
/// request changes something or opens the socket.
async fn guard(State(web): State<Web>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let framed = path.starts_with("/diagrams/");
    let own = path.starts_with("/api/");
    let checked = !matches!(*request.method(), Method::GET | Method::HEAD) || path == "/socket";
    let site = site(&web, request.headers());

    let secure = site.as_ref().is_some_and(|site| site.secure);
    let response = match site {
        None => wrong_host(),
        Some(site)
            if checked && single(request.headers(), header::ORIGIN) != Some(&*site.origin) =>
        {
            StatusCode::FORBIDDEN.into_response()
        }
        Some(site) if own && foreign(request.headers(), &site) => {
            StatusCode::FORBIDDEN.into_response()
        }
        Some(site) => {
            request.extensions_mut().insert(site);
            next.run(request).await
        }
    };

    headed(response, secure, framed)
}

pub(crate) fn wrong_host() -> Response {
    (StatusCode::MISDIRECTED_REQUEST, Html(WRONG_HOST)).into_response()
}

/// `response` with the headers every answer has, for one that came over HTTPS if `secure`.
pub(crate) fn headed(mut response: Response, secure: bool, framed: bool) -> Response {
    // A browser that came over HTTPS stays on it.
    if secure {
        response.headers_mut().insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }

    secured(response, framed)
}

/// Reads the body before the handler, so a stalled one does not hold its connection. The
/// handler has no time limit: what it changed must still be answered.
pub(crate) async fn whole_body(request: Request, next: Next) -> Response {
    read_within(API_LIMIT, request, next).await
}

/// [`whole_body`] for a tool call, which can carry a prompt.
pub(crate) async fn whole_call(request: Request, next: Next) -> Response {
    read_within(CALL_LIMIT, request, next).await
}

async fn read_within(limit: usize, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    match timeout(BODY_WITHIN, to_bytes(body, limit)).await {
        Ok(Ok(body)) => next.run(Request::from_parts(parts, Body::from(body))).await,
        Ok(Err(_)) => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "The request is too large. Send less in one call.",
        )
            .into_response(),
        Err(_) => (
            StatusCode::REQUEST_TIMEOUT,
            "The request came too slowly. Send it again.",
        )
            .into_response(),
    }
}

/// `response` with the headers every answer has. The app frames its own diagram page.
fn secured(mut response: Response, framed: bool) -> Response {
    let headers = response.headers_mut();
    let ancestors = if framed { "'self'" } else { "'none'" };
    if let Ok(policy) = HeaderValue::from_str(&format!("{POLICY}{ancestors}")) {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    // Only the app's page, which says so itself, may ask for the microphone.
    headers
        .entry("permissions-policy")
        .or_insert(HeaderValue::from_static(
            "microphone=(), camera=(), geolocation=(), display-capture=()",
        ));
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-cache"));

    response
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<SecretString> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|line| line.to_str().ok())
        .flat_map(|line| line.split(';'))
        .find_map(|pair| {
            let (given, value) = pair.trim().split_once('=')?;
            (given == name).then(|| value.to_owned().into())
        })
}

fn set_cookie(name: &str, value: &str, path: &str, seconds: u64, site: &Site) -> HeaderValue {
    let secure = if site.secure { "; Secure" } else { "" };
    let cookie = format!(
        "{name}={value}; HttpOnly; SameSite=Strict; Path={path}; Max-Age={seconds}{secure}"
    );
    let mut cookie = HeaderValue::from_str(&cookie).unwrap_or(HeaderValue::from_static(""));
    cookie.set_sensitive(true);
    cookie
}

fn session_cookie(token: &SecretString, site: &Site) -> HeaderValue {
    let seconds = SESSION_LIFE.as_secs();
    set_cookie(SESSION, token.expose_secret(), "/", seconds, site)
}

pub(crate) fn refused(status: StatusCode, error: &str) -> Response {
    let body = serde_json::json!({ "error": error });
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

pub(crate) fn internal(e: impl std::fmt::Display) -> Response {
    log::error!("login: {e}");
    refused(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.")
}

pub(crate) fn refusal(refusal: Refusal) -> Response {
    match refusal {
        Refusal::Wait { left, .. } => {
            let seconds = left.as_millis().div_ceil(1000);
            let mut response = refused(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("Too many attempts. Wait {seconds} s."),
            );
            if let Ok(seconds) = HeaderValue::from_str(&seconds.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, seconds);
            }
            response
        }
        Refusal::Wrong => refused(StatusCode::UNAUTHORIZED, "Wrong password or code."),
        Refusal::SetupRestarted => {
            let body = serde_json::json!({
                "error": "The server restarted. The setup must start again.",
                "restart": true,
            });
            let headers = [(header::CACHE_CONTROL, "no-store")];
            (StatusCode::CONFLICT, headers, Json(body)).into_response()
        }
        Refusal::AlreadySetUp => refused(StatusCode::CONFLICT, "A password is set already."),
        Refusal::ShortPassword => refused(
            StatusCode::BAD_REQUEST,
            &format!("Use at least {MIN_PASSWORD} characters."),
        ),
        Refusal::NeedsReset => refused(
            StatusCode::FORBIDDEN,
            "This address needs an authenticator code. Run `beep-web reset-login` in the \
             container, restart it and set up again.",
        ),
        Refusal::Failed(e) => internal(format!("{e:#}")),
    }
}

/// The session the request's cookie names, `None` when it names none. An error is the answer
/// to give: that the store cannot be read says nothing of the login.
async fn session(
    web: &Web,
    peer: &Peer,
    headers: &HeaderMap,
) -> Result<Option<SessionId>, Box<Response>> {
    let Some(token) = cookie(headers, SESSION) else {
        return Ok(None);
    };
    let found = web
        .login
        .with(move |store| store.check(&token))
        .await
        .and_then(|checked| checked)
        .map_err(|e| Box::new(internal(format!("{e:#}"))))?;
    if found.is_some() {
        peer.logged_in();
    }

    Ok(found)
}

/// The session of a request that needs one.
pub(crate) async fn logged_in(
    web: &Web,
    peer: &Peer,
    headers: &HeaderMap,
) -> Result<SessionId, Box<Response>> {
    session(web, peer, headers)
        .await?
        .ok_or_else(|| Box::new(refused(StatusCode::UNAUTHORIZED, "Log in first.")))
}

/// A page of the built files.
pub(crate) async fn page(web: &Web, name: &str) -> Response {
    match tokio::fs::read_to_string(web.config.assets.join(name)).await {
        Ok(html) => ([(header::CACHE_CONTROL, "no-store")], Html(html)).into_response(),
        Err(e) => internal(format!("reading {name}: {e}")),
    }
}

async fn app_page(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    match session(&web, &peer, &headers).await {
        Ok(Some(_)) => {}
        Ok(None) => return Redirect::to("/login").into_response(),
        Err(response) => return *response,
    }

    let mut response = page(&web, "web.html").await;
    response.headers_mut().insert(
        "permissions-policy",
        HeaderValue::from_static(
            "microphone=(self), camera=(), geolocation=(), display-capture=()",
        ),
    );
    // The browser keeps the cookie as long as the server keeps the session.
    if let Some(token) = cookie(&headers, SESSION) {
        response
            .headers_mut()
            .append(header::SET_COOKIE, session_cookie(&token, &site));
    }
    response
}

async fn login_page(State(web): State<Web>) -> Response {
    page(&web, "login.html").await
}

async fn connect(
    State(web): State<Web>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let session = match logged_in(&web, &peer, &headers).await {
        Ok(session) => session,
        Err(response) => return *response,
    };
    let socket = socket::Socket {
        session,
        peer,
        hub: web.hub.clone(),
        login: web.login.clone(),
        limits: web.config.limits.clone(),
    };

    upgrade
        .max_message_size(socket::FRAME_LIMIT)
        .max_frame_size(socket::FRAME_LIMIT)
        .on_upgrade(move |websocket| socket::serve(websocket, socket))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginState {
    /// There is no password yet.
    setup: bool,
    /// A login takes an authenticator code.
    code: bool,
    logged_in: bool,
}

async fn login_state(
    State(web): State<Web>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    let logged_in = match session(&web, &peer, &headers).await {
        Ok(found) => found.is_some(),
        Err(response) => return *response,
    };
    match web.login.with(|store| store.state()).await {
        Ok(Ok((setup, code))) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(LoginState {
                setup,
                code,
                logged_in,
            }),
        )
            .into_response(),
        Ok(Err(e)) | Err(e) => internal(format!("{e:#}")),
    }
}

#[derive(Deserialize)]
struct LoginBody {
    password: SecretString,
    code: Option<SecretString>,
}

#[derive(Deserialize)]
struct SetupBody {
    code: SecretString,
    password: SecretString,
    totp: Option<SecretString>,
}

fn attempt(headers: &HeaderMap, password: SecretString, code: Option<SecretString>) -> Attempt {
    Attempt {
        password,
        code: code.filter(|code| !code.expose_secret().is_empty()),
        device: cookie(headers, DEVICE),
        agent: single(headers, header::USER_AGENT)
            .unwrap_or_default()
            .to_owned(),
    }
}

/// The answer to a login: its two cookies.
fn granted(granted: &Granted, site: &Site) -> Response {
    let mut response = (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "done": true })),
    )
        .into_response();
    let device = set_cookie(
        DEVICE,
        granted.device.expose_secret(),
        "/api/login",
        DEVICE_LIFE.as_secs(),
        site,
    );
    let headers = response.headers_mut();
    headers.append(header::SET_COOKIE, session_cookie(&granted.session, site));
    headers.append(header::SET_COOKIE, device);
    response
}

async fn setup(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    headers: HeaderMap,
    Json(body): Json<SetupBody>,
) -> Response {
    let attempt = attempt(&headers, body.password, body.totp);
    let code = body.code;

    match web
        .login
        .with(move |store| store.setup(&code, attempt))
        .await
    {
        Ok(Ok(SetupStep::Done(done))) => {
            log::info!("the password is set");
            granted(&done, &site)
        }
        Ok(Ok(SetupStep::Enroll(enroll))) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({
                "uri": enroll.uri.expose_secret(),
                "svg": enroll.svg.expose_secret(),
            })),
        )
            .into_response(),
        Ok(Err(e)) => {
            web.refusals.note("setup", &e, (web.config.limits.clock)());
            // A wrong code answers late, and holds nobody else back.
            if matches!(e, Refusal::Wrong) {
                tokio::time::sleep(web.config.limits.setup_delay).await;
            }
            refusal(e)
        }
        Err(e) => internal(format!("{e:#}")),
    }
}

/// The least time between two lines of one kind of refusal.
const NOTE_EVERY: Duration = Duration::from_secs(60);

/// When each kind of refusal was last logged, and how many were left out since.
#[derive(Default)]
pub(crate) struct Refusals(Mutex<HashMap<Kind, Noted>>);

/// What was refused, and why.
type Kind = (&'static str, &'static str);

/// When a line was last logged, and the refusals left out since.
type Noted = (Instant, u64);

impl Refusals {
    /// Logs a refused attempt. A caller that keeps asking fills no log, and nothing it chose
    /// is in the line.
    pub(crate) fn note(&self, what: &'static str, refusal: &Refusal, now: Instant) {
        if let Some(line) = self.line(what, refusal, now) {
            log::info!("{line}");
        }
    }

    /// What to log of a refusal made `now`, `None` while its kind was just logged.
    fn line(&self, what: &'static str, refusal: &Refusal, now: Instant) -> Option<String> {
        let why = match refusal {
            Refusal::Wait { .. } => "too many attempts",
            Refusal::Wrong => "wrong password or code",
            Refusal::AlreadySetUp => "a password is set already",
            Refusal::ShortPassword => "the password is too short",
            Refusal::NeedsReset => "no authenticator for this address",
            Refusal::SetupRestarted => "the setup must start again",
            Refusal::Failed(_) => return None,
        };
        let mut logged = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let left_out = match logged.get_mut(&(what, why)) {
            Some((at, left_out)) if now.saturating_duration_since(*at) < NOTE_EVERY => {
                *left_out += 1;
                return None;
            }
            Some((_, left_out)) => *left_out,
            None => 0,
        };
        logged.insert((what, why), (now, 0));
        let more = match left_out {
            0 => String::new(),
            left_out => format!(" ({left_out} more left out)"),
        };

        Some(format!("{what} refused: {why}{more}"))
    }
}

async fn login(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Response {
    let attempt = attempt(&headers, body.password, body.code);

    match web.login.with(move |store| store.login(attempt)).await {
        Ok(Ok(done)) => {
            log::info!("logged in");
            granted(&done, &site)
        }
        Ok(Err(e)) => {
            web.refusals.note("login", &e, (web.config.limits.clock)());
            refusal(e)
        }
        Err(e) => internal(format!("{e:#}")),
    }
}

/// Ends session `id`, its connections and its pages.
async fn end(web: &Web, id: SessionId) -> Result<bool, Box<Response>> {
    let ended = web
        .login
        .with(move |store| store.end(id))
        .await
        .and_then(|ended| ended)
        .map_err(|e| Box::new(internal(format!("{e:#}"))))?;
    if ended {
        web.hub.end(vec![id]);
    }

    Ok(ended)
}

async fn logout(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    match session(&web, &peer, &headers).await {
        Ok(Some(id)) => {
            if let Err(response) = end(&web, id).await {
                return *response;
            }
        }
        Ok(None) => {}
        Err(response) => return *response,
    }

    let gone = set_cookie(SESSION, "", "/", 0, &site);
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, gone)]).into_response()
}

#[derive(Serialize)]
struct Listed {
    #[serde(flatten)]
    row: SessionRow,
    current: bool,
}

async fn sessions(
    State(web): State<Web>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    let own = match logged_in(&web, &peer, &headers).await {
        Ok(own) => own,
        Err(response) => return *response,
    };

    match web.login.with(|store| store.sessions()).await {
        Ok(Ok(rows)) => {
            let listed: Vec<Listed> = rows
                .into_iter()
                .map(|row| Listed {
                    current: row.id == own,
                    row,
                })
                .collect();
            ([(header::CACHE_CONTROL, "no-store")], Json(listed)).into_response()
        }
        Ok(Err(e)) | Err(e) => internal(format!("{e:#}")),
    }
}

async fn end_session(
    State(web): State<Web>,
    Path(id): Path<i64>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = logged_in(&web, &peer, &headers).await {
        return *response;
    }

    match end(&web, SessionId(id)).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => refused(StatusCode::NOT_FOUND, "No such session."),
        Err(response) => *response,
    }
}
