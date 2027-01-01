//! What the node knows of the agents it can start: which ones, how their
//! adapters stand, the user's settings for them, and how sessions reach the
//! Beep MCP server and skills.

use super::{
    acp::Offered,
    adapters,
    harnesses::{self, Latest, Settings},
    kinds::{AgentKind, Detection},
    mcp_launch::Launch,
    models::{self, ModelCache},
};
use crate::{
    process::{
        self,
        spawn_env::{self, Scope},
    },
    status::{Agent, AgentState},
};
use anyhow::Result;
use beep_proto::node::AdapterInstall;
use beep_proto::node::agent::{self, ModelList, SESSIONS_PROTOCOL};
use beep_proto::node::harness::{AgentSettings, HarnessReport};
use beep_proto::watched;
use beep_proto::{AccountName, AgentHost};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Notify, watch},
    time::{Instant, timeout},
};

/// How long resumed sessions wait for the user's agent settings before
/// starting without them.
pub(super) const SETTINGS_WAIT: Duration = Duration::from_secs(60);

/// How the adapters the node installs stand, by agent name, and Try again.
#[derive(Default)]
pub(crate) struct Installs {
    pub(in crate::agents) states: watch::Sender<BTreeMap<&'static str, Install>>,
    /// Wakes the worker for a detection now rather than in an hour.
    pub(in crate::agents) again: Notify,
    /// The adapters' folder, once the node's folder is known.
    pub(in crate::agents) root: Mutex<Option<PathBuf>>,
    /// The agents whose adapter is being installed or updated.
    busy: Mutex<BTreeSet<&'static str>>,
}

/// An agent's adapter being installed, until dropped.
pub(in crate::agents) struct Claim<'a> {
    installs: &'a Installs,
    name: &'static str,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        crate::lock(&self.installs.busy).remove(self.name);
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum Install {
    Running,
    Done,
    Failed(String),
}

impl Installs {
    /// The right to install or update `name`'s adapter; `None` while another
    /// does, so installs of one agent never overlap.
    pub(in crate::agents) fn claim(&self, name: &'static str) -> Option<Claim<'_>> {
        // The guard goes before any `Claim` exists: dropping one locks `busy`.
        let claimed = crate::lock(&self.busy).insert(name);

        if !claimed {
            return None;
        }

        Some(Claim {
            installs: self,
            name,
        })
    }

    /// Whether `name` runs on the adapter the node installed.
    pub(in crate::agents) fn is_own(&self, name: &str) -> bool {
        watched::read_sent(&self.states, |states| {
            matches!(states.get(name), Some(Install::Done))
        })
    }

    pub(in crate::agents) fn set(&self, name: &'static str, install: Install) {
        self.states.send_modify(|states| {
            states.insert(name, install);
        });
    }

    /// Takes what a detection found: an agent on the node's own adapter is
    /// done, one still lacking keeps how its last try went, and the others
    /// are forgotten.
    pub(in crate::agents) fn saw(&self, detection: &Detection) {
        self.states.send_if_modified(|installs| {
            let before = installs.clone();
            installs.retain(|name, _| detection.lacking.iter().any(|known| known.name == *name));

            for name in &detection.on_own_node {
                installs.insert(name, Install::Done);
            }
            *installs != before
        });
    }

    /// The adapters on their way or failed, for the machine's report.
    pub(in crate::agents) fn pending(&self) -> Vec<AdapterInstall> {
        watched::read_sent(&self.states, |states| {
            states
                .iter()
                .filter_map(|(name, install)| {
                    let failed = match install {
                        Install::Running => None,
                        Install::Failed(reason) => Some(reason.clone()),
                        Install::Done => return None,
                    };
                    Some(AdapterInstall {
                        agent: (*name).to_owned(),
                        failed,
                    })
                })
                .collect()
        })
    }

    /// `kinds`, then the agents whose adapter is on its way or failed.
    pub(in crate::agents) fn report(&self, kinds: &[AgentKind]) -> Vec<Agent> {
        let installs = watched::read_sent(&self.states, Clone::clone);
        let mut agents: Vec<Agent> = kinds
            .iter()
            .map(|kind| Agent {
                name: kind.name.clone(),
                state: match installs.get(kind.name.as_str()) {
                    Some(Install::Done) => AgentState::OwnAdapter,
                    _ => AgentState::Ready,
                },
            })
            .collect();
        for (name, install) in installs.iter() {
            if kinds.iter().any(|kind| kind.name == *name) {
                continue;
            }

            let state = match install {
                Install::Running => AgentState::Installing,
                Install::Failed(reason) => AgentState::Failed {
                    reason: reason.clone(),
                },
                Install::Done => continue,
            };
            agents.push(Agent {
                name: (*name).to_owned(),
                state,
            });
        }

        agents
    }
}

/// Runs agent detection and returns what it found.
pub(super) type Detector = Arc<dyn Fn() -> Detection + Send + Sync>;

pub(super) enum Scan<'a> {
    Refresh,
    /// Recheck a named agent, or any agent when the tool chose Auto.
    Missing(Option<&'a str>),
}

#[derive(Default)]
pub struct Catalog {
    /// The agents it can start, replaced when detection finds others.
    pub(super) kinds: watch::Sender<Arc<Vec<AgentKind>>>,
    /// Runs agent detection again; `None` for a catalog with a fixed list of
    /// agents, as in tests.
    pub(super) detector: Mutex<Option<Detector>>,
    /// Serializes detection passes so an older detection never overwrites a
    /// newer one. Records when a miss last left the catalog unchanged.
    pub(super) detecting: crate::AsyncMutex<Option<Instant>>,
    /// The adapters the node installs itself.
    pub(super) adapters: Installs,
    /// The models each agent offers, found lately.
    pub(super) models: ModelCache,
    /// The user's settings for each agent, applied when one starts.
    pub(super) settings: Settings,
    /// Saved Beep instructions, supplied to sessions without editing agent files.
    pub(super) instructions: Mutex<Option<String>>,
    /// The newest versions of the agents, found lately.
    pub(super) latest: Latest,
    /// Set once the mesh gave the user's agent settings, which resumed
    /// sessions start with.
    pub(super) settled: watch::Sender<bool>,
    /// How sessions start the Beep MCP server: `None` for a node that does
    /// not serve it, as in tests.
    pub(super) mcp: Option<Arc<Launch>>,
    /// Beep's own skills folder, listed for sessions: `None` lists none.
    pub(super) skills_dir: Option<PathBuf>,
}

/// The program and arguments an agent session was spawned with.
pub(in crate::agents) struct Launched {
    pub(in crate::agents) program: String,
    pub(in crate::agents) args: Vec<String>,
}

/// Where a session reports the models its agent offers, and the launch
/// those offers come from.
pub(in crate::agents) struct Offering {
    pub(super) catalog: Arc<Catalog>,
    pub(super) launch: Launched,
}

impl Offering {
    pub(super) fn new(catalog: Arc<Catalog>, kind: &AgentKind) -> Self {
        let launch = Launched {
            program: kind.program.clone(),
            args: kind.args.clone(),
        };

        Self { catalog, launch }
    }
}

impl Catalog {
    pub(crate) fn new(
        kinds: Vec<AgentKind>,
        node_dir: Option<PathBuf>,
        extra_agents: Vec<AgentKind>,
        mcp: Option<Arc<Launch>>,
        skills_dir: Option<PathBuf>,
    ) -> Self {
        let catalog = Self {
            kinds: watch::Sender::new(Arc::new(kinds)),
            mcp,
            skills_dir,
            ..Self::default()
        };

        if let Some(dir) = node_dir {
            catalog.set_detector(dir, extra_agents);
        }

        catalog
    }

    pub(super) fn host_detector(node_dir: PathBuf, extra: Vec<AgentKind>) -> Detector {
        Arc::new(move || super::kinds::detection(&extra, Some(&node_dir)))
    }

    pub(super) fn set_detector(&self, node_dir: PathBuf, extra: Vec<AgentKind>) {
        *crate::lock(&self.adapters.root) = Some(adapters::layout::root(&node_dir));
        *crate::lock(&self.detector) = Some(Self::host_detector(node_dir, extra));
    }

    /// The CLI of agent `name`, with `args`, as a plan read starts it: signed
    /// in as the agent's sessions on `account` are, with the user's settings
    /// for it. `None` when this node does not run it or the user turned it off.
    pub(super) fn cli(
        &self,
        name: &str,
        account: Option<&AccountName>,
        args: &[&str],
    ) -> Option<(tokio::process::Command, Option<super::profiles::Lease>)> {
        let kind = watched::read_sent(&self.kinds, |kinds| {
            kinds.iter().find(|kind| kind.name == name).cloned()
        })?;
        let kind = self.settings.configured(&kind).ok()?;
        let program = harnesses::find(name)?;
        let mut command = process::command(program);
        spawn_env::apply(&mut command, Scope::for_agent(name, account));
        command
            .args(args)
            .envs(&kind.env)
            .current_dir(env::temp_dir());
        let lease = super::profiles::configure(&mut command, name, account, false).ok()?;
        Some((command, lease))
    }

    /// What this node finds of each agent harness it knows.
    pub(crate) async fn harnesses(&self, refresh: bool) -> HarnessReport {
        self.harnesses_with(refresh, harnesses::find).await
    }

    /// Updates `agent` with the installer it came from, then detects it
    /// again and installs the adapters it lacks. With `pin`, only that
    /// release of its npm package is installed, and nothing else.
    pub(crate) async fn update_harness(&self, agent: &str, pin: Option<&str>) -> Result<()> {
        harnesses::update(&self.kinds(), &self.latest, agent, pin).await?;
        self.redetect(Scan::Refresh).await;
        self.install_adapters_now();
        crate::machine::env::changed();
        Ok(())
    }

    /// The installed npm agents with their versions and the newest found.
    pub(crate) async fn agent_versions(&self) -> Vec<harnesses::AgentVersion> {
        harnesses::agent_versions(&self.kinds(), &self.latest).await
    }

    /// Changes each time the newest agent versions were looked up.
    pub(crate) fn releases_checked(&self) -> watch::Receiver<u64> {
        self.latest.checked()
    }

    pub(super) async fn harnesses_with(
        &self,
        refresh: bool,
        find: impl Fn(&str) -> Option<PathBuf> + Sync,
    ) -> HarnessReport {
        if refresh {
            self.redetect(Scan::Refresh).await;
        }
        let kinds = self.kinds();

        harnesses::report_with(&kinds, &self.settings, &self.latest, refresh, find).await
    }

    /// Applies the saved Beep instructions to sessions started or resumed from now on.
    pub(crate) fn set_instructions(&self, text: Option<String>) {
        *crate::lock(&self.instructions) = text;
    }

    /// Takes the user's settings for the agents in place of the ones
    /// before; sessions start with them from now on.
    pub(crate) fn set_settings(&self, settings: AgentSettings) {
        self.settings.set(settings);
    }

    /// The mesh gave the user's settings: sessions held over a restart
    /// may start.
    pub(crate) fn settings_arrived(&self) {
        self.settled.send_replace(true);
    }

    /// Takes the agents a new detection found, when they differ. Returns
    /// whether the list changed.
    pub(super) fn set_kinds(&self, kinds: Vec<AgentKind>) -> bool {
        let changed = self.kinds.send_if_modified(|current| {
            if **current == kinds {
                return false;
            }
            *current = Arc::new(kinds);
            true
        });

        if changed {
            let names: Vec<String> = watched::read_sent(&self.kinds, |kinds| {
                kinds.iter().map(|kind| kind.name.clone()).collect()
            });
            log::info!("coding agents now: {}", names.join(", "));
        }

        changed
    }

    /// Readies what `kind` reads before it starts: for flsh, the user's
    /// flsh settings in its config.
    pub(super) async fn prepare(&self, kind: &AgentKind) -> Result<()> {
        let configured = self.settings.configured(kind)?;
        self.settings.prepare(&configured).await
    }

    /// Waits for the user's agent settings for `SETTINGS_WAIT` at most;
    /// whether they came.
    pub(crate) async fn settings_came(&self) -> bool {
        let mut settled = self.settled.subscribe();

        timeout(
            SETTINGS_WAIT,
            watched::wait_for(&mut settled, |settled| *settled),
        )
        .await
        .is_ok()
    }

    /// Keeps flsh's `config.toml` and pi's `models.json` and `settings.json`
    /// under `home` in step with the mesh's agent settings and detected agents.
    pub(crate) async fn follow_settings(self: Arc<Self>, home: Option<PathBuf>) {
        let Some(home) = home else {
            return;
        };
        let mut settled = self.settled.subscribe();
        if watched::wait_for(&mut settled, |settled| *settled)
            .await
            .is_err()
        {
            return;
        }

        let mut settings = self.settings.changed();
        let mut kinds = self.kinds_changed();
        let mut synced = harnesses::SyncedConfigs::default();

        loop {
            watched::read_and_update(&mut settings, |_| ());
            watched::read_and_update(&mut kinds, |_| ());
            let current_kinds = self.kinds();
            self.settings
                .sync_configs(&current_kinds, &home, &mut synced)
                .await;

            tokio::select! {
                changed = settings.changed() => if changed.is_err() {
                    return;
                },
                changed = kinds.changed() => if changed.is_err() {
                    return;
                },
            }
        }
    }

    /// The settings now in force.
    pub fn settings(&self) -> AgentSettings {
        self.settings.current()
    }

    /// The models the agent `name` can run on here; `None` when this node
    /// has no such agent.
    pub(crate) async fn models(&self, name: &str) -> Option<ModelList> {
        let kind = self.configured(name)?;
        Some(self.models_for(kind).await)
    }

    /// A tool must not probe an agent the user turned off.
    pub(crate) async fn harness_models(&self, name: &str) -> Result<ModelList, String> {
        let kind = self.resolve_harness(name).await?;
        let kind = self.settings.configured(&kind).map_err(|e| e.to_string())?;
        Ok(self.models_for(kind).await)
    }

    async fn models_for(&self, kind: AgentKind) -> ModelList {
        let list = self
            .models
            .get(&kind.name, models::find(kind.clone()))
            .await;

        with_default(&kind, list)
    }

    /// The agent `name` with the user's settings, when this node has it.
    pub(super) fn configured(&self, name: &str) -> Option<AgentKind> {
        let kind = self.named(name)?;

        Some(self.settings.configured(&kind).unwrap_or(kind))
    }

    /// The list kept for the agent `name`, if any: what a pushed read gives, so a
    /// watcher never starts a probe.
    pub(crate) fn kept_models(&self, name: &str) -> Option<ModelList> {
        let list = self.models.kept(name)?;
        let kind = self.named(name)?;
        let kind = self.settings.configured(&kind).unwrap_or(kind);

        Some(with_default(&kind, list))
    }

    /// Whether `launch` is the program and arguments the agent `name` starts with now.
    pub(in crate::agents) fn runs_current(&self, name: &str, launch: &Launched) -> bool {
        self.configured(name)
            .is_some_and(|now| now.program == launch.program && now.args == launch.args)
    }

    /// A session of the agent `name` started and its agent offered `offered`.
    /// Keeps the list when it differs from the kept one and tells watchers.
    /// Only Claude Code and Codex list the same models in every folder;
    /// the others merge the folder's own config.
    /// Ignored unless `launch` is the agent's current one: a session that
    /// started before an adapter update lists the old models.
    pub(in crate::agents) fn offered(
        self: &Arc<Self>,
        name: &str,
        launch: &Launched,
        offered: Offered,
    ) {
        let own = matches!(
            name.parse::<crate::logs::found::Agent>(),
            Ok(crate::logs::found::Agent::Claude | crate::logs::found::Agent::Codex)
        );

        if !own || offered.models.is_empty() {
            return;
        }

        let Some(kind) = self.named(name) else {
            return;
        };

        if !self.runs_current(name, launch) {
            return;
        }

        let catalog = self.clone();
        tokio::spawn(async move {
            let kind = catalog.settings.configured(&kind).unwrap_or(kind);
            let list = models::list_of(&kind, offered).await;

            if catalog.models.offer(&kind.name, list) {
                crate::events::system().changed(beep_proto::node::events::Topic::keyed(
                    beep_proto::node::events::AGENT_MODELS_TOPIC,
                    kind.name,
                ));
            }
        });
    }

    /// The protocols to offer: one per agent, and `agents/1` always, so the
    /// sessions found on disk list even when no agent's program was found.
    pub fn offers(&self) -> Vec<String> {
        let mut offers: Vec<String> = self
            .kinds()
            .iter()
            .map(|kind| agent::protocol(&kind.name))
            .collect();
        offers.push(SESSIONS_PROTOCOL.to_owned());
        offers.push(agent::SESSION_FOLLOW_PROTOCOL.to_owned());
        offers.push(beep_proto::node::events::PROTOCOL.to_owned());
        offers
    }

    /// The agent called `name`, when this node has it.
    pub(crate) fn named(&self, name: &str) -> Option<AgentKind> {
        self.kinds().iter().find(|kind| kind.name == name).cloned()
    }

    /// A tool can be the first request after a CLI was installed.
    pub(crate) async fn resolve_harness(&self, name: &str) -> Result<AgentKind, String> {
        if let Some(kind) = self.named(name) {
            return Ok(kind);
        }

        self.redetect(Scan::Missing(Some(name))).await;
        self.kind_or_refusal(name)
    }

    pub(crate) async fn auto_or_refusal(&self) -> Result<String, String> {
        if self.kinds().is_empty() {
            self.redetect(Scan::Missing(None)).await;
        }

        self.auto_harness()
            .map(|kind| kind.name)
            .ok_or_else(|| "This machine has no coding agents available.".to_owned())
    }

    /// The agent called `name`, or why this node cannot start it.
    pub(crate) fn kind_or_refusal(&self, name: &str) -> Result<AgentKind, String> {
        let kinds = self.kinds();

        kinds
            .iter()
            .find(|kind| kind.name == name)
            .cloned()
            .ok_or_else(|| {
                let have: Vec<&str> = kinds.iter().map(|kind| kind.name.as_str()).collect();
                format!(
                    "This machine has no {name} agent. It has: {}.",
                    have.join(", ")
                )
            })
    }

    /// The agents this node can start now.
    pub(crate) fn kinds(&self) -> Arc<Vec<AgentKind>> {
        watched::read_sent(&self.kinds, Clone::clone)
    }

    /// Changes each time the agents this node can start change.
    pub(crate) fn kinds_changed(&self) -> watch::Receiver<Arc<Vec<AgentKind>>> {
        self.kinds.subscribe()
    }

    /// The harness Auto starts here, as a desktop picks one when the start
    /// names none.
    pub(crate) fn auto_harness(&self) -> Option<AgentKind> {
        let kinds = self.kinds();
        let host = AgentHost {
            machine_id: String::new(),
            machine_name: String::new(),
            agents: kinds.iter().map(|kind| kind.name.clone()).collect(),
            workspace: None,
            home: None,
            capabilities: Vec::new(),
        };
        let name = beep_mesh::machine::pick_agent(&host, None).ok()?;

        kinds.iter().find(|kind| kind.name == name).cloned()
    }
}

/// `list` with the model the user set as `kind`'s default.
fn with_default(kind: &AgentKind, mut list: ModelList) -> ModelList {
    if let Some(model) = &kind.default_model {
        list.current = Some(model.to_string());
    }

    list
}

#[cfg(test)]
#[path = "../tests/agents_catalog.rs"]
mod tests;
