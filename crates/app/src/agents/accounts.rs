//! Settings, Agent accounts: how the coding agents sign in on the user's
//! machines. Claude Code signs in once, here: Beep runs `claude
//! setup-token`, which opens the browser and prints a long-lived token, and
//! the token goes into the mesh, which hands it to the machines.
//! Codex signs in on each machine with its device sign-in, which the
//! machine runs, or uses an API key the mesh hands out.

use crate::host::{App, State};
pub use crate::settings::cli_login::CliSignIn as ClaudeSignIn;
use crate::{
    beep::epoch_ms,
    error::{DesktopError, Result},
    fleet::{
        Fleet,
        projects::desk,
        view_signal::{Change, ring},
    },
    settings::cli_login::{find_tool, refused},
};
use anyhow::Context;
use beep_fleet::Session;
use beep_mesh::machine::codex_login;
use beep_proto::node::events::Topic;
use beep_proto::{
    AccountName, AgentAccount, AgentAccounts, AgentMachine, AgentToken, CodexLogin,
    CodexLoginState, NamedAgentToken, SecretText, watched,
};
use serde::Serialize;
use std::{path::Path, process::Stdio, str::FromStr, sync::Arc, time::Duration};
use tokio::{
    io::AsyncReadExt,
    process::{ChildStdout, Command},
    select,
    sync::watch,
    time::timeout,
};

/// How long the browser sign-in may take.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How long `claude` may take to exit once it printed the token.
const EXIT_WAIT: Duration = Duration::from_secs(3);
/// The most of `claude`'s output kept while looking for the token.
const MAX_OUTPUT: usize = 256 * 1024;

/// A coding agent's token as the bar shows it: never the secret.
#[derive(Debug, Serialize)]
pub struct TokenView {
    last4: String,
    /// Milliseconds since the Unix epoch.
    created_at: u64,
    unreadable: bool,
}

impl From<AgentToken> for TokenView {
    fn from(token: AgentToken) -> Self {
        Self {
            last4: token.last4,
            created_at: epoch_ms(token.created_at),
            unreadable: token.unreadable,
        }
    }
}

/// One machine with Claude Code or Codex.
#[derive(Debug, Serialize)]
pub struct MachineView {
    id: String,
    name: String,
    online: bool,
    claude: bool,
    codex: bool,
    claude_sessions: u32,
    codex_signed_in: Option<bool>,
}

impl From<AgentMachine> for MachineView {
    fn from(machine: AgentMachine) -> Self {
        Self {
            id: machine.machine_id,
            name: machine.machine_name,
            online: machine.online,
            claude: machine.claude,
            codex: machine.codex,
            claude_sessions: machine.claude_sessions,
            codex_signed_in: machine.codex_signed_in,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AccountsView {
    claude: Option<TokenView>,
    codex_key: Option<TokenView>,
    machines: Vec<MachineView>,
    named: Vec<NamedView>,
    native_profiles: bool,
}

/// A named account of a coding agent, such as Claude Code's `Work`.
#[derive(Debug, Serialize)]
pub struct NamedView {
    agent: String,
    name: AccountName,
    token: Option<TokenView>,
}

impl From<NamedAgentToken> for NamedView {
    fn from(named: NamedAgentToken) -> Self {
        Self {
            agent: named.agent.as_ref().to_owned(),
            name: named.name,
            token: Some(named.token.into()),
        }
    }
}

/// A Codex sign-in under way on a machine.
#[derive(Debug, Serialize)]
pub struct CodexLoginView {
    task: u32,
    url: String,
    code: String,
    /// Milliseconds since the Unix epoch.
    expires_at: u64,
}

/// How a Codex sign-in stands: `waiting`, `signed_in`, `failed` (with
/// `message`) or `gone`.
#[derive(Debug, Serialize)]
pub struct CodexStateView {
    state: &'static str,
    message: Option<String>,
}

impl From<CodexLoginState> for CodexStateView {
    fn from(state: CodexLoginState) -> Self {
        let (state, message) = match state {
            CodexLoginState::Waiting {} => ("waiting", None),
            CodexLoginState::SignedIn {} => ("signed_in", None),
            CodexLoginState::Failed { message } => ("failed", Some(message)),
            CodexLoginState::Gone {} => ("gone", None),
        };
        Self { state, message }
    }
}

fn agent(slug: &str) -> Result<AgentAccount> {
    AgentAccount::from_str(slug).map_err(|_| refused("Beep keeps no token for that agent"))
}

fn named_views(tokens: Vec<NamedAgentToken>) -> Vec<NamedView> {
    let named = tokens.into_iter().map(NamedView::from);
    #[cfg(target_os = "macos")]
    let named = named.chain(
        beep_node::agents::profiles::AGENTS
            .into_iter()
            .flat_map(|agent| {
                beep_node::agents::profiles::names(agent)
                    .into_iter()
                    .map(move |name| NamedView {
                        agent: agent.to_owned(),
                        name,
                        token: None,
                    })
            }),
    );
    named.collect()
}

pub async fn agent_profile_identity(
    agent: String,
    name: Option<String>,
) -> Result<Option<serde_json::Value>> {
    #[cfg(target_os = "macos")]
    if beep_node::agents::profiles::available()
        && beep_node::agents::profiles::AGENTS.contains(&agent.as_str())
        && let Some(program) = find_tool(&agent)
    {
        let account = name.as_deref().map(AccountName::from_str).transpose()?;
        return Ok(
            beep_node::agents::profiles::identity(&program, &agent, account.as_ref())
                .await
                .map(|value| serde_json::json!(value)),
        );
    }
    let _ = (agent, name);
    Ok(None)
}

/// Sign in through the native CLI. For extra Antigravity accounts Beep
/// stores the CLI credentials in the Mac Keychain between sessions.
pub async fn agent_profile(
    agent: String,
    fleet: State<Arc<Session>>,
    app: App,
    sign_in: State<ClaudeSignIn>,
    name: String,
    logout: bool,
) -> Result<()> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, fleet, agent, sign_in, name, logout);
        Err(refused("Native profiles require a Mac"))
    }
    #[cfg(target_os = "macos")]
    {
        use std::{fs, os::unix::fs::DirBuilderExt};
        let name = AccountName::from_str(&name)?;
        let home = beep_node::agents::profiles::home(&agent, &name)?;
        if !logout
            && desk(&fleet)
                .await?
                .named_agent_tokens()
                .iter()
                .any(|t| t.agent.as_ref() == agent && t.name == name)
        {
            return Err(refused("Choose another account name"));
        }
        let (login, status, sign_out): (&[&str], &[&str], &[&str]) = match agent.as_str() {
            "claude" => (
                &["auth", "login", "--claudeai"],
                &["auth", "status"],
                &["auth", "logout"],
            ),
            "agy" => (&["login"], &["login", "--status"], &["logout"]),
            "codex" => (&["login"], &["login", "status"], &["logout"]),
            _ => return Err(refused("Unsupported agent")),
        };
        let marker = home.join(".enabled");
        let program = find_tool(&agent)
            .ok_or_else(|| refused("Install this agent’s CLI on your Mac first"))?;
        let mut cancelled = sign_in.start_with("Another sign-in is already running")?;
        if home.is_symlink() || marker.is_symlink() || home.join(".signed-out").is_symlink() {
            return Err(refused("Invalid profile folder"));
        }
        if marker.is_file() != logout {
            return Err(refused(if logout {
                "Profile is no longer active"
            } else {
                "Choose another account name"
            }));
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&home)
            .context("Could not create the profile")?;
        let lease = (agent == "agy")
            .then(|| beep_node::agents::profiles::Lease::open(&home, !logout, true))
            .transpose()?;
        let run = async |args: &[&str]| {
            let mut cmd = Command::new(&program);
            if let Some(lease) = &lease {
                lease.apply(&mut cmd);
            } else {
                beep_node::agents::profiles::native_env(&mut cmd, &agent, &home)?;
            }
            cmd.args(args)
                .current_dir(&home)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .status()
                .await
                .context("Could not run the CLI")
        };
        let change = async {
            if logout {
                if !run(sign_out).await?.success() {
                    return Err(refused("The CLI could not sign out"));
                }
                if let Some(lease) = &lease {
                    lease.commit(true)?;
                }
                fs::rename(&marker, home.join(".signed-out"))
                    .context("Could not disable the profile")?;
            } else {
                if !run(login).await?.success() || !run(status).await?.success() {
                    return Err(refused("The CLI did not confirm sign-in. Try again."));
                }
                if let Some(lease) = &lease {
                    lease.commit(false)?;
                }
                if home.join(".signed-out").exists() {
                    fs::rename(home.join(".signed-out"), &marker)
                        .context("Could not restore the profile")?;
                } else {
                    fs::write(&marker, []).context("Could not enable the profile")?;
                }
            }
            Ok::<(), DesktopError>(())
        };
        select! {
            _ = watched::wait_for(&mut cancelled, |stop| *stop) => Err(refused("Sign-in cancelled")),
            result = timeout(if logout { Duration::from_secs(30) } else { SIGN_IN_LIMIT }, change) =>
                result.map_err(|_| refused("The CLI timed out"))?,
        }?;
        drop(lease);
        accounts_changed(&app, &agent);
        Ok(())
    }
}

/// The agents' tokens and machines.
pub async fn agent_accounts(fleet: State<Arc<Session>>) -> Result<Option<AccountsView>> {
    let AgentAccounts {
        claude,
        codex_key,
        machines,
        named,
    } = desk(&fleet).await?.agent_accounts().await?;
    Ok(Some(AccountsView {
        claude: claude.map(Into::into),
        codex_key: codex_key.map(Into::into),
        machines: machines.into_iter().map(Into::into).collect(),
        named: named_views(named),
        #[cfg(target_os = "macos")]
        native_profiles: beep_node::agents::profiles::available(),
        #[cfg(not(target_os = "macos"))]
        native_profiles: false,
    }))
}

/// The named accounts alone, for the start form: no machine is asked.
pub async fn agent_account_names(fleet: State<Arc<Session>>) -> Result<Vec<NamedView>> {
    let named = desk(&fleet).await?.named_agent_tokens();
    Ok(named_views(named))
}

/// Saves a pasted token for `agent` (`claude` or `codex`), as its account
/// `name` or as its default account without one.
pub async fn save_agent_token(
    app: App,
    fleet: State<Arc<Session>>,
    agent_slug: String,
    name: Option<String>,
    secret: String,
) -> Result<TokenView> {
    let agent = agent(&agent_slug)?;
    save(
        &app,
        &fleet,
        agent,
        name.as_deref(),
        SecretText::new(secret),
    )
    .await
}

/// Saves `secret` and tells the windows the accounts changed: the mesh pushes no accounts
/// view for a token saved or revoked here.
async fn save(
    app: &App,
    fleet: &Arc<Session>,
    agent: AgentAccount,
    name: Option<&str>,
    secret: SecretText,
) -> Result<TokenView> {
    #[cfg(target_os = "macos")]
    if let Some(name) = name
        && beep_node::agents::profiles::names(agent.as_ref())
            .contains(&AccountName::from_str(name)?)
    {
        return Err(refused("Choose another account name"));
    }
    let saved = desk(fleet)
        .await?
        .save_agent_token(agent.as_ref(), name, &secret)
        .await?;
    accounts_changed(app, agent.as_ref());
    Ok(saved.into())
}

/// The accounts of `agent` changed: the models its machines list are read again, since they
/// depend on the account.
fn accounts_changed(app: &App, agent: &str) {
    app.state::<Arc<Fleet>>()
        .projections()
        .forget_models_of(agent);
    ring(app, Change::Topic(Topic::new("accounts")));
}

pub async fn revoke_agent_token(
    app: App,
    fleet: State<Arc<Session>>,
    agent_slug: String,
    name: Option<String>,
) -> Result<()> {
    let agent = agent(&agent_slug)?;
    desk(&fleet)
        .await?
        .revoke_agent_token(agent.as_ref(), name.as_deref())
        .await?;
    accounts_changed(&app, agent.as_ref());
    Ok(())
}

pub async fn codex_login_start(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
) -> Result<CodexLoginView> {
    let machine = fleet.machine(&machine_id)?;
    let client = fleet.client(machine).await?;
    let CodexLogin {
        task,
        url,
        code,
        expires_at,
    } = codex_login::start(&client)
        .await
        .map_err(|e| DesktopError::BadRequest(format!("{}: {e}", fleet.name_of(machine))))?;
    Ok(CodexLoginView {
        task,
        url,
        code,
        expires_at: epoch_ms(expires_at),
    })
}

pub async fn codex_login_state(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    task: u32,
) -> Result<CodexStateView> {
    let client = fleet.client(fleet.machine(&machine_id)?).await?;
    Ok(codex_login::state(&client, task).await?.into())
}

pub async fn codex_login_cancel(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    task: u32,
) -> Result<()> {
    let client = fleet.client(fleet.machine(&machine_id)?).await?;
    Ok(codex_login::cancel(&client, task).await?)
}

/// Runs `claude setup-token` on this Mac, which opens the browser, and
/// saves the token it prints once the user approves. The token never
/// reaches the page.
pub async fn claude_sign_in(
    app: App,
    fleet: State<Arc<Session>>,
    sign_in: State<ClaudeSignIn>,
    name: Option<String>,
) -> Result<TokenView> {
    // A bad name is refused before the browser opens.
    if let Some(name) = &name {
        AccountName::from_str(name)?;
    }

    let claude = find_tool("claude").ok_or_else(|| {
        refused("Claude Code is not installed on this machine. Install it in Coding agents, or paste a token.")
    })?;
    let cancelled = sign_in.start()?;
    let token = tokio::spawn(async move {
        // A command cancelled by its window must leave the child with an owner.
        let mut cancelled = cancelled;
        setup_token(&claude, &mut cancelled).await
    })
    .await
    .map_err(anyhow::Error::from)??;

    save(&app, &fleet, AgentAccount::Claude, name.as_deref(), token).await
}

pub async fn cancel_claude_sign_in(sign_in: State<ClaudeSignIn>) -> Result<()> {
    sign_in.stop_and_wait().await;
    Ok(())
}

/// Runs `claude setup-token` in a terminal of its own (it draws its prompt
/// only on one), wide enough that the token is printed on one line, until
/// it prints the token, ends, times out or is cancelled.
async fn setup_token(claude: &Path, cancelled: &mut watch::Receiver<bool>) -> Result<SecretText> {
    let cancelled_error = || refused("Sign-in cancelled");

    if watched::read(cancelled, |cancelled| *cancelled) {
        return Err(cancelled_error());
    }

    let mut child = Command::new("/usr/bin/script")
        .args(["-q", "/dev/null", "/bin/sh", "-c"])
        .arg("stty cols 1000 rows 50 2>/dev/null; exec \"$0\" setup-token")
        .arg(claude)
        // Held open: `script` passes its end on to `claude`.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("starting claude setup-token")?;
    let stdout = child
        .stdout
        .take()
        .context("claude's output was not piped")?;
    let found = select! {
        biased;
        _ = watched::wait_for(cancelled, |cancelled| *cancelled) => Err(cancelled_error()),
        found = timeout(SIGN_IN_LIMIT, read_token(stdout)) => {
            found.map_err(|_| refused("The sign-in was not approved within 10 minutes"))
        }
    };

    let token = match found {
        Ok(token) => select! {
            biased;
            _ = watched::wait_for(cancelled, |cancelled| *cancelled) => Err(cancelled_error()),
            exited = timeout(EXIT_WAIT, child.wait()) => {
                if matches!(exited, Ok(Ok(_))) {
                    return token;
                }

                token
            }
        },
        Err(error) => Err(error),
    };

    if let Err(e) = child.kill().await {
        log::warn!("stopping claude setup-token: {e}");
    }

    token
}

/// Reads `claude`'s output until the token is in it.
async fn read_token(mut stdout: ChildStdout) -> Result<SecretText> {
    let mut seen: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];

    loop {
        let read = stdout
            .read(&mut chunk)
            .await
            .context("reading claude's output")?;
        if read == 0 {
            let output = String::from_utf8_lossy(&seen);
            return Err(refused(&parse::ended_without_token(&output)));
        }

        seen.extend_from_slice(&chunk[..read]);

        if seen.len() > MAX_OUTPUT {
            let cut = seen.len() - MAX_OUTPUT;
            seen.drain(..cut);
        }

        if let Some(token) = parse::token(&String::from_utf8_lossy(&seen)) {
            return Ok(SecretText::new(token));
        }
    }
}

/// Reading the token out of what `claude setup-token` drew on its
/// terminal. Plain functions, so they test without a terminal.
mod parse;
