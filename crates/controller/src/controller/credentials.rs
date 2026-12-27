//! The saved credentials, as Settings lists them without their secrets, and replacing one.

use super::inner::{AppController, Inner};
use crate::{events::AppEvent, state::SavedCredential};
use anyhow::{Context as _, Result};
use beep_proto::{Credential, GitHubAccount, SecretText, Service};
use tokio::sync::oneshot;

/// The rows of `credentials`, with each GitHub account of `github` on a row of its own.
pub(crate) fn rows(github: &[GitHubAccount], credentials: &[Credential]) -> Vec<SavedCredential> {
    let login = |login: &str| {
        if login.is_empty() {
            String::new()
        } else {
            format!("@{login}")
        }
    };
    let accounts = github.iter().map(|account| SavedCredential {
        id: account.id.clone(),
        service: Service::GitHub,
        name: "GitHub".to_owned(),
        account: login(&account.login),
        env_var: String::new(),
        default: account.default,
        unreadable: account.unreadable,
    });
    // A GitHub token Beep cannot open has no account and is only among the credentials.
    let others = credentials
        .iter()
        .filter(|credential| github.is_empty() || credential.service != Service::GitHub)
        .map(|credential| {
            let (name, account) = match &credential.service {
                Service::GitHub => (
                    "GitHub".to_owned(),
                    login(credential.account.as_deref().unwrap_or_default()),
                ),
                Service::Forgejo { url } => (
                    url.as_ref()
                        .split_once("://")
                        .map_or(url.as_ref(), |(_, rest)| rest)
                        .to_owned(),
                    login(credential.account.as_deref().unwrap_or_default()),
                ),
                Service::ApiKey { provider } => (
                    provider.human_readable_name().to_owned(),
                    format!("…{}", credential.last4),
                ),
                Service::Agent { agent } => {
                    (agent.env_var().to_owned(), format!("…{}", credential.last4))
                }
            };
            SavedCredential {
                id: credential.id.clone(),
                service: credential.service.clone(),
                name,
                account,
                env_var: credential.env_var.clone(),
                default: false,
                unreadable: credential.unreadable,
            }
        });

    accounts.chain(others).collect()
}

impl AppController {
    /// The saved credentials; `None` without a mesh.
    pub fn credentials(&self) -> Option<Vec<SavedCredential>> {
        if self.inner.offline_preview {
            return Some(crate::preview::preview_credentials());
        }
        let core = self.inner.live_core()?;

        Some(rows(&core.desk.github_accounts(), &core.desk.credentials()))
    }

    /// Checks `secret` with its host and saves it in place of the one of the row `id`.
    pub fn replace_credential(
        &self,
        id: String,
        service: Service,
        secret: SecretText,
    ) -> oneshot::Receiver<Result<()>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let _ = tx.send(save(&inner, &id, service, secret).await);
        });
        self.inner.track_task(task.abort_handle());

        rx
    }
}

async fn save(inner: &Inner, id: &str, service: Service, secret: SecretText) -> Result<()> {
    if inner.offline_preview {
        return Ok(());
    }
    let core = inner.live_core().context("Mesh is unavailable")?;
    // A token Beep cannot open has no account, and is saved as a new one.
    let account = core
        .desk
        .github_accounts()
        .iter()
        .any(|account| account.id == id);
    if account {
        core.desk.replace_github(id, &secret).await?;
    } else {
        core.desk.save_credential(&service, &secret).await?;
    }
    inner.sink.emit(AppEvent::SettingsChanged);

    Ok(())
}

#[cfg(test)]
#[path = "../tests/controller_credentials.rs"]
mod tests;
