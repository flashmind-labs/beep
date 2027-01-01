//! The models a coding agent can run on here, for the start form's Model
//! field (`find`, `ModelCache`). flsh lists its text models that call tools
//! with `flsh models`; the others are read from a `session/new` made only to
//! ask.

use super::{
    AgentKind,
    acp::{self, MAX_MODELS, Offered},
    flsh_config::{flsh_default_model, flsh_dir_of},
    launch::{AgentIn, AgentOut, Started},
};
use crate::known::known;
use crate::{
    AsyncMutex, lock,
    logs::found::Agent,
    process::spawn_env::{self, Scope},
    process::{STOP_GRACE, command},
};
use agent_client_protocol::{Builder, Client, ConnectionTo, JsonRpcMessage};
use anyhow::{Context, Result};
use beep_proto::node::agent::{ModelList, ModelOption, ModelPick};
use std::{
    collections::HashMap,
    future::Future,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::AsyncReadExt, sync::mpsc, task::spawn_blocking, time::Instant};

mod context;
mod names;

/// How long an agent's list is kept.
const KEEP: Duration = Duration::from_secs(60 * 60);
/// How many agents may probe their model catalogs at once on a machine.
const MAX_CONCURRENT_PROBES: usize = 2;
/// How long an agent has to start and make a session; npx may first
/// download its adapter.
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);
/// How long `flsh models` has to read its providers' catalogs.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// The most of `flsh models`' output read.
const MAX_LIST_OUTPUT: u64 = 1024 * 1024;

/// The lists found lately, by agent.
pub(super) struct ModelCache {
    found: Mutex<HashMap<String, Found>>,
    /// Held while an agent is asked, so a second request for the same agent
    /// waits for the first one's list. Each agent has its own: a slow probe
    /// of one does not hold back the others.
    finding: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    /// Caps concurrent CLI model probes so startup does not spawn every adapter at once.
    probes: tokio::sync::Semaphore,
}

impl Default for ModelCache {
    fn default() -> Self {
        Self {
            found: Mutex::default(),
            finding: Mutex::default(),
            probes: tokio::sync::Semaphore::new(MAX_CONCURRENT_PROBES),
        }
    }
}

struct Found {
    list: ModelList,
    at: Instant,
}

impl ModelCache {
    /// `agent`'s list: the one kept when it is recent, else what `find`
    /// gives, kept.
    pub(super) async fn get(
        &self,
        agent: &str,
        find: impl Future<Output = ModelList>,
    ) -> ModelList {
        if let Some(list) = self.recent(agent, Instant::now()) {
            return list;
        }

        let finding = lock(&self.finding)
            .entry(agent.to_owned())
            .or_default()
            .clone();
        let _finding = finding.lock().await;

        if let Some(list) = self.recent(agent, Instant::now()) {
            return list;
        }

        self.ask(agent, find).await
    }

    /// Asks `agent` again whatever is kept: waits for a probe in flight, so
    /// that one's list cannot be the answer. The list before and the one now.
    pub(super) async fn refresh(
        &self,
        agent: &str,
        find: impl Future<Output = ModelList>,
    ) -> (Option<ModelList>, ModelList) {
        let finding = lock(&self.finding)
            .entry(agent.to_owned())
            .or_default()
            .clone();
        let _finding = finding.lock().await;
        let old = lock(&self.found).remove(agent).map(|found| found.list);

        (old, self.ask(agent, find).await)
    }

    /// Asks the agent, with the agent's `finding` lock held, and keeps what
    /// it says.
    async fn ask(&self, agent: &str, find: impl Future<Output = ModelList>) -> ModelList {
        let _probe = self.probes.acquire().await;
        let list = find.await;
        self.keep(agent, list.clone(), Instant::now());
        list
    }

    /// `agent`'s list as of `now`, when it was found less than `KEEP` ago.
    fn recent(&self, agent: &str, now: Instant) -> Option<ModelList> {
        let found = lock(&self.found);
        found
            .get(agent)
            .filter(|found| now.saturating_duration_since(found.at) < KEEP)
            .map(|found| found.list.clone())
    }

    /// `agent`'s list when one is kept, however old.
    pub(super) fn kept(&self, agent: &str) -> Option<ModelList> {
        lock(&self.found).get(agent).map(|found| found.list.clone())
    }

    /// Keeps the list a started session's agent offered, when one is kept
    /// already (the probe makes the first). True when it differs. The kept
    /// default model and time stay, so the hourly probe still reads the
    /// default again: a session's own `current` may be the model it was
    /// asked for.
    pub(super) fn offer(&self, agent: &str, mut list: ModelList) -> bool {
        let mut found = lock(&self.found);
        let Some(old) = found.get_mut(agent) else {
            return false;
        };
        list.current = old.list.current.clone();
        let changed = old.list != list;
        old.list = list;

        changed
    }

    fn keep(&self, agent: &str, list: ModelList, at: Instant) {
        let mut found = lock(&self.found);
        found.insert(agent.to_owned(), Found { list, at });
    }
}

/// The models `kind` can run on here. Never fails: an agent that cannot
/// say gives a list without models.
pub(super) async fn find(kind: AgentKind) -> ModelList {
    if kind.name.parse::<Agent>().ok() == Some(Agent::Flsh) {
        return flsh(&kind).await;
    }

    let Some(home) = dirs::home_dir() else {
        return list_of(&kind, Offered::default()).await;
    };
    let offered = match tokio::time::timeout(PROBE_TIMEOUT, probe(&kind, &home)).await {
        Ok(Ok(offered)) => offered,
        Ok(Err(e)) => {
            log::info!("{} did not list its models: {e:#}", kind.name);
            Offered::default()
        }
        Err(_) => {
            log::info!("{} did not list its models in time", kind.name);
            Offered::default()
        }
    };

    list_of(&kind, offered).await
}

/// Starts `kind` and asks it for a session, as a probe does: whether it
/// works, for an adapter not yet in use.
pub(super) async fn works(kind: &AgentKind) -> Result<()> {
    let home = dirs::home_dir().context("this machine has no home folder")?;
    tokio::time::timeout(PROBE_TIMEOUT, probe(kind, &home))
        .await
        .context("it did not answer in time")??;
    Ok(())
}

/// The list the models `kind` offered make, whether a probe or a started
/// session heard them.
pub(super) async fn list_of(kind: &AgentKind, offered: Offered) -> ModelList {
    let flag = known(&kind.name).is_some_and(|known| known.model_flag);
    let agent = kind.name.parse::<Agent>().ok();
    let mut list = listed(offered, flag);
    // Claude Code takes any model id, listed or not, at launch and mid-session.
    list.named |= agent == Some(Agent::Claude);
    if matches!(agent, Some(Agent::Pi | Agent::Omp)) {
        for model in &mut list.models {
            names::split_pi_name(model);
        }
    }

    context::enrich(kind, &mut list).await;
    list
}

/// The list an ACP agent's `offered` models make. With none, a model can
/// still be named when the agent's command line takes one (`flag`).
fn listed(offered: Offered, flag: bool) -> ModelList {
    let pick = if !offered.models.is_empty() && (offered.switch.is_some() || flag) {
        ModelPick::Listed
    } else if flag {
        ModelPick::Named
    } else {
        ModelPick::Fixed
    };
    let models = match pick {
        ModelPick::Listed => offered.models,
        _ => Vec::new(),
    };
    ModelList {
        pick,
        current: offered.current,
        models,
        named: flag,
    }
}

/// Starts `kind` in `cwd`, makes a session to read the models it offers,
/// and stops it.
async fn probe(kind: &AgentKind, cwd: &Path) -> Result<Offered> {
    let mut process = command(&kind.program);
    spawn_env::apply(&mut process, Scope::for_agent(&kind.name, None));
    process.args(&kind.args).envs(&kind.env).current_dir(cwd);
    let Started {
        stdin,
        stdout,
        mut running,
        ..
    } = super::start(process, kind.bridge.as_ref())?;
    let sign_in = known(&kind.name).and_then(|known| known.sign_in_method);
    let asked = ask(stdin, stdout, cwd, sign_in).await;
    running.stop(STOP_GRACE).await;
    asked
}

/// Asks the agent on `stdin` and `stdout` for a session in `cwd` and reads
/// the models its answer offers.
async fn ask(
    stdin: AgentIn,
    stdout: AgentOut,
    cwd: &Path,
    sign_in: Option<&'static str>,
) -> Result<Offered> {
    // An oversized answer is dropped, and the request then fails.
    let (oversized, _reports) = mpsc::channel(1);
    let answer = Builder::new(Client)
        .name("beep-node")
        .connect_with(
            acp::transport(stdin, stdout, oversized),
            async |cx: ConnectionTo<agent_client_protocol::Agent>| {
                let request = acp::initialize(false).to_untyped_message()?;
                let answer = cx.send_request(request).block_task().await?;
                let initialized = acp::initialized(answer)?;

                if let Some(request) = acp::authenticate(&initialized, sign_in) {
                    let request = request.to_untyped_message()?;

                    // The request for a session then says what is wrong.
                    if let Err(e) = cx.send_request(request).block_task().await {
                        log::info!("the agent did not take its sign-in: {e}");
                    }
                }

                let request = acp::new_session(cwd, Vec::new(), None, true)?;
                cx.send_request(request).block_task().await
            },
        )
        .await
        .context("the agent did not make a session")?;
    Ok(acp::offers(&answer))
}

/// flsh's models: `flsh models` lists every configured provider's, and its
/// `config.toml` names the default. With no list, any name can be given.
async fn flsh(kind: &AgentKind) -> ModelList {
    let current = match flsh_dir_of(kind) {
        Some(dir) => spawn_blocking(move || flsh_default_model(&dir.join("config.toml")))
            .await
            .unwrap_or_else(|e| {
                log::warn!("reading flsh's config failed: {e}");
                None
            }),
        None => None,
    };
    let models = match tokio::time::timeout(LIST_TIMEOUT, flsh_models(kind)).await {
        Ok(Ok(models)) => models,
        Ok(Err(e)) => {
            log::info!("flsh did not list its models: {e:#}");
            Vec::new()
        }
        Err(_) => {
            log::info!("flsh did not list its models in time");
            Vec::new()
        }
    };
    let pick = if models.is_empty() {
        ModelPick::Named
    } else {
        ModelPick::Listed
    };
    ModelList {
        pick,
        current,
        models,
        named: true,
    }
}

/// What `flsh models` prints for models that call tools and answer only in
/// text: one `provider:model` per line.
async fn flsh_models(kind: &AgentKind) -> Result<Vec<ModelOption>> {
    let mut process = command(&kind.program);
    spawn_env::apply(&mut process, Scope::for_agent(&kind.name, None));
    process
        .args(["models", "--feature", "tools", "--output", "text"])
        .envs(&kind.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = process
        .spawn()
        .with_context(|| format!("starting {} models", kind.program))?;
    let stdout = child.stdout.take().context("flsh has no stdout")?;
    let mut output = Vec::new();
    stdout
        .take(MAX_LIST_OUTPUT)
        .read_to_end(&mut output)
        .await
        .context("reading flsh's models")?;
    let status = child.wait().await.context("waiting for flsh")?;
    anyhow::ensure!(status.success(), "flsh models exited with {status}");
    Ok(flsh_listing(&String::from_utf8_lossy(&output)))
}

/// The models in `flsh models`' output, in its order.
fn flsh_listing(output: &str) -> Vec<ModelOption> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains(char::is_whitespace))
        .take(MAX_MODELS)
        .map(|id| {
            let (provider, name) = names::flsh_name(id);
            ModelOption {
                id: id.to_owned(),
                name,
                provider,
                ..ModelOption::default()
            }
        })
        .collect()
}
