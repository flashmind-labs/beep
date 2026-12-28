//! Who an assistant says it is: a registration this server signed, or a client ID metadata
//! document it serves at an `https` address. And where it may have its codes sent.

use crate::config::is_loopback;
use anyhow::Result;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use secrecy::{ExposeSecret, SecretSlice};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{
    collections::HashMap,
    error::Error,
    future::ready,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::{net::lookup_host, time::timeout};
use url::{Host, Url};

const NAME_LENGTH: usize = 64;
const REDIRECTS: usize = 3;
const REDIRECT_LENGTH: usize = 200;
/// The time and the bytes a document may take.
const FETCH_WITHIN: Duration = Duration::from_secs(5);
const DOCUMENT_LIMIT: usize = 64 * 1024;
/// How long a fetched document is kept, and how many are.
const KEPT_FOR: Duration = Duration::from_secs(5 * 60);
const KEPT: usize = 32;
/// Sets the signature of a client apart from any other.
const SIGNED_AS: &[u8] = b"beep client\0";

pub(super) const BAD_DOCUMENT_ADDRESS: &str = "A client's document needs an https address on \
    port 443, with a host name and a path.";
const PRIVATE: &str = "The client's document is at a private address. It was not fetched.";
const UNREADABLE: &str = "The client's document could not be read.";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Client {
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "r")]
    pub redirects: Vec<String>,
}

impl Client {
    /// Whether a code may be sent to `asked`: an `https` address exactly as given, and one on
    /// this computer with any port and the same path.
    pub(super) fn returns_to(&self, asked: &str) -> Option<Url> {
        let url = redirect(asked)?;
        let known = self.redirects.iter().any(|given| {
            given == asked
                || url.scheme() == "http"
                    && redirect(given).is_some_and(|given| {
                        given.scheme() == "http"
                            && given.host_str() == url.host_str()
                            && given.path() == url.path()
                            && given.query() == url.query()
                    })
        });

        known.then_some(url)
    }
}

/// `address` as a place a code may go: `https`, or `http` on this computer.
fn redirect(address: &str) -> Option<Url> {
    if address.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let url = Url::parse(address).ok()?;
    let plain = url.fragment().is_none() && url.username().is_empty() && url.password().is_none();
    let reached = match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    };

    (plain && reached).then_some(url)
}

/// Whether `url` returns to the computer the browser is on.
pub(super) fn on_this_computer(url: &Url) -> bool {
    url.host_str().is_some_and(is_loopback)
}

/// A name to show on a page: one line, with nothing that turns the text around.
fn named(name: Option<&str>) -> String {
    let name: String = name
        .unwrap_or_default()
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
        .collect();
    let name: String = name.trim().chars().take(NAME_LENGTH).collect();

    if name.is_empty() {
        "Assistant".into()
    } else {
        name
    }
}

/// Why a registration is refused: the OAuth error and what to say.
type Unfit = (&'static str, &'static str);

/// The client a registration asks for.
pub(super) fn registration(name: Option<&str>, redirects: Vec<String>) -> Result<Client, Unfit> {
    let fits = !redirects.is_empty()
        && redirects.len() <= REDIRECTS
        && redirects
            .iter()
            .all(|given| given.len() <= REDIRECT_LENGTH && redirect(given).is_some());
    if !fits {
        return Err((
            "invalid_redirect_uri",
            "Give 1 to 3 redirect addresses of up to 200 characters: https, or http on \
             localhost, 127.0.0.1 or [::1].",
        ));
    }

    Ok(Client {
        name: named(name),
        redirects,
    })
}

fn mac(key: &SecretSlice<u8>, payload: &str) -> Result<Hmac<Sha256>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.expose_secret())?;
    mac.update(SIGNED_AS);
    mac.update(payload.as_bytes());

    Ok(mac)
}

/// The `client_id` of a registration: the client itself, signed, so nothing is stored.
pub(super) fn sign(key: &SecretSlice<u8>, client: &Client) -> Result<String> {
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(client)?);
    let signature = URL_SAFE_NO_PAD.encode(mac(key, &payload)?.finalize().into_bytes());

    Ok(format!("{payload}.{signature}"))
}

/// The client `id` holds, when this server signed it.
pub(super) fn signed(key: &SecretSlice<u8>, id: &str) -> Option<Client> {
    let (payload, signature) = id.split_once('.')?;
    let signature = URL_SAFE_NO_PAD.decode(signature).ok()?;
    mac(key, payload).ok()?.verify_slice(&signature).ok()?;

    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
}

/// Whether `address` is in the open internet: nothing of this computer or its networks.
fn public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => public_v4(address),
        IpAddr::V6(address) => public_v6(address),
    }
}

fn public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();

    !(matches!(a, 0 | 10 | 127 | 224..)
        || (a == 100 && (64..128).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..32).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && matches!(b, 18 | 19)))
}

/// Global unicast alone, without the parts of it that lead to an IPv4 address. So loopback,
/// link-local, ULA, multicast, mapped and NAT64 addresses are all out.
fn public_v6(address: Ipv6Addr) -> bool {
    let [first, second, ..] = address.segments();

    (first & 0xe000) == 0x2000
        && first != 0x2002
        && !(first == 0x2001 && (second < 0x200 || second == 0xdb8))
}

/// `address` as the address of a client's document, before its host is looked up.
fn document_address(address: &str) -> Result<Url, &'static str> {
    let url = Url::parse(address).map_err(|_| BAD_DOCUMENT_ADDRESS)?;
    let fits = url.as_str() == address
        && url.scheme() == "https"
        && matches!(url.host(), Some(Host::Domain(_)))
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.path() != "/";

    fits.then_some(url).ok_or(BAD_DOCUMENT_ADDRESS)
}

/// Whether the client document at `address`, whose host has the addresses `resolved`, may
/// be fetched. Public for the tests, which have no network.
pub fn client_document_allowed(address: &str, resolved: &[IpAddr]) -> Result<(), &'static str> {
    document_address(address)?;
    if resolved.is_empty() || !resolved.iter().copied().all(public_address) {
        return Err(PRIVATE);
    }

    Ok(())
}

#[derive(Deserialize)]
struct Document {
    client_id: String,
    client_name: Option<String>,
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
}

/// Resolves one host to the addresses that were checked, and no other name at all.
struct Pinned {
    host: String,
    addresses: Vec<SocketAddr>,
}

impl Resolve for Pinned {
    fn resolve(&self, name: Name) -> Resolving {
        let found: Result<Addrs, Box<dyn Error + Send + Sync>> = if name.as_str() == self.host {
            Ok(Box::new(self.addresses.clone().into_iter()))
        } else {
            Err("a name that was not checked".into())
        };

        Box::pin(ready(found))
    }
}

/// Fetches the document at `address` from an address that was checked, and from no other.
async fn fetch(address: &str) -> Result<Client, &'static str> {
    let url = document_address(address)?;
    let host = url.host_str().ok_or(BAD_DOCUMENT_ADDRESS)?;
    let resolved: Vec<SocketAddr> = lookup_host((host, 443))
        .await
        .map_err(|_| UNREADABLE)?
        .collect();
    let addresses: Vec<IpAddr> = resolved.iter().map(SocketAddr::ip).collect();
    client_document_allowed(address, &addresses)?;

    // No proxy: it would look the host up itself.
    let pinned = Pinned {
        host: host.to_owned(),
        addresses: resolved,
    };
    let client = beep_proto::https::client()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .dns_resolver(pinned)
        .build()
        .map_err(|_| UNREADABLE)?;
    let mut response = client
        .get(url.clone())
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| UNREADABLE)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(UNREADABLE);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNREADABLE)? {
        if body.len() + chunk.len() > DOCUMENT_LIMIT {
            return Err(UNREADABLE);
        }
        body.extend_from_slice(&chunk);
    }

    let document: Document = serde_json::from_slice(&body).map_err(|_| UNREADABLE)?;
    if document.client_id != address {
        return Err("The client's document names another client.");
    }
    if document
        .token_endpoint_auth_method
        .is_some_and(|method| method != "none")
    {
        return Err("The client wants to sign in with a secret, which this server has not.");
    }

    Ok(Client {
        name: named(document.client_name.as_deref().or(Some(host))),
        redirects: document.redirect_uris,
    })
}

/// The documents fetched of late, so an answer checks what the page showed.
#[derive(Clone, Default)]
pub(super) struct Documents(Arc<Mutex<HashMap<String, (Instant, Client)>>>);

impl Documents {
    /// The document at `address`, if it was fetched of late.
    pub(super) fn kept(&self, address: &str, now: Instant) -> Option<Client> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (at, client) = kept.get(address)?;

        (now.saturating_duration_since(*at) < KEPT_FOR).then(|| client.clone())
    }

    pub(super) async fn get(&self, address: &str, now: Instant) -> Result<Client, &'static str> {
        if let Some(client) = self.kept(address, now) {
            return Ok(client);
        }

        let client = timeout(FETCH_WITHIN, fetch(address))
            .await
            .map_err(|_| UNREADABLE)??;

        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|_, (at, _)| now.saturating_duration_since(*at) < KEPT_FOR);
        if kept.len() >= KEPT {
            kept.clear();
        }
        kept.insert(address.to_owned(), (now, client.clone()));

        Ok(client)
    }
}
