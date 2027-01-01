//! Public domain types for the Beep companion SDK.

use beep_mesh::{Key as MeshKey, Mesh, machine::Device as MeshDevice};
use beep_proto::SessionId;
use beep_proto::node::{
    EnvReport, StatsReport,
    agent::{EntryKind, ExternalSession, Presence, Question, SessionInfo, Status},
    device::{Button, Device, DeviceId, Element, Key, Reply as DeviceWireReply},
    mesh_state::{Place, ProjectRecord, StateValue, SyncSpec},
};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// A machine in the mesh as the companion sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineInfo {
    pub id: EndpointId,
    pub name: String,
    pub kind: String,
    pub online: bool,
    pub can_host: bool,
}

/// Detailed live status returned by a node over `status/1`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineDetail {
    pub id: EndpointId,
    pub name: String,
    pub protocols: Vec<String>,
    /// The coding harnesses it can start now, as `StartAgent::harness` names them.
    pub harnesses: Vec<String>,
    pub env: Option<EnvReport>,
    pub stats: Option<StatsReport>,
}

/// One machine's checkout of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCheckout {
    pub machine_id: EndpointId,
    pub machine_name: String,
    pub online: bool,
    pub folder: String,
}

/// A project registered in the mesh and where it is checked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub name: String,
    pub display_name: Option<String>,
    pub url: Option<String>,
    pub checkouts: Vec<ProjectCheckout>,
}

/// A coding agent session running or recently active on a node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub machine_id: EndpointId,
    pub machine_name: String,
    pub id: SessionId,
    pub agent: String,
    pub title: String,
    /// Where it runs: the project's own checkout, also when it works in a worktree.
    pub cwd: String,
    /// The checkout it works in, such as a worktree, when that is not `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub works_in: Option<String>,
    pub status: Status,
    #[serde(default)]
    pub turns: u32,
    #[serde(default)]
    pub subagents: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
    pub doing: Option<String>,
    pub error: Option<String>,
    pub question: Option<Question>,
    pub model: Option<String>,
    pub started_at: u64,
    pub last_activity: u64,
    /// Started outside Beep: it takes `send_to_agent` without `wait`, and nothing else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
}

impl SessionSummary {
    pub(crate) fn from_info(
        machine_id: EndpointId,
        machine_name: String,
        info: SessionInfo,
    ) -> Self {
        let doing = (!info.state.summary.is_empty()).then_some(info.state.summary);
        let subagents = info.state.subagents;
        let status = match info.state.status {
            Status::Idle if subagents > 0 => Status::Working,
            other => other,
        };
        // The start's worktree stands until the agent is seen at work in one.
        let started = info.start_tree.and_then(|tree| tree.folder);
        let works_in = match info.place {
            Some(place) if place.linked => Some(place.folder),
            place => started.or(place.map(|place| place.folder)),
        }
        .filter(|folder| *folder != info.cwd);
        Self {
            machine_id,
            machine_name,
            id: info.id,
            agent: info.agent,
            title: info.title.unwrap_or_default(),
            cwd: info.cwd,
            works_in,
            status,
            turns: info.turns,
            subagents,
            last_message: (!info.last_message.is_empty()).then_some(info.last_message),
            doing,
            error: info.state.error,
            question: info.question,
            model: info.model.map(|model| model.to_string()),
            started_at: info.started_at,
            last_activity: info.last_activity,
            outside: false,
        }
    }

    pub(crate) fn from_outside(
        machine_id: EndpointId,
        machine_name: String,
        session: ExternalSession,
    ) -> Self {
        let status = match session.presence {
            Presence::Waiting => Status::Idle,
            _ => Status::Working,
        };
        Self {
            machine_id,
            machine_name,
            id: session.id,
            agent: session.agent,
            title: session.title.unwrap_or_default(),
            cwd: session.cwd,
            works_in: None,
            status,
            turns: 0,
            subagents: 0,
            last_message: (!session.last_message.is_empty()).then_some(session.last_message),
            doing: None,
            error: None,
            question: None,
            model: None,
            started_at: session.started_at,
            last_activity: session.last_activity,
            outside: true,
        }
    }
}

/// The `StartAgent::model` that runs the harness's or persona's own default model.
pub const DEFAULT_MODEL: &str = "default";

/// Parameters for starting a coding agent on a mesh node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartAgent {
    pub machine: String,
    /// One of `MachineDetail::harnesses`.
    pub harness: String,
    /// A model id from `harness_info`, or [`DEFAULT_MODEL`].
    pub model: String,
    pub prompt: String,
    /// A mesh project with a checkout on `machine`, which the agent works in.
    pub project: String,
    #[serde(default)]
    pub worktree: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub persona: Option<String>,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub wait: bool,
}

/// New repository parameters for [`CreateProjectArgs`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRepoArgs {
    pub host: String,
    pub owner: String,
    #[serde(default)]
    pub private: Option<bool>,
}

/// Parameters for [`crate::Companion::projects_create`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProjectArgs {
    pub name: String,
    /// At least one.
    pub machines: Vec<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub repository: Option<NewRepoArgs>,
}

/// Parameters for [`crate::Companion::projects_clone`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloneProjectArgs {
    pub url: String,
    /// At least one.
    pub machines: Vec<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
}

/// Parameters for starting or polling a read-only diff review on a machine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReviewArgs {
    pub machine: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub focus: Option<String>,
    /// Needed with `project`; a review of a `session` runs on its harness without one.
    #[serde(default)]
    pub harness: Option<String>,
    /// Needed with `project`: a model id from `harness_info`, or [`DEFAULT_MODEL`].
    #[serde(default)]
    pub model: Option<String>,
}

/// Structured status and findings returned by [`crate::Companion::review`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewView {
    pub id: SessionId,
    #[serde(default)]
    pub machine: String,
    pub state: String,
    #[serde(default)]
    pub review: Option<beep_proto::node::agent::SubmittedReview>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// Parameters for [`crate::Companion::beep_logs`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LogsQuery {
    #[serde(default)]
    pub machine: Option<String>,
    #[serde(default)]
    pub minutes: Option<u32>,
    #[serde(default)]
    pub lines: Option<usize>,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub regex: Option<bool>,
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
}

/// Parameters for [`crate::Companion::beep_metrics`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetricsQueryArgs {
    #[serde(default)]
    pub machine: Option<String>,
    #[serde(default)]
    pub period: Option<String>,
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub regex: Option<bool>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

/// Devices listed on one machine by [`crate::Companion::list_devices`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineDevices {
    pub machine_id: EndpointId,
    pub machine_name: String,
    pub devices: Vec<Device>,
}

/// Structured status of an agent session returned by `start_agent` / `agent_status`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentView {
    pub id: String,
    #[serde(default)]
    pub key: String,
    pub harness: String,
    #[serde(default)]
    pub machine: String,
    pub state: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub last_message: String,
    #[serde(default)]
    pub files_changed: usize,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_question: Option<Question>,
    #[serde(default)]
    pub turns: usize,
    #[serde(default)]
    pub error: Option<String>,
}

/// One entry in a session transcript page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub kind: EntryKind,
    pub text: String,
    pub truncated: bool,
}

/// A page of session transcript entries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptPage {
    pub machine: String,
    pub session: SessionId,
    pub entries: Vec<TranscriptEntry>,
    pub next_before: Option<u64>,
}

/// Parameters for running a command on a mesh node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteRun {
    pub machine: String,
    pub command: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub background: bool,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// Actions against Android emulators/phones and iOS simulators on a node.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DeviceAction {
    List,
    Boot {
        id: DeviceId,
    },
    Shutdown {
        id: DeviceId,
    },
    Show {
        id: DeviceId,
        #[serde(default)]
        session: Option<String>,
    },
    Screenshot {
        id: DeviceId,
        #[serde(default)]
        max_side: Option<u32>,
    },
    Tap {
        id: DeviceId,
        x: f32,
        y: f32,
    },
    TapAt {
        id: DeviceId,
        x: f32,
        y: f32,
        #[serde(default)]
        pixels: bool,
    },
    Swipe {
        id: DeviceId,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    SwipeAt {
        id: DeviceId,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        pixels: bool,
    },
    Type {
        id: DeviceId,
        text: String,
    },
    Press {
        id: DeviceId,
        #[serde(default)]
        key: Option<Key>,
        #[serde(default)]
        button: Option<Button>,
    },
    Logs {
        id: DeviceId,
        #[serde(default)]
        lines: Option<u32>,
        #[serde(default)]
        filter: Option<String>,
    },
    Ui {
        id: DeviceId,
    },
    Install {
        id: DeviceId,
        path: String,
    },
    Launch {
        id: DeviceId,
        target: String,
    },
    Reset {
        id: DeviceId,
        app: String,
    },
}

/// Result of a [`DeviceAction`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeviceResult {
    Devices {
        devices: Vec<Device>,
    },
    Done,
    Screenshot {
        width: u32,
        height: u32,
        jpeg: Vec<u8>,
    },
    Logs {
        text: String,
    },
    Ui {
        elements: Vec<Element>,
    },
}

impl DeviceResult {
    pub(crate) fn from_wire(reply: DeviceWireReply) -> Result<Self, String> {
        match reply {
            DeviceWireReply::Devices { devices } => Ok(Self::Devices { devices }),
            DeviceWireReply::Done {} => Ok(Self::Done),
            DeviceWireReply::Logs { text } => Ok(Self::Logs { text }),
            DeviceWireReply::Ui { elements } => Ok(Self::Ui { elements }),
            DeviceWireReply::Failed { reason } => Err(reason),
            other => Err(format!("unexpected device reply: {other:?}")),
        }
    }
}

/// Known `CompanionEvent` wire tag names accepted by event filters.
pub const EVENT_NAMES: &[&str] = &[
    "machine_changed",
    "machine_removed",
    "projects_changed",
    "sessions_snapshot",
    "session_changed",
    "session_settled",
    "session_removed",
    "alert_waiting",
];

/// Push events emitted by [`crate::Companion::subscribe`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum CompanionEvent {
    MachineChanged {
        machine: MachineInfo,
    },
    MachineRemoved {
        machine_id: EndpointId,
    },
    ProjectsChanged {
        projects: Vec<ProjectInfo>,
    },
    SessionsSnapshot {
        machine_id: EndpointId,
        machine_name: String,
        sessions: Vec<SessionSummary>,
    },
    SessionChanged {
        session: SessionSummary,
    },
    SessionSettled {
        session: SessionSummary,
    },
    SessionRemoved {
        machine_id: EndpointId,
        session_id: SessionId,
    },
    AlertWaiting {
        session: SessionSummary,
    },
}

impl CompanionEvent {
    /// Returns the wire tag name matching `#[serde(tag = "event", rename_all = "snake_case")]`.
    pub fn event_name(&self) -> &'static str {
        match self {
            Self::MachineChanged { .. } => "machine_changed",
            Self::MachineRemoved { .. } => "machine_removed",
            Self::ProjectsChanged { .. } => "projects_changed",
            Self::SessionsSnapshot { .. } => "sessions_snapshot",
            Self::SessionChanged { .. } => "session_changed",
            Self::SessionSettled { .. } => "session_settled",
            Self::SessionRemoved { .. } => "session_removed",
            Self::AlertWaiting { .. } => "alert_waiting",
        }
    }

    /// Returns the `(machine_id, machine_name)` associated with this event, if any.
    pub fn machine_ref(&self) -> (Option<EndpointId>, Option<&str>) {
        match self {
            Self::MachineChanged { machine } => (Some(machine.id), Some(machine.name.as_str())),
            Self::MachineRemoved { machine_id } => (Some(*machine_id), None),
            Self::ProjectsChanged { .. } => (None, None),
            Self::SessionsSnapshot {
                machine_id,
                machine_name,
                ..
            } => (Some(*machine_id), Some(machine_name.as_str())),
            Self::SessionChanged { session }
            | Self::SessionSettled { session }
            | Self::AlertWaiting { session } => (
                Some(session.machine_id),
                Some(session.machine_name.as_str()),
            ),
            Self::SessionRemoved { machine_id, .. } => (Some(*machine_id), None),
        }
    }
}

/// Sequenced event stored by the MCP event log and returned by `read_events` / `wait_for_event`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedEvent {
    pub seq: u64,
    pub ts_ms: u64,
    #[serde(flatten)]
    pub event: CompanionEvent,
}

/// Filter criteria for selecting companion events.
#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub machine_id: Option<EndpointId>,
    pub machine_name: Option<String>,
    pub session_ids: Vec<String>,
    pub events: Option<Vec<String>>,
}

impl EventFilter {
    /// Validates and normalizes a list of event tag names.
    pub fn validate_events(raw: Option<Vec<String>>) -> Result<Option<Vec<String>>, String> {
        let Some(names) = raw else {
            return Ok(None);
        };
        if names.is_empty() {
            return Ok(None);
        }
        let mut normalized = Vec::with_capacity(names.len());
        for name in names {
            let trimmed = name.trim().to_ascii_lowercase();
            if !EVENT_NAMES.contains(&trimmed.as_str()) {
                return Err(format!(
                    "unknown event type {name:?} (expected one of: {})",
                    EVENT_NAMES.join(", ")
                ));
            }
            if !normalized.contains(&trimmed) {
                normalized.push(trimmed);
            }
        }
        Ok(Some(normalized))
    }

    /// Returns whether `event` matches every active predicate in this filter.
    pub fn matches(&self, event: &CompanionEvent) -> bool {
        if let Some(allowed) = &self.events
            && !allowed.iter().any(|name| name == event.event_name())
        {
            return false;
        }

        if let Some(wanted) = self.machine_id {
            let (ev_id, _) = event.machine_ref();
            if ev_id != Some(wanted) {
                return false;
            }
        } else if let Some(wanted) = self.machine_name.as_deref() {
            let (_, ev_name) = event.machine_ref();
            if !ev_name.is_some_and(|got| got.eq_ignore_ascii_case(wanted)) {
                return false;
            }
        }

        if !self.session_ids.is_empty() {
            let matches_id = |id: &str| self.session_ids.iter().any(|wanted| wanted == id);
            let matched = match event {
                CompanionEvent::SessionChanged { session }
                | CompanionEvent::SessionSettled { session }
                | CompanionEvent::AlertWaiting { session } => matches_id(session.id.as_ref()),
                CompanionEvent::SessionRemoved { session_id, .. } => {
                    matches_id(session_id.as_ref())
                }
                CompanionEvent::SessionsSnapshot { sessions, .. } => sessions
                    .iter()
                    .any(|session| matches_id(session.id.as_ref())),
                _ => false,
            };
            if !matched {
                return false;
            }
        }

        true
    }
}

/// Paths for a companion's persistent identity and mesh state.
#[derive(Debug, Clone)]
pub struct CompanionPaths {
    pub root: PathBuf,
}

impl CompanionPaths {
    /// Default companion state directory (`<config_dir>/beep-companion`).
    pub fn default_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("beep-companion")
    }

    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn key_file(&self) -> PathBuf {
        self.root.join("key")
    }

    pub fn mesh_dir(&self) -> PathBuf {
        self.root.join("mesh")
    }

    pub fn blobs_dir(&self) -> PathBuf {
        self.root.join("blobs")
    }

    pub fn lock_file(&self) -> PathBuf {
        self.root.join("companion.lock")
    }
}

pub(crate) fn machines_of(mesh: &Mesh) -> Vec<MachineInfo> {
    let me = mesh.me();
    mesh.inventory()
        .into_iter()
        .map(|device| {
            let kind_label = Into::<&'static str>::into(&device);
            let status = match device {
                MeshDevice::Phone(status)
                | MeshDevice::Companion(status)
                | MeshDevice::Desktop(status)
                | MeshDevice::Node(status) => status,
            };
            let (kind, can_host) = if status.device.id == me {
                ("companion".to_owned(), false)
            } else {
                (kind_label.to_owned(), !mesh.is_observer(status.device.id))
            };
            MachineInfo {
                id: status.device.id,
                name: status.device.name,
                kind,
                online: status.online,
                can_host,
            }
        })
        .collect()
}

pub(crate) fn code_hosts_of(mesh: &Mesh) -> Vec<MachineInfo> {
    machines_of(mesh)
        .into_iter()
        .filter(|machine| machine.can_host)
        .collect()
}

pub(crate) fn projects_of(mesh: &Mesh) -> Vec<ProjectInfo> {
    let hosts = code_hosts_of(mesh);
    let mut names = BTreeMap::<String, Option<String>>::new();

    for (key, bytes) in mesh.scan("project/") {
        let MeshKey::Project(name) = key else {
            continue;
        };
        if let Some((project, machine)) = name.rsplit_once('/')
            && machine.parse::<EndpointId>().is_ok()
            && Place::from_bytes(&bytes).is_ok()
        {
            names.entry(project.to_owned()).or_insert(None);
        } else if let Ok(record) = ProjectRecord::from_bytes(&bytes) {
            names.insert(name, Some(record.url));
        }
    }

    for (key, bytes) in mesh.scan("sync/") {
        if let MeshKey::Sync(name) = key
            && SyncSpec::from_bytes(&bytes).is_ok()
        {
            names.entry(name).or_insert(None);
        }
    }

    names
        .into_iter()
        .map(|(name, url)| {
            let record = mesh
                .get(&MeshKey::Project(name.clone()))
                .and_then(|bytes| ProjectRecord::from_bytes(&bytes).ok());
            let checkouts = hosts
                .iter()
                .filter_map(|host| {
                    project_folder(mesh, &name, &host.id).map(|folder| ProjectCheckout {
                        machine_id: host.id,
                        machine_name: host.name.clone(),
                        online: host.online,
                        folder,
                    })
                })
                .collect();
            ProjectInfo {
                name,
                display_name: record.and_then(|item| item.display_name),
                url,
                checkouts,
            }
        })
        .collect()
}

fn project_folder(mesh: &Mesh, project: &str, machine: &EndpointId) -> Option<String> {
    mesh.get(&MeshKey::Sync(project.to_owned()))
        .and_then(|bytes| SyncSpec::from_bytes(&bytes).ok())
        .and_then(|mut spec| spec.folders.remove(machine))
        .filter(|folder| !folder.trim().is_empty())
        .or_else(|| {
            let bytes = mesh.get(&MeshKey::Project(format!("{project}/{machine}")))?;
            Place::from_bytes(&bytes)
                .ok()
                .map(|place| place.folder)
                .filter(|folder| !folder.trim().is_empty())
        })
}

pub(crate) fn slug_name(name: &str) -> String {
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
