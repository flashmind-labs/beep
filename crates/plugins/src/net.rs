use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use reqwest::Method;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::{Host, Url};

use crate::ident::Permission;

/// Most allowlisted hosts one plugin may declare.
pub const MAX_NET_HOSTS: usize = 16;
/// Most in-flight HTTP requests one plugin may have at once.
pub const MAX_IN_FLIGHT: usize = 8;
/// Per-request timeout enforced by the host.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest request body a plugin may send, in bytes.
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;
/// Largest response body the host returns to a plugin, in bytes.
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// Most request headers one fetch call may set.
const MAX_HEADERS: usize = 32;
/// Most redirects followed per fetch (each hop is checked against the allowlist).
const MAX_REDIRECTS: usize = 5;

const BLOCKED_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "cookie",
];

#[derive(Debug, Error, PartialEq, Eq)]
#[error(
    "invalid net host {0:?}: use a lowercase hostname (e.g. \"api.example.com\") or loopback with optional port (e.g. \"localhost:3000\")"
)]
pub struct InvalidNetHost(String);

/// One host allowlisted by a plugin's `net` manifest list.
/// Non-loopback entries allow HTTPS only; loopback entries (`localhost`, `127.0.0.1`, `[::1]`)
/// allow both HTTP and HTTPS.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct NetHost(String);

impl NetHost {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Splits the normalized entry into `(host, optional_port)`.
    fn host_and_port(&self) -> (&str, Option<u16>) {
        if let Some(rest) = self.0.strip_prefix("[::1]") {
            let port = rest.strip_prefix(':').and_then(|p| p.parse().ok());
            return ("[::1]", port);
        }
        match self.0.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()),
            None => (self.0.as_str(), None),
        }
    }

    pub fn is_loopback(&self) -> bool {
        let (host, _) = self.host_and_port();
        matches!(host, "localhost" | "127.0.0.1" | "[::1]")
    }

    /// Whether `url` is permitted by this allowlist entry.
    pub fn matches(&self, url: &Url) -> bool {
        if !url.username().is_empty() || url.password().is_some() {
            return false;
        }
        let scheme = url.scheme();
        if scheme != "https" && !(scheme == "http" && self.is_loopback()) {
            return false;
        }
        let Some(url_host) = url.host_str() else {
            return false;
        };
        let (allowed_host, allowed_port) = self.host_and_port();
        if !url_host.eq_ignore_ascii_case(allowed_host) {
            return false;
        }
        match allowed_port {
            Some(port) => url.port_or_known_default() == Some(port),
            None => {
                if self.is_loopback() {
                    true
                } else {
                    url.port().is_none() || url.port() == Some(443)
                }
            }
        }
    }
}

impl FromStr for NetHost {
    type Err = InvalidNetHost;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let text = raw.trim();
        if text.is_empty()
            || text.len() > 253
            || text.contains("://")
            || text.contains('/')
            || text.contains('?')
            || text.contains('#')
            || text.contains('@')
            || text.contains('*')
        {
            return Err(InvalidNetHost(raw.to_owned()));
        }

        let normalized = text.to_ascii_lowercase();
        let (host, port_str) = if let Some(rest) = normalized.strip_prefix("[::1]") {
            if rest.is_empty() {
                ("[::1]", None)
            } else if let Some(port) = rest.strip_prefix(':') {
                ("[::1]", Some(port))
            } else {
                return Err(InvalidNetHost(raw.to_owned()));
            }
        } else if let Some((h, p)) = normalized.rsplit_once(':') {
            (h, Some(p))
        } else {
            (normalized.as_str(), None)
        };

        if let Some(port) = port_str {
            let parsed: u16 = port.parse().map_err(|_| InvalidNetHost(raw.to_owned()))?;
            if parsed == 0 {
                return Err(InvalidNetHost(raw.to_owned()));
            }
        }

        let valid_host = match host {
            "localhost" | "127.0.0.1" | "[::1]" => true,
            other => is_valid_hostname(other),
        };
        if !valid_host {
            return Err(InvalidNetHost(raw.to_owned()));
        }

        Ok(Self(normalized))
    }
}

fn is_valid_hostname(host: &str) -> bool {
    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    // Reject bare numeric IPv4 addresses other than 127.0.0.1 so plugins cannot bypass DNS/hostname clarity.
    if labels
        .iter()
        .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

impl TryFrom<String> for NetHost {
    type Error = InvalidNetHost;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<NetHost> for String {
    fn from(host: NetHost) -> Self {
        host.0
    }
}

impl fmt::Display for NetHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum NetError {
    #[error("net hosts need the net permission")]
    Permission,
    #[error("the net permission needs at least one host in net")]
    Empty,
    #[error("plugin declares {0} net hosts, the limit is {MAX_NET_HOSTS}")]
    TooMany(usize),
    #[error("duplicate net host {0}")]
    Duplicate(NetHost),
}

pub(crate) fn check_net(hosts: &[NetHost], permissions: &[Permission]) -> Result<(), NetError> {
    let has_perm = permissions.contains(&Permission::Net);
    if hosts.is_empty() {
        return if has_perm {
            Err(NetError::Empty)
        } else {
            Ok(())
        };
    }
    if !has_perm {
        return Err(NetError::Permission);
    }
    if hosts.len() > MAX_NET_HOSTS {
        return Err(NetError::TooMany(hosts.len()));
    }
    let mut seen = BTreeSet::new();
    for host in hosts {
        if !seen.insert(host) {
            return Err(NetError::Duplicate(host.clone()));
        }
    }
    Ok(())
}

pub(crate) fn sorted_hosts(hosts: &[NetHost]) -> Vec<NetHost> {
    let unique: BTreeSet<NetHost> = hosts.iter().cloned().collect();
    unique.into_iter().collect()
}

/// Request options serialized from `beep.fetch(url, options)`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawFetchOptions {
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
}

fn default_method() -> String {
    "GET".to_owned()
}

/// Response delivered back into QuickJS when a fetch completes.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FetchResponse {
    pub status: u16,
    pub ok: bool,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub text: String,
}

/// Completed fetch waiting in the plugin's mailbox.
#[derive(Debug)]
pub(crate) struct FetchReply {
    pub id: u32,
    pub result: Result<FetchResponse, String>,
}

/// Shared non-blocking HTTP runtime for all plugins.
fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("plugin-net")
            .enable_all()
            .build()
            .expect("plugin-net tokio runtime")
    })
}

/// Which addresses a plugin's requests may reach, of the hosts its manifest allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Any: the computer is the user's own.
    Any,
    /// Public ones only, for a server: not the server itself and not its network.
    Public,
}

const LOCAL_ADDRESS: &str = "a plugin on a server reaches public addresses only";

impl Reach {
    fn takes(self, address: IpAddr) -> bool {
        self == Reach::Any || is_public(address)
    }

    /// Whether `url` may be asked for, as far as its text says: a name is checked when
    /// it is resolved, since no other address is ever connected to.
    fn takes_url(self, url: &Url) -> bool {
        match url.host() {
            Some(Host::Ipv4(address)) => self.takes(address.into()),
            Some(Host::Ipv6(address)) => self.takes(address.into()),
            Some(Host::Domain(_)) => true,
            None => false,
        }
    }
}

/// Whether `address` is one of the internet, not of this computer or a network it is in.
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(a == 0
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                // Shared by carriers, and by cloud and mesh networks.
                || (a == 100 && (64..128).contains(&b))
                // Protocol assignments, where some clouds have their metadata.
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            let [a, b, c, .., high, low] = v6.segments();
            // An IPv4 address written as IPv6 is judged as itself.
            let embedded = |high: u16, low: u16| {
                let [first, second] = high.to_be_bytes();
                let [third, fourth] = low.to_be_bytes();
                is_public(Ipv4Addr::new(first, second, third, fourth).into())
            };
            if let Some(v4) = v6.to_ipv4_mapped() {
                is_public(v4.into())
            } else if a == 0x64 && b == 0xff9b && c == 0 {
                embedded(high, low)
            } else if a == 0x2002 {
                embedded(b, c)
            } else {
                // The global unicast range: all else is loopback, link or site local,
                // unique local, multicast or unspecified.
                (a & 0xe000) == 0x2000
            }
        }
    }
}

/// The system's resolver, without the addresses a `Reach` refuses.
struct Within(Reach);

impl Resolve for Within {
    fn resolve(&self, name: Name) -> Resolving {
        let reach = self.0;

        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| reach.takes(address.ip()))
                .collect();
            if found.is_empty() {
                return Err(LOCAL_ADDRESS.into());
            }

            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Host-side HTTP executor for one plugin, bound to its approved allowlist.
pub(crate) struct NetClient {
    allowed: Arc<Vec<NetHost>>,
    reach: Reach,
    in_flight: Arc<AtomicUsize>,
    deliver: Arc<dyn Fn(FetchReply) + Send + Sync>,
}

impl NetClient {
    pub(crate) fn new(
        allowed: Vec<NetHost>,
        reach: Reach,
        deliver: Arc<dyn Fn(FetchReply) + Send + Sync>,
    ) -> Self {
        Self {
            allowed: Arc::new(allowed),
            reach,
            in_flight: Arc::new(AtomicUsize::new(0)),
            deliver,
        }
    }

    /// Validates a fetch request synchronously; starts it in the background and
    /// returns `""`, or returns why the host refused it.
    pub(crate) fn start(&self, id: u32, raw_url: &str, opts_json: &str) -> String {
        if self.allowed.is_empty() {
            return "beep.fetch needs the net permission".to_owned();
        }
        let url = match Url::parse(raw_url) {
            Ok(url) => url,
            Err(err) => return format!("invalid URL: {err}"),
        };
        if !self.allowed.iter().any(|host| host.matches(&url)) {
            return format!("host is not in the plugin's net allowlist: {raw_url}");
        }
        if !self.reach.takes_url(&url) {
            return format!("{LOCAL_ADDRESS}: {raw_url}");
        }
        let opts: RawFetchOptions = match serde_json::from_str(opts_json) {
            Ok(opts) => opts,
            Err(err) => return format!("invalid fetch options: {err}"),
        };
        let method = match parse_method(&opts.method) {
            Ok(method) => method,
            Err(err) => return err,
        };
        if opts.headers.len() > MAX_HEADERS {
            return format!("too many headers (limit {MAX_HEADERS})");
        }
        let mut headers = HeaderMap::new();
        for (k, v) in opts.headers {
            let lower = k.to_ascii_lowercase();
            if BLOCKED_HEADERS.contains(&lower.as_str()) || lower.starts_with("proxy-") {
                return format!("header {k:?} is not allowed");
            }
            let Ok(name) = HeaderName::from_bytes(k.as_bytes()) else {
                return format!("invalid header name {k:?}");
            };
            let Ok(val) = HeaderValue::from_str(&v) else {
                return format!("invalid header value for {k:?}");
            };
            headers.insert(name, val);
        }
        if let Some(body) = &opts.body
            && body.len() > MAX_REQUEST_BYTES
        {
            return format!("request body exceeds {MAX_REQUEST_BYTES} bytes");
        }

        let current = self.in_flight.fetch_add(1, Ordering::AcqRel);
        if current >= MAX_IN_FLIGHT {
            self.in_flight.fetch_sub(1, Ordering::AcqRel);
            return format!("too many in-flight requests (limit {MAX_IN_FLIGHT})");
        }

        let allowed = Arc::clone(&self.allowed);
        let in_flight = Arc::clone(&self.in_flight);
        let deliver = Arc::clone(&self.deliver);
        let body = opts.body;
        let reach = self.reach;

        runtime().spawn(async move {
            let result = execute(url, method, headers, body, allowed, reach).await;
            in_flight.fetch_sub(1, Ordering::AcqRel);
            deliver(FetchReply { id, result });
        });

        String::new()
    }
}

fn parse_method(raw: &str) -> Result<Method, String> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(Method::GET),
        "POST" => Ok(Method::POST),
        "PUT" => Ok(Method::PUT),
        "PATCH" => Ok(Method::PATCH),
        "DELETE" => Ok(Method::DELETE),
        "HEAD" => Ok(Method::HEAD),
        other => Err(format!("unsupported HTTP method {other:?}")),
    }
}

async fn execute(
    url: Url,
    method: Method,
    headers: HeaderMap,
    body: Option<String>,
    allowed: Arc<Vec<NetHost>>,
    reach: Reach,
) -> Result<FetchResponse, String> {
    let redirect_allowed = Arc::clone(&allowed);
    let policy = RedirectPolicy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        if !reach.takes_url(attempt.url()) {
            attempt.error(LOCAL_ADDRESS)
        } else if redirect_allowed
            .iter()
            .any(|host| host.matches(attempt.url()))
        {
            attempt.follow()
        } else {
            attempt.error("redirect target is outside the plugin's net allowlist")
        }
    });

    let mut client = beep_proto::https::client();
    if reach == Reach::Public {
        // A proxy would connect to addresses that are never seen here.
        client = client.no_proxy().dns_resolver(Arc::new(Within(reach)));
    }
    let client = client
        .timeout(FETCH_TIMEOUT)
        .redirect(policy)
        .user_agent("beep-plugin/1")
        .build()
        .map_err(|err| format!("http client error: {err}"))?;

    let mut req = client.request(method, url).headers(headers);
    if let Some(body) = body {
        req = req.body(body);
    }

    let mut resp = req
        .send()
        .await
        .map_err(|err| format!("fetch failed: {}", chain(&err)))?;
    let status = resp.status();
    let final_url = resp.url().to_string();
    let mut resp_headers = BTreeMap::new();
    for (k, v) in resp.headers() {
        if let Ok(val) = v.to_str() {
            resp_headers.insert(k.as_str().to_owned(), val.to_owned());
        }
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|err| format!("reading response failed: {err}"))?
    {
        if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(format!("response exceeds {MAX_RESPONSE_BYTES} bytes"));
        }
        bytes.extend_from_slice(&chunk);
    }

    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(FetchResponse {
        status: status.as_u16(),
        ok: status.is_success(),
        url: final_url,
        headers: resp_headers,
        text,
    })
}

/// `error` with what caused it.
fn chain(error: &dyn std::error::Error) -> String {
    std::iter::successors(Some(error), |error| error.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

#[cfg(test)]
#[path = "tests/net.rs"]
mod tests;
