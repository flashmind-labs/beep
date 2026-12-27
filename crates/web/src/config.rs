//! The settings `beep-web` reads from its environment, and which requests they accept.

use anyhow::{Context, Result, bail};
use std::{
    env,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
};
use url::Url;

const LISTEN: &str = "127.0.0.1:47130";
const DATA: &str = "/data";
const NAME: &str = "Beep web";

pub struct Config {
    pub listen: SocketAddr,
    pub data: PathBuf,
    /// The public address, `BEEP_WEB_URL`.
    pub url: Option<PublicUrl>,
    pub allow_http: bool,
    /// The device's name in the mesh.
    pub name: String,
    /// The built pages, `apps/desktop/dist`.
    pub assets: PathBuf,
}

/// The address `BEEP_WEB_URL` names.
#[derive(Debug, Clone)]
pub struct PublicUrl(Url);

/// How a request reached the server, by its `Host`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// The `Origin` a browser gives for the server's own pages.
    pub origin: String,
    /// Whether cookies are `Secure`.
    pub secure: bool,
}

impl PublicUrl {
    pub fn parse(address: &str) -> Result<Self> {
        let url = Url::parse(address).context("BEEP_WEB_URL is not an address")?;

        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            bail!("BEEP_WEB_URL must start with https:// or http:// and name a host");
        }
        if url.path() != "/" || url.query().is_some() || !url.username().is_empty() {
            bail!("BEEP_WEB_URL must name a host only, with no path");
        }

        Ok(Self(url))
    }

    fn is_loopback(&self) -> bool {
        self.0.host_str().is_some_and(is_loopback)
    }

    fn matches(&self, host: &str, port: Option<u16>) -> bool {
        let same_host = self
            .0
            .host_str()
            .is_some_and(|own| own.eq_ignore_ascii_case(host));
        let own_port = self.0.port_or_known_default();

        same_host && port.or(self.default_port()) == own_port
    }

    fn default_port(&self) -> Option<u16> {
        match self.0.scheme() {
            "https" => Some(443),
            _ => Some(80),
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let var = |name: &str| env::var(name).ok().filter(|value| !value.is_empty());
        let listen = var("BEEP_WEB_LISTEN").unwrap_or_else(|| LISTEN.into());
        let config = Self {
            listen: listen
                .parse()
                .with_context(|| format!("BEEP_WEB_LISTEN is not an address: {listen}"))?,
            data: var("BEEP_WEB_DATA").unwrap_or_else(|| DATA.into()).into(),
            url: var("BEEP_WEB_URL")
                .map(|url| PublicUrl::parse(&url))
                .transpose()?,
            allow_http: var("BEEP_WEB_ALLOW_HTTP").as_deref() == Some("1"),
            name: var("BEEP_WEB_NAME").unwrap_or_else(|| NAME.into()),
            assets: var("BEEP_WEB_ASSETS").map_or_else(
                || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/dist"),
                PathBuf::from,
            ),
        };
        config.check()?;

        Ok(config)
    }

    /// Refuses a public address over plain HTTP, unless that was asked for.
    pub fn check(&self) -> Result<()> {
        match &self.url {
            Some(url) if url.0.scheme() == "http" && !url.is_loopback() && !self.allow_http => {
                bail!(
                    "BEEP_WEB_URL starts with http://. Set BEEP_WEB_ALLOW_HTTP=1 to accept plain HTTP."
                )
            }
            _ => Ok(()),
        }
    }

    /// Whether the address is one that others reach, so a login needs an authenticator code.
    /// The setting decides, never a request: a caller picks its `Host`.
    pub fn is_public(&self) -> bool {
        self.url.as_ref().is_some_and(|url| !url.is_loopback())
    }

    /// How a request with `Host: host` reached the server, `None` when that host is refused.
    pub fn site(&self, host: &str) -> Option<Site> {
        if host.contains(['@', '/']) {
            return None;
        }

        let authority: axum::http::uri::Authority = host.parse().ok()?;
        let name = authority.host();
        let port = authority.port_u16();

        if let Some(url) = &self.url
            && url.matches(name, port)
        {
            return Some(Site {
                origin: url.0.origin().ascii_serialization(),
                secure: url.0.scheme() == "https",
            });
        }

        let plain = is_loopback(name) || (self.url.is_none() && self.allow_http);
        plain.then(|| Site {
            origin: format!("http://{}", host.to_ascii_lowercase()),
            secure: false,
        })
    }
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "[::1]"
        || host
            .parse::<Ipv4Addr>()
            .is_ok_and(|address| address.is_loopback())
}

#[cfg(test)]
#[path = "tests/config.rs"]
mod tests;
