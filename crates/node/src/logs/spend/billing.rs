//! Whether what a session spent was paid by the token or covered by a
//! subscription (`Accounts`), as far as this machine tells without reading a
//! secret.

use crate::logs::found::Agent;
use beep_proto::node::usage::Billing;
use serde::{Deserialize, de::IgnoredAny};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

/// Providers that ride a subscription, as pi, OpenCode and flsh name them.
const SUBSCRIPTION_PROVIDERS: &[&str] = &[
    "github-copilot",
    "github-copilot-enterprise",
    "copilot",
    "openai-codex",
    "codex",
    "chatgpt",
    "claude-code",
    "claude-max",
    "claude-pro",
    "google-antigravity",
    "kimi-code",
    "kimi-for-coding",
    "zai-coding-plan",
];

/// Settings env keys that send Claude Code through a key or a cloud.
const CLAUDE_METERED_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];
/// The settings env key of a Claude account's long-lived token.
const CLAUDE_ACCOUNT_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";

/// The largest settings or auth file read.
const MAX_FILE: u64 = 1024 * 1024;
/// The most project folders whose Claude Code settings are kept per pass.
const MAX_PROJECTS: usize = 1_000;

/// Where the files that tell how each agent signs in are.
#[derive(Debug, Clone, Default)]
pub(crate) struct AccountFiles {
    /// Claude Code's own folder, with `settings.json`.
    pub(crate) claude: Option<PathBuf>,
    /// Codex's `auth.json`.
    pub(crate) codex: Option<PathBuf>,
    /// pi's `auth.json`.
    pub(crate) pi: Option<PathBuf>,
    /// omp's agent folder, with `agent.db`.
    pub(crate) omp_agent: Option<PathBuf>,
    /// Grok's `auth.json`, never read: whether it is there tells.
    pub(crate) grok: Option<PathBuf>,
    /// OpenCode's `auth.json`.
    pub(crate) opencode: Option<PathBuf>,
}

/// How each agent signs in here, read again each pass. What stays unknown
/// the caller counts as a subscription for Claude Code and Codex.
#[derive(Debug, Default)]
pub(crate) struct Accounts {
    /// From Claude Code's user settings.
    claude: Billing,
    /// From each project's Claude Code settings, by folder, as asked.
    claude_projects: HashMap<String, Billing>,
    /// From Codex's `auth_mode`.
    codex: Billing,
    /// By provider, from `auth.json`.
    pi: BTreeMap<String, Billing>,
    /// By provider, from omp's `agent.db`.
    omp: BTreeMap<String, Billing>,
    opencode: BTreeMap<String, Billing>,
    grok: Billing,
}

/// The keys of Claude Code's settings that tell how it signs in.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ClaudeSettings {
    /// Only the names are kept.
    env: BTreeMap<String, IgnoredAny>,
    api_key_helper: Option<IgnoredAny>,
    /// `claudeai` or `console`.
    force_login_method: Option<String>,
}

/// The only field of Codex's `auth.json` that is read.
#[derive(Deserialize, Default)]
#[serde(default)]
struct CodexAuth {
    auth_mode: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ProviderAuth {
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// `path` parsed, when it is there, small and well formed. Nothing of it
/// is logged: an auth file holds tokens.
pub(crate) fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let meta = fs::metadata(path).ok()?;

    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }

    let bytes = fs::read(path).ok()?;

    match serde_json::from_slice(&bytes) {
        Ok(value) => Some(value),
        Err(_) => {
            log::debug!("sign-in file not read; path={}", path.display());
            None
        }
    }
}

/// How Claude Code's settings at `path` say it signs in, from which keys
/// they set, never their values. `.credentials.json` is never read.
fn claude_settings(path: &Path) -> Billing {
    let Some(settings) = read::<ClaudeSettings>(path) else {
        return Billing::Unknown;
    };
    let keyed = CLAUDE_METERED_ENV
        .iter()
        .any(|key| settings.env.contains_key(*key));
    if keyed || settings.api_key_helper.is_some() {
        return Billing::Metered;
    }

    match settings.force_login_method.as_deref() {
        Some("console") => Billing::Metered,
        Some("claudeai") => Billing::Subscription,
        _ if settings.env.contains_key(CLAUDE_ACCOUNT_ENV) => Billing::Subscription,
        _ => Billing::Unknown,
    }
}

/// What a provider's `auth.json` entry type means.
fn auth_kind(kind: Option<&str>) -> Billing {
    match kind {
        Some("oauth") => Billing::Subscription,
        Some(_) => Billing::Metered,
        None => Billing::Unknown,
    }
}

fn provider_auth(path: &Path) -> BTreeMap<String, Billing> {
    read::<BTreeMap<String, ProviderAuth>>(path)
        .unwrap_or_default()
        .into_iter()
        .map(|(provider, auth)| (provider, auth_kind(auth.kind.as_deref())))
        .filter(|(_, billing)| *billing != Billing::Unknown)
        .collect()
}

/// What a provider named `provider` is, by name alone.
fn provider_by_name(provider: &str) -> Billing {
    if provider.is_empty() {
        Billing::Unknown
    } else if SUBSCRIPTION_PROVIDERS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(provider))
    {
        Billing::Subscription
    } else {
        Billing::Metered
    }
}

/// Whether a Claude Code request went through Bedrock or Vertex, by its
/// message id (`msg_bdrk_`, `msg_vrtx_`) or model (`us.anthropic.claude-`,
/// `claude-opus-4@20250514`).
pub(crate) fn claude_cloud(message_id: Option<&str>, model: &str) -> bool {
    let cloud_id =
        message_id.is_some_and(|id| id.starts_with("msg_bdrk_") || id.starts_with("msg_vrtx_"));
    cloud_id || model.contains("anthropic.") || model.contains('@')
}

/// The provider flsh names in a model such as `openrouter:example/model`.
pub(crate) fn flsh_provider(model: &str) -> Option<&str> {
    model.split_once(':').map(|(provider, _)| provider)
}

impl Accounts {
    pub(crate) fn read(files: &AccountFiles) -> Self {
        let codex = files
            .codex
            .as_deref()
            .and_then(read::<CodexAuth>)
            .and_then(|auth| auth.auth_mode)
            .map_or(Billing::Unknown, |mode| {
                let mode = mode.to_ascii_lowercase();
                if mode.starts_with("chatgpt") {
                    Billing::Subscription
                } else if mode.contains("api") {
                    Billing::Metered
                } else {
                    Billing::Unknown
                }
            });
        // Signed in on grok.com, its plan covers it; else it runs on a key.
        let grok = match &files.grok {
            Some(auth) if auth.is_file() => Billing::Subscription,
            _ => Billing::Metered,
        };
        Self {
            grok,
            claude: files.claude.as_deref().map_or(Billing::Unknown, |dir| {
                claude_settings(&dir.join("settings.json"))
            }),
            claude_projects: HashMap::new(),
            codex,
            pi: files.pi.as_deref().map(provider_auth).unwrap_or_default(),
            omp: files
                .omp_agent
                .as_deref()
                .map(crate::logs::found::omp::provider_billing)
                .unwrap_or_default(),
            opencode: files
                .opencode
                .as_deref()
                .map(provider_auth)
                .unwrap_or_default(),
        }
    }

    /// How a request of `agent` was paid for: `seen` when its log said,
    /// else from its provider and folder and how the agent signs in here.
    pub(crate) fn resolve(
        &mut self,
        agent: Agent,
        seen: Billing,
        provider: Option<&str>,
        cwd: Option<&str>,
    ) -> Billing {
        if seen != Billing::Unknown {
            return seen;
        }

        match agent {
            Agent::Claude => self.claude(cwd),
            Agent::Codex => match provider {
                Some(provider) if !provider.eq_ignore_ascii_case("openai") => Billing::Metered,
                _ => self.codex,
            },
            Agent::Pi => self.provider(&self.pi, provider),
            Agent::Omp => self.provider(&self.omp, provider),
            Agent::Grok => self.grok,
            Agent::OpenCode => self.provider(&self.opencode, provider),
            Agent::Flsh => provider.map_or(Billing::Unknown, provider_by_name),
            // Antigravity signs in with a Google account, whose plan covers it.
            Agent::Agy => Billing::Subscription,
        }
    }

    fn provider(&self, auth: &BTreeMap<String, Billing>, provider: Option<&str>) -> Billing {
        let Some(provider) = provider else {
            return Billing::Unknown;
        };
        auth.get(provider)
            .copied()
            .unwrap_or_else(|| provider_by_name(provider))
    }

    /// Claude Code in `cwd`: the project's local settings, then its shared
    /// ones, then the user's, the first that tells.
    fn claude(&mut self, cwd: Option<&str>) -> Billing {
        let Some(cwd) = cwd.filter(|cwd| Path::new(cwd).is_absolute()) else {
            return self.claude;
        };

        if let Some(billing) = self.claude_projects.get(cwd) {
            return *billing;
        }

        let dir = Path::new(cwd).join(".claude");
        let project = [
            claude_settings(&dir.join("settings.local.json")),
            claude_settings(&dir.join("settings.json")),
        ]
        .into_iter()
        .find(|billing| *billing != Billing::Unknown)
        .unwrap_or(self.claude);
        if self.claude_projects.len() < MAX_PROJECTS {
            self.claude_projects.insert(cwd.to_owned(), project);
        }
        project
    }
}
