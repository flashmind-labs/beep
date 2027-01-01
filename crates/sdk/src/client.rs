//! High-level async client for a paired Beep companion.

use crate::error::{CompanionError, Result};
use crate::events::{EventStream, READ_TIMEOUT, open_agents_watch};
use crate::identity::{self, BlobGrants, Runtime};
use crate::types::{
    AgentView, CloneProjectArgs, CompanionPaths, CreateProjectArgs, DEFAULT_MODEL, DeviceAction,
    DeviceResult, EventFilter, LogsQuery, MachineDetail, MachineDevices, MachineInfo,
    MetricsQueryArgs, ProjectInfo, RemoteRun, ReviewArgs, ReviewView, SessionSummary, StartAgent,
    TranscriptEntry, TranscriptPage, code_hosts_of, machines_of, projects_of, slug_name,
};
use anyhow::Context;
use beep_mesh::{DEADLINE as MESH_DEADLINE, Mesh, PeerClient};
use beep_proto::SessionId;
use beep_proto::node::{
    agent::{
        Detail, EntryKind, ExternalSession, ParentLink, SessionDevice, SessionsReply,
        SessionsRequest, Status, agent_of, valid_branch, valid_model,
    },
    device::{
        self, DeviceState, Input as DeviceInput, MAX_LOG_LINES, MAX_SIDE, MAX_TEXT,
        Reply as DeviceWireReply, Request as DeviceWireRequest, TouchPhase,
    },
    events::{HeldSessions, Value as EventValue},
    status::{self, Report as StatusReport},
    subscriptions::Reply as SubsReply,
    tools::{self, Approved, Reply as ToolReply, Request as ToolRequest, Tool},
    transfer::{Content, ContentKind, MAX_BYTES},
};
use iroh::{Endpoint, EndpointAddr, EndpointId, protocol::Router};
use iroh_blobs::{
    BlobFormat,
    api::{Store, blobs::AddPathOptions, proto::ImportMode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::time::{Instant, sleep, timeout};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

/// Protocol name for bounded read-only transcript reads on a node.
const TRANSCRIPT_PROTOCOL: &str = "agent-transcripts/1";
/// Default call timeout for fast metadata or control requests.
const FAST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a session list waits for a machine's chats outside Beep.
const OUTSIDE_TIMEOUT: Duration = Duration::from_secs(5);
/// Default call timeout for remote commands or sync operations.
const LONG_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Timeout for installing an APK or `.app` bundle on a mobile device/simulator.
const DEVICE_INSTALL_TIMEOUT: Duration = Duration::from_secs(330);
/// Pacing delay between touch phases so Android/iOS recognize taps and swipes.
const TOUCH_PACE: Duration = Duration::from_millis(50);
/// Backoff before reconnecting a dropped `wait_for_session` subscription stream.
const WAIT_RETRY_DELAY: Duration = Duration::from_secs(1);
/// Budget for transcript text returned per page.
const TRANSCRIPT_TEXT_BUDGET: usize = 64 * 1024;
/// Default max side for device screenshots.
const DEFAULT_SCREENSHOT_SIDE: u32 = 1024;
/// Default number of device log lines.
const DEFAULT_LOG_LINES: u32 = 200;
/// Grace window after the first code host connects so remaining online peers can
/// finish their mesh handshake before cross-machine reads fan out.
pub const MULTI_HOST_SETTLE: Duration = Duration::from_millis(1500);
/// Cold-start window after `Companion::open` during which cross-machine reads
/// give slower online code hosts a chance to connect before fanning out.
const COLD_START_WINDOW: Duration = Duration::from_secs(3);

struct Inner {
    mesh: Mesh,
    endpoint: Endpoint,
    router: Router,
    blobs: Store,
    grants: Arc<BlobGrants>,
    cancel: CancellationToken,
    started_at: Instant,
    _events_task: Option<AbortOnDropHandle<()>>,
    _lock: Option<File>,
}

/// A paired Beep companion connected directly to the iroh mesh.
#[derive(Clone)]
pub struct Companion {
    inner: Arc<Inner>,
}

impl Companion {
    /// Joins a Beep mesh using a one-use companion ticket minted by Beep Desktop.
    pub async fn join(dir: impl Into<PathBuf>, ticket: &str, name: &str) -> Result<Self> {
        let paths = CompanionPaths::new(dir.into());
        let runtime = identity::join(&paths, ticket, name).await?;
        Ok(Self::from_runtime(runtime))
    }

    /// The endpoint id a companion in `dir` joins with, made at the first ask: for a host
    /// that records it before [`Companion::join`] spends a ticket.
    pub fn identity(dir: impl Into<PathBuf>) -> Result<EndpointId> {
        let paths = CompanionPaths::new(dir.into());
        Ok(identity::load_or_create_key(&paths.key_file())?.public())
    }

    /// Opens an already-paired companion state directory and reconnects to the mesh.
    pub async fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let paths = CompanionPaths::new(dir.into());
        let runtime = identity::open(&paths).await?;
        Ok(Self::from_runtime(runtime))
    }

    /// Wraps an already-running mesh, endpoint, router, and blob store (useful for tests
    /// or custom embedding).
    pub fn from_parts(
        mesh: Mesh,
        endpoint: Endpoint,
        router: Router,
        blobs: impl Into<Store>,
    ) -> Self {
        Self::from_runtime(Runtime {
            mesh,
            endpoint,
            router,
            blobs: blobs.into(),
            grants: Arc::new(BlobGrants::default()),
            _events_task: None,
            _lock: None,
        })
    }

    fn from_runtime(runtime: Runtime) -> Self {
        Self {
            inner: Arc::new(Inner {
                mesh: runtime.mesh,
                endpoint: runtime.endpoint,
                router: runtime.router,
                blobs: runtime.blobs,
                grants: runtime.grants,
                cancel: CancellationToken::new(),
                started_at: Instant::now(),
                _events_task: runtime._events_task,
                _lock: runtime._lock,
            }),
        }
    }

    /// Forgets the saved mesh membership in `dir`. Close any open [`Companion`] first.
    pub async fn leave(dir: impl Into<PathBuf>) -> Result<()> {
        identity::leave(&CompanionPaths::new(dir.into())).await
    }

    /// This companion's iroh endpoint id.
    pub fn me(&self) -> EndpointId {
        self.inner.mesh.me()
    }

    /// Underlying `beep-mesh` handle for advanced callers.
    pub fn mesh(&self) -> &Mesh {
        &self.inner.mesh
    }

    /// Waits until at least one code host is online, or returns when `wait` elapses.
    pub async fn wait_online(&self, wait: Duration) -> bool {
        if self.has_online_host() {
            return true;
        }

        let mut updates = self.inner.mesh.updates();
        let wait_loop = async {
            while !self.has_online_host() {
                if updates.changed().await.is_err() {
                    return false;
                }
            }
            true
        };
        timeout(wait, wait_loop).await.unwrap_or(false)
    }

    /// Waits until a specific machine is online, or returns when `wait` elapses.
    pub async fn wait_machine_online(&self, id: EndpointId, wait: Duration) -> bool {
        let is_online = || self.machines().into_iter().any(|m| m.id == id && m.online);
        if is_online() {
            return true;
        }

        let mut updates = self.inner.mesh.updates();
        let wait_loop = async {
            while !is_online() {
                if updates.changed().await.is_err() {
                    return false;
                }
            }
            true
        };
        timeout(wait, wait_loop).await.unwrap_or(false)
    }

    /// Waits for `wanted` code hosts (or every known code host when `wanted` is `None`)
    /// to come online: up to `first_wait` for the first host, then up to `settle` for
    /// the remaining hosts, returning immediately once every wanted host is online.
    pub async fn wait_hosts_settled(
        &self,
        wanted: Option<&[EndpointId]>,
        first_wait: Duration,
        settle: Duration,
    ) -> bool {
        let counts = || {
            let hosts = self.code_hosts();
            let mut total = 0usize;
            let mut online = 0usize;
            for host in hosts {
                if wanted.is_some_and(|ids| !ids.contains(&host.id)) {
                    continue;
                }
                total += 1;
                if host.online {
                    online += 1;
                }
            }
            (online, total)
        };

        let (online, total) = counts();
        if total == 0 {
            return false;
        }
        if online >= total {
            return true;
        }

        let mut updates = self.inner.mesh.updates();
        if online == 0 && !first_wait.is_zero() {
            let wait_first = async {
                loop {
                    let (online, _) = counts();
                    if online > 0 {
                        return true;
                    }
                    if updates.changed().await.is_err() {
                        return false;
                    }
                }
            };
            if !timeout(first_wait, wait_first).await.unwrap_or(false) {
                return false;
            }
        }

        let (online, total) = counts();
        if online == 0 {
            return false;
        }
        if online >= total || settle.is_zero() {
            return true;
        }

        let wait_rest = async {
            loop {
                let (online, total) = counts();
                if total > 0 && online >= total {
                    return;
                }
                if updates.changed().await.is_err() {
                    return;
                }
            }
        };
        let _ = timeout(settle, wait_rest).await;
        counts().0 > 0
    }

    /// Waits for code hosts before a cross-machine fan-out. During cold start (or when
    /// no wanted host is online yet), waits briefly so slower online hosts finish their
    /// handshake; on a warm companion with online hosts, returns immediately.
    pub(crate) async fn wait_for_fanout(&self, wanted: Option<&[EndpointId]>) {
        if self.code_hosts().is_empty() {
            return;
        }
        let any_wanted_online = self
            .code_hosts()
            .into_iter()
            .any(|host| host.online && wanted.is_none_or(|ids| ids.contains(&host.id)));
        let cold_remaining = COLD_START_WINDOW.saturating_sub(self.inner.started_at.elapsed());

        if !any_wanted_online {
            let first = if self.has_online_host() {
                MULTI_HOST_SETTLE
            } else {
                Duration::from_secs(5)
            };
            let _ = self
                .wait_hosts_settled(wanted, first, MULTI_HOST_SETTLE)
                .await;
        } else if !cold_remaining.is_zero() {
            let _ = self
                .wait_hosts_settled(
                    wanted,
                    Duration::ZERO,
                    cold_remaining.min(MULTI_HOST_SETTLE),
                )
                .await;
        }
    }

    fn has_online_host(&self) -> bool {
        let me = self.inner.mesh.me();
        self.inner
            .mesh
            .code_hosts()
            .iter()
            .any(|status| status.online && status.device.id != me)
    }

    /// Gracefully shuts down active event streams, router, blob store, mesh, and iroh endpoint.
    pub async fn close(self) -> Result<()> {
        let inner = Arc::try_unwrap(self.inner).map_err(|_| {
            CompanionError::Other(anyhow::anyhow!(
                "other Companion handles are still alive; drop clones before closing"
            ))
        })?;
        inner.cancel.cancel();
        let _ = inner.router.shutdown().await;
        drop(inner._events_task);
        let _ = inner.blobs.shutdown().await;
        let _ = timeout(Duration::from_secs(5), inner.mesh.released()).await;
        let closed = inner.mesh.close().await;
        inner.endpoint.close().await;
        drop(inner._lock);
        if closed.is_err() {
            return Err(CompanionError::Other(anyhow::anyhow!(
                "mesh handles are still alive during close"
            )));
        }
        Ok(())
    }

    /// All devices registered in the mesh (code hosts, phones, and companions).
    pub fn machines(&self) -> Vec<MachineInfo> {
        machines_of(&self.inner.mesh)
    }

    /// Machines that can host coding agents and projects.
    pub fn code_hosts(&self) -> Vec<MachineInfo> {
        code_hosts_of(&self.inner.mesh)
    }

    /// Resolves a machine by display name (case-insensitive), slugified name, or endpoint id.
    pub fn resolve_machine(&self, machine: &str) -> Result<MachineInfo> {
        resolve_in(&self.code_hosts(), machine)
    }

    /// Projects registered in the mesh with their per-machine checkout folders.
    pub fn projects(&self) -> Vec<ProjectInfo> {
        projects_of(&self.inner.mesh)
    }

    /// Reads detailed live status (`status/1`) from a machine.
    pub async fn machine_status(&self, machine: &str) -> Result<MachineDetail> {
        let target = self.resolve_online_machine(machine).await?;
        let client = PeerClient::over(self.inner.mesh.clone(), target.id);
        let (_tx, mut rx) = client.open(status::PROTOCOL).await?;

        let mut protocols = Vec::new();
        let mut saw_offers = false;
        let mut env = None;
        let mut stats = None;
        let hard_deadline = Instant::now() + Duration::from_secs(5);
        let mut stats_grace: Option<Instant> = None;

        loop {
            if saw_offers && env.is_some() && stats.is_some() {
                break;
            }
            let deadline = match stats_grace {
                Some(grace) => hard_deadline.min(grace),
                None => hard_deadline,
            };
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let Ok(received) = timeout(remaining, rx.recv::<StatusReport>()).await else {
                break;
            };
            match received {
                Ok(Some(StatusReport::Offers(offers))) => {
                    protocols = offers;
                    saw_offers = true;
                }
                Ok(Some(StatusReport::Env(report))) => {
                    env = Some(report);
                }
                Ok(Some(StatusReport::Stats(report))) => {
                    stats = Some(report);
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
            if saw_offers && env.is_some() && stats.is_none() && stats_grace.is_none() {
                stats_grace = Some(Instant::now() + Duration::from_millis(500));
            }
        }

        let harnesses = protocols
            .iter()
            .filter_map(|protocol| agent_of(protocol))
            .map(str::to_owned)
            .collect();

        Ok(MachineDetail {
            id: target.id,
            name: target.name,
            protocols,
            harnesses,
            env,
            stats,
        })
    }

    /// Queries a coding harness's available models and thinking levels on `machine`. With
    /// `search`, only the models whose id or name has each of its words.
    pub async fn harness_info(
        &self,
        machine: &str,
        harness: &str,
        search: Option<&str>,
    ) -> Result<Value> {
        let harness = harness.trim();
        if harness.is_empty() {
            return Err(CompanionError::InvalidArgument(
                "harness must not be empty".into(),
            ));
        }
        let target = self.resolve_online_machine(machine).await?;
        let text = self
            .call_tool(
                target.id,
                Tool::HarnessInfo,
                json!({ "harness": harness }),
                Duration::from_secs(60),
            )
            .await?;
        let mut info: Value = serde_json::from_str(&text)
            .context("invalid JSON returned by harness_info")
            .map_err(CompanionError::Other)?;
        if let Some(search) = search
            && let Some(models) = info["models"].as_array_mut()
        {
            models.retain(|model| model_matches(model, search));
        }

        Ok(info)
    }

    /// Lists active sessions (Beep chats and coding agent threads) across one machine
    /// or all online code hosts.
    pub async fn list_sessions(
        &self,
        machine: Option<&str>,
        project: Option<&str>,
    ) -> Result<Vec<SessionSummary>> {
        if project.is_some() && self.projects().is_empty() && !self.code_hosts().is_empty() {
            let _ = self.wait_online(Duration::from_secs(5)).await;
        }
        let resolved_project = match project {
            Some(wanted) => Some(self.resolve_project(wanted)?),
            None => None,
        };
        let targets = match machine {
            Some(name) => vec![self.resolve_online_machine(name).await?],
            None => {
                if let Some(proj) = resolved_project.as_ref() {
                    let checkout_ids: Vec<EndpointId> =
                        proj.checkouts.iter().map(|c| c.machine_id).collect();
                    self.wait_for_fanout(Some(&checkout_ids)).await;
                    self.code_hosts()
                        .into_iter()
                        .filter(|host| host.online && checkout_ids.contains(&host.id))
                        .collect()
                } else {
                    self.wait_for_fanout(None).await;
                    self.code_hosts()
                        .into_iter()
                        .filter(|host| host.online)
                        .collect()
                }
            }
        };

        let mut all = Vec::new();
        let reads = targets.into_iter().map(|host| {
            let this = self.clone();
            async move {
                let (sessions, outside) = tokio::join!(
                    this.fetch_machine_sessions(&host),
                    this.fetch_outside_sessions(&host)
                );
                let sessions = sessions.map(|mut sessions| {
                    sessions.extend(outside);
                    sessions
                });
                (host, sessions)
            }
        });

        for (host, result) in futures::future::join_all(reads).await {
            match result {
                Ok(rows) => {
                    let project_folder = resolved_project.as_ref().and_then(|proj| {
                        proj.checkouts
                            .iter()
                            .find(|checkout| checkout.machine_id == host.id)
                            .map(|checkout| checkout.folder.as_str())
                    });
                    for row in rows {
                        if let Some(folder) = project_folder
                            && !remote_path_within(&row.cwd, folder)
                        {
                            continue;
                        }
                        if resolved_project.is_some() && project_folder.is_none() {
                            continue;
                        }
                        all.push(row);
                    }
                }
                Err(err) if machine.is_some() => return Err(err),
                Err(err) => {
                    tracing::debug!(machine = %host.name, "skipping session read: {err}");
                }
            }
        }

        all.sort_by_key(|a| std::cmp::Reverse(a.last_activity));
        Ok(all)
    }

    /// The live Codex chats `host` found outside Beep. A node that cannot list them adds none.
    async fn fetch_outside_sessions(&self, host: &MachineInfo) -> Vec<SessionSummary> {
        /// An older node answers with an array of its own sessions, which does not read.
        #[derive(Deserialize)]
        struct Outside {
            outside: Vec<ExternalSession>,
        }

        let args = json!({ "outside": true });
        let reply = self
            .call_tool(host.id, Tool::ListAgents, args, OUTSIDE_TIMEOUT)
            .await;
        let listed = match reply {
            Ok(text) => serde_json::from_str::<Outside>(&text).map(|found| found.outside),
            Err(err) => {
                tracing::debug!(machine = %host.name, "no outside sessions: {err}");
                return Vec::new();
            }
        };

        listed
            .unwrap_or_default()
            .into_iter()
            .map(|session| SessionSummary::from_outside(host.id, host.name.clone(), session))
            .collect()
    }

    /// Reads the current live `agents` snapshot from `host` over `peer-subscriptions/1`.
    pub(crate) async fn fetch_machine_sessions(
        &self,
        host: &MachineInfo,
    ) -> Result<Vec<SessionSummary>> {
        let (_tx, mut rx) = open_agents_watch(&self.inner.mesh, host.id, false).await?;

        loop {
            let reply = timeout(FAST_TIMEOUT, rx.recv::<SubsReply>())
                .await
                .map_err(|_| {
                    CompanionError::Timeout(format!("sessions snapshot on {}", host.name))
                })?
                .map_err(CompanionError::Other)?
                .ok_or_else(|| {
                    CompanionError::Other(anyhow::anyhow!(
                        "{} closed subscriptions stream",
                        host.name
                    ))
                })?;

            match reply {
                SubsReply::Watching { .. } | SubsReply::Pong { .. } => {}
                SubsReply::Snapshot(snapshot) => {
                    let mut held = HeldSessions::default();
                    let Some(snapshot) = held.hear(*snapshot) else {
                        continue;
                    };
                    let list = match snapshot.value {
                        EventValue::Sessions(reply) => match *reply {
                            SessionsReply::Sessions { sessions } => sessions,
                            SessionsReply::Error { message } => {
                                return Err(CompanionError::NodeRefused(message));
                            }
                            _ => Vec::new(),
                        },
                        _ => Vec::new(),
                    };
                    return Ok(list
                        .into_iter()
                        .map(|info| SessionSummary::from_info(host.id, host.name.clone(), info))
                        .collect());
                }
                SubsReply::SnapshotError { reason, .. } | SubsReply::Error { reason, .. } => {
                    return Err(CompanionError::NodeRefused(reason));
                }
                SubsReply::Ready | SubsReply::ReadyCompressed => {}
            }
        }
    }

    /// Starts a standalone coding agent session on `args.machine`.
    pub async fn start_agent(&self, args: StartAgent) -> Result<AgentView> {
        if args.prompt.trim().is_empty() {
            return Err(CompanionError::InvalidArgument(
                "prompt must not be empty".into(),
            ));
        }
        let harness = args.harness.trim();
        if harness.is_empty() {
            return Err(CompanionError::InvalidArgument(
                "harness must not be empty; machine_status lists a machine's harnesses".into(),
            ));
        }
        let model = args.model.trim();
        if !valid_model(model) {
            return Err(CompanionError::InvalidArgument(format!(
                "invalid model {model:?}; harness_info lists a harness's models, or give {DEFAULT_MODEL:?}"
            )));
        }
        if let Some(branch) = &args.worktree
            && !valid_branch(branch.trim())
        {
            return Err(CompanionError::InvalidArgument(format!(
                "invalid branch {branch:?}"
            )));
        }

        let target = self.resolve_online_machine(&args.machine).await?;
        let cwd = self.resolve_project_folder(&args.project, &target)?;

        let tool = if args
            .worktree
            .as_deref()
            .is_some_and(|w| !w.trim().is_empty())
        {
            Tool::StartAgentWorktree
        } else {
            Tool::StartAgent
        };

        // `parent.session` intentionally differs from `ToolRequest.session` ("companion"):
        // updated nodes take the `is_companion && standalone` branch cleanly, while older
        // nodes (which ignore `standalone`) hit `same_link` and refuse before starting anything.
        let order = json!({
            "harness": harness,
            "prompt": args.prompt,
            "cwd": cwd,
            "model": (model != DEFAULT_MODEL).then_some(model),
            "parent": ParentLink {
                machine: Some(self.me()),
                session: SessionId::from("standalone"),
                key: SessionId::from("standalone"),
                root_machine: Some(self.me()),
                root: SessionId::from("standalone"),
                depth: 1,
                others: 0,
                agent: String::new(),
                mode: None,
                background: false,
                independent: false,
                reopens: false,
            },
            "account": args.account.as_deref().map(str::trim).filter(|a| !a.is_empty()),
            "title": args.title,
            "worktree": args.worktree,
            "persona": args.persona.as_deref().map(str::trim).filter(|p| !p.is_empty()),
            "standalone": true,
        });

        let text = self
            .call_tool(target.id, tool, order, Duration::from_secs(60))
            .await
            .map_err(|err| match err {
                CompanionError::NodeRefused(reason) if reason.contains("names another ") => {
                    CompanionError::NodeRefused(format!(
                        "{} runs an older beep-node that does not support companion standalone sessions; update beep-node",
                        target.name
                    ))
                }
                other => other,
            })?;
        let mut view: AgentView = serde_json::from_str(&text)
            .context("invalid JSON returned by start_agent")
            .map_err(CompanionError::Other)?;
        if view.machine.is_empty() {
            view.machine = target.name.clone();
        }
        if args.wait {
            let _ = self
                .wait_for_session(&target.name, &view.id, Duration::from_secs(45))
                .await;
            if let Ok(latest) = self.agent_status(&target.name, &view.id).await {
                view = latest;
            }
        }
        Ok(view)
    }

    /// Starts or polls a read-only diff review on `args.machine` over `tools/1`.
    pub async fn review(&self, args: ReviewArgs) -> Result<ReviewView> {
        let target = self.resolve_online_machine(&args.machine).await?;
        let payload = if let Some(id) = args.id.as_deref().map(str::trim).filter(|i| !i.is_empty())
        {
            let raw_id = parse_session_id(id, &target)?;
            json!({ "id": raw_id })
        } else {
            let given = |value: &Option<String>| {
                value
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            };
            let harness = given(&args.harness);
            let model = given(&args.model);
            if let Some(model) = &model
                && !valid_model(model)
            {
                return Err(CompanionError::InvalidArgument(format!(
                    "invalid model {model:?}"
                )));
            }
            let session = given(&args.session)
                .map(|raw| parse_session_id(&raw, &target).map(str::to_owned))
                .transpose()?;
            let cwd = given(&args.project)
                .map(|project| self.resolve_project_folder(&project, &target))
                .transpose()?;
            if session.is_none() && cwd.is_none() {
                return Err(CompanionError::InvalidArgument(
                    "give session or project to review (or id to check a running review)".into(),
                ));
            }
            if session.is_none() && (harness.is_none() || model.is_none()) {
                return Err(CompanionError::InvalidArgument(format!(
                    "give the harness and model to review a project with; machine_status lists a \
                     machine's harnesses, and harness_info a harness's models, or give {DEFAULT_MODEL:?}"
                )));
            }
            json!({
                "session": session,
                "cwd": cwd,
                "base": args.base,
                "focus": args.focus,
                "harness": harness,
                "model": model.filter(|model| model != DEFAULT_MODEL),
            })
        };

        let text = self
            .call_tool(target.id, Tool::Review, payload, Duration::from_secs(60))
            .await?;
        let mut view: ReviewView = serde_json::from_str(&text)
            .context("invalid JSON returned by review")
            .map_err(CompanionError::Other)?;
        if view.machine.is_empty() {
            view.machine = target.name;
        }
        Ok(view)
    }

    /// Fetches status of an agent session on `machine`.
    pub async fn agent_status(&self, machine: &str, session: &str) -> Result<AgentView> {
        let target = self.resolve_online_machine(machine).await?;
        let raw_id = parse_session_id(session, &target)?;
        let text = self
            .call_tool(
                target.id,
                Tool::AgentStatus,
                json!({ "id": raw_id }),
                FAST_TIMEOUT,
            )
            .await?;
        let mut view: AgentView = serde_json::from_str(&text)
            .context("invalid JSON returned by agent_status")
            .map_err(CompanionError::Other)?;
        if view.machine.is_empty() {
            view.machine = target.name;
        }
        Ok(view)
    }

    /// Sends a follow-up message to a session.
    pub async fn send_to_agent(&self, machine: &str, session: &str, text: &str) -> Result<String> {
        if text.trim().is_empty() {
            return Err(CompanionError::InvalidArgument(
                "text must not be empty".into(),
            ));
        }
        let target = self.resolve_online_machine(machine).await?;
        let raw_id = parse_session_id(session, &target)?;
        let payload = json!({
            "id": raw_id,
            "text": text,
        });
        self.call_tool(target.id, Tool::SendToAgent, payload, FAST_TIMEOUT)
            .await
    }

    /// Sends a follow-up message to a session and waits via push updates for the new turn
    /// to settle (`Idle`, `Asking`, or `Ended`), returning the settled status with full
    /// `last_message`. If `wait` elapses while the session is still working, returns its
    /// current in-progress status instead of failing so callers do not resend the prompt.
    pub async fn send_to_agent_and_wait(
        &self,
        machine: &str,
        session: &str,
        text: &str,
        wait: Duration,
    ) -> Result<SessionSummary> {
        if text.trim().is_empty() {
            return Err(CompanionError::InvalidArgument(
                "text must not be empty".into(),
            ));
        }
        let target = self.resolve_online_machine(machine).await?;
        let before = self.agent_status(&target.name, session).await?;
        let prior_turn = u32::try_from(before.turns).unwrap_or(u32::MAX);
        self.send_to_agent(&target.name, session, text).await?;

        match self
            .wait_for_session_after(&target.name, session, wait, Some(prior_turn))
            .await
        {
            Ok(summary) => Ok(summary),
            Err(CompanionError::Timeout(_)) => {
                let latest = self.agent_status(&target.name, session).await?;
                Ok(summary_from_view(target.id, &target.name, latest))
            }
            Err(err) => Err(err),
        }
    }

    /// Answers an open question, option form or plan prompt in `session` on `machine`.
    /// Permission approvals stay user-only in Beep.
    pub async fn answer_agent(
        &self,
        machine: &str,
        session: &str,
        reply: &str,
        question: Option<u32>,
    ) -> Result<AgentView> {
        if reply.trim().is_empty() {
            return Err(CompanionError::InvalidArgument(
                "reply must not be empty".into(),
            ));
        }
        let target = self.resolve_online_machine(machine).await?;
        let raw_id = parse_session_id(session, &target)?;
        let payload = json!({
            "id": raw_id,
            "question": question,
            "reply": reply,
        });
        let text = self
            .call_tool(target.id, Tool::AnswerAgent, payload, FAST_TIMEOUT)
            .await
            .map_err(|err| match err {
                CompanionError::NodeRefused(reason)
                    if reason.contains("does not serve unknown") =>
                {
                    CompanionError::NodeRefused(format!(
                        "{} runs an older beep-node that does not support answer_agent; update beep-node",
                        target.name
                    ))
                }
                other => other,
            })?;
        let mut view: AgentView = serde_json::from_str(&text)
            .context("invalid JSON returned by answer_agent")
            .map_err(CompanionError::Other)?;
        if view.machine.is_empty() {
            view.machine = target.name;
        }
        Ok(view)
    }

    /// Answers an open question, option form or plan prompt in `session` on `machine` and waits
    /// via push updates for the resumed turn (or next form field) to settle. If `wait` elapses
    /// while the session still works, returns its current in-progress status instead of failing.
    pub async fn answer_agent_and_wait(
        &self,
        machine: &str,
        session: &str,
        reply: &str,
        question: Option<u32>,
        wait: Duration,
    ) -> Result<SessionSummary> {
        if reply.trim().is_empty() {
            return Err(CompanionError::InvalidArgument(
                "reply must not be empty".into(),
            ));
        }
        let target = self.resolve_online_machine(machine).await?;
        let before = self.agent_status(&target.name, session).await?;
        let prior_turn = u32::try_from(before.turns).unwrap_or(u32::MAX);
        let answered_question =
            question.or_else(|| before.open_question.as_ref().map(|open| open.id));
        let after = self
            .answer_agent(&target.name, session, reply, question)
            .await?;
        let saw_working = after.state == "working";

        match self
            .wait_for_session_internal(
                &target.name,
                session,
                wait,
                Some(prior_turn),
                answered_question,
                saw_working,
            )
            .await
        {
            Ok(summary) => Ok(summary),
            Err(CompanionError::Timeout(_)) => {
                let latest = self.agent_status(&target.name, session).await?;
                Ok(summary_from_view(target.id, &target.name, latest))
            }
            Err(err) => Err(err),
        }
    }

    /// Stops a visible coding agent session on `machine` (or only its current turn when `turn_only` is true).
    pub async fn stop_agent(
        &self,
        machine: &str,
        session: &str,
        turn_only: bool,
        stop_all: bool,
    ) -> Result<String> {
        let target = self.resolve_online_machine(machine).await?;
        let raw_id = parse_session_id(session, &target)?;
        self.call_tool(
            target.id,
            Tool::StopAgent,
            json!({
                "id": raw_id,
                "turn_only": turn_only,
                "stop_all": stop_all,
            }),
            FAST_TIMEOUT,
        )
        .await
    }

    /// Waits using push updates (`peer-subscriptions/1`) until `session` on `machine`
    /// settles (`Idle` with no running subagents, `Asking`, or `Ended`), or until `wait` elapses.
    pub async fn wait_for_session(
        &self,
        machine: &str,
        session: &str,
        wait: Duration,
    ) -> Result<SessionSummary> {
        self.wait_for_session_after(machine, session, wait, None)
            .await
    }

    /// Waits using push updates (`peer-subscriptions/1`) until `session` on `machine`
    /// settles, optionally requiring a new turn beyond `after_turn` (or an observed
    /// working -> settled transition) so an already-idle session does not return stale state.
    pub async fn wait_for_session_after(
        &self,
        machine: &str,
        session: &str,
        wait: Duration,
        after_turn: Option<u32>,
    ) -> Result<SessionSummary> {
        self.wait_for_session_internal(machine, session, wait, after_turn, None, false)
            .await
    }

    async fn wait_for_session_internal(
        &self,
        machine: &str,
        session: &str,
        wait: Duration,
        after_turn: Option<u32>,
        after_question: Option<u32>,
        initial_working: bool,
    ) -> Result<SessionSummary> {
        let waiting = async {
            let target = self.resolve_online_machine(machine).await?;
            let raw_id = parse_session_id(session, &target)?;
            // Fail fast on unknown session IDs and resolve the node's listing `key`
            // (since `start_agent` returns `id = link_name` while `agents` snapshots key by `key`).
            let current = self.agent_status(machine, session).await?;
            let mut wanted_key =
                (!current.key.is_empty()).then(|| SessionId::from(current.key.as_str()));
            let wanted_raw = SessionId::from(raw_id);
            let mut saw_working = initial_working || current.state == "working";

            loop {
                let (_tx, mut rx) = match open_agents_watch(&self.inner.mesh, target.id, true).await
                {
                    Ok(stream) => stream,
                    Err(err @ CompanionError::NodeRefused(_)) => return Err(err),
                    Err(err) => {
                        tracing::debug!(machine = %target.name, "wait_for_session open failed: {err}");
                        sleep(WAIT_RETRY_DELAY).await;
                        continue;
                    }
                };
                let mut held = HeldSessions::default();

                loop {
                    let received = match timeout(READ_TIMEOUT, rx.recv::<SubsReply>()).await {
                        Ok(Ok(Some(reply))) => reply,
                        // Stream dropped (e.g., membership refresh) or heartbeat missed: reconnect.
                        Ok(Ok(None)) | Ok(Err(_)) | Err(_) => {
                            sleep(WAIT_RETRY_DELAY).await;
                            break;
                        }
                    };
                    match received {
                        SubsReply::Watching { .. }
                        | SubsReply::Pong { .. }
                        | SubsReply::Ready
                        | SubsReply::ReadyCompressed => {}
                        SubsReply::Snapshot(snapshot) => {
                            let Some(snapshot) = held.hear(*snapshot) else {
                                // Missed delta revision: reopen a fresh full snapshot stream.
                                sleep(WAIT_RETRY_DELAY).await;
                                break;
                            };
                            let rows = match snapshot.value {
                                EventValue::Sessions(reply) => match *reply {
                                    SessionsReply::Sessions { sessions } => sessions,
                                    SessionsReply::Error { message } => {
                                        return Err(CompanionError::NodeRefused(message));
                                    }
                                    _ => continue,
                                },
                                _ => continue,
                            };
                            if let Some(info) = rows.iter().find(|row| {
                                wanted_key.as_ref().is_some_and(|key| row.id == *key)
                                    || row.id == wanted_raw
                            }) {
                                if info.state.status == Status::Asking
                                    && after_question.is_some()
                                    && info.question.as_ref().map(|q| q.id) == after_question
                                {
                                    continue;
                                }
                                if !session_settled(&info.state) {
                                    saw_working = true;
                                } else if settled_after_turn(
                                    info.state.status,
                                    info.turns,
                                    after_turn,
                                    saw_working,
                                ) {
                                    let mut summary = SessionSummary::from_info(
                                        target.id,
                                        target.name.clone(),
                                        info.clone(),
                                    );
                                    if let Ok(view) = self.agent_status(machine, session).await {
                                        if !view.last_message.is_empty() {
                                            summary.last_message = Some(view.last_message);
                                        }
                                        if summary.error.is_none() {
                                            summary.error = view.error;
                                        }
                                        if summary.title.is_empty()
                                            && let Some(title) = view.title
                                        {
                                            summary.title = title;
                                        }
                                    }
                                    return Ok(summary);
                                }
                            } else {
                                // Session vanished (deleted/evicted) or restarted under a new key.
                                // Re-check status: fails fast if deleted, updates wanted_key, or returns if settled.
                                let latest = self.agent_status(machine, session).await?;
                                if !latest.key.is_empty() {
                                    wanted_key = Some(SessionId::from(latest.key.as_str()));
                                }
                                let latest_status = match latest.state.as_str() {
                                    "idle" => Status::Idle,
                                    "waiting_on_user" => Status::Asking,
                                    "ended" => Status::Ended,
                                    _ => Status::Working,
                                };
                                if latest_status == Status::Asking
                                    && after_question.is_some()
                                    && latest.open_question.as_ref().map(|q| q.id) == after_question
                                {
                                    continue;
                                }
                                if latest_status == Status::Working {
                                    saw_working = true;
                                } else if settled_after_turn(
                                    latest_status,
                                    u32::try_from(latest.turns).unwrap_or(u32::MAX),
                                    after_turn,
                                    saw_working,
                                ) {
                                    return Ok(summary_from_view(target.id, &target.name, latest));
                                }
                            }
                        }
                        SubsReply::SnapshotError { reason, .. }
                        | SubsReply::Error { reason, .. } => {
                            return Err(CompanionError::NodeRefused(reason));
                        }
                    }
                }
            }
        };

        timeout(wait, waiting)
            .await
            .map_err(|_| CompanionError::Timeout(format!("session {session} on {machine}")))?
    }

    /// Reads bounded transcript entries for any session on `machine`.
    pub async fn read_transcript(
        &self,
        machine: &str,
        session: &str,
        last: u32,
        before: Option<u64>,
    ) -> Result<TranscriptPage> {
        self.read_transcript_filtered(machine, session, last, before, false)
            .await
    }

    /// Reads bounded transcript entries for any session on `machine`,
    /// optionally keeping only assistant (`EntryKind::Agent`) outputs.
    pub async fn read_transcript_filtered(
        &self,
        machine: &str,
        session: &str,
        last: u32,
        before: Option<u64>,
        assistant_only: bool,
    ) -> Result<TranscriptPage> {
        if !(1..=50).contains(&last) {
            return Err(CompanionError::InvalidArgument(
                "last must be between 1 and 50".into(),
            ));
        }

        let target = self.resolve_online_machine(machine).await?;
        let session_id = parse_session_id(session, &target)?;
        if session_id.len() > 512 {
            return Err(CompanionError::InvalidArgument(
                "session must be between 1 and 512 bytes".into(),
            ));
        }
        let ask_last = if assistant_only { 50 } else { last };
        let client = PeerClient::over(self.inner.mesh.clone(), target.id);
        let reply: SessionsReply = client
            .call_within(
                Duration::from_secs(45),
                TRANSCRIPT_PROTOCOL,
                &SessionsRequest::Transcript {
                    session: SessionId::from(session_id),
                    last: ask_last,
                    // Left out below: a page without them does not say where each entry is.
                    thoughts: assistant_only,
                    before,
                    detail: Detail::Full,
                    call: 0,
                },
            )
            .await?;

        match reply {
            SessionsReply::Transcript {
                entries,
                earlier,
                at_start,
            } => {
                let (entries, cut) =
                    select_transcript_entries(entries, last as usize, assistant_only);
                let next_before = match cut {
                    Some(oldest) => Some(u64::from(earlier).saturating_add(oldest as u64)),
                    None => (!at_start && earlier > 0).then_some(u64::from(earlier)),
                };
                Ok(TranscriptPage {
                    machine: target.name,
                    session: SessionId::from(session_id),
                    entries,
                    next_before,
                })
            }
            SessionsReply::Error { message } => Err(CompanionError::NodeRefused(message)),
            other => Err(CompanionError::Other(anyhow::anyhow!(
                "unexpected transcript reply: {other:?}"
            ))),
        }
    }

    /// Runs a shell command on `args.machine`.
    pub async fn remote_run(&self, args: RemoteRun) -> Result<String> {
        if args.command.trim().is_empty() {
            return Err(CompanionError::InvalidArgument(
                "command must not be empty".into(),
            ));
        }
        if args.timeout_secs == Some(0) {
            return Err(CompanionError::InvalidArgument(
                "timeout_secs must be at least 1".into(),
            ));
        }
        let target = self.resolve_online_machine(&args.machine).await?;
        let call_limit = args
            .timeout_secs
            .map(|secs| Duration::from_secs(secs.saturating_add(30)))
            .unwrap_or(LONG_TIMEOUT);
        self.call_tool(
            target.id,
            Tool::RunOn,
            json!({
                "command": args.command,
                "cwd": args.cwd,
                "background": args.background,
                "timeout_secs": args.timeout_secs,
            }),
            call_limit,
        )
        .await
    }

    /// Checks status and output of a background command started by [`Self::remote_run`].
    pub async fn remote_run_status(&self, machine: &str, job_id: &str) -> Result<String> {
        let target = self.resolve_online_machine(machine).await?;
        self.call_tool(
            target.id,
            Tool::JobStatus,
            json!({ "id": job_id.trim() }),
            FAST_TIMEOUT,
        )
        .await
    }

    /// Cancels a background command started by [`Self::remote_run`].
    pub async fn remote_run_cancel(&self, machine: &str, job_id: &str) -> Result<String> {
        let target = self.resolve_online_machine(machine).await?;
        self.call_tool(
            target.id,
            Tool::Cancel,
            json!({ "id": job_id.trim() }),
            FAST_TIMEOUT,
        )
        .await
    }

    /// Triggers a project sync scan on `machine` and waits for it to settle.
    pub async fn sync_project(&self, machine: &str, project: &str) -> Result<String> {
        let target = self.resolve_online_machine(machine).await?;
        let canonical = self
            .resolve_project(project)
            .map(|item| item.name)
            .unwrap_or_else(|_| project.trim().to_owned());
        self.call_tool(
            target.id,
            Tool::SyncProject,
            json!({ "project": canonical }),
            Duration::from_secs(120),
        )
        .await
    }

    /// Syncs `project` on `machine`, or across all online checkouts when `machine` is `None`.
    pub async fn sync_project_on(&self, machine: Option<&str>, project: &str) -> Result<String> {
        if let Some(name) = machine.map(str::trim).filter(|m| !m.is_empty()) {
            return self.sync_project(name, project).await;
        }
        if self.projects().is_empty() && !self.code_hosts().is_empty() {
            let _ = self.wait_online(Duration::from_secs(5)).await;
        }
        let initial = self.resolve_project(project)?;
        let checkout_ids: Vec<EndpointId> =
            initial.checkouts.iter().map(|c| c.machine_id).collect();
        self.wait_for_fanout(Some(&checkout_ids)).await;
        let found = self.resolve_project(project)?;
        let online_checkouts: Vec<String> = found
            .checkouts
            .into_iter()
            .filter(|c| c.online)
            .map(|c| c.machine_name)
            .collect();
        if online_checkouts.is_empty() {
            return Err(CompanionError::MachineOffline(format!(
                "no online machine has a checkout of {}",
                found.name
            )));
        }
        let runs = online_checkouts.iter().map(|host| {
            let project_name = found.name.clone();
            async move {
                let res = self.sync_project(host, &project_name).await;
                (host.clone(), res)
            }
        });
        let mut lines = Vec::with_capacity(online_checkouts.len());
        let mut any_ok = false;
        for (host, outcome) in futures::future::join_all(runs).await {
            match outcome {
                Ok(line) => {
                    any_ok = true;
                    lines.push(format!("{host}: {line}"));
                }
                Err(err) => lines.push(format!("{host}: failed ({err})")),
            }
        }
        let joined = lines.join("\n");
        if any_ok {
            Ok(joined)
        } else {
            Err(CompanionError::NodeRefused(joined))
        }
    }

    /// Lists Git hosts and owners configured in Beep Desktop (`projects_hosts`).
    pub async fn projects_hosts(&self) -> Result<Value> {
        crate::desktop::projects_hosts(&self.inner.mesh).await
    }

    /// Creates a new project on one or more machines (`projects_create`).
    pub async fn projects_create(&self, args: CreateProjectArgs) -> Result<Value> {
        crate::desktop::projects_create(&self.inner.mesh, args).await
    }

    /// Clones a repository URL as a Beep project on one or more machines (`projects_clone`).
    pub async fn projects_clone(&self, args: CloneProjectArgs) -> Result<Value> {
        crate::desktop::projects_clone(&self.inner.mesh, args).await
    }

    /// Finds unimported repository checkouts on online machines (`projects_found`).
    pub async fn projects_found(&self, machines: Vec<String>) -> Result<Value> {
        crate::desktop::projects_found(&self.inner.mesh, machines).await
    }

    /// Imports checkouts previously discovered by [`Self::projects_found`] (`projects_import`).
    pub async fn projects_import(
        &self,
        projects: Vec<String>,
        machines: Vec<String>,
    ) -> Result<Value> {
        crate::desktop::projects_import(&self.inner.mesh, projects, machines).await
    }

    /// Has Beep forget a project and stop syncing it (`projects_remove`). Its files stay on
    /// every machine, and so does its Git repository.
    pub async fn projects_remove(&self, project: &str) -> Result<Value> {
        crate::desktop::projects_remove(&self.inner.mesh, project).await
    }

    /// Reads Beep settings and their key descriptions from the mesh (`beep_settings` `get`).
    pub fn settings_get(&self, key: Option<&str>) -> Result<Value> {
        crate::desktop::settings_get(&self.inner.mesh, key)
    }

    /// Updates a Beep setting via an online Beep Desktop (`beep_settings` `set`).
    pub async fn settings_set(
        &self,
        key: &str,
        value: Value,
        desktop: Option<&str>,
    ) -> Result<String> {
        crate::desktop::settings_set(&self.inner.mesh, key, value, desktop).await
    }

    /// Collects redacted multi-machine status across the mesh (`beep_status`).
    pub async fn beep_status(&self) -> Result<String> {
        self.wait_for_fanout(None).await;
        crate::diagnostics::beep_status(&self.inner.mesh).await
    }

    /// Queries redacted Beep logs from a machine (`beep_logs`).
    pub async fn beep_logs(&self, args: LogsQuery) -> Result<String> {
        crate::diagnostics::beep_logs(&self.inner.mesh, args).await
    }

    /// Queries redacted Beep metrics from a machine (`beep_metrics`).
    pub async fn beep_metrics(&self, args: MetricsQueryArgs) -> Result<String> {
        crate::diagnostics::beep_metrics(&self.inner.mesh, args).await
    }

    /// Collects and submits a signed, redacted Beep problem report (`beep_report`).
    pub async fn beep_report(&self, description: &str, period: Option<&str>) -> Result<String> {
        crate::diagnostics::beep_report(
            &self.inner.mesh,
            self.inner.endpoint.secret_key(),
            description,
            period,
        )
        .await
    }

    /// Sends one or more local files to `machine` over iroh-blobs + `tools/1`.
    /// `dest`, when provided, is a destination folder on `machine`.
    pub async fn send_files(
        &self,
        machine: &str,
        paths: &[PathBuf],
        dest: Option<&str>,
    ) -> Result<Vec<String>> {
        if paths.is_empty() {
            return Err(CompanionError::InvalidArgument(
                "give at least one file path".into(),
            ));
        }

        // Validate every file upfront so a bad later path never leaves partial uploads behind.
        struct StagedFile {
            original: PathBuf,
            canonical: PathBuf,
            name: String,
            executable: bool,
            identity: FileIdentity,
        }
        let mut staged = Vec::with_capacity(paths.len());
        for path in paths {
            let meta = tokio::fs::symlink_metadata(path).await?;
            if !meta.is_file() {
                return Err(CompanionError::InvalidArgument(format!(
                    "{} is not a regular file",
                    path.display()
                )));
            }
            if meta.len() > MAX_BYTES {
                return Err(CompanionError::InvalidArgument(format!(
                    "{} exceeds maximum transfer size",
                    path.display()
                )));
            }
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .ok_or_else(|| {
                    CompanionError::InvalidArgument(format!(
                        "invalid file name for {}",
                        path.display()
                    ))
                })?
                .to_owned();
            let identity = file_identity(&meta);
            let canonical = tokio::fs::canonicalize(path).await?;
            let after_meta = tokio::fs::symlink_metadata(&canonical).await?;
            if !after_meta.is_file() || file_identity(&after_meta) != identity {
                return Err(CompanionError::InvalidArgument(format!(
                    "{} changed while staging for transfer",
                    path.display()
                )));
            }
            staged.push(StagedFile {
                original: path.clone(),
                canonical,
                name,
                executable: is_executable(&meta),
                identity,
            });
        }

        let target = self.resolve_online_machine(machine).await?;
        let from = self.inner.endpoint.addr();
        let mut results = Vec::with_capacity(staged.len());

        for item in staged {
            let tag = self
                .inner
                .blobs
                .blobs()
                .add_path_with_opts(AddPathOptions {
                    path: item.canonical.clone(),
                    format: BlobFormat::Raw,
                    mode: ImportMode::TryReference,
                })
                .temp_tag()
                .await
                .context("failed to stage blob for send_files")
                .map_err(CompanionError::Other)?;
            // Confirm the path was not swapped for a symlink or another file during hashing.
            let check_meta = tokio::fs::symlink_metadata(&item.original).await?;
            if !check_meta.is_file() || file_identity(&check_meta) != item.identity {
                drop(tag);
                return Err(CompanionError::InvalidArgument(format!(
                    "{} changed while staging for transfer",
                    item.original.display()
                )));
            }
            let blob_hash = tag.hash();
            let lease = self.inner.grants.grant(target.id, blob_hash);
            let hash = *blob_hash.as_bytes();

            #[derive(Serialize)]
            struct Incoming {
                from: EndpointAddr,
                content: Content,
                name: String,
                executable: bool,
                dest: Option<String>,
            }

            let incoming = Incoming {
                from: from.clone(),
                content: Content {
                    hash,
                    kind: ContentKind::File,
                },
                name: item.name,
                executable: item.executable,
                dest: dest.map(str::to_owned),
            };
            let reply = self
                .call_tool(
                    target.id,
                    Tool::SendFiles,
                    serde_json::to_value(incoming)
                        .context("serializing transfer offer")
                        .map_err(CompanionError::Other)?,
                    LONG_TIMEOUT,
                )
                .await;
            drop(lease);
            drop(tag);
            results.push(reply?);
        }

        Ok(results)
    }

    /// Lists Android emulators/phones and iOS simulators on one machine or all online hosts.
    pub async fn list_devices(&self, machine: Option<&str>) -> Result<Vec<MachineDevices>> {
        let targets = match machine.map(str::trim).filter(|m| !m.is_empty()) {
            Some(name) => vec![self.resolve_online_machine(name).await?],
            None => {
                self.wait_for_fanout(None).await;
                self.code_hosts()
                    .into_iter()
                    .filter(|host| host.online)
                    .collect()
            }
        };
        let explicit = machine.is_some();
        let queries = targets.into_iter().map(|host| {
            let this = self.clone();
            async move {
                let client = PeerClient::over(this.inner.mesh.clone(), host.id);
                let reply = this
                    .device_call(&client, DeviceWireRequest::List {}, Duration::from_secs(60))
                    .await;
                (host, reply)
            }
        });

        let mut out = Vec::new();
        for (host, result) in futures::future::join_all(queries).await {
            match result {
                Ok(DeviceResult::Devices { devices }) => out.push(MachineDevices {
                    machine_id: host.id,
                    machine_name: host.name,
                    devices,
                }),
                Ok(_) => {}
                Err(err) if explicit => return Err(err),
                Err(err) => {
                    tracing::debug!(machine = %host.name, "skipping device_list: {err}");
                }
            }
        }
        Ok(out)
    }

    /// Drives Android emulators/phones or iOS simulators on `machine` over `device/1`.
    pub async fn device(&self, machine: &str, action: DeviceAction) -> Result<DeviceResult> {
        // Validate coordinates upfront before opening any network stream.
        match &action {
            DeviceAction::Tap { x, y, .. }
            | DeviceAction::TapAt {
                x,
                y,
                pixels: false,
                ..
            } => {
                validate_unit_coord("x", *x)?;
                validate_unit_coord("y", *y)?;
            }
            DeviceAction::TapAt {
                x, y, pixels: true, ..
            } => {
                validate_pixel_coord("x", *x)?;
                validate_pixel_coord("y", *y)?;
            }
            DeviceAction::Swipe { x1, y1, x2, y2, .. }
            | DeviceAction::SwipeAt {
                x1,
                y1,
                x2,
                y2,
                pixels: false,
                ..
            } => {
                validate_unit_coord("x1", *x1)?;
                validate_unit_coord("y1", *y1)?;
                validate_unit_coord("x2", *x2)?;
                validate_unit_coord("y2", *y2)?;
            }
            DeviceAction::SwipeAt {
                x1,
                y1,
                x2,
                y2,
                pixels: true,
                ..
            } => {
                validate_pixel_coord("x1", *x1)?;
                validate_pixel_coord("y1", *y1)?;
                validate_pixel_coord("x2", *x2)?;
                validate_pixel_coord("y2", *y2)?;
            }
            _ => {}
        }

        let target = self.resolve_online_machine(machine).await?;
        let client = PeerClient::over(self.inner.mesh.clone(), target.id);

        match action {
            DeviceAction::List => {
                self.device_call(&client, DeviceWireRequest::List {}, Duration::from_secs(60))
                    .await
            }
            DeviceAction::Boot { id } => {
                let id = self.resolve_device_id(&client, id).await;
                self.device_call(
                    &client,
                    DeviceWireRequest::Boot { id },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Shutdown { id } => {
                let id = self.resolve_device_id(&client, id).await;
                self.device_call(
                    &client,
                    DeviceWireRequest::Shutdown { id },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Show { id, session } => {
                let DeviceResult::Devices { devices } = self
                    .device_call(&client, DeviceWireRequest::List {}, Duration::from_secs(60))
                    .await?
                else {
                    return Err(CompanionError::Other(anyhow::anyhow!(
                        "unexpected device_list reply"
                    )));
                };
                let found = match_device(&devices, &id.0).ok_or_else(|| {
                    CompanionError::InvalidArgument(format!(
                        "no device {:?} found on {}",
                        id.0, target.name
                    ))
                })?;
                if found.state == DeviceState::Off {
                    return Err(CompanionError::NodeRefused(format!(
                        "{} on {} is off; boot it first with device_boot.",
                        found.name, target.name
                    )));
                }
                if let Some(raw_session) =
                    session.as_deref().map(str::trim).filter(|s| !s.is_empty())
                {
                    let (session_host, raw_id) = match raw_session.split_once('@') {
                        Some((sid, host)) if !host.trim().is_empty() => {
                            let host_info = self.resolve_online_machine(host.trim()).await?;
                            (host_info, sid.trim())
                        }
                        _ => (target.clone(), raw_session),
                    };
                    if raw_id.is_empty() {
                        return Err(CompanionError::InvalidArgument(
                            "session id must not be empty".into(),
                        ));
                    }
                    let used = SessionDevice {
                        machine: target.id,
                        device: found.id.clone(),
                    };
                    let _ = self
                        .call_tool(
                            session_host.id,
                            Tool::AgentStatus,
                            json!({
                                "id": raw_id,
                                "device": used,
                            }),
                            FAST_TIMEOUT,
                        )
                        .await?;
                }
                Ok(DeviceResult::Done)
            }
            DeviceAction::Logs { id, lines, filter } => {
                let id = self.resolve_device_id(&client, id).await;
                let lines = lines.unwrap_or(DEFAULT_LOG_LINES).clamp(1, MAX_LOG_LINES);
                self.device_call(
                    &client,
                    DeviceWireRequest::Logs {
                        id,
                        lines,
                        filter: filter.unwrap_or_default(),
                    },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Ui { id } => {
                let id = self.resolve_device_id(&client, id).await;
                self.device_call(
                    &client,
                    DeviceWireRequest::Ui { id },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Install { id, path } => {
                let id = self.resolve_device_id(&client, id).await;
                self.device_call(
                    &client,
                    DeviceWireRequest::Install { id, path },
                    DEVICE_INSTALL_TIMEOUT,
                )
                .await
            }
            DeviceAction::Launch { id, target } => {
                let id = self.resolve_device_id(&client, id).await;
                self.device_call(
                    &client,
                    DeviceWireRequest::Launch { id, target },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Reset { id, app } => {
                let id = self.resolve_device_id(&client, id).await;
                self.device_call(
                    &client,
                    DeviceWireRequest::Reset { id, app },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Screenshot { id, max_side } => {
                let id = self.resolve_device_id(&client, id).await;
                let max_side = max_side
                    .unwrap_or(DEFAULT_SCREENSHOT_SIDE)
                    .clamp(128, MAX_SIDE);
                let (_tx, mut rx) = client
                    .open_sending(
                        device::PROTOCOL,
                        &DeviceWireRequest::Attach { id, max_side },
                    )
                    .await?;
                match timeout(FAST_TIMEOUT, rx.recv::<DeviceWireReply>())
                    .await
                    .map_err(|_| CompanionError::Timeout("device screenshot".into()))?
                    .map_err(CompanionError::Other)?
                {
                    Some(DeviceWireReply::Frame(frame)) => Ok(DeviceResult::Screenshot {
                        width: frame.width,
                        height: frame.height,
                        jpeg: frame.jpeg,
                    }),
                    Some(DeviceWireReply::Failed { reason })
                    | Some(DeviceWireReply::Ended { reason }) => {
                        Err(CompanionError::NodeRefused(reason))
                    }
                    other => Err(CompanionError::Other(anyhow::anyhow!(
                        "unexpected screenshot reply: {other:?}"
                    ))),
                }
            }
            DeviceAction::Tap { id, x, y } => {
                let id = self.resolve_device_id(&client, id).await;
                self.send_device_inputs(&client, id, DEFAULT_SCREENSHOT_SIDE, move |_, _| {
                    Ok(tap_inputs(x, y))
                })
                .await
            }
            DeviceAction::TapAt { id, x, y, pixels } => {
                let id = self.resolve_device_id(&client, id).await;
                self.send_device_inputs(&client, id, DEFAULT_SCREENSHOT_SIDE, move |w, h| {
                    let (nx, ny) = scale_coords(x, y, w, h, pixels)?;
                    Ok(tap_inputs(nx, ny))
                })
                .await
            }
            DeviceAction::Swipe { id, x1, y1, x2, y2 } => {
                let id = self.resolve_device_id(&client, id).await;
                self.send_device_inputs(&client, id, DEFAULT_SCREENSHOT_SIDE, move |_, _| {
                    Ok(swipe_inputs(x1, y1, x2, y2, None))
                })
                .await
            }
            DeviceAction::SwipeAt {
                id,
                x1,
                y1,
                x2,
                y2,
                duration_ms,
                pixels,
            } => {
                let id = self.resolve_device_id(&client, id).await;
                self.send_device_inputs(&client, id, DEFAULT_SCREENSHOT_SIDE, move |w, h| {
                    let (nx1, ny1) = scale_coords(x1, y1, w, h, pixels)?;
                    let (nx2, ny2) = scale_coords(x2, y2, w, h, pixels)?;
                    Ok(swipe_inputs(nx1, ny1, nx2, ny2, duration_ms))
                })
                .await
            }
            DeviceAction::Type { id, text } => {
                if text.is_empty() || text.len() > MAX_TEXT {
                    return Err(CompanionError::InvalidArgument(format!(
                        "text must be between 1 and {MAX_TEXT} bytes"
                    )));
                }
                let id = self.resolve_device_id(&client, id).await;
                self.send_device_inputs(&client, id, 256, move |_, _| {
                    Ok(vec![(DeviceInput::Text { text }, Duration::ZERO)])
                })
                .await
            }
            DeviceAction::Press { id, key, button } => {
                let input = match (key, button) {
                    (Some(key), None) => DeviceInput::Key { key },
                    (None, Some(button)) => DeviceInput::Button { button },
                    _ => {
                        return Err(CompanionError::InvalidArgument(
                            "give either key or button".into(),
                        ));
                    }
                };
                let id = self.resolve_device_id(&client, id).await;
                self.send_device_inputs(&client, id, 256, move |_, _| {
                    Ok(vec![(input, Duration::ZERO)])
                })
                .await
            }
        }
    }

    /// Subscribes to live push events for machines, projects, sessions, and waiting alerts.
    pub fn subscribe(&self) -> EventStream {
        crate::events::subscribe(self.inner.mesh.clone(), self.inner.cancel.clone())
    }

    /// Resolves optional machine, session, and event-name filters into an [`EventFilter`].
    pub async fn resolve_event_filter(
        &self,
        machine: Option<&str>,
        session: Option<&str>,
        events: Option<Vec<String>>,
    ) -> Result<EventFilter> {
        let events =
            EventFilter::validate_events(events).map_err(CompanionError::InvalidArgument)?;

        let explicit_machine = match machine {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(CompanionError::InvalidArgument(
                        "machine must not be empty".into(),
                    ));
                }
                Some(trimmed)
            }
            None => None,
        };

        let (raw_session, session_raw, session_host) = match session {
            Some(raw) => {
                let trimmed = raw.trim();
                let (id, suffix) = match trimmed.split_once('@') {
                    Some((id, host)) => (id.trim(), Some(host.trim()).filter(|s| !s.is_empty())),
                    None => (trimmed, None),
                };
                if id.is_empty() {
                    return Err(CompanionError::InvalidArgument(
                        "session id must not be empty".into(),
                    ));
                }
                (Some(id.to_owned()), Some(raw), suffix)
            }
            None => (None, None, None),
        };

        let all_machines = self.machines();
        let (machine_id, machine_name, online_machine) = match explicit_machine {
            Some(wanted) => match resolve_in(&all_machines, wanted) {
                Ok(device) => {
                    if let Some(raw) = session_raw {
                        parse_session_id(raw, &device)?;
                    }
                    (
                        Some(device.id),
                        Some(device.name),
                        (device.online && device.can_host).then(|| device.id.to_string()),
                    )
                }
                Err(err) => match wanted.parse::<EndpointId>() {
                    Ok(id) => {
                        if let Some(host) = session_host
                            && host != id.to_string()
                        {
                            return Err(CompanionError::InvalidArgument(format!(
                                "session {:?} targets {host:?}, not {id}",
                                session_raw.unwrap_or_default()
                            )));
                        }
                        (Some(id), None, None)
                    }
                    Err(_) => return Err(err),
                },
            },
            None => match session_host {
                Some(host) => match resolve_in(&all_machines, host) {
                    Ok(device) => (
                        Some(device.id),
                        Some(device.name),
                        (device.online && device.can_host).then(|| device.id.to_string()),
                    ),
                    Err(err) => match host.parse::<EndpointId>() {
                        Ok(id) => (Some(id), None, None),
                        Err(_) => return Err(err),
                    },
                },
                None => (None, None, None),
            },
        };

        let mut session_ids = Vec::new();
        if let Some(raw) = raw_session {
            session_ids.push(raw.clone());
            if let Some(host_id) = online_machine.as_deref() {
                if let Ok(view) = self.agent_status(host_id, &raw).await
                    && !view.key.is_empty()
                    && !session_ids.iter().any(|existing| existing == &view.key)
                {
                    session_ids.push(view.key);
                }
            } else if machine_id.is_none() {
                let online_hosts: Vec<String> = all_machines
                    .into_iter()
                    .filter(|m| m.online && m.can_host)
                    .map(|m| m.id.to_string())
                    .collect();
                let queries = online_hosts
                    .iter()
                    .map(|host| self.agent_status(host, &raw));
                for outcome in futures::future::join_all(queries).await {
                    if let Ok(view) = outcome
                        && !view.key.is_empty()
                        && !session_ids.iter().any(|existing| existing == &view.key)
                    {
                        session_ids.push(view.key);
                    }
                }
            }
        }

        Ok(EventFilter {
            machine_id,
            machine_name,
            session_ids,
            events,
        })
    }

    async fn device_call(
        &self,
        client: &PeerClient,
        request: DeviceWireRequest,
        limit: Duration,
    ) -> Result<DeviceResult> {
        let reply: DeviceWireReply = client
            .call_within(limit, device::PROTOCOL, &request)
            .await?;
        DeviceResult::from_wire(reply).map_err(CompanionError::NodeRefused)
    }

    async fn resolve_device_id(
        &self,
        client: &PeerClient,
        wanted: device::DeviceId,
    ) -> device::DeviceId {
        let Ok(DeviceResult::Devices { devices }) = self
            .device_call(client, DeviceWireRequest::List {}, Duration::from_secs(30))
            .await
        else {
            return wanted;
        };
        match_device(&devices, &wanted.0)
            .map(|dev| dev.id.clone())
            .unwrap_or(wanted)
    }

    async fn send_device_inputs(
        &self,
        client: &PeerClient,
        id: device::DeviceId,
        max_side: u32,
        build: impl FnOnce(u32, u32) -> Result<Vec<(DeviceInput, Duration)>>,
    ) -> Result<DeviceResult> {
        let (mut tx, mut rx) = client
            .open_sending(
                device::PROTOCOL,
                &DeviceWireRequest::Attach { id, max_side },
            )
            .await?;
        // Wait for the initial attach confirmation frame (or error) before injecting input.
        let (width, height) = match timeout(FAST_TIMEOUT, rx.recv::<DeviceWireReply>())
            .await
            .map_err(|_| CompanionError::Timeout("device attach".into()))?
            .map_err(CompanionError::Other)?
        {
            Some(DeviceWireReply::Frame(frame)) => (frame.width, frame.height),
            Some(DeviceWireReply::Failed { reason }) | Some(DeviceWireReply::Ended { reason }) => {
                return Err(CompanionError::NodeRefused(reason));
            }
            other => {
                return Err(CompanionError::Other(anyhow::anyhow!(
                    "unexpected device attach reply: {other:?}"
                )));
            }
        };
        let inputs = build(width, height)?;

        for (input, after) in inputs {
            tx.send(&DeviceWireRequest::Input { input })
                .await
                .map_err(CompanionError::Other)?;
            if !after.is_zero() {
                sleep(after).await;
            }
        }
        timeout(FAST_TIMEOUT, tx.finish())
            .await
            .map_err(|_| CompanionError::Timeout("device input finish".into()))?
            .map_err(CompanionError::Other)?;

        // Wait for the node to close the stream after finishing all queued inputs
        // (so slow `adb`/`idb` commands are never aborted mid-flight by `STOP_SENDING`).
        let deadline = Instant::now() + FAST_TIMEOUT;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match timeout(remaining, rx.recv::<DeviceWireReply>()).await {
                Ok(Ok(Some(DeviceWireReply::Failed { reason }))) => {
                    return Err(CompanionError::NodeRefused(reason));
                }
                Ok(Ok(Some(DeviceWireReply::Ended { .. }))) => break,
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) | Ok(Err(_)) | Err(_) => break,
            }
        }

        Ok(DeviceResult::Done)
    }

    pub(crate) async fn resolve_online_machine(&self, machine: &str) -> Result<MachineInfo> {
        let target = self.resolve_machine(machine)?;
        if target.online {
            return Ok(target);
        }

        let mut updates = self.inner.mesh.updates();
        let wanted_id = target.id;
        let wait = async {
            loop {
                if let Some(current) = self
                    .code_hosts()
                    .into_iter()
                    .find(|item| item.id == wanted_id && item.online)
                {
                    return Some(current);
                }
                if updates.changed().await.is_err() {
                    return None;
                }
            }
        };
        timeout(MESH_DEADLINE, wait)
            .await
            .ok()
            .flatten()
            .ok_or_else(|| CompanionError::MachineOffline(target.name))
    }

    pub(crate) fn resolve_project(&self, project: &str) -> Result<ProjectInfo> {
        let wanted = project.trim();
        self.projects()
            .into_iter()
            .find(|item| {
                item.name.eq_ignore_ascii_case(wanted)
                    || item
                        .display_name
                        .as_deref()
                        .is_some_and(|label| label.eq_ignore_ascii_case(wanted))
            })
            .ok_or_else(|| {
                CompanionError::InvalidArgument(format!(
                    "unknown project {project:?}. list_projects shows the projects. To add one, \
                     choose its machines, then use projects_found and projects_import for a \
                     checkout already there, projects_clone for a repository, or projects_create \
                     for a new one"
                ))
            })
    }

    /// The folder of `project` on `machine`.
    fn resolve_project_folder(&self, project: &str, machine: &MachineInfo) -> Result<String> {
        let found = self.resolve_project(project)?;
        if let Some(checkout) = found
            .checkouts
            .iter()
            .find(|checkout| checkout.machine_id == machine.id)
        {
            return Ok(checkout.folder.clone());
        }

        let mut holders: Vec<&str> = found
            .checkouts
            .iter()
            .map(|checkout| checkout.machine_name.as_str())
            .collect();
        holders.sort_unstable();
        let holders = if holders.is_empty() {
            "no machine".to_owned()
        } else {
            holders.join(", ")
        };

        Err(CompanionError::InvalidArgument(format!(
            "project {} has no checkout on {}. It is on: {holders}. Use one of those, or add it to \
             {} with projects_found and projects_import, or with projects_clone",
            found.name, machine.name, machine.name
        )))
    }

    async fn call_tool(
        &self,
        peer: EndpointId,
        tool: Tool,
        args: Value,
        limit: Duration,
    ) -> Result<String> {
        let client = PeerClient::over(self.inner.mesh.clone(), peer);
        let request = ToolRequest {
            tool,
            args: args.to_string(),
            session: SessionId::from("companion"),
            approved: Approved::No,
        };
        let reply: ToolReply = client.call_within(limit, tools::PROTOCOL, &request).await?;
        match reply {
            ToolReply::Done {
                text,
                failed: false,
            } => Ok(text),
            ToolReply::Done { text, failed: true } => Err(CompanionError::NodeRefused(text)),
            ToolReply::Ask { app, action, .. } => Err(CompanionError::NodeRefused(format!(
                "node asked for confirmation: {app} ({action})"
            ))),
            other => Err(CompanionError::Other(anyhow::anyhow!(
                "unexpected tool reply: {other:?}"
            ))),
        }
    }
}

/// Whether `model`, of `harness_info`, has each word of `search` in its id or name.
fn model_matches(model: &Value, search: &str) -> bool {
    let text = format!(
        "{} {}",
        model["id"].as_str().unwrap_or_default(),
        model["name"].as_str().unwrap_or_default()
    )
    .to_lowercase();

    search
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn match_device<'a>(
    devices: &'a [beep_proto::node::device::Device],
    wanted: &str,
) -> Option<&'a beep_proto::node::device::Device> {
    let trimmed = wanted.trim();
    if let Some(exact) = devices.iter().find(|dev| dev.id.0 == trimmed) {
        return Some(exact);
    }
    if let Some(named) = devices
        .iter()
        .find(|dev| dev.name.eq_ignore_ascii_case(trimmed))
    {
        return Some(named);
    }
    let wanted_slug = slug_name(trimmed);
    (!wanted_slug.is_empty())
        .then(|| {
            devices
                .iter()
                .find(|dev| slug_name(&dev.name) == wanted_slug)
        })
        .flatten()
}

fn validate_pixel_coord(name: &str, value: f32) -> Result<()> {
    if !value.is_finite() || value < 0.0 {
        return Err(CompanionError::InvalidArgument(format!(
            "{name} must be a non-negative finite pixel coordinate"
        )));
    }
    Ok(())
}

fn scale_coords(x: f32, y: f32, width: u32, height: u32, pixels: bool) -> Result<(f32, f32)> {
    if !pixels {
        return Ok((x, y));
    }
    if width == 0 || height == 0 {
        return Err(CompanionError::Other(anyhow::anyhow!(
            "device screenshot returned zero dimensions"
        )));
    }
    Ok((
        (x / width as f32).clamp(0.0, 1.0),
        (y / height as f32).clamp(0.0, 1.0),
    ))
}

fn tap_inputs(x: f32, y: f32) -> Vec<(DeviceInput, Duration)> {
    vec![
        (
            DeviceInput::Touch {
                phase: TouchPhase::Down,
                x,
                y,
            },
            TOUCH_PACE,
        ),
        (
            DeviceInput::Touch {
                phase: TouchPhase::Up,
                x,
                y,
            },
            Duration::ZERO,
        ),
    ]
}

fn swipe_inputs(
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    duration_ms: Option<u64>,
) -> Vec<(DeviceInput, Duration)> {
    const STEPS: u64 = 5;
    let pace = match duration_ms {
        Some(ms) => Duration::from_millis(ms.min(5_000) / (STEPS + 1)),
        None => TOUCH_PACE,
    };
    let mut inputs = vec![(
        DeviceInput::Touch {
            phase: TouchPhase::Down,
            x: x1,
            y: y1,
        },
        pace,
    )];
    for step in 1..=STEPS {
        let t = step as f32 / STEPS as f32;
        inputs.push((
            DeviceInput::Touch {
                phase: TouchPhase::Move,
                x: x1 + (x2 - x1) * t,
                y: y1 + (y2 - y1) * t,
            },
            pace,
        ));
    }
    inputs.push((
        DeviceInput::Touch {
            phase: TouchPhase::Up,
            x: x2,
            y: y2,
        },
        Duration::ZERO,
    ));
    inputs
}

fn resolve_in(devices: &[MachineInfo], machine: &str) -> Result<MachineInfo> {
    let wanted = machine.trim();
    let wanted_slug = slug_name(wanted);
    devices
        .iter()
        .find(|item| item.name.eq_ignore_ascii_case(wanted) || item.id.to_string() == wanted)
        .or_else(|| {
            (!wanted_slug.is_empty()).then(|| {
                devices
                    .iter()
                    .find(|item| slug_name(&item.name) == wanted_slug)
            })?
        })
        .cloned()
        .ok_or_else(|| CompanionError::MachineNotFound(machine.to_owned()))
}

pub(crate) fn parse_session_id<'a>(session: &'a str, target: &MachineInfo) -> Result<&'a str> {
    let trimmed = session.trim();
    let (id, suffix) = match trimmed.split_once('@') {
        Some((id, machine)) => (id.trim(), Some(machine.trim())),
        None => (trimmed, None),
    };
    if id.is_empty() {
        return Err(CompanionError::InvalidArgument(
            "session id must not be empty".into(),
        ));
    }
    if let Some(suffix) = suffix
        && !suffix.is_empty()
    {
        let matches = suffix.eq_ignore_ascii_case(&target.name)
            || suffix == target.id.to_string()
            || (!slug_name(suffix).is_empty() && slug_name(suffix) == slug_name(&target.name));
        if !matches {
            return Err(CompanionError::InvalidArgument(format!(
                "session {session:?} targets {suffix:?}, not {}",
                target.name
            )));
        }
    }
    Ok(id)
}

pub(crate) fn strip_machine_suffix(session: &str) -> &str {
    let trimmed = session.trim();
    trimmed.split_once('@').map_or(trimmed, |(id, _)| id.trim())
}

fn remote_path_within(cwd: &str, folder: &str) -> bool {
    let norm = |value: &str| {
        let mut s: String = value
            .trim()
            .chars()
            .map(|c| if c == '\\' { '/' } else { c })
            .collect();
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
        s
    };
    let cwd = norm(cwd);
    let folder = norm(folder);
    if folder.is_empty() {
        return false;
    }
    let windows_like = folder.as_bytes().get(1) == Some(&b':');
    let (cwd_cmp, folder_cmp) = if windows_like {
        (cwd.to_ascii_lowercase(), folder.to_ascii_lowercase())
    } else {
        (cwd, folder)
    };
    if cwd_cmp == folder_cmp {
        return true;
    }
    cwd_cmp
        .strip_prefix(&folder_cmp)
        .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
}

#[cfg(unix)]
fn file_identity(meta: &fs::Metadata) -> FileIdentity {
    use std::os::unix::fs::MetadataExt;
    FileIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    }
}

#[cfg(not(unix))]
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    len: u64,
}

#[cfg(not(unix))]
fn file_identity(meta: &fs::Metadata) -> FileIdentity {
    FileIdentity { len: meta.len() }
}

fn validate_unit_coord(name: &str, value: f32) -> Result<()> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(CompanionError::InvalidArgument(format!(
            "{name} must be a normalized coordinate between 0.0 and 1.0"
        )));
    }
    Ok(())
}

fn summary_from_view(
    machine_id: EndpointId,
    machine_name: &str,
    view: AgentView,
) -> SessionSummary {
    let status = match view.state.as_str() {
        "idle" => Status::Idle,
        "waiting_on_user" => Status::Asking,
        "ended" => Status::Ended,
        _ => Status::Working,
    };
    let id = if !view.key.is_empty() {
        SessionId::from(view.key)
    } else {
        SessionId::from(strip_machine_suffix(&view.id))
    };
    SessionSummary {
        outside: false,
        machine_id,
        machine_name: machine_name.to_owned(),
        id,
        agent: view.harness,
        title: view.title.unwrap_or_default(),
        cwd: String::new(),
        works_in: None,
        status,
        turns: u32::try_from(view.turns).unwrap_or(u32::MAX),
        subagents: 0,
        last_message: (!view.last_message.is_empty()).then_some(view.last_message),
        doing: None,
        error: view.error,
        question: view.open_question,
        model: None,
        started_at: 0,
        last_activity: 0,
    }
}

fn session_settled(state: &beep_proto::node::agent::State) -> bool {
    match state.status {
        Status::Ended | Status::Asking => true,
        Status::Idle => state.subagents == 0,
        _ => false,
    }
}

fn settled_after_turn(
    status: Status,
    turns: u32,
    after_turn: Option<u32>,
    saw_working: bool,
) -> bool {
    match after_turn {
        None => true,
        Some(prior) => {
            saw_working || turns > prior || matches!(status, Status::Asking | Status::Ended)
        }
    }
}

/// The newest `limit` entries, and the index of the oldest one kept when the
/// limit left out older entries that the next page must still return.
fn select_transcript_entries(
    entries: Vec<beep_proto::node::agent::Entry>,
    limit: usize,
    assistant_only: bool,
) -> (Vec<TranscriptEntry>, Option<usize>) {
    // Spend the byte budget from newest entry backward so the most recent
    // reply is never wiped out by an earlier giant tool output.
    let mut used = 0usize;
    let mut reversed = Vec::with_capacity(entries.len().min(limit));
    let mut oldest = 0;
    let mut cut = None;
    for (index, entry) in entries.into_iter().enumerate().rev() {
        if assistant_only && entry.kind != EntryKind::Agent {
            continue;
        }
        if reversed.len() >= limit {
            cut = Some(oldest);
            break;
        }
        oldest = index;
        let remaining = TRANSCRIPT_TEXT_BUDGET.saturating_sub(used);
        let (text, truncated) = truncate_utf8(entry.text, remaining);
        used = used.saturating_add(text.len());
        reversed.push(TranscriptEntry {
            kind: entry.kind,
            text,
            truncated,
        });
    }
    reversed.reverse();

    (reversed, cut)
}

fn truncate_utf8(mut text: String, limit: usize) -> (String, bool) {
    if text.len() <= limit {
        return (text, false);
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

#[cfg(unix)]
fn is_executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &fs::Metadata) -> bool {
    false
}

#[cfg(test)]
#[path = "tests/client.rs"]
mod tests;
