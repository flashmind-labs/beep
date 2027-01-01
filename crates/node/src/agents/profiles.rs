//! Native CLI sign-ins live in separate local folders. Only a confirmed
//! login enables a profile. Its name never becomes a raw path component.
use super::plans;
use crate::process::spawn_env;
use anyhow::{Context, Result, ensure};
use beep_proto::{AccountName, AgentAccount};
use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};
use tokio::process::Command;

#[cfg(target_os = "macos")]
mod ram;
#[cfg(target_os = "macos")]
pub use ram::{Lease, release_all};
#[cfg(not(target_os = "macos"))]
pub struct Lease;

pub const AGENTS: [&str; 3] = ["claude", "codex", "agy"];

// Only a desktop host can enable local profiles. Isolate dev builds from
// installed builds in both Application Support and Keychain.
struct Store {
    root: PathBuf,
}

static STORE: std::sync::OnceLock<Store> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
pub fn init(data: &Path, identifier: &str) -> Result<()> {
    ensure!(
        data.is_absolute() && !identifier.trim().is_empty(),
        "Invalid desktop profile location"
    );
    STORE
        .set(Store {
            root: data.join("profiles"),
        })
        .map_err(|_| anyhow::anyhow!("Desktop profiles already configured"))?;
    crate::logs::claude_dir::set_accounts(data.join(crate::logs::claude_dir::ACCOUNTS_FOLDER));
    ram::init(format!("{identifier}.antigravity"))
}

pub fn available() -> bool {
    STORE.get().is_some()
}

fn store() -> Result<&'static Store> {
    STORE
        .get()
        .context("Local profiles require the Mac desktop app")
}

fn root(agent: &str) -> Result<PathBuf> {
    ensure!(AGENTS.contains(&agent), "Unsupported local profile");
    let root = &store()?.root;
    let path = root.join(if agent == "agy" {
        "agy-keychain"
    } else {
        agent
    });
    ensure!(
        !root.is_symlink() && !path.is_symlink(),
        "Invalid profile directory"
    );
    Ok(path)
}

fn enabled(dir: &Path) -> bool {
    !dir.is_symlink() && fs::symlink_metadata(dir.join(".enabled")).is_ok_and(|m| m.is_file())
}

pub fn home(agent: &str, name: &AccountName) -> Result<PathBuf> {
    Ok(root(agent)?.join(hex::encode(name.as_ref().as_bytes())))
}

pub fn names(agent: &str) -> Vec<AccountName> {
    let mut names: Vec<_> = root(agent)
        .ok()
        .and_then(|path| fs::read_dir(path).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_dir() || !enabled(&entry.path()) {
                return None;
            }
            let text = String::from_utf8(hex::decode(entry.file_name().to_str()?).ok()?).ok()?;
            let name = AccountName::from_str(&text).ok()?;
            (home(agent, &name).ok()? == entry.path()).then_some(name)
        })
        .collect();
    names.sort();
    names
}

/// The extra Claude account whose folder holds `transcript`.
pub(crate) fn claude_account_of(transcript: &Path) -> Option<AccountName> {
    let inside = transcript.strip_prefix(root("claude").ok()?).ok()?;
    let folder = inside.components().next()?.as_os_str().to_str()?;
    let name = String::from_utf8(hex::decode(folder).ok()?).ok()?;
    AccountName::from_str(&name).ok()
}

pub fn native_env(command: &mut Command, agent: &str, dir: &Path) -> Result<()> {
    match agent {
        "claude" => {
            command
                .env("CLAUDE_CONFIG_DIR", dir)
                .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
                .env_remove("ANTHROPIC_API_KEY")
                .env_remove("ANTHROPIC_AUTH_TOKEN");
        }
        "codex" => {
            command
                .env("CODEX_HOME", dir)
                .env_remove("CODEX_ACCESS_TOKEN")
                .env_remove("CODEX_API_KEY")
                .env_remove("OPENAI_API_KEY");
        }
        _ => anyhow::bail!("Unsupported agent"),
    }
    #[cfg(unix)]
    if agent == "codex" {
        share_sessions(dir)?;
    }
    Ok(())
}

/// Links a Codex account's chats to the default home, where the node reads them. Claude's are
/// not linked: Claude deletes old chats by the account's own retention setting.
#[cfg(unix)]
fn share_sessions(dir: &Path) -> Result<()> {
    let link = dir.join("sessions");
    if dir.is_dir() && fs::symlink_metadata(&link).is_err() {
        let home = crate::logs::found::codex::configured().context("No home folder")?;
        let shared = home.join("sessions");
        fs::create_dir_all(&shared)?;
        std::os::unix::fs::symlink(shared, link)?;
    }
    Ok(())
}

pub(super) fn selected(agent: &str, name: &AccountName) -> Result<Option<PathBuf>> {
    let native = home(agent, name).ok().filter(|p| enabled(p));
    let token = AgentAccount::from_str(agent).is_ok_and(|a| spawn_env::has_account(a, name));
    ensure!(
        native.is_some() != token,
        "Check {agent} account {name} in Settings. The account is missing or has a duplicate name."
    );
    Ok(native)
}

#[cfg(target_os = "macos")]
impl Lease {
    pub fn apply(&self, command: &mut Command) {
        command
            .env("HOME", &self.home)
            .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "true")
            .env("AGY_CLI_EMBEDDED", "true")
            .env_remove("GEMINI_API_KEY")
            .env_remove("GOOGLE_API_KEY")
            .env_remove("GOOGLE_APPLICATION_CREDENTIALS")
            .env_remove("AGY_ADC_AUTH");
    }
}

pub(super) fn configure(
    command: &mut Command,
    agent: &str,
    account: Option<&AccountName>,
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] interactive: bool,
) -> Result<Option<Lease>> {
    if let Some(name) = account
        && let Some(dir) = selected(agent, name)?
    {
        #[cfg(target_os = "macos")]
        if agent == "agy" {
            let lease = Lease::acquire(&dir, false, false, interactive)?;
            lease.apply(command);
            return Ok(Some(lease));
        }
        native_env(command, agent, &dir)?;
    }
    Ok(None)
}

#[derive(serde::Serialize)]
pub struct Identity {
    email: String,
    plan: Option<String>,
    expires: Option<String>,
    active_until: Option<String>,
    login_expires: Option<String>,
}

pub async fn identity(
    program: &Path,
    agent: &str,
    account: Option<&AccountName>,
) -> Option<Identity> {
    let mut command = Command::new(program);
    command.current_dir(std::env::temp_dir()).kill_on_drop(true);
    spawn_env::apply(&mut command, spawn_env::Scope::for_agent(agent, account));
    let _lease = configure(&mut command, agent, account, false).ok()?;
    let codex_home = if agent == "codex" {
        match account {
            Some(name) => selected(agent, name).ok().flatten(),
            None => std::env::var_os("CODEX_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| dirs::home_dir().map(|dir| dir.join(".codex"))),
        }
    } else {
        None
    };
    let probe = async {
        let status = if agent == "codex" {
            command.args(plans::CODEX_ARGS);
            plans::codex_identity(command).await?
        } else {
            let args: &[&str] = match agent {
                "claude" => &["auth", "status", "--json"],
                "agy" => &["login", "--status"],
                _ => return None,
            };
            let output = command.args(args).output().await.ok()?;
            if !output.status.success() {
                return None;
            }
            if agent == "claude" {
                serde_json::from_slice(&output.stdout).ok()?
            } else {
                let text = String::from_utf8([output.stdout, output.stderr].concat()).ok()?;
                serde_json::json!({"email":text.split_once("Signed in as ")?.1.split_whitespace().next()?})
            }
        };
        let email = status["email"].as_str()?;
        if !email.contains('@') || email.len() > 320 || email.chars().any(char::is_whitespace) {
            return None;
        }
        let display_name = match agent {
            "claude" => claude_plan_name(&status, email),
            #[cfg(target_os = "macos")]
            "agy" => {
                let mut acp = Command::new(program);
                spawn_env::apply(&mut acp, spawn_env::Scope::for_agent(agent, account));
                let scratch = match &_lease {
                    Some(lease) => {
                        lease.apply(&mut acp);
                        lease.probe_home().ok()
                    }
                    None => tempfile::tempdir().ok(),
                };
                if let Some(dir) = scratch {
                    if _lease.is_some() {
                        acp.env("HOME", dir.path());
                    }
                    tokio::time::timeout(Duration::from_secs(7), plans::agy_tier(acp, dir.path()))
                        .await
                        .ok()
                        .flatten()
                } else {
                    None
                }
            }
            _ => None,
        };
        let plan = display_name.or_else(|| {
            ["planTier", "subscriptionType", "planType"]
                .into_iter()
                .find_map(|k| status[k].as_str().filter(|s| !s.is_empty()))
                .map(str::to_owned)
        });
        Some(Identity {
            active_until: codex_home
                .as_deref()
                .and_then(|dir| codex_period(dir, email, plan.as_deref()?)),
            login_expires: status["loginExpiresAt"].as_str().map(str::to_owned),
            email: email.to_owned(),
            plan,
            expires: status["subscriptionExpiresAt"].as_str().map(str::to_owned),
        })
    };
    tokio::time::timeout(Duration::from_secs(12), probe)
        .await
        .ok()
        .flatten()
}

// Display metadata only. The app server remains authoritative for identity.
// Never return the token or infer entitlement from its own expiration.
fn codex_period(dir: &Path, email: &str, plan: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde_json::Value;

    let path = dir.join("auth.json");
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return None;
    }
    let auth: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let tokens = &auth["tokens"];
    let payload = tokens["id_token"].as_str()?.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
    let owner = claims["email"]
        .as_str()
        .or_else(|| claims["https://api.openai.com/profile"]["email"].as_str())?;
    let subscription = &claims["https://api.openai.com/auth"];
    if !owner.eq_ignore_ascii_case(email)
        || subscription["chatgpt_plan_type"] != plan
        || tokens["account_id"].as_str()? != subscription["chatgpt_account_id"].as_str()?
    {
        return None;
    }
    let until = subscription["chatgpt_subscription_active_until"].as_str()?;
    let end = chrono::DateTime::parse_from_rfc3339(until).ok()?;
    (end > chrono::Utc::now()).then(|| until.to_owned())
}

// Ultra accounts can still report max_20x as their rate-limit tier.
fn claude_plan_name(status: &serde_json::Value, email: &str) -> Option<String> {
    let dir = Path::new(status["configDirectory"].as_str()?);
    let home = dirs::home_dir()?;
    let path = if dir == home.join(".claude") {
        home.join(".claude.json")
    } else if dir.parent()? == root("claude").ok()? && !dir.is_symlink() {
        dir.join(".claude.json")
    } else {
        return None;
    };
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    let config: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let profile = &config["oauthAccount"];
    let name = profile["planDisplayName"].as_str()?.trim();
    (profile["emailAddress"]
        .as_str()?
        .eq_ignore_ascii_case(email)
        && profile["organizationUuid"].as_str()? == status["orgId"].as_str()?
        && !name.is_empty()
        && name.len() <= 60)
        .then(|| name.to_owned())
}
