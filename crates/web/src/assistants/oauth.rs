//! The OAuth 2.1 server: its metadata, registration, the owner's approval and the tokens, and
//! the bearer check of `/mcp`.

use super::{
    Access, Assistant, Caller,
    client::{self, Client, Documents},
    mcp,
    store::{ACCESS_LIFE, Approval, Denied, Exchange, Grants, Refresh, Tokens},
};
use crate::{
    Web,
    config::{Site, is_loopback},
    login::{Attempt, Login},
    pages::{self, internal, refused},
    serve::Peer,
};
use axum::{
    Extension, Json, Router,
    body::{Body, Bytes},
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use beep_app::fleet::Fleet;
use futures::StreamExt;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};
use url::{Url, form_urlencoded};

const SCOPES: [&str; 2] = ["beep:read", "beep:control"];
const INSECURE: &str = "Assistants need HTTPS. Set BEEP_WEB_URL to an https:// address, or use \
    Beep on the server's own computer.";

/// The path of `/mcp`, which with the site's origin is the resource of every token.
const RESOURCE: &str = "/mcp";
const PROTECTED: &str = "/.well-known/oauth-protected-resource/mcp";

/// What the server holds for assistants.
#[derive(Clone)]
pub(crate) struct Assistants {
    pub grants: Grants,
    documents: Documents,
}

impl Assistants {
    pub(crate) async fn open(login: Login) -> anyhow::Result<Self> {
        Ok(Self {
            grants: Grants::open(login).await?,
            documents: Documents::default(),
        })
    }
}

fn resource(site: &Site) -> String {
    format!("{}{RESOURCE}", site.origin)
}

fn scope(access: Access) -> &'static str {
    match access {
        Access::Read => "beep:read",
        Access::Control => "beep:read beep:control",
    }
}

fn asks(scope: Option<&str>) -> Access {
    let control = scope
        .unwrap_or_default()
        .split(' ')
        .any(|one| one == "beep:control");

    if control {
        Access::Control
    } else {
        Access::Read
    }
}

/// The routes of the pages, inside their guard: the consent and the list in Settings.
pub(crate) fn pages() -> Router<Web> {
    let consent = Router::new()
        .route("/authorize", get(consent_page))
        .route("/api/authorize", post(describe))
        .route("/api/authorize/answer", post(answer))
        .layer(middleware::from_fn(secure_only));

    consent
        .route("/api/assistants", get(list))
        .route("/api/assistants/{id}", delete(revoke))
}

/// The routes an assistant asks, outside the pages' guard: it sends no `Origin`.
pub(crate) fn router(web: Web) -> Router {
    let oauth = Router::new()
        .route(PROTECTED, get(protected_resource))
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server),
        )
        .route("/oauth/token", post(token))
        .route("/oauth/register", post(register))
        .layer(middleware::from_fn(pages::whole_body));
    // No layer reads a body of `/mcp` before its token is checked.
    let mcp = Router::new()
        .route_service(RESOURCE, mcp::service(web.clone()))
        .layer(middleware::from_fn(pages::whole_call))
        .layer(middleware::from_fn_with_state(web.clone(), authorize))
        .layer(middleware::from_fn(own_origin));

    oauth
        .merge(mcp)
        .route_layer(middleware::from_fn(secure_only))
        .route_layer(middleware::from_fn_with_state(web.clone(), known_host))
        .with_state(web)
}

/// Refuses a host the server does not answer for, and gives every answer its headers.
async fn known_host(State(web): State<Web>, mut request: Request, next: Next) -> Response {
    let Some(site) = pages::site(&web, request.headers()) else {
        return pages::headed(pages::wrong_host(), false, false);
    };
    let secure = site.secure;
    request.extensions_mut().insert(site);

    pages::headed(next.run(request).await, secure, false)
}

/// Tokens go over HTTPS, or stay on this computer.
async fn secure_only(Extension(site): Extension<Site>, request: Request, next: Next) -> Response {
    let here =
        Url::parse(&site.origin).is_ok_and(|origin| origin.host_str().is_some_and(is_loopback));
    if !site.secure && !here {
        return refused(StatusCode::FORBIDDEN, INSECURE);
    }

    next.run(request).await
}

/// `/mcp` takes no page of another site: an `Origin` is absent or the server's own.
async fn own_origin(Extension(site): Extension<Site>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if headers.contains_key(header::ORIGIN)
        && pages::single(headers, header::ORIGIN) != Some(&*site.origin)
    {
        let why = "This page may not call the server. Send no Origin header, or the server's own.";
        return (StatusCode::FORBIDDEN, why).into_response();
    }

    next.run(request).await
}

/// The 429 of an assistant that has its most calls.
fn busy() -> Box<Response> {
    let headers = [(header::RETRY_AFTER, "1")];
    let why = "Too many calls run at once. Wait for one to end, then call again.";

    Box::new((StatusCode::TOO_MANY_REQUESTS, headers, why).into_response())
}

/// Checks the token of `/mcp` before the body is read, and hands the assistant on. It and the
/// permit of the call are held until the last byte of the answer is out.
async fn authorize(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    Extension(peer): Extension<Peer>,
    mut request: Request,
    next: Next,
) -> Response {
    match authorized(&web, &site, request.headers()).await {
        Ok(assistant) => {
            let caller = Arc::new(Caller::new(assistant, peer));
            request.extensions_mut().insert(caller.clone());
            let (parts, body) = next.run(request).await.into_parts();
            let body = body.into_data_stream().inspect(move |_| {
                let _held = &caller;
            });

            Response::from_parts(parts, Body::from_stream(body))
        }
        Err(response) => *response,
    }
}

/// The assistant `headers` prove, or the 401 to answer: a 429 when it has its most calls.
async fn authorized(
    web: &Web,
    site: &Site,
    headers: &HeaderMap,
) -> Result<Assistant, Box<Response>> {
    let unproven = || {
        let challenge = format!(
            "Bearer resource_metadata=\"{}{PROTECTED}\", scope=\"{}\"",
            site.origin,
            SCOPES.join(" ")
        );
        let why = "The token does not work. Connect this server again and have its owner \
            allow it.";
        let mut response = (StatusCode::UNAUTHORIZED, why).into_response();
        if let Ok(challenge) = HeaderValue::from_str(&challenge) {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, challenge);
        }
        Box::new(response)
    };
    let token: SecretString = pages::single(headers, header::AUTHORIZATION)
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.to_owned().into())
        .ok_or_else(unproven)?;

    let proven = web
        .assistants
        .grants
        .prove(token, resource(site))
        .await
        .map_err(|e| Box::new(internal(format!("{e:#}"))))?
        .ok_or_else(unproven)?;
    let call = proven
        .calls
        .all
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;

    Ok(Assistant {
        name: proven.name,
        mesh: proven.mesh,
        access: proven.access,
        revoked: proven.revoked,
        _call: call,
        calls: proven.calls,
    })
}

async fn protected_resource(Extension(site): Extension<Site>) -> Response {
    Json(json!({
        "resource": resource(&site),
        "authorization_servers": [site.origin],
        "scopes_supported": SCOPES,
        "bearer_methods_supported": ["header"],
        "resource_name": "Beep",
    }))
    .into_response()
}

async fn authorization_server(Extension(site): Extension<Site>) -> Response {
    let origin = &site.origin;
    Json(json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/oauth/token"),
        "registration_endpoint": format!("{origin}/oauth/register"),
        "scopes_supported": SCOPES,
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": true,
    }))
    .into_response()
}

/// An OAuth error of the token or registration address.
fn oauth_error(error: &str, description: &str) -> Response {
    let body = json!({ "error": error, "error_description": description });
    let headers = [(header::CACHE_CONTROL, "no-store")];
    (StatusCode::BAD_REQUEST, headers, Json(body)).into_response()
}

#[derive(Deserialize)]
struct Registering {
    redirect_uris: Vec<String>,
    client_name: Option<String>,
}

async fn register(State(web): State<Web>, body: Bytes) -> Response {
    let Ok(asked) = serde_json::from_slice::<Registering>(&body) else {
        return oauth_error(
            "invalid_client_metadata",
            "Give redirect_uris, and a client_name.",
        );
    };
    let client = match client::registration(asked.client_name.as_deref(), asked.redirect_uris) {
        Ok(client) => client,
        Err((error, description)) => return oauth_error(error, description),
    };
    let id = web
        .assistants
        .grants
        .client_key()
        .await
        .and_then(|key| client::sign(&key, &client));

    match id {
        Ok(id) => (
            StatusCode::CREATED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "client_id": id,
                "client_name": client.name,
                "redirect_uris": client.redirects,
                "token_endpoint_auth_method": "none",
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
            })),
        )
            .into_response(),
        Err(e) => internal(format!("{e:#}")),
    }
}

/// The fields of a form, `None` when one is given twice: OAuth takes each once.
fn form(body: &[u8]) -> Option<HashMap<String, String>> {
    let mut fields = HashMap::new();
    for (name, value) in form_urlencoded::parse(body) {
        if fields
            .insert(name.into_owned(), value.into_owned())
            .is_some()
        {
            return None;
        }
    }

    Some(fields)
}

async fn token(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form_type = pages::single(&headers, header::CONTENT_TYPE)
        .is_some_and(|given| given.starts_with("application/x-www-form-urlencoded"));
    let Some(mut fields) = form(&body).filter(|_| form_type) else {
        return oauth_error("invalid_request", "Send a form, each field once.");
    };
    let mut field = |name: &str| fields.remove(name);
    let grant = field("grant_type");
    let resource = field("resource").unwrap_or_else(|| resource(&site));
    let grants = &web.assistants.grants;

    let given = match grant.as_deref() {
        Some("authorization_code") => {
            let (Some(code), Some(client), Some(redirect), Some(verifier)) = (
                field("code"),
                field("client_id"),
                field("redirect_uri"),
                field("code_verifier"),
            ) else {
                return oauth_error(
                    "invalid_request",
                    "Give code, client_id, redirect_uri and code_verifier.",
                );
            };
            grants
                .exchange(Exchange {
                    code: code.into(),
                    client,
                    redirect,
                    verifier: verifier.into(),
                    resource,
                })
                .await
        }
        Some("refresh_token") => {
            let (Some(token), Some(client)) = (field("refresh_token"), field("client_id")) else {
                return oauth_error("invalid_request", "Give refresh_token and client_id.");
            };
            let wants_control = asks(field("scope").as_deref()) == Access::Control;
            grants
                .refresh(Refresh {
                    token: token.into(),
                    client,
                    resource,
                    wants_control,
                })
                .await
        }
        _ => {
            return oauth_error(
                "unsupported_grant_type",
                "Use authorization_code or refresh_token.",
            );
        }
    };

    match given {
        Ok(Ok(tokens)) => issued(&tokens),
        Ok(Err(Denied::Grant)) => oauth_error("invalid_grant", "The code or token does not work."),
        Ok(Err(Denied::Target)) => oauth_error("invalid_target", "That is another resource."),
        Ok(Err(Denied::Scope)) => oauth_error("invalid_scope", "The owner did not give that."),
        Ok(Err(Denied::Failed(e))) | Err(e) => internal(format!("{e:#}")),
    }
}

fn issued(tokens: &Tokens) -> Response {
    let headers = [
        (header::CACHE_CONTROL, "no-store"),
        (header::PRAGMA, "no-cache"),
    ];
    let body = json!({
        "access_token": tokens.access_token.expose_secret(),
        "token_type": "Bearer",
        "expires_in": ACCESS_LIFE.as_secs(),
        "refresh_token": tokens.refresh_token.expose_secret(),
        "scope": scope(tokens.access),
    });

    (headers, Json(body)).into_response()
}

async fn consent_page(State(web): State<Web>) -> Response {
    pages::page(&web, "login.html").await
}

/// The parameters of an authorization request, as the page got them.
#[derive(Deserialize)]
struct Parameters {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    state: Option<String>,
    scope: Option<String>,
    resource: Option<String>,
}

/// An authorization request that may be approved.
struct Asked {
    client_id: String,
    client: Client,
    /// As given, which the exchange must repeat.
    redirect_uri: String,
    redirect: Url,
    challenge: String,
}

/// Which of a client's documents a request is checked against.
#[derive(Clone, Copy)]
enum Read {
    /// Fetched when none is kept: for the page that shows it.
    Fetch,
    /// The one the page showed, and no other: for the owner's answer.
    Shown,
}

/// Checks a request. Every refusal is shown on the page, and none sends the browser away.
async fn checked(
    web: &Web,
    site: &Site,
    asked: &Parameters,
    read: Read,
) -> Result<Asked, Box<Response>> {
    let no = |error: &str| Box::new(refused(StatusCode::BAD_REQUEST, error));
    let client_id = asked
        .client_id
        .clone()
        .ok_or_else(|| no("The request names no client."))?;
    let client = if client_id.starts_with("https://") {
        let now = (web.config.limits.clock)();
        let documents = &web.assistants.documents;
        match read {
            Read::Fetch => documents.get(&client_id, now).await.map_err(no)?,
            Read::Shown => documents
                .kept(&client_id, now)
                .ok_or_else(|| no("This request is old. Reload the page."))?,
        }
    } else {
        let key = web
            .assistants
            .grants
            .client_key()
            .await
            .map_err(|e| Box::new(internal(format!("{e:#}"))))?;
        client::signed(&key, &client_id).ok_or_else(|| {
            no("This server does not know the client. Add it again in the assistant.")
        })?
    };
    let (redirect_uri, redirect) = asked
        .redirect_uri
        .as_deref()
        .and_then(|asked| Some((asked.to_owned(), client.returns_to(asked)?)))
        .ok_or_else(|| no("The client may not be answered at that address."))?;

    if asked.response_type.as_deref() != Some("code") {
        return Err(no("The client asks for no code."));
    }
    let challenge = asked
        .code_challenge
        .clone()
        .filter(|challenge| {
            challenge.len() == 43
                && challenge
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
        .filter(|_| asked.code_challenge_method.as_deref() == Some("S256"))
        .ok_or_else(|| no("The client must use PKCE with S256."))?;
    if asked
        .resource
        .as_ref()
        .is_some_and(|asked| *asked != resource(site))
    {
        return Err(no("The client asks for another server."));
    }

    Ok(Asked {
        client_id,
        client,
        redirect_uri,
        redirect,
        challenge,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Described {
    name: String,
    returns_to: String,
    local: bool,
    access: Access,
    /// Whether Control takes an authenticator code too.
    code: bool,
}

async fn describe(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
    Json(asked): Json<Parameters>,
) -> Response {
    // Before a document is fetched for anyone.
    if let Err(response) = pages::logged_in(&web, &peer, &headers).await {
        return *response;
    }
    let request = match checked(&web, &site, &asked, Read::Fetch).await {
        Ok(request) => request,
        Err(response) => return *response,
    };
    let code = match web.login.with(|store| store.state()).await {
        Ok(Ok((_, code))) => code,
        Ok(Err(e)) | Err(e) => return internal(format!("{e:#}")),
    };
    let host = request.redirect.host_str().unwrap_or_default();
    let described = Described {
        returns_to: match request.redirect.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        },
        local: client::on_this_computer(&request.redirect),
        name: request.client.name,
        access: asks(asked.scope.as_deref()),
        code,
    };

    ([(header::CACHE_CONTROL, "no-store")], Json(described)).into_response()
}

#[derive(Deserialize)]
struct Choice {
    #[serde(flatten)]
    asked: Parameters,
    allow: bool,
    access: Option<Access>,
    password: Option<SecretString>,
    code: Option<SecretString>,
}

async fn answer(
    State(web): State<Web>,
    Extension(site): Extension<Site>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
    Json(choice): Json<Choice>,
) -> Response {
    let session = match pages::logged_in(&web, &peer, &headers).await {
        Ok(session) => session,
        Err(response) => return *response,
    };
    let request = match checked(&web, &site, &choice.asked, Read::Shown).await {
        Ok(request) => request,
        Err(response) => return *response,
    };
    let state = choice.asked.state.as_deref();
    if !choice.allow {
        return location(request.redirect, ("error", "access_denied"), state, &site);
    }

    // Read unless the owner says more.
    let access = choice.access.unwrap_or(Access::Read);
    // Control is the owner's login, so it takes what a login takes.
    let attempt = (access == Access::Control).then(|| {
        let password = choice.password.unwrap_or_else(|| String::new().into());
        Attempt {
            password,
            code: choice.code.filter(|code| !code.expose_secret().is_empty()),
            device: None,
            agent: String::new(),
        }
    });
    // Each grant keeps the mesh it was given in, so there has to be one.
    let mesh = match web.app.try_state::<Arc<Fleet>>() {
        Some(fleet) => match fleet.mesh().filter(|mesh| mesh.is_member(mesh.me())) {
            Some(mesh) => mesh.id().to_string(),
            None => {
                let why = "This server is in no mesh now. Try again in a moment, or join one. \
                    If you removed this server on a desktop, remove Assistants there too.";
                return refused(StatusCode::SERVICE_UNAVAILABLE, why);
            }
        },
        // A test's backend has none.
        None => String::new(),
    };
    let approval = Approval {
        client: request.client_id,
        name: request.client.name,
        redirect: request.redirect_uri,
        challenge: request.challenge,
        resource: resource(&site),
        access,
        mesh,
    };

    let grants = &web.assistants.grants;
    match grants.approve(approval, session, attempt).await {
        Ok(Ok(code)) => {
            web.companion.pair();
            location(
                request.redirect,
                ("code", code.expose_secret()),
                state,
                &site,
            )
        }
        Ok(Err(e)) => {
            web.refusals
                .note("approval", &e, (web.config.limits.clock)());
            pages::refusal(e)
        }
        Err(e) => internal(format!("{e:#}")),
    }
}

/// Where the page goes with an answer: the client's address, with `iss` (RFC 9207).
fn location(mut to: Url, given: (&str, &str), state: Option<&str>, site: &Site) -> Response {
    {
        let mut query = to.query_pairs_mut();
        query.append_pair(given.0, given.1);
        if let Some(state) = state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", &site.origin);
    }
    let body = json!({ "location": to.as_str() });

    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn list(
    State(web): State<Web>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = pages::logged_in(&web, &peer, &headers).await {
        return *response;
    }

    match web.assistants.grants.list().await {
        Ok(listed) => ([(header::CACHE_CONTROL, "no-store")], Json(listed)).into_response(),
        Err(e) => internal(format!("{e:#}")),
    }
}

async fn revoke(
    State(web): State<Web>,
    Path(id): Path<i64>,
    Extension(peer): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = pages::logged_in(&web, &peer, &headers).await {
        return *response;
    }

    match web.assistants.grants.revoke(id).await {
        Ok(true) => {
            log::info!("an assistant is revoked");
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => refused(StatusCode::NOT_FOUND, "No such assistant."),
        Err(e) => internal(format!("{e:#}")),
    }
}
