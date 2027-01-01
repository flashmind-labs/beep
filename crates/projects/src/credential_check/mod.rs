//! Checks a token with its host before it is saved, and learns its login.

pub mod machines;

use crate::model::ForgejoUrl;
use reqwest::{Client, StatusCode, header};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

const GITHUB_API: &str = "https://api.github.com";
/// The most orgs kept per GitHub account: GitHub's largest page.
pub const MAX_ORGS: usize = 100;

/// What a host said about a token.
#[derive(Debug, PartialEq, Eq)]
pub enum Checked {
    /// It signs in, as `login` when the host said.
    Valid { login: Option<String> },
    /// The host refused it; the text says why, for the user.
    Refused(String),
    /// The host could not be reached, such as one only the user's network reaches.
    Unreachable,
}

#[derive(Deserialize)]
struct UserReply {
    login: Option<String>,
}

/// Asks hosts about tokens.
pub struct Checker {
    client: Client,
    github_api: String,
}

impl Checker {
    /// A checker that asks through `client`, which the caller builds with the limits its place needs.
    pub fn new(client: Client) -> Self {
        Self {
            client,
            github_api: GITHUB_API.to_owned(),
        }
    }

    /// Asks GitHub's API at `base` instead of `https://api.github.com`, for a GitHub Enterprise
    /// server or a test.
    pub fn github_at(mut self, base: &str) -> Self {
        self.github_api = base.trim_end_matches('/').to_owned();
        self
    }

    /// `GET https://api.github.com/user` with `token`.
    pub async fn github(&self, token: &SecretString) -> Checked {
        self.user(&format!("{}/user", self.github_api), "GitHub", token)
            .await
    }

    /// The orgs `token` can see (one page, at most [`MAX_ORGS`]); `None` when GitHub does not say.
    pub async fn github_orgs(&self, token: &SecretString) -> Option<Vec<String>> {
        let sent = self
            .client
            .get(format!("{}/user/orgs?per_page={MAX_ORGS}", self.github_api))
            .header(header::ACCEPT, "application/vnd.github+json")
            .header(
                header::AUTHORIZATION,
                format!("token {}", token.expose_secret()),
            )
            .send()
            .await;
        let reply = match sent {
            Ok(reply) if reply.status().is_success() => reply,
            Ok(reply) => {
                log::info!("GitHub did not list the token's orgs: {}", reply.status());
                return None;
            }
            Err(e) => {
                log::info!("could not list a token's orgs on GitHub: {e}");
                return None;
            }
        };

        match reply.json::<Vec<UserReply>>().await {
            Ok(orgs) => Some(
                orgs.into_iter()
                    .filter_map(|org| org.login)
                    .take(MAX_ORGS)
                    .collect(),
            ),
            Err(e) => {
                log::info!("GitHub's org list did not read: {e}");
                None
            }
        }
    }

    /// `GET <url>/api/v1/user` with `token`.
    pub async fn forgejo(&self, url: &ForgejoUrl, token: &SecretString) -> Checked {
        let host = url.host();
        self.user(&format!("{}/api/v1/user", url.as_ref()), &host, token)
            .await
    }

    async fn user(&self, url: &str, host: &str, token: &SecretString) -> Checked {
        let sent = self
            .client
            .get(url)
            .header(header::ACCEPT, "application/json")
            .header(
                header::AUTHORIZATION,
                format!("token {}", token.expose_secret()),
            )
            .send()
            .await;
        let reply = match sent {
            Ok(reply) => reply,
            Err(e) => {
                log::info!("could not check a token with {host}: {e}");
                return Checked::Unreachable;
            }
        };

        if !reply.status().is_success() {
            return refused(host, reply.status());
        }

        match reply.json::<UserReply>().await {
            Ok(user) => Checked::Valid { login: user.login },
            Err(_) => Checked::Refused(format!(
                "{host} did not take the token. Check the URL and the token."
            )),
        }
    }
}

/// What the user is told about a refusal; never the host's status or body.
fn refused(host: &str, status: StatusCode) -> Checked {
    Checked::Refused(match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            format!("{host} refused the token. Check that it is current and has access.")
        }
        _ => format!("{host} did not take the token. Check the URL and the token."),
    })
}
