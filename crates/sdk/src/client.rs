//! High-level async client for a paired Beep companion.

use crate::error::{CompanionError, Result};
use crate::events::{EventStream, open_agents_watch};
use crate::identity::{self, Runtime};
use crate::types::{
    AgentView, CompanionPaths, DeviceAction, DeviceResult, MachineDetail, MachineInfo, ProjectInfo,
    RemoteRun, SessionSummary, StartAgent, TranscriptEntry, TranscriptPage, code_hosts_of,
    machines_of, projects_of,
};
use anyhow::Context;
use beep_mesh::{Mesh, PeerClient};
use beep_proto::SessionId;
use beep_proto::node::{
    agent::{ParentLink, SessionsReply, SessionsRequest, Status, valid_branch, valid_model},
    device::{
        self, Input as DeviceInput, MAX_LOG_LINES, MAX_SIDE, Reply as DeviceWireReply,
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
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;

/// Protocol name for bounded read-only transcript reads on a node.
const TRANSCRIPT_PROTOCOL: &str = "agent-transcripts/1";
/// Default call timeout for fast metadata or control requests.
const FAST_TIMEOUT: Duration = Duration::from_secs(30);
/// Default call timeout for remote commands or sync operations.
const LONG_TIMEOUT: Duration = Duration::from_secs(10 * 60);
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
        })
    }

    fn from_runtime(runtime: Runtime) -> Self {
        Self {
            inner: Arc::new(Inner {
                mesh: runtime.mesh,
                endpoint: runtime.endpoint,
                router: runtime.router,
                blobs: runtime.blobs,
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

    fn has_online_host(&self) -> bool {
        self.inner
            .mesh
            .code_hosts()
            .iter()
            .any(|status| status.online)
    }

    /// Gracefully shuts down the router, mesh, and iroh endpoint.
    pub async fn close(self) -> Result<()> {
        let inner = Arc::try_unwrap(self.inner).map_err(|_| {
            CompanionError::Other(anyhow::anyhow!(
                "other Companion handles are still alive; drop clones before closing"
            ))
        })?;
        let _ = inner.router.shutdown().await;
        if let Err(in_use) = inner.mesh.close().await {
            drop(in_use);
        }
        inner.endpoint.close().await;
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

    /// Resolves a machine by display name (case-insensitive) or endpoint id.
    pub fn resolve_machine(&self, machine: &str) -> Result<MachineInfo> {
        let wanted = machine.trim();
        let hosts = self.code_hosts();
        hosts
            .iter()
            .find(|item| item.name.eq_ignore_ascii_case(wanted) || item.id.to_string() == wanted)
            .cloned()
            .ok_or_else(|| CompanionError::MachineNotFound(machine.to_owned()))
    }

    /// Projects registered in the mesh with their per-machine checkout folders.
    pub fn projects(&self) -> Vec<ProjectInfo> {
        projects_of(&self.inner.mesh)
    }

    /// Reads detailed live status (`status/1`) from a machine.
    pub async fn machine_status(&self, machine: &str) -> Result<MachineDetail> {
        let target = self.resolve_online_machine(machine)?;
        let client = PeerClient::over(self.inner.mesh.clone(), target.id);
        let (_tx, mut rx) = client.open(status::PROTOCOL).await?;

        let mut protocols = Vec::new();
        let mut env = None;
        let mut stats = None;

        // Nodes emit Offers first, then Env (and optionally Stats). Collect initial burst.
        for _ in 0..3 {
            let wait = if env.is_some() {
                Duration::from_millis(250)
            } else {
                Duration::from_secs(5)
            };
            let Ok(received) = timeout(wait, rx.recv::<StatusReport>()).await else {
                break;
            };
            match received {
                Ok(Some(StatusReport::Offers(offers))) => protocols = offers,
                Ok(Some(StatusReport::Env(report))) => env = Some(report),
                Ok(Some(StatusReport::Stats(report))) => {
                    stats = Some(report);
                    break;
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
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
        let target = self.resolve_online_machine(machine)?;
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
        let targets = match machine {
            Some(name) => vec![self.resolve_online_machine(name)?],
            None => self
                .code_hosts()
                .into_iter()
                .filter(|host| host.online)
                .collect(),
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
                    let project_folder = project
                        .and_then(|wanted| self.resolve_project_folder(wanted, host.id).ok());
                    for row in rows {
                        if let Some(folder) = &project_folder
                            && !Path::new(&row.cwd).starts_with(folder)
                        {
                            continue;
                        }
                        if project.is_some() && project_folder.is_none() {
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

        let target = self.resolve_online_machine(&args.machine)?;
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
                CompanionError::NodeRefused(reason) if reason.contains("does not match") => {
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
        let target = self.resolve_online_machine(machine)?;
        let raw_id = strip_machine_suffix(session);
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
        let target = self.resolve_online_machine(machine)?;
        let raw_id = strip_machine_suffix(session);
        let payload = json!({
            "id": raw_id,
            "text": text,
        });
        self.call_tool(target.id, Tool::SendToAgent, payload, FAST_TIMEOUT)
            .await
    }

    /// Stops a session started by this companion (or only its current turn when `turn_only` is true).
    pub async fn stop_agent(
        &self,
        machine: &str,
        session: &str,
        turn_only: bool,
        stop_all: bool,
    ) -> Result<String> {
        let target = self.resolve_online_machine(machine)?;
        let raw_id = strip_machine_suffix(session);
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
        let target = self.resolve_online_machine(machine)?;
        // Fail fast on unknown session IDs and resolve the node's listing `key`
        // (since `start_agent` returns `id = link_name` while `agents` snapshots key by `key`).
        let current = self.agent_status(machine, session).await?;
        let wanted_key = (!current.key.is_empty()).then(|| SessionId::from(current.key.as_str()));
        let wanted_raw = SessionId::from(strip_machine_suffix(session));
        let (_tx, mut rx) = open_agents_watch(&self.inner.mesh, target.id, true).await?;

        let mut held = HeldSessions::default();
        let waiting = async {
            loop {
                let reply = rx
                    .recv::<SubsReply>()
                    .await
                    .map_err(CompanionError::Other)?
                    .ok_or_else(|| {
                        CompanionError::Other(anyhow::anyhow!(
                            "{} closed subscriptions stream",
                            target.name
                        ))
                    })?;
                match reply {
                    SubsReply::Watching { .. }
                    | SubsReply::Pong { .. }
                    | SubsReply::Ready
                    | SubsReply::ReadyCompressed => {}
                    SubsReply::Snapshot(snapshot) => {
                        let Some(snapshot) = held.hear(*snapshot) else {
                            continue;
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
                        }) && session_settled(&info.state)
                        {
                            return Ok(SessionSummary::from_info(
                                target.id,
                                target.name.clone(),
                                info.clone(),
                            ));
                        }
                    }
                    SubsReply::SnapshotError { reason, .. } | SubsReply::Error { reason, .. } => {
                        return Err(CompanionError::NodeRefused(reason));
                    }
                }
            }
        };

        timeout(wait, waiting)
            .await
            .map_err(|_| CompanionError::Timeout(format!("session {session} on {}", target.name)))?
    }

    /// Reads bounded transcript entries for any session on `machine`.
    pub async fn read_transcript(
        &self,
        machine: &str,
        session: &str,
        last: u32,
        before: Option<u64>,
    ) -> Result<TranscriptPage> {
        let session_id = session.trim();
        if session_id.is_empty() || session_id.len() > 512 {
            return Err(CompanionError::InvalidArgument(
                "session must be between 1 and 512 bytes".into(),
            ));
        }
        if !(1..=50).contains(&last) {
            return Err(CompanionError::InvalidArgument(
                "last must be between 1 and 50".into(),
            ));
        }

        let target = self.resolve_online_machine(machine)?;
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
                let mut used = 0usize;
                let rendered = entries
                    .into_iter()
                    .map(|entry| {
                        let remaining = TRANSCRIPT_TEXT_BUDGET.saturating_sub(used);
                        let (text, truncated) = truncate_utf8(entry.text, remaining);
                        used = used.saturating_add(text.len());
                        TranscriptEntry {
                            kind: entry.kind,
                            text,
                            truncated,
                        }
                    })
                    .collect();
                let next_before = (!at_start && earlier > 0).then_some(u64::from(earlier));
                Ok(TranscriptPage {
                    machine: target.name,
                    session: SessionId::from(session_id),
                    entries: rendered,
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
        let target = self.resolve_online_machine(&args.machine)?;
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
        let target = self.resolve_online_machine(machine)?;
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
        let target = self.resolve_online_machine(machine)?;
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
        let target = self.resolve_online_machine(machine)?;
        self.call_tool(
            target.id,
            Tool::SyncProject,
            json!({ "project": project.trim() }),
            Duration::from_secs(120),
        )
        .await
    }

    /// Sends one or more local files to `machine` over iroh-blobs + `tools/1`.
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

        let target = self.resolve_online_machine(machine)?;
        let from = self.inner.endpoint.addr();
        let mut results = Vec::with_capacity(paths.len());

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
            let canonical = tokio::fs::canonicalize(path).await?;
            let tag = self
                .inner
                .blobs
                .blobs()
                .add_path_with_opts(AddPathOptions {
                    path: canonical,
                    format: BlobFormat::Raw,
                    mode: ImportMode::TryReference,
                })
                .temp_tag()
                .await
                .context("failed to stage blob for send_files")
                .map_err(CompanionError::Other)?;
            let hash = *tag.hash().as_bytes();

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
                name,
                executable: is_executable(&meta),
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
            drop(tag);
            results.push(reply?);
        }

        Ok(results)
    }

    /// Drives Android emulators/phones or iOS simulators on `machine` over `device/1`.
    pub async fn device(&self, machine: &str, action: DeviceAction) -> Result<DeviceResult> {
        let target = self.resolve_online_machine(machine)?;
        let client = PeerClient::over(self.inner.mesh.clone(), target.id);

        match action {
            DeviceAction::List => self.device_call(&client, DeviceWireRequest::List {}).await,
            DeviceAction::Boot { id } => {
                self.device_call(&client, DeviceWireRequest::Boot { id })
                    .await
            }
            DeviceAction::Shutdown { id } => {
                self.device_call(&client, DeviceWireRequest::Shutdown { id })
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
                )
                .await
            }
            DeviceAction::Ui { id } => {
                self.device_call(&client, DeviceWireRequest::Ui { id })
                    .await
            }
            DeviceAction::Install { id, path } => {
                self.device_call(&client, DeviceWireRequest::Install { id, path })
                    .await
            }
            DeviceAction::Launch { id, target } => {
                self.device_call(&client, DeviceWireRequest::Launch { id, target })
                    .await
            }
            DeviceAction::Reset { id, app } => {
                self.device_call(&client, DeviceWireRequest::Reset { id, app })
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
                self.send_device_inputs(
                    &client,
                    id,
                    vec![
                        DeviceInput::Touch {
                            phase: TouchPhase::Down,
                            x,
                            y,
                        },
                        DeviceInput::Touch {
                            phase: TouchPhase::Up,
                            x,
                            y,
                        },
                    ],
                )
                .await
            }
            DeviceAction::Swipe { id, x1, y1, x2, y2 } => {
                let mut inputs = vec![DeviceInput::Touch {
                    phase: TouchPhase::Down,
                    x: x1,
                    y: y1,
                }];
                for step in 1..=5 {
                    let t = step as f32 / 5.0;
                    inputs.push(DeviceInput::Touch {
                        phase: TouchPhase::Move,
                        x: x1 + (x2 - x1) * t,
                        y: y1 + (y2 - y1) * t,
                    });
                }
                inputs.push(DeviceInput::Touch {
                    phase: TouchPhase::Up,
                    x: x2,
                    y: y2,
                });
                self.send_device_inputs(&client, id, inputs).await
            }
            DeviceAction::Type { id, text } => {
                self.send_device_inputs(&client, id, vec![DeviceInput::Text { text }])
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
                self.send_device_inputs(&client, id, vec![input]).await
            }
        }
    }

    /// Subscribes to live push events for machines, projects, sessions, and waiting alerts.
    pub fn subscribe(&self) -> EventStream {
        crate::events::subscribe(self.inner.mesh.clone())
    }

    async fn device_call(
        &self,
        client: &PeerClient,
        request: DeviceWireRequest,
    ) -> Result<DeviceResult> {
        let reply: DeviceWireReply = client
            .call_within(Duration::from_secs(60), device::PROTOCOL, &request)
            .await?;
        DeviceResult::from_wire(reply).map_err(CompanionError::NodeRefused)
    }

    async fn send_device_inputs(
        &self,
        client: &PeerClient,
        id: device::DeviceId,
        inputs: Vec<DeviceInput>,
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

        for input in inputs {
            tx.send(&DeviceWireRequest::Input { input })
                .await
                .map_err(CompanionError::Other)?;
        }
        let _ = tx.finish().await;
        Ok(DeviceResult::Done)
    }

    fn resolve_online_machine(&self, machine: &str) -> Result<MachineInfo> {
        let target = self.resolve_machine(machine)?;
        if !target.online {
            return Err(CompanionError::MachineOffline(target.name));
        }
        Ok(target)
    }

    fn resolve_project_folder(&self, project: &str, machine: EndpointId) -> Result<String> {
        let wanted = project.trim();
        let found = self
            .projects()
            .into_iter()
            .find(|item| {
                item.name.eq_ignore_ascii_case(wanted)
                    || item
                        .display_name
                        .as_deref()
                        .is_some_and(|label| label.eq_ignore_ascii_case(wanted))
            })
            .ok_or_else(|| {
                CompanionError::InvalidArgument(format!("unknown project {project:?}"))
            })?;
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

fn strip_machine_suffix(session: &str) -> &str {
    let trimmed = session.trim();
    trimmed
        .rsplit_once('@')
        .map_or(trimmed, |(id, _)| id.trim())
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
