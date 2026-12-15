//! High-level async client for a paired Beep companion.

use crate::error::{CompanionError, Result};
use crate::events::{EventStream, READ_TIMEOUT, open_agents_watch};
use crate::identity::{self, BlobGrants, Runtime};
use crate::types::{
    AgentView, CompanionPaths, DeviceAction, DeviceResult, EventFilter, MachineDetail, MachineInfo,
    ProjectInfo, RemoteRun, SessionSummary, StartAgent, TranscriptEntry, TranscriptPage,
    code_hosts_of, machines_of, projects_of,
};
use anyhow::Context;
use beep_mesh::{DEADLINE as MESH_DEADLINE, Mesh, PeerClient};
use beep_proto::SessionId;
use beep_proto::node::{
    agent::{ParentLink, SessionsReply, SessionsRequest, Status, valid_branch, valid_model},
    device::{
        self, Input as DeviceInput, MAX_LOG_LINES, MAX_SIDE, MAX_TEXT, Reply as DeviceWireReply,
        Request as DeviceWireRequest, TouchPhase,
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
use serde::Serialize;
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

struct Inner {
    mesh: Mesh,
    endpoint: Endpoint,
    router: Router,
    blobs: Store,
    grants: Arc<BlobGrants>,
    cancel: CancellationToken,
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

        Ok(MachineDetail {
            id: target.id,
            name: target.name,
            protocols,
            env,
            stats,
        })
    }

    /// Queries a coding harness's available models and thinking levels on `machine`.
    pub async fn harness_info(&self, machine: &str, harness: &str) -> Result<Value> {
        let target = self.resolve_online_machine(machine).await?;
        let text = self
            .call_tool(
                target.id,
                Tool::HarnessInfo,
                json!({ "harness": harness.trim() }),
                Duration::from_secs(60),
            )
            .await?;
        serde_json::from_str(&text)
            .context("invalid JSON returned by harness_info")
            .map_err(CompanionError::Other)
    }

    /// Lists active sessions across one machine or all online code hosts.
    pub async fn list_sessions(
        &self,
        machine: Option<&str>,
        project: Option<&str>,
    ) -> Result<Vec<SessionSummary>> {
        let resolved_project = match project {
            Some(wanted) => Some(self.resolve_project(wanted)?),
            None => None,
        };
        let targets = match machine {
            Some(name) => vec![self.resolve_online_machine(name).await?],
            None => {
                if !self.has_online_host() && !self.code_hosts().is_empty() {
                    let _ = self.wait_online(Duration::from_secs(5)).await;
                }
                self.code_hosts()
                    .into_iter()
                    .filter(|host| host.online)
                    .collect()
            }
        };

        let mut all = Vec::new();
        let reads = targets.into_iter().map(|host| {
            let this = self.clone();
            async move {
                let sessions = this.fetch_machine_sessions(&host).await;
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
        if let Some(model) = &args.model
            && !valid_model(model)
        {
            return Err(CompanionError::InvalidArgument(format!(
                "invalid model {model:?}"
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
        let cwd = match (&args.project, &args.cwd) {
            (Some(_), Some(_)) => {
                return Err(CompanionError::InvalidArgument(
                    "give either project or cwd, not both".into(),
                ));
            }
            (Some(project), None) => Some(self.resolve_project_folder(project, target.id)?),
            (None, cwd) => cwd.clone(),
        };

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
            "harness": args.harness.trim(),
            "prompt": args.prompt,
            "cwd": cwd,
            "model": args.model,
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
            },
            "title": args.title,
            "worktree": args.worktree,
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
        let waiting = async {
            let target = self.resolve_online_machine(machine).await?;
            let raw_id = parse_session_id(session, &target)?;
            // Fail fast on unknown session IDs and resolve the node's listing `key`
            // (since `start_agent` returns `id = link_name` while `agents` snapshots key by `key`).
            let current = self.agent_status(machine, session).await?;
            let mut wanted_key =
                (!current.key.is_empty()).then(|| SessionId::from(current.key.as_str()));
            let wanted_raw = SessionId::from(raw_id);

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
                                if session_settled(&info.state) {
                                    return Ok(SessionSummary::from_info(
                                        target.id,
                                        target.name.clone(),
                                        info.clone(),
                                    ));
                                }
                            } else {
                                // Session vanished (deleted/evicted) or restarted under a new key.
                                // Re-check status: fails fast if deleted, updates wanted_key, or returns if settled.
                                let latest = self.agent_status(machine, session).await?;
                                if !latest.key.is_empty() {
                                    wanted_key = Some(SessionId::from(latest.key.as_str()));
                                }
                                if matches!(
                                    latest.state.as_str(),
                                    "idle" | "waiting_on_user" | "ended"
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
        let client = PeerClient::over(self.inner.mesh.clone(), target.id);
        let reply: SessionsReply = client
            .call_within(
                Duration::from_secs(45),
                TRANSCRIPT_PROTOCOL,
                &SessionsRequest::Transcript {
                    session: SessionId::from(session_id),
                    last,
                    thoughts: false,
                    before,
                },
            )
            .await?;

        match reply {
            SessionsReply::Transcript {
                entries,
                earlier,
                at_start,
            } => {
                // Spend the byte budget from newest entry backward so the most recent
                // reply is never wiped out by an earlier giant tool output.
                let mut used = 0usize;
                let mut reversed = Vec::with_capacity(entries.len());
                for entry in entries.into_iter().rev() {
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
                let next_before = (!at_start && earlier > 0).then_some(u64::from(earlier));
                Ok(TranscriptPage {
                    machine: target.name,
                    session: SessionId::from(session_id),
                    entries: reversed,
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

    /// Drives Android emulators/phones or iOS simulators on `machine` over `device/1`.
    pub async fn device(&self, machine: &str, action: DeviceAction) -> Result<DeviceResult> {
        let target = self.resolve_online_machine(machine).await?;
        let client = PeerClient::over(self.inner.mesh.clone(), target.id);

        match action {
            DeviceAction::List => {
                self.device_call(&client, DeviceWireRequest::List {}, Duration::from_secs(60))
                    .await
            }
            DeviceAction::Boot { id } => {
                self.device_call(
                    &client,
                    DeviceWireRequest::Boot { id },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Shutdown { id } => {
                self.device_call(
                    &client,
                    DeviceWireRequest::Shutdown { id },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Logs { id, lines, filter } => {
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
                self.device_call(
                    &client,
                    DeviceWireRequest::Ui { id },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Install { id, path } => {
                self.device_call(
                    &client,
                    DeviceWireRequest::Install { id, path },
                    DEVICE_INSTALL_TIMEOUT,
                )
                .await
            }
            DeviceAction::Launch { id, target } => {
                self.device_call(
                    &client,
                    DeviceWireRequest::Launch { id, target },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Reset { id, app } => {
                self.device_call(
                    &client,
                    DeviceWireRequest::Reset { id, app },
                    Duration::from_secs(60),
                )
                .await
            }
            DeviceAction::Screenshot { id, max_side } => {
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
                validate_unit_coord("x", x)?;
                validate_unit_coord("y", y)?;
                self.send_device_inputs(
                    &client,
                    id,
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
                    ],
                )
                .await
            }
            DeviceAction::Swipe { id, x1, y1, x2, y2 } => {
                validate_unit_coord("x1", x1)?;
                validate_unit_coord("y1", y1)?;
                validate_unit_coord("x2", x2)?;
                validate_unit_coord("y2", y2)?;
                let mut inputs = vec![(
                    DeviceInput::Touch {
                        phase: TouchPhase::Down,
                        x: x1,
                        y: y1,
                    },
                    TOUCH_PACE,
                )];
                for step in 1..=5 {
                    let t = step as f32 / 5.0;
                    inputs.push((
                        DeviceInput::Touch {
                            phase: TouchPhase::Move,
                            x: x1 + (x2 - x1) * t,
                            y: y1 + (y2 - y1) * t,
                        },
                        TOUCH_PACE,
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
                self.send_device_inputs(&client, id, inputs).await
            }
            DeviceAction::Type { id, text } => {
                if text.is_empty() || text.len() > MAX_TEXT {
                    return Err(CompanionError::InvalidArgument(format!(
                        "text must be between 1 and {MAX_TEXT} bytes"
                    )));
                }
                self.send_device_inputs(
                    &client,
                    id,
                    vec![(DeviceInput::Text { text }, Duration::ZERO)],
                )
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
                self.send_device_inputs(&client, id, vec![(input, Duration::ZERO)])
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

    async fn send_device_inputs(
        &self,
        client: &PeerClient,
        id: device::DeviceId,
        inputs: Vec<(DeviceInput, Duration)>,
    ) -> Result<DeviceResult> {
        let (mut tx, mut rx) = client
            .open_sending(
                device::PROTOCOL,
                &DeviceWireRequest::Attach { id, max_side: 256 },
            )
            .await?;
        // Wait for the initial attach confirmation frame (or error) before injecting input.
        match timeout(FAST_TIMEOUT, rx.recv::<DeviceWireReply>())
            .await
            .map_err(|_| CompanionError::Timeout("device attach".into()))?
            .map_err(CompanionError::Other)?
        {
            Some(DeviceWireReply::Frame(_)) => {}
            Some(DeviceWireReply::Failed { reason }) | Some(DeviceWireReply::Ended { reason }) => {
                return Err(CompanionError::NodeRefused(reason));
            }
            other => {
                return Err(CompanionError::Other(anyhow::anyhow!(
                    "unexpected device attach reply: {other:?}"
                )));
            }
        }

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

    async fn resolve_online_machine(&self, machine: &str) -> Result<MachineInfo> {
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

    fn resolve_project(&self, project: &str) -> Result<ProjectInfo> {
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
            .ok_or_else(|| CompanionError::InvalidArgument(format!("unknown project {project:?}")))
    }

    fn resolve_project_folder(&self, project: &str, machine: EndpointId) -> Result<String> {
        let found = self.resolve_project(project)?;
        found
            .checkouts
            .into_iter()
            .find(|checkout| checkout.machine_id == machine)
            .map(|checkout| checkout.folder)
            .ok_or_else(|| {
                CompanionError::InvalidArgument(format!(
                    "project {} has no checkout on that machine",
                    found.name
                ))
            })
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

fn slug_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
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

fn parse_session_id<'a>(session: &'a str, target: &MachineInfo) -> Result<&'a str> {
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

fn strip_machine_suffix(session: &str) -> &str {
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
        machine_id,
        machine_name: machine_name.to_owned(),
        id,
        agent: view.harness,
        title: view.title.unwrap_or_default(),
        cwd: String::new(),
        status,
        turns: u32::try_from(view.turns).unwrap_or(u32::MAX),
        subagents: 0,
        doing: None,
        error: view.error,
        question: None,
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
