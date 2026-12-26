//! Tauri-free Beep application controller backed by `beep-mesh`, `beep-fleet`, and `beep-node`.

#[cfg(feature = "desktop")]
use crate::voice::VoiceStatus;
use crate::{
    approvals::PendingQuestion,
    devices::{self, DeviceAction, DeviceKind, DeviceScreenFrame, DeviceSummary},
    dictation,
    diff::{DiffFile, DiffScope, WorktreeDiff},
    events::{AppEvent, SharedSink},
    git_diff, identity,
    notes::Notes,
    notices,
    paths::AppPaths,
    preview, project_index,
    state::{
        AppSnapshot, ChatEntry, ChatEntryKind, FileBrowserAction, ForgeNotice, FoundFolderSummary,
        ImageAttachment, MachineSummary, MeshBanner, ModelChoice, ModelNaming, ProjectGroupSummary,
        ProjectSummary, RemoteFileEntry, SendPromptRequest, SessionDetail, SessionImageState,
        SessionRow, StartSessionRequest, TerminalSummary, TimelineEntry, TodoItem, ToolStep,
        TranscriptLoad, UsageSnapshot, WorktreeSummary, deterministic_color_index,
    },
    status::{RowStatus, RowStatusFacts},
    transcript, usage,
    voice::VoiceState,
    worktree,
};
use anyhow::{Context, Result, anyhow, bail};
use beep_fleet::{
    Changed, Desk, GitKept, ImportJob, Machines, MeshState, Options as FleetOptions,
    Session as FleetSession,
};
#[cfg(feature = "desktop")]
use beep_mesh::{JOIN_ALPN, PEER_ALPN};
use beep_mesh::{
    Key, Mesh, RETRY,
    machine::{
        Host, NodeFile, NodeWork, WorkRead, WorkWrite, beep_session,
        listing::{self, Linked},
        open_agent, open_agent_staged, order, queued_instead, sessions,
        terminals::{self as mesh_terminals, Kept as KeptTerminal},
    },
};
use beep_projects::imports::found::MachineFound;
use beep_proto::node::{
    process::TaskId,
    terminal::{MAX_INPUT, Reply as TerminalReply, Request as TerminalRequest, Size},
};
use beep_proto::{
    AGENT_FILE_CHUNK, ApiKey, ListWorkTree, MAX_TREE_DEPTH, MachineSession, SessionId,
    TerminalState, Upload, check_agent_images,
    node::{
        agent::{
            CsvOp, CsvReply, DiffAsk, Effort, FileAction, ModelPick, RelPath, Request, SessionInfo,
            Status as NodeSessionStatus,
        },
        mesh_state::{StateValue, SyncSpec, TerminalRecord},
        process::{Task as NodeProcessTask, TaskState},
        status::{PROTOCOL as STATUS_PROTOCOL, Report as StatusReport},
    },
    port::bind_endpoint,
    watched,
};
use iroh::{EndpointId, protocol::Router};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Deref,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, Semaphore, broadcast, mpsc, oneshot, watch},
    task::{AbortHandle, JoinHandle, JoinSet},
    time::{sleep, timeout},
};
use uuid::Uuid;

/// The start of the id a session has until its machine gave it one.
const PENDING_ID: &str = "pending-";

mod credentials;
#[cfg(feature = "desktop")]
mod forwards;
mod history;
pub use credentials::SavedCredential;
pub use history::{
    HistoryRequest, MachineFailure, MachinePage, MachineProblem, ProjectHistory, SearchReply,
    SessionHit, SessionSearch, problem_line,
};
pub use project_skills::ProjectLibraries;
pub use routines::{MachineRoutines, ProjectRoutine, RoutineWatch};
mod live;
mod notes;
mod project_skills;
mod routines;
mod steers;
#[cfg(feature = "desktop")]
mod updates;
#[cfg(feature = "desktop")]
mod watch_notes;
pub use live::SideChat;
use live::{follow_open, follow_sessions, follow_side};

/// Shared handle held by GPUI, SwiftUI, or Compose views.
pub type ControllerHandle = Arc<AppController>;

#[derive(Default)]
pub struct TimelineHistory {
    pub revision: u64,
    pub turns: HashMap<String, HashMap<String, Vec<beep_proto::node::agent::TimelineTurn>>>,
}

#[derive(Default)]
pub struct DesktopSettings {
    pub models: HashMap<String, String>,
    pub libraries: Vec<(String, usize)>,
    pub named_accounts: HashMap<String, usize>,
    pub provider_sort: Option<String>,
    pub quantizations: Vec<String>,
    pub flsh_zdr: Option<bool>,
    pub language: Option<String>,
    pub mistral: bool,
    pub skill_sync: bool,
    pub instructions: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingTarget {
    Phone,
    Desktop,
    Node,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectSource {
    Clone,
    Create,
    Checkout,
}

#[derive(Clone, Debug)]
pub enum SessionMoveAction {
    Start(String),
    Status,
    Cancel,
}

pub struct SessionMoveStatus {
    pub message: String,
    pub can_cancel: bool,
    pub destination: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadDestination {
    Temporary,
    SessionFolder,
}

pub enum AttachmentUpload {
    Progress { done: u64, total: u64 },
    Complete(String),
    Failed(String),
}

pub enum GitQuery {
    History {
        revision: Option<crate::CommitId>,
        offset: u32,
        search: String,
    },
    Patch(crate::CommitId),
}

pub enum GitResult {
    History(crate::History),
    Patch(WorktreeDiff),
}

pub enum SharedChange {
    DefaultModel {
        agent: String,
        model: Option<crate::ModelId>,
    },
    Routing {
        sort: Option<crate::FlshSort>,
        precisions: Vec<crate::FlshQuantization>,
    },
    AddLibrary(String),
    UpdateLibrary(String),
    GlobalSkills {
        name: String,
        all: bool,
    },
    SelectSkill {
        name: String,
        skill: String,
        enabled: bool,
    },
    RemoveLibrary(String),
}

pub enum RemoteOperation {
    List,
    Save(beep_fleet::SaveRemoteRequest),
    Remove(String),
}
pub enum RemoteReply {
    List(beep_fleet::ProjectRemotes),
    Changed(beep_fleet::SaveRemoteResult),
}
pub enum DesktopSetting {
    Language(Option<String>),
    FlshZdr(bool),
    SkillSync(bool),
}

pub struct ProjectIndexSnapshot {
    pub project_groups: Vec<ProjectGroupSummary>,
    pub found_folders: Vec<FoundFolderSummary>,
}

const MACHINE_READ_LIMIT: Duration = Duration::from_secs(6);
const DIFF_READ_LIMIT: Duration = Duration::from_secs(20);
const ORDER_WAIT: Duration = Duration::from_secs(10);
const MODEL_READ_LIMIT: Duration = Duration::from_secs(8);
const MAX_TRANSCRIPT_ENTRIES: u32 = 200;
const MAX_REMOTE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const REMOTE_WRITE_CHUNK_BYTES: usize = 256 * 1024;
const LIST_CONCURRENCY: usize = 4;
const MODEL_AGENTS: [&str; 5] = ["claude", "codex", "flsh", "pi", "opencode"];
const UI_STARTUP_CACHE_FILE: &str = "ui-cache.msgpack";
const MAX_SESSION_IMAGE_CACHE_ENTRIES: usize = 256;

#[derive(Debug, Clone)]
enum CachedImageEntry {
    Thumb(Arc<[u8]>),
    Full { thumb: Arc<[u8]>, full: Arc<[u8]> },
    Missing,
}

#[derive(Default)]
struct SessionImageCache {
    entries: HashMap<(String, String), CachedImageEntry>,
    order: VecDeque<(String, String)>,
    in_flight: HashSet<(String, String, bool)>,
    connectivity_generation: u64,
}

impl SessionImageCache {
    fn clear_missing(&mut self) {
        self.entries
            .retain(|_, entry| !matches!(entry, CachedImageEntry::Missing));
        self.order.retain(|key| self.entries.contains_key(key));
        self.connectivity_generation = self.connectivity_generation.wrapping_add(1);
    }

    fn put_entry(&mut self, cache_key: (String, String), entry: CachedImageEntry) {
        if self.entries.contains_key(&cache_key) {
            if let Some(pos) = self.order.iter().position(|k| k == &cache_key) {
                self.order.remove(pos);
            }
        } else {
            while self.entries.len() >= MAX_SESSION_IMAGE_CACHE_ENTRIES {
                let Some(oldest) = self.order.pop_front() else {
                    break;
                };
                self.entries.remove(&oldest);
            }
        }
        self.order.push_back(cache_key.clone());
        self.entries.insert(cache_key, entry);
    }

    fn insert_full_bytes(&mut self, session_id: &str, key: &str, bytes: Arc<[u8]>) {
        let pair = (session_id.to_owned(), key.to_owned());
        self.in_flight
            .remove(&(session_id.to_owned(), key.to_owned(), false));
        self.in_flight
            .remove(&(session_id.to_owned(), key.to_owned(), true));
        let thumb = match self.entries.get(&pair) {
            Some(CachedImageEntry::Thumb(existing)) => Arc::clone(existing),
            Some(CachedImageEntry::Full { thumb, .. }) => Arc::clone(thumb),
            _ => Arc::clone(&bytes),
        };
        self.put_entry(pair, CachedImageEntry::Full { thumb, full: bytes });
    }

    fn insert_thumb_bytes(&mut self, session_id: &str, key: &str, bytes: Arc<[u8]>) {
        let pair = (session_id.to_owned(), key.to_owned());
        self.in_flight
            .remove(&(session_id.to_owned(), key.to_owned(), false));
        if matches!(self.entries.get(&pair), Some(CachedImageEntry::Full { .. })) {
            return;
        }
        self.put_entry(pair, CachedImageEntry::Thumb(bytes));
    }

    fn insert_missing(&mut self, session_id: &str, key: &str, full_resolution: bool) {
        let pair = (session_id.to_owned(), key.to_owned());
        self.in_flight
            .remove(&(session_id.to_owned(), key.to_owned(), full_resolution));
        if full_resolution {
            self.in_flight
                .remove(&(session_id.to_owned(), key.to_owned(), false));
        }
        let has_loaded = matches!(
            self.entries.get(&pair),
            Some(CachedImageEntry::Thumb(_) | CachedImageEntry::Full { .. })
        ) || (!session_id.is_empty()
            && matches!(
                self.entries.get(&(String::new(), key.to_owned())),
                Some(CachedImageEntry::Thumb(_) | CachedImageEntry::Full { .. })
            ));
        if !has_loaded {
            self.put_entry(pair, CachedImageEntry::Missing);
        }
    }

    fn state(&self, session_id: &str, key: &str) -> SessionImageState {
        let pair = (session_id.to_owned(), key.to_owned());
        match self.entries.get(&pair) {
            Some(CachedImageEntry::Thumb(bytes) | CachedImageEntry::Full { thumb: bytes, .. }) => {
                return SessionImageState::Loaded(Arc::clone(bytes));
            }
            Some(CachedImageEntry::Missing) => {
                if !session_id.is_empty()
                    && let Some(
                        CachedImageEntry::Thumb(bytes)
                        | CachedImageEntry::Full { thumb: bytes, .. },
                    ) = self.entries.get(&(String::new(), key.to_owned()))
                {
                    return SessionImageState::Loaded(Arc::clone(bytes));
                }
                return SessionImageState::Missing;
            }
            None => {
                if !session_id.is_empty()
                    && let Some(
                        CachedImageEntry::Thumb(bytes)
                        | CachedImageEntry::Full { thumb: bytes, .. },
                    ) = self.entries.get(&(String::new(), key.to_owned()))
                {
                    return SessionImageState::Loaded(Arc::clone(bytes));
                }
            }
        }

        if self
            .in_flight
            .contains(&(session_id.to_owned(), key.to_owned(), false))
            || self
                .in_flight
                .contains(&(session_id.to_owned(), key.to_owned(), true))
        {
            SessionImageState::Loading
        } else {
            SessionImageState::NotRequested
        }
    }

    fn full_bytes(&self, session_id: &str, key: &str) -> Option<Arc<[u8]>> {
        if let Some(CachedImageEntry::Full { full, .. }) =
            self.entries.get(&(session_id.to_owned(), key.to_owned()))
        {
            return Some(Arc::clone(full));
        }
        if !session_id.is_empty()
            && let Some(CachedImageEntry::Full { full, .. }) =
                self.entries.get(&(String::new(), key.to_owned()))
        {
            return Some(Arc::clone(full));
        }
        None
    }

    fn begin_request(&mut self, session_id: &str, key: &str, full_resolution: bool) -> bool {
        if key.trim().is_empty() {
            return false;
        }
        let pair = (session_id.to_owned(), key.to_owned());
        match self.entries.get(&pair) {
            Some(CachedImageEntry::Missing | CachedImageEntry::Full { .. }) => return false,
            Some(CachedImageEntry::Thumb(_)) if !full_resolution => return false,
            Some(CachedImageEntry::Thumb(_)) | None => {}
        }

        if !session_id.is_empty() {
            match self.entries.get(&(String::new(), key.to_owned())) {
                Some(CachedImageEntry::Full { .. }) => return false,
                Some(CachedImageEntry::Thumb(_)) if !full_resolution => return false,
                _ => {}
            }
        }

        if full_resolution {
            if self
                .in_flight
                .contains(&(session_id.to_owned(), key.to_owned(), true))
            {
                return false;
            }
        } else if self
            .in_flight
            .contains(&(session_id.to_owned(), key.to_owned(), false))
            || self
                .in_flight
                .contains(&(session_id.to_owned(), key.to_owned(), true))
        {
            return false;
        }

        self.in_flight
            .insert((session_id.to_owned(), key.to_owned(), full_resolution));
        true
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct UiStartupCache {
    #[serde(default)]
    machines: Vec<MachineSummary>,
    #[serde(default)]
    projects: Vec<ProjectSummary>,
    #[serde(default)]
    sessions: Vec<SessionRow>,
}

/// Replicated pinned-project record (`pin/<project>`), matching `beep_fleet::records::PinRecord`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MeshPinRecord {
    #[serde(default)]
    at_ms: u64,
}

impl StateValue for MeshPinRecord {}

type PreviewTranscriptMap = HashMap<(String, String), (Vec<ChatEntry>, Vec<TodoItem>)>;

/// Keep only a small recent tail for instant display while the host refreshes it.
/// Never cache controls, pending approvals, or the user's queued prompts here.
#[derive(Default)]
struct RecentChats(VecDeque<CachedTail>);

struct CachedTail {
    machine: String,
    session: String,
    entries: Vec<ChatEntry>,
}

impl RecentChats {
    fn remember(&mut self, detail: &SessionDetail) {
        const MAX_CHATS: usize = 12;
        const MAX_ENTRIES: usize = 36;
        const MAX_BYTES: usize = 512 * 1024;
        if detail.entries.is_empty() || detail.row.id.starts_with(PENDING_ID) {
            return;
        }
        let mut remaining = MAX_BYTES;
        let mut start = detail.entries.len();
        for entry in detail.entries.iter().rev().take(MAX_ENTRIES) {
            let mut size = entry.id.len() + entry.markdown.len() + size_of::<ChatEntry>();
            if let ChatEntryKind::Assistant { tools, .. } = &entry.kind {
                for step in tools {
                    size += size_of::<ToolStep>()
                        + step.id.len()
                        + step.label.len()
                        + step.detail.as_ref().map_or(0, String::len);
                }
            }
            let Some(left) = remaining.checked_sub(size) else {
                break;
            };
            remaining = left;
            start -= 1;
        }
        let row = &detail.row;
        self.take(&row.machine_id, &row.id);
        if start == detail.entries.len() {
            return;
        }
        self.0.push_front(CachedTail {
            machine: row.machine_id.clone(),
            session: row.id.clone(),
            entries: detail.entries[start..].to_vec(),
        });
        self.0.truncate(MAX_CHATS);
    }

    fn take(&mut self, machine: &str, session: &str) -> Option<Vec<ChatEntry>> {
        let index = self
            .0
            .iter()
            .position(|tail| tail.machine == machine && tail.session == session)?;
        self.0.remove(index).map(|tail| tail.entries)
    }
}

#[derive(Default)]
struct Snapshot {
    banner: MeshBanner,
    machines: Arc<[MachineSummary]>,
    projects: Arc<[ProjectSummary]>,
    project_groups: Vec<ProjectGroupSummary>,
    found_folders: Vec<FoundFolderSummary>,
    found_checkouts: HashMap<EndpointId, MachineFound>,
    /// `(project_id, machine_id, folder)` places learned from the mesh.
    project_places: Vec<(String, String, String)>,
    sessions: Arc<[SessionRow]>,
    open_session: Option<Arc<SessionDetail>>,
    recent_chats: RecentChats,
    open_diff: Option<Arc<WorktreeDiff>>,
    diff_scope: DiffScope,
    open_files: Vec<RemoteFileEntry>,
    open_files_root: Option<PathBuf>,
    manual_worktrees: HashMap<(String, String), PathBuf>,
    models: Arc<[ModelChoice]>,
    model_naming: Arc<HashMap<String, ModelNaming>>,
    usage: Arc<UsageSnapshot>,
    git_notices: Vec<ForgeNotice>,
    forge_notices: Arc<[ForgeNotice]>,
    git_kept: Option<GitKept>,
    terminals: Arc<[TerminalSummary]>,
    timeline: Arc<[TimelineEntry]>,
    preview_transcripts: PreviewTranscriptMap,
    pending_questions: HashMap<(String, String), PendingQuestion>,
    queued_messages: HashMap<(String, String), Vec<String>>,
    devices: Vec<DeviceSummary>,
    last_device_frames: HashMap<String, (u32, u32)>,
    voice: VoiceState,
    #[cfg(feature = "desktop")]
    dictation: Option<RunningDictation>,
    #[cfg(feature = "desktop")]
    voice_events: Option<VecDeque<VoiceState>>,
}

impl Snapshot {
    fn copy_catalog(&mut self, source: &Self, event: Option<&AppEvent>) {
        if matches!(event, None | Some(AppEvent::MeshStatusChanged(_))) {
            self.banner = source.banner.clone();
        }
        if matches!(event, None | Some(AppEvent::MachinesChanged)) {
            self.machines = source.machines.clone();
        }
        if matches!(event, None | Some(AppEvent::ProjectsChanged)) {
            self.projects = source.projects.clone();
            self.project_groups.clone_from(&source.project_groups);
            self.project_places.clone_from(&source.project_places);
            self.found_folders.clone_from(&source.found_folders);
            self.found_checkouts.clone_from(&source.found_checkouts);
        }
        if matches!(event, None | Some(AppEvent::SessionsChanged)) {
            self.sessions = source.sessions.clone();
            self.timeline = source.timeline.clone();
            self.queued_messages.clone_from(&source.queued_messages);
            self.pending_questions.clone_from(&source.pending_questions);
            if let Some(detail) = &mut self.open_session
                && let Some(row) = self
                    .sessions
                    .iter()
                    .find(|row| row.machine_id == detail.row.machine_id && row.id == detail.row.id)
                && detail.row != *row
            {
                Arc::make_mut(detail).row = row.clone();
            }
        }
        if matches!(
            event,
            None | Some(
                AppEvent::SettingsChanged | AppEvent::SessionsChanged | AppEvent::MachinesChanged
            )
        ) {
            self.models = source.models.clone();
            self.model_naming = source.model_naming.clone();
        }
        if matches!(event, None | Some(AppEvent::NoticesChanged)) {
            self.git_notices.clone_from(&source.git_notices);
            self.forge_notices = source.forge_notices.clone();
            self.git_kept.clone_from(&source.git_kept);
        }
        if matches!(event, None | Some(AppEvent::UsageChanged)) {
            self.usage = source.usage.clone();
        }
        if matches!(event, None | Some(AppEvent::TerminalsChanged)) {
            self.terminals = source.terminals.clone();
        }
        #[cfg(feature = "desktop")]
        if matches!(event, None | Some(AppEvent::DevicesChanged)) {
            self.devices.clone_from(&source.devices);
        }
    }

    fn session_row(&self, machine: &str, session: &str) -> Option<&SessionRow> {
        let matches = |row: &SessionRow| row.machine_id == machine && row.id == session;
        self.open_session
            .as_ref()
            .map(|open| &open.row)
            .filter(|row| matches(row))
            .or_else(|| self.sessions.iter().find(|row| matches(row)))
    }

    /// Recomputes merged `forge_notices` (including live `NeedsYou` session approvals) and
    /// `timeline`, returning `(notices_changed, timeline_changed)`.
    fn recompute_derived_raw(&mut self, now_ms: i64) -> (bool, bool) {
        let next_notices = notices::merge_forge_notices(
            &self.git_notices,
            &self.sessions,
            &self.pending_questions,
            &self.projects,
        );
        let notices_changed = self.forge_notices.as_ref() != next_notices.as_slice();
        if notices_changed {
            self.forge_notices = Arc::from(next_notices);
        }
        let next_timeline =
            notices::build_timeline(&self.sessions, &self.git_notices, &self.projects, now_ms);
        let timeline_changed = self.timeline.as_ref() != next_timeline.as_slice();
        if timeline_changed {
            self.timeline = Arc::from(next_timeline);
        }
        (notices_changed, timeline_changed)
    }
}

/// Write guard over [`Snapshot`] that updates `Arc` fields and bumps monotonic revision counters
/// before releasing the underlying `RwLockWriteGuard`.
struct SnapshotGuard<'a> {
    guard: RwLockWriteGuard<'a, Snapshot>,
    inner: &'a Inner,
    diff_dirty: bool,
    session_dirty: bool,
    snapshot_dirty: bool,
}

impl Deref for SnapshotGuard<'_> {
    type Target = Snapshot;

    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl Drop for SnapshotGuard<'_> {
    fn drop(&mut self) {
        if self.diff_dirty {
            self.inner.diff_rev.fetch_add(1, Ordering::AcqRel);
        }
        if self.session_dirty {
            self.inner.session_rev.fetch_add(1, Ordering::AcqRel);
        }
        if self.snapshot_dirty {
            self.inner.snapshot_rev.fetch_add(1, Ordering::AcqRel);
        }
    }
}

impl SnapshotGuard<'_> {
    fn set_open_diff(&mut self, diff: Option<WorktreeDiff>) {
        match diff {
            Some(diff) => {
                self.guard.open_diff = Some(Arc::new(diff));
                self.diff_dirty = true;
            }
            None => {
                if self.guard.open_diff.take().is_some() {
                    self.diff_dirty = true;
                }
            }
        }
    }

    fn set_diff_scope(&mut self, scope: DiffScope) {
        if self.guard.diff_scope != scope {
            self.guard.diff_scope = scope;
            self.diff_dirty = true;
        }
    }

    fn set_diff_loading(&mut self, loading: bool) {
        if self.inner.diff_loading.swap(loading, Ordering::AcqRel) != loading {
            self.diff_dirty = true;
        }
    }

    fn bump_diff_revision(&mut self) {
        self.diff_dirty = true;
    }

    fn update_open_diff_file(&mut self, file_path: &str, loaded: Option<DiffFile>) -> bool {
        let Some(ref mut diff_arc) = self.guard.open_diff else {
            return false;
        };
        if !diff_arc.files.iter().any(|f| f.path == file_path) {
            return false;
        }
        let diff = Arc::make_mut(diff_arc);
        let Some(target) = diff.files.iter_mut().find(|f| f.path == file_path) else {
            return false;
        };
        if let Some(loaded_file) = loaded {
            target.lines = loaded_file.lines;
            if target.additions == 0 && loaded_file.additions > 0 {
                target.additions = loaded_file.additions;
            }
            if target.deletions == 0 && loaded_file.deletions > 0 {
                target.deletions = loaded_file.deletions;
            }
        }
        target.left_out_reason = None;
        self.diff_dirty = true;
        true
    }

    fn set_open_session(&mut self, session: Option<SessionDetail>) {
        match (&self.guard.open_session, session) {
            (None, None) => {}
            (_, next) => {
                self.guard.open_session = next.map(Arc::new);
                self.session_dirty = true;
            }
        }
    }

    fn update_open_session_if(
        &mut self,
        pred: impl FnOnce(&SessionDetail) -> bool,
        mutate: impl FnOnce(&mut SessionDetail),
    ) -> bool {
        let matches = self.guard.open_session.as_deref().is_some_and(pred);
        if matches && let Some(arc) = self.guard.open_session.as_mut() {
            mutate(Arc::make_mut(arc));
            self.session_dirty = true;
            true
        } else {
            false
        }
    }

    fn set_machines(&mut self, next: Vec<MachineSummary>) -> bool {
        if self.guard.machines.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.machines = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    fn mutate_machines(&mut self, mutate: impl FnOnce(&mut Vec<MachineSummary>) -> bool) -> bool {
        let mut items = self.guard.machines.to_vec();
        if mutate(&mut items) {
            self.guard.machines = Arc::from(items);
            self.snapshot_dirty = true;
            true
        } else {
            false
        }
    }

    fn set_projects(&mut self, next: Vec<ProjectSummary>) -> bool {
        if self.guard.projects.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.projects = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    fn set_project_groups(&mut self, next: Vec<ProjectGroupSummary>) -> bool {
        if self.guard.project_groups == next {
            return false;
        }
        self.guard.project_groups = next;
        self.snapshot_dirty = true;
        true
    }

    fn sync_found_folders(&mut self, core: &LiveCore) -> bool {
        let next: Vec<_> = grouped_found(core, &self.found_checkouts)
            .into_iter()
            .map(project_index::found_summary)
            .collect();
        if self.guard.found_folders == next {
            return false;
        }
        self.guard.found_folders = next;
        self.snapshot_dirty = true;
        true
    }

    fn mutate_projects(&mut self, mutate: impl FnOnce(&mut Vec<ProjectSummary>) -> bool) -> bool {
        let mut items = self.guard.projects.to_vec();
        if mutate(&mut items) {
            self.guard.projects = Arc::from(items);
            self.snapshot_dirty = true;
            true
        } else {
            false
        }
    }

    fn set_sessions(&mut self, next: Vec<SessionRow>) -> bool {
        if self.guard.sessions.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.sessions = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    fn mutate_sessions(&mut self, mutate: impl FnOnce(&mut Vec<SessionRow>) -> bool) -> bool {
        let mut items = self.guard.sessions.to_vec();
        if mutate(&mut items) {
            self.guard.sessions = Arc::from(items);
            self.snapshot_dirty = true;
            true
        } else {
            false
        }
    }

    fn set_session_model(&mut self, machine: &str, session: &str, model: Option<String>) {
        self.update_open_session_if(
            |open| open.row.machine_id == machine && open.row.id == session,
            |open| open.row.model = model.clone(),
        );
        self.mutate_sessions(|rows| {
            let Some(row) = rows
                .iter_mut()
                .find(|row| row.machine_id == machine && row.id == session)
            else {
                return false;
            };
            row.model = model;
            true
        });
    }

    fn touch_session_config(&mut self, machine: &str, session: &str) {
        self.snapshot_dirty = true;
        if self
            .guard
            .open_session
            .as_ref()
            .is_some_and(|open| open.row.machine_id == machine && open.row.id == session)
        {
            self.session_dirty = true;
        }
    }

    fn set_models(&mut self, next: Vec<ModelChoice>) -> bool {
        if self.guard.models.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.models = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    fn set_model_naming(&mut self, agent: &str, naming: ModelNaming) -> bool {
        if self.guard.model_naming.get(agent) == Some(&naming) {
            false
        } else {
            Arc::make_mut(&mut self.guard.model_naming).insert(agent.to_owned(), naming);
            self.snapshot_dirty = true;
            true
        }
    }

    fn set_usage(&mut self, next: UsageSnapshot) -> bool {
        if *self.guard.usage == next {
            false
        } else {
            self.guard.usage = Arc::new(next);
            self.snapshot_dirty = true;
            true
        }
    }

    fn set_terminals(&mut self, next: Vec<TerminalSummary>) -> bool {
        if self.guard.terminals.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.terminals = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    fn recompute_derived(&mut self, now_ms: i64) -> bool {
        let (notices_changed, timeline_changed) = self.guard.recompute_derived_raw(now_ms);
        if notices_changed || timeline_changed {
            self.snapshot_dirty = true;
        }
        notices_changed
    }

    fn set_banner(&mut self, banner: MeshBanner) -> bool {
        if self.guard.banner == banner {
            false
        } else {
            self.guard.banner = banner;
            true
        }
    }

    fn set_project_places(&mut self, places: Vec<(String, String, String)>) -> bool {
        if self.guard.project_places == places {
            false
        } else {
            self.guard.project_places = places;
            true
        }
    }

    fn set_open_files(&mut self, root: Option<PathBuf>, files: Vec<RemoteFileEntry>) {
        self.guard.open_files_root = root;
        self.guard.open_files = files;
    }

    fn clear_open_files(&mut self) {
        self.guard.open_files.clear();
        self.guard.open_files_root = None;
    }

    fn manual_worktrees_mut(&mut self) -> &mut HashMap<(String, String), PathBuf> {
        &mut self.guard.manual_worktrees
    }

    fn set_git_notices(&mut self, notices: Vec<ForgeNotice>, kept: Option<GitKept>) {
        if let Some(saved_kept) = kept {
            self.guard.git_kept = Some(saved_kept);
        }
        self.guard.git_notices = notices;
    }

    fn preview_transcripts_mut(&mut self) -> &mut PreviewTranscriptMap {
        &mut self.guard.preview_transcripts
    }

    fn pending_questions_mut(&mut self) -> &mut HashMap<(String, String), PendingQuestion> {
        &mut self.guard.pending_questions
    }

    fn queued_messages_mut(&mut self) -> &mut HashMap<(String, String), Vec<String>> {
        &mut self.guard.queued_messages
    }

    fn set_devices(&mut self, next: Vec<DeviceSummary>) {
        self.guard.devices = next;
    }

    fn devices_mut(&mut self) -> &mut Vec<DeviceSummary> {
        &mut self.guard.devices
    }

    fn last_device_frames_mut(&mut self) -> &mut HashMap<String, (u32, u32)> {
        &mut self.guard.last_device_frames
    }

    fn voice_mut(&mut self) -> &mut VoiceState {
        &mut self.guard.voice
    }

    fn queue_voice_changed(&mut self) -> bool {
        #[cfg(feature = "desktop")]
        {
            let state = self.guard.voice.clone();
            if let Some(queue) = self.guard.voice_events.as_mut() {
                queue.push_back(state);
                return false;
            }
            self.guard.voice_events = Some(VecDeque::from([state]));
            true
        }
        #[cfg(not(feature = "desktop"))]
        false
    }
}

/// Live mesh/node handles held once background boot completes.
struct LiveCore {
    #[cfg(feature = "desktop")]
    endpoint: iroh::Endpoint,
    me: EndpointId,
    machine_name: String,
    machines: Arc<Machines>,
    mesh: Mesh,
    fleet_session: Arc<FleetSession>,
    desk: Desk,
    _usage_active: watch::Sender<bool>,
    #[cfg(feature = "desktop")]
    nodes: updates::Nodes,
    refresh_usage: Notify,
    refresh_found: Notify,
    /// Has the session lists read and shown again: a title changed, a project moved or an order
    /// was refused.
    relist: watch::Sender<u64>,
    /// A machine took an order. Only one that cannot push its sessions has to be asked again.
    ordered: watch::Sender<u64>,
    /// Messages on their way to their machine, by session. Their sessions show as working.
    sending: Mutex<HashMap<(String, String), usize>>,
    #[cfg(feature = "desktop")]
    forwards: forwards::Forwards,
    _router: Option<Router>,
    #[cfg(feature = "desktop")]
    _local_peers: Option<beep_node::link::peers::Peers>,
}

impl LiveCore {
    fn host_of(&self, machine: EndpointId) -> Host {
        Host {
            id: machine.to_string(),
            name: self.machines.name_of(machine),
        }
    }

    fn relist(&self) {
        self.relist
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    fn ordered(&self) {
        self.ordered
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    /// Whether a message or an answer to the session is on its way.
    fn is_sending(&self, machine_id: &str, session_id: &str) -> bool {
        self.sending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&(machine_id.to_owned(), session_id.to_owned()))
    }

    /// Shows `row` as working while a message to it is on its way, which its machine cannot
    /// know yet.
    fn show_sending(&self, row: &mut SessionRow) {
        if self.is_sending(&row.machine_id, &row.id) {
            row.status = RowStatus::Working;
            row.is_running = true;
            row.is_idle = false;
        }
    }

    fn send_to(self: &Arc<Self>, machine_id: &str, session_id: &str) -> Sending {
        let key = (machine_id.to_owned(), session_id.to_owned());
        *self
            .sending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.clone())
            .or_default() += 1;

        Sending {
            core: Arc::clone(self),
            key,
        }
    }
}

/// A message on its way, until its machine took or refused it.
struct Sending {
    core: Arc<LiveCore>,
    key: (String, String),
}

impl Drop for Sending {
    fn drop(&mut self) {
        let mut sending = self
            .core
            .sending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = sending.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                sending.remove(&self.key);
            }
        }
    }
}

/// Shared interior referenced by background tasks so dropping `AppController` cleanly aborts
/// every task without reference cycles.
#[cfg(feature = "desktop")]
struct SetupChoice {
    invite: Option<beep_mesh::Invitation>,
    reply: oneshot::Sender<Result<()>>,
}

type EffortKey = (String, String);

#[derive(Default)]
struct ThinkingPreferences {
    selected: RwLock<HashMap<EffortKey, String>>,
    saved: Mutex<HashMap<EffortKey, String>>,
}

impl ThinkingPreferences {
    fn load(paths: &AppPaths) -> Self {
        let saved = std::fs::read(paths.root().join("thinking.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<(EffortKey, String)>>(&bytes).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, level)| parse_effort(Some(level)).is_some())
            .collect::<HashMap<_, _>>();
        Self {
            selected: RwLock::new(saved.clone()),
            saved: Mutex::new(saved),
        }
    }
}

struct Following {
    machine_id: String,
    session_id: String,
    task: AbortHandle,
}

/// What the windows of one app share.
struct Shared {
    steers: Arc<Mutex<steers::Steers>>,
    effort: Arc<ThinkingPreferences>,
    notes: Arc<Notes>,
    #[cfg(feature = "desktop")]
    updates: updates::SharedPrefs,
}

struct Inner {
    #[cfg(feature = "desktop")]
    setup: Mutex<Option<oneshot::Sender<SetupChoice>>>,
    paths: AppPaths,
    sink: SharedSink,
    runtime: tokio::runtime::Handle,
    snapshot: RwLock<Snapshot>,
    effort: Arc<ThinkingPreferences>,
    /// The bell's notes, one list for every window.
    notes: Arc<Notes>,
    /// The update settings, one for every window.
    #[cfg(feature = "desktop")]
    updates: updates::SharedPrefs,
    /// Names this window to `notes`.
    window: Uuid,
    fast: RwLock<HashMap<(String, String), bool>>,
    session_images: Mutex<SessionImageCache>,
    core: Arc<RwLock<Option<Arc<LiveCore>>>>,
    tasks: Mutex<Vec<AbortHandle>>,
    prewarm: Mutex<Option<AbortHandle>>,
    /// The follow of the open conversation.
    following: Mutex<Option<Following>>,
    /// The steers the windows of this app sent.
    steers: Arc<Mutex<steers::Steers>>,
    history: RwLock<Arc<TimelineHistory>>,
    history_request: Mutex<Option<AbortHandle>>,
    diff_seq: AtomicU64,
    files_seq: AtomicU64,
    diff_loading: AtomicBool,
    diff_rev: AtomicU64,
    session_rev: AtomicU64,
    snapshot_rev: AtomicU64,
    ui_cache_dirty: AtomicBool,
    ui_cache_saving: AtomicBool,
    offline_preview: bool,
    /// The task session lookups under way, by project and title.
    task_lookups: Mutex<HashSet<(String, String)>>,
    /// The sessions opened from history or search, by machine and session.
    adopted: Mutex<HashMap<(String, String), SessionRow>>,
}

/// Owns the Beep mesh/node runtime and pushes updates through `UiSink`.
pub struct AppController {
    inner: Arc<Inner>,
}

impl Drop for AppController {
    fn drop(&mut self) {
        self.inner.cancel_prewarm();
        self.inner.notes.show(self.inner.window, None);
        #[cfg(feature = "desktop")]
        if let Some(running) = self.inner.write_snapshot().guard.dictation.take() {
            running.task.abort();
        }
        let mut tasks = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for handle in tasks.drain(..) {
            handle.abort();
        }
    }
}

impl AppController {
    /// Each workspace owns its selection, transcript, file pane and tasks. Only the
    /// original controller boots the node and subscribes to mesh updates.
    pub fn new_window(&self, sink: SharedSink) -> ControllerHandle {
        let parent = &self.inner;
        let mut snapshot = Snapshot::default();
        {
            let from = parent.read_snapshot();
            snapshot.voice = VoiceState::for_data_root(parent.paths.root());
            snapshot
                .preview_transcripts
                .clone_from(&from.preview_transcripts);
            snapshot.copy_catalog(&from, None);
        }
        let inner = Inner::new(
            parent.paths.clone(),
            sink,
            parent.runtime.clone(),
            snapshot,
            parent.offline_preview,
            parent.core.clone(),
            Some(Shared {
                steers: parent.steers.clone(),
                effort: parent.effort.clone(),
                notes: parent.notes.clone(),
                #[cfg(feature = "desktop")]
                updates: parent.updates.clone(),
            }),
        );
        Arc::new(Self { inner })
    }

    /// Called by the desktop event dispatcher, serially, before waking a sibling window.
    pub fn receive_window_event(&self, source: &Self, event: &AppEvent) -> bool {
        if std::ptr::eq(self, source) {
            return true;
        }
        #[cfg(feature = "desktop")]
        let devices = matches!(event, AppEvent::DevicesChanged);
        #[cfg(not(feature = "desktop"))]
        let devices = false;
        if !devices
            && !matches!(
                event,
                AppEvent::ProjectsChanged
                    | AppEvent::MachinesChanged
                    | AppEvent::MeshStatusChanged(_)
                    | AppEvent::SessionsChanged
                    | AppEvent::NoticesChanged
                    | AppEvent::NotesChanged
                    | AppEvent::SettingsChanged
                    | AppEvent::TerminalsChanged
                    | AppEvent::UsageChanged
            )
        {
            return false;
        }
        let mut patch = Snapshot::default();
        patch.copy_catalog(&source.inner.read_snapshot(), Some(event));
        let mut target = self.inner.write_snapshot();
        target.guard.copy_catalog(&patch, Some(event));
        target.snapshot_dirty = true;
        drop(target);
        if matches!(event, AppEvent::SessionsChanged) {
            self.inner.follow_if_running();
        }
        true
    }

    /// Starts the controller against Beep's real mesh and optional local desktop node.
    ///
    /// Returns immediately so frame 1 is never blocked on disk I/O, socket binding, or network
    /// handshakes; background boot emits `AppEvent` notifications as state becomes available.
    pub fn start(
        paths: AppPaths,
        sink: SharedSink,
        runtime: tokio::runtime::Handle,
    ) -> Result<ControllerHandle> {
        let voice = VoiceState::for_data_root(paths.root());
        let inner = Inner::new(
            paths,
            sink,
            runtime.clone(),
            Snapshot {
                banner: MeshBanner::Opening,
                voice,
                ..Snapshot::default()
            },
            false,
            Arc::default(),
            None,
        );

        inner
            .sink
            .emit(AppEvent::MeshStatusChanged(MeshBanner::Opening));

        let boot_inner = Arc::clone(&inner);
        let handle = runtime.spawn(async move {
            boot_live(boot_inner).await;
        });
        inner.track_task(handle.abort_handle());

        Ok(Arc::new(Self { inner }))
    }

    /// Starts the controller with realistic in-memory preview state for headless UI tests and
    /// `--bench` mode, without touching `~/.local/share/com.flashmind.beep.desktop` or opening sockets.
    pub fn start_offline_preview(
        paths: AppPaths,
        sink: SharedSink,
        runtime: tokio::runtime::Handle,
    ) -> Result<ControllerHandle> {
        let seed = preview::build_preview_seed(paths.root());
        let banner = seed.banner.clone();
        let open_meta = seed
            .open_session
            .as_ref()
            .map(|detail| (detail.row.machine_id.clone(), detail.row.id.clone()));

        let mut snapshot = Snapshot {
            banner: seed.banner,
            machines: Arc::from(seed.machines),
            projects: Arc::from(seed.projects),
            project_groups: seed.project_groups,
            found_folders: seed.found_folders,
            found_checkouts: HashMap::new(),
            project_places: Vec::new(),
            sessions: Arc::from(seed.sessions),
            open_session: seed.open_session.map(Arc::new),
            recent_chats: RecentChats::default(),
            open_diff: seed.open_diff.map(Arc::new),
            diff_scope: DiffScope::Branch,
            open_files: Vec::new(),
            open_files_root: None,
            manual_worktrees: HashMap::new(),
            models: Arc::from(seed.models),
            model_naming: Arc::new(seed.model_naming),
            usage: Arc::new(seed.usage),
            git_notices: seed.git_notices,
            forge_notices: Arc::default(),
            git_kept: None,
            terminals: Arc::from(seed.terminals),
            timeline: Arc::default(),
            preview_transcripts: seed.transcripts,
            pending_questions: seed.pending_questions,
            queued_messages: HashMap::new(),
            devices: seed.devices,
            last_device_frames: HashMap::new(),
            voice: VoiceState::for_data_root(paths.root()),
            #[cfg(feature = "desktop")]
            dictation: None,
            #[cfg(feature = "desktop")]
            voice_events: None,
        };
        let _ = snapshot.recompute_derived_raw(transcript::now_epoch_ms());

        let inner = Inner::new(paths, sink, runtime, snapshot, true, Arc::default(), None);
        for note in seed.notes {
            inner.notes.put(note);
        }

        inner.sink.emit(AppEvent::MeshStatusChanged(banner));
        inner.sink.emit(AppEvent::MachinesChanged);
        inner.sink.emit(AppEvent::ProjectsChanged);
        inner.sink.emit(AppEvent::SessionsChanged);
        inner.sink.emit(AppEvent::UsageChanged);
        inner.sink.emit(AppEvent::NoticesChanged);
        inner.sink.emit(AppEvent::TerminalsChanged);
        inner.emit_devices_changed();
        if let Some((machine_id, session_id)) = open_meta {
            inner.sink.emit(AppEvent::TranscriptUpdated {
                machine_id: machine_id.clone(),
                session_id: session_id.clone(),
            });
            inner.sink.emit(AppEvent::DiffUpdated {
                machine_id,
                session_id,
            });
        }

        Ok(Arc::new(Self { inner }))
    }

    pub fn paths(&self) -> &AppPaths {
        &self.inner.paths
    }

    pub fn snapshot(&self) -> AppSnapshot {
        let snap = self.inner.read_snapshot();
        AppSnapshot {
            banner: snap.banner.clone(),
            machines: snap.machines.to_vec(),
            projects: snap.projects.to_vec(),
            project_groups: snap.project_groups.clone(),
            found_folders: snap.found_folders.clone(),
            sessions: snap.sessions.to_vec(),
            open_session: snap.open_session.as_deref().cloned(),
            models: snap.models.to_vec(),
            usage: (*snap.usage).clone(),
            forge_notices: snap.forge_notices.to_vec(),
            terminals: snap.terminals.to_vec(),
            timeline: snap.timeline.to_vec(),
            open_files: snap.open_files.clone(),
            open_files_root: snap.open_files_root.clone(),
        }
    }

    pub fn banner(&self) -> MeshBanner {
        self.inner.read_snapshot().banner.clone()
    }

    pub fn machines(&self) -> Vec<MachineSummary> {
        self.inner.read_snapshot().machines.to_vec()
    }

    pub fn machines_arc(&self) -> Arc<[MachineSummary]> {
        Arc::clone(&self.inner.read_snapshot().machines)
    }

    pub fn projects(&self) -> Vec<ProjectSummary> {
        self.inner.read_snapshot().projects.to_vec()
    }

    pub fn projects_arc(&self) -> Arc<[ProjectSummary]> {
        Arc::clone(&self.inner.read_snapshot().projects)
    }

    pub fn project_index(&self) -> ProjectIndexSnapshot {
        let snap = self.inner.read_snapshot();
        ProjectIndexSnapshot {
            project_groups: snap.project_groups.clone(),
            found_folders: snap.found_folders.clone(),
        }
    }

    pub fn sessions(&self) -> Vec<SessionRow> {
        self.inner.read_snapshot().sessions.to_vec()
    }

    pub fn sessions_arc(&self) -> Arc<[SessionRow]> {
        Arc::clone(&self.inner.read_snapshot().sessions)
    }

    pub fn open_session(&self) -> Option<SessionDetail> {
        self.inner.read_snapshot().open_session.as_deref().cloned()
    }

    pub fn open_session_arc(&self) -> Option<Arc<SessionDetail>> {
        self.inner.read_snapshot().open_session.clone()
    }

    pub fn open_diff(&self) -> Option<WorktreeDiff> {
        self.inner.read_snapshot().open_diff.as_deref().cloned()
    }

    pub fn open_diff_arc(&self) -> Option<Arc<WorktreeDiff>> {
        self.inner.read_snapshot().open_diff.clone()
    }

    pub fn is_diff_loading(&self) -> bool {
        self.inner.diff_loading.load(Ordering::Acquire)
    }

    pub fn diff_revision(&self) -> u64 {
        self.inner.diff_rev.load(Ordering::Acquire)
    }

    pub fn session_revision(&self) -> u64 {
        self.inner.session_rev.load(Ordering::Acquire)
    }

    pub fn snapshot_revision(&self) -> u64 {
        self.inner.snapshot_rev.load(Ordering::Acquire)
    }

    pub fn open_files(&self) -> Vec<RemoteFileEntry> {
        self.inner.read_snapshot().open_files.clone()
    }

    pub fn open_files_root(&self) -> Option<PathBuf> {
        self.inner.read_snapshot().open_files_root.clone()
    }

    pub fn models(&self) -> Vec<ModelChoice> {
        self.inner.read_snapshot().models.to_vec()
    }

    pub fn models_arc(&self) -> Arc<[ModelChoice]> {
        Arc::clone(&self.inner.read_snapshot().models)
    }

    pub fn model_naming(&self) -> Arc<HashMap<String, ModelNaming>> {
        Arc::clone(&self.inner.read_snapshot().model_naming)
    }

    pub fn usage(&self) -> UsageSnapshot {
        (*self.inner.read_snapshot().usage).clone()
    }

    pub fn usage_arc(&self) -> Arc<UsageSnapshot> {
        Arc::clone(&self.inner.read_snapshot().usage)
    }

    pub fn forge_notices(&self) -> Vec<ForgeNotice> {
        self.inner.read_snapshot().forge_notices.to_vec()
    }

    pub fn forge_notices_arc(&self) -> Arc<[ForgeNotice]> {
        Arc::clone(&self.inner.read_snapshot().forge_notices)
    }

    pub fn attach_terminal(
        &self,
        row: TerminalSummary,
        cols: u16,
        rows: u16,
    ) -> TerminalConnection {
        let (input, rx) = mpsc::channel(128);
        let (tx, output) = mpsc::channel(32);
        let core = self.inner.live_core();
        let task = self.inner.runtime.spawn(async move {
            let result = tokio::select! {
                () = tx.closed() => return,
                outcome = async {
                    follow_terminal(core.context("Mesh is unavailable")?,row,Size::clamped(cols.into(),rows.into()),rx,&tx).await
                } => outcome,
            };
            if let Err(error) = result { let _ = tx.send(Err(error)).await; }
        });
        self.inner.track_task(task.abort_handle());
        TerminalConnection { input, output }
    }

    pub fn create_terminal(
        &self,
        machine: String,
    ) -> tokio::sync::oneshot::Receiver<Result<TerminalSummary>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let outcome = async {
                let core = inner.live_core().context("Mesh is unavailable")?;
                let host = machine.parse::<EndpointId>()?;
                let client = core.machines.client(host).await?;
                let shell =
                    mesh_terminals::open(&client, None, None, Size::clamped(100, 30)).await?;
                let row = TerminalSummary {
                    id: format!("{host}:pty:{}", shell.id.0),
                    machine_id: machine,
                    machine_name: core.machines.name_of(host),
                    title: shell.command,
                    cwd: None,
                    running: true,
                };
                Ok(row)
            }
            .await;
            let created = outcome.is_ok();
            let _ = tx.send(outcome);
            if created && let Some(core) = inner.live_core() {
                refresh_terminals_live(inner, core).await;
            }
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn terminals(&self) -> Vec<TerminalSummary> {
        self.inner.read_snapshot().terminals.to_vec()
    }

    pub fn terminals_arc(&self) -> Arc<[TerminalSummary]> {
        Arc::clone(&self.inner.read_snapshot().terminals)
    }

    pub fn timeline_history(&self) -> Arc<TimelineHistory> {
        self.inner
            .history
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn refresh_turn_history(&self) {
        let Some(core) = self.inner.live_core() else {
            return;
        };
        let inner = self.inner.clone();
        let mut pending = inner
            .history_request
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if pending.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let owner = inner.clone();
        let task = inner.runtime.spawn(async move {
            let since = u64::try_from(transcript::now_epoch_ms() / 1000)
                .unwrap_or_default()
                .saturating_sub(7 * 86400);
            let mut requests = JoinSet::new();
            let mut history = TimelineHistory::default();
            let slots = Arc::new(Semaphore::new(4));
            for machine in online_code_hosts(&core) {
                let core = core.clone();
                let slots = slots.clone();
                requests.spawn(async move {
                    let _permit = slots.acquire_owned().await.ok()?;
                    let client = core.machines.client(machine).await.ok()?;
                    let mut before = None;
                    let mut turns = HashMap::<String, Vec<_>>::new();
                    for _ in 0..20 {
                        let Ok(Ok(Some((page, more)))) = timeout(
                            MACHINE_READ_LIMIT,
                            sessions::timeline(&client, before, Some(since), 500),
                        )
                        .await
                        else {
                            break;
                        };
                        let next = page.last().map(|turn| turn.at);
                        for turn in page {
                            turns
                                .entry(turn.session.to_string())
                                .or_default()
                                .push(turn);
                        }
                        if !more || next.is_none() || next == before {
                            break;
                        }
                        before = next;
                    }
                    for session in turns.values_mut() {
                        session.reverse();
                    }
                    Some((machine.to_string(), turns))
                });
            }
            while let Some(result) = requests.join_next().await {
                if let Ok(Some((machine, turns))) = result {
                    history.turns.insert(machine, turns);
                }
            }
            {
                let mut current = owner
                    .history
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                history.revision = current.revision.wrapping_add(1);
                *current = Arc::new(history);
            }
            owner.sink.emit(AppEvent::TurnHistoryChanged);
        });
        *pending = Some(task.abort_handle());
        inner.track_task(task.abort_handle());
    }

    pub fn timeline(&self) -> Vec<TimelineEntry> {
        self.inner.read_snapshot().timeline.to_vec()
    }

    pub fn timeline_arc(&self) -> Arc<[TimelineEntry]> {
        Arc::clone(&self.inner.read_snapshot().timeline)
    }

    pub fn devices(&self) -> Vec<DeviceSummary> {
        self.inner.read_snapshot().devices.clone()
    }

    pub fn voice_state(&self) -> VoiceState {
        self.inner.read_snapshot().voice.clone()
    }

    /// Toggles the pinned state of `project_id` (matching by `ProjectSummary::id` or `name`),
    /// updating the in-memory snapshot immediately and persisting `pin/<project>` to the mesh when live.
    pub fn toggle_project_pin(&self, project_id: String) {
        let needle = project_id.trim();
        if needle.is_empty() {
            return;
        }

        let toggled = {
            let mut snap = self.inner.write_snapshot();
            let Some(idx) = snap
                .projects
                .iter()
                .position(|p| p.id == needle || p.name.eq_ignore_ascii_case(needle))
            else {
                return;
            };

            let mut all_projects = snap.projects.to_vec();
            let next_pinned = !all_projects[idx].pinned;
            let project_name = all_projects[idx].name.clone();
            all_projects[idx].pinned = next_pinned;

            // Keep existing pinned projects in their relative order, place newly pinned at the
            // end of the pinned block, and sort unpinned projects alphabetically.
            let toggled_item = all_projects.remove(idx);
            let mut pinned: Vec<ProjectSummary> = Vec::new();
            let mut unpinned: Vec<ProjectSummary> = Vec::new();
            for proj in all_projects {
                if proj.pinned {
                    pinned.push(proj);
                } else {
                    unpinned.push(proj);
                }
            }
            if next_pinned {
                pinned.push(toggled_item);
            } else {
                unpinned.push(toggled_item);
            }
            unpinned.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.name.cmp(&b.name))
            });
            pinned.extend(unpinned);
            snap.set_projects(pinned);

            Some((project_name, next_pinned))
        };

        let Some((project_name, next_pinned)) = toggled else {
            return;
        };

        self.inner.sink.emit(AppEvent::ProjectsChanged);

        if self.inner.offline_preview {
            return;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            persist_project_pin_live(inner, project_name, next_pinned).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    pub fn desktop_settings(&self) -> Option<DesktopSettings> {
        let core = self.inner.live_core()?;
        let flsh = core.desk.flsh();
        let mut named_accounts = HashMap::new();
        for account in core.desk.named_agent_tokens() {
            *named_accounts
                .entry(account.agent.as_ref().to_owned())
                .or_default() += 1;
        }
        Some(DesktopSettings {
            named_accounts,
            libraries: core
                .desk
                .skill_libraries()
                .into_iter()
                .map(|(name, lib)| (name, lib.skills.len()))
                .collect(),
            models: ["claude", "codex", "opencode", "agy", "hermes", "pi", "flsh"]
                .into_iter()
                .filter_map(|id| {
                    core.desk
                        .harness_default_model(id)
                        .ok()
                        .flatten()
                        .map(|model| (id.to_owned(), model.to_string()))
                })
                .collect(),
            quantizations: flsh
                .quantizations
                .iter()
                .map(|q| {
                    let label: &'static str = (*q).into();
                    label.to_owned()
                })
                .collect(),
            provider_sort: flsh.sort.map(|sort| {
                let label: &'static str = sort.into();
                label.to_owned()
            }),
            flsh_zdr: flsh.zdr,
            language: core.desk.dictation().language,
            mistral: core.desk.api_key_secret(ApiKey::ElevenLabs).is_none()
                && core.desk.api_key_secret(ApiKey::Mistral).is_some(),
            skill_sync: core.desk.skill_sync_enabled(),
            instructions: core
                .desk
                .instructions()
                .map(|version| version.text)
                .unwrap_or_default(),
        })
    }

    pub fn instructions_history(&self) -> Option<Vec<(u32, String)>> {
        Some(
            self.inner
                .live_core()?
                .desk
                .instructions_versions()
                .into_iter()
                .map(|v| (v.version, v.text))
                .collect(),
        )
    }

    pub fn save_instructions(
        &self,
        text: String,
        base: Option<u32>,
    ) -> oneshot::Receiver<Result<()>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result: Result<()> = async {
                let core = inner.live_core().context("Mesh is unavailable")?;
                core.desk.save_instructions(&text, base, "").await?;
                inner.sink.emit(AppEvent::SettingsChanged);
                Ok(())
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn change_shared_setting(&self, change: SharedChange) -> oneshot::Receiver<Result<()>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = async {
                let core = inner
                    .live_core()
                    .context("Settings require a connected mesh.")?;
                let desk = &core.desk;
                match change {
                    SharedChange::DefaultModel { agent, model } => {
                        desk.save_harness_default_model(&agent, model).await?
                    }
                    SharedChange::Routing { sort, precisions } => {
                        let mut flsh = desk.flsh();
                        flsh.sort = sort;
                        flsh.quantizations = precisions;
                        desk.save_flsh(&flsh).await?;
                    }
                    SharedChange::AddLibrary(url) => {
                        desk.add_skill_library(url, false).await?;
                    }
                    SharedChange::UpdateLibrary(name) => desk.update_skill_library(&name).await?,
                    SharedChange::GlobalSkills { name, all } => {
                        use beep_proto::node::mesh_state::Pick;
                        desk.edit_skill_library(&name, |lib| {
                            lib.global = if all { Pick::All } else { Pick::None }
                        })
                        .await?;
                    }
                    SharedChange::SelectSkill {
                        name,
                        skill,
                        enabled,
                    } => {
                        desk.edit_skill_library(&name, |lib| {
                            use beep_proto::node::mesh_state::Pick;
                            let selected = lib
                                .skills
                                .iter()
                                .filter(|item| {
                                    if item.name == skill {
                                        enabled
                                    } else {
                                        lib.global.has(&item.name)
                                    }
                                })
                                .map(|item| item.name.clone())
                                .collect();
                            lib.global = Pick::Only(selected);
                        })
                        .await?;
                    }
                    SharedChange::RemoveLibrary(name) => desk.remove_skill_library(&name).await?,
                }
                Ok(())
            }
            .await;
            inner.sink.emit(AppEvent::SettingsChanged);
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn library_selections(&self) -> Vec<(String, Vec<(String, bool)>)> {
        self.inner
            .live_core()
            .map(|core| {
                core.desk
                    .skill_libraries()
                    .into_iter()
                    .map(|(name, lib)| {
                        let skills = lib
                            .skills
                            .into_iter()
                            .map(|s| {
                                let enabled = lib.global.has(&s.name);
                                (s.name, enabled)
                            })
                            .collect();
                        (name, skills)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn update_desktop_setting(&self, setting: DesktopSetting) {
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result: Result<()> = async {
                let core = inner.live_core().context("Mesh is unavailable")?;
                match setting {
                    DesktopSetting::Language(language) => {
                        let mut settings = core.desk.dictation();
                        settings.language = language;
                        core.desk.save_dictation(&settings).await?;
                    }
                    DesktopSetting::SkillSync(enabled) => {
                        core.desk.set_skill_sync_enabled(enabled).await?
                    }
                    DesktopSetting::FlshZdr(enabled) => {
                        let mut settings = core.desk.flsh();
                        settings.zdr = Some(enabled);
                        core.desk.save_flsh(&settings).await?;
                    }
                }
                Ok(())
            }
            .await;
            if let Err(error) = result {
                inner
                    .sink
                    .emit(AppEvent::Error(format!("Could not save setting: {error}")));
            }
            inner.sink.emit(AppEvent::SettingsChanged);
        });
        self.inner.track_task(task.abort_handle());
    }

    pub fn remove_machine(&self, id: String) {
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result: Result<()> = async {
                let core = inner.live_core().context("Mesh is unavailable")?;
                let id = id.parse::<EndpointId>()?;
                anyhow::ensure!(
                    id != core.me && core.mesh.machines().iter().any(|m| m.device.id == id),
                    "Select a paired remote machine"
                );
                core.mesh.remove(id).await?;
                inner.sync_mesh_snapshot(&core);
                Ok(())
            }
            .await;
            if let Err(error) = result {
                inner.sink.emit(AppEvent::Error(format!(
                    "Could not remove machine: {error}"
                )));
            }
        });
        self.inner.track_task(task.abort_handle());
    }

    pub fn join_project_team(&self, ticket: String) {
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let Some(core) = inner.live_core() else {
                inner.sink.emit(AppEvent::Error("Mesh unavailable".into()));
                return;
            };
            match core.desk.team_join(&ticket).await {
                Ok(_) => inner.sink.emit(AppEvent::Notice("Joined team".into())),
                Err(error) => inner
                    .sink
                    .emit(AppEvent::Error(format!("Could not join team: {error}"))),
            }
        });
        self.inner.track_task(task.abort_handle());
    }

    /// Saves a mesh project group from the selected project IDs or names.
    pub fn save_project_group(
        &self,
        id: Option<String>,
        name: String,
        projects: Option<Vec<String>>,
    ) {
        let Some(core) = self.inner.live_core() else {
            return;
        };
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let outcome: Result<()> = async {
                let id = id
                    .map(|id| id.parse::<Uuid>())
                    .transpose()
                    .context("Invalid group ID")?;
                let paths = if let Some(projects) = projects {
                    let snap = inner.read_snapshot();
                    group_paths_for_projects(&projects, &snap.projects, &snap.project_places)?
                } else {
                    core.desk
                        .groups()
                        .into_iter()
                        .find(|group| Some(group.id) == id)
                        .context("Group no longer exists")?
                        .paths
                };
                core.desk.save_group(id, &name, &paths).await?;
                Ok(())
            }
            .await;
            match outcome {
                Ok(()) => inner.sync_mesh_snapshot(&core),
                Err(error) => inner
                    .sink
                    .emit(AppEvent::Error(format!("Could not save group: {error}"))),
            }
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Deletes a mesh project group by ID.
    pub fn delete_project_group(&self, id: String) {
        let Some(core) = self.inner.live_core() else {
            return;
        };
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let outcome: Result<()> = async {
                let id = id.parse::<Uuid>().context("Invalid group ID")?;
                core.desk.delete_group(id).await?;
                Ok(())
            }
            .await;
            match outcome {
                Ok(()) => inner.sync_mesh_snapshot(&core),
                Err(error) => inner
                    .sink
                    .emit(AppEvent::Error(format!("Could not delete group: {error}"))),
            }
        });
        self.inner.track_task(handle.abort_handle());
    }

    pub fn browse_project_folders(
        &self,
        machine: String,
        path: String,
    ) -> oneshot::Receiver<Result<Vec<beep_proto::MachineFolder>>> {
        use beep_projects::imports::folder::{self, FolderPath};
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = async {
                let start =
                    FolderPath::parse(&path)?.unwrap_or_else(|| FolderPath::Home(String::new()));
                let core = inner.live_core().context("Mesh is unavailable")?;
                let client = core
                    .machines
                    .client(parse_target_machine(&machine, core.me)?)
                    .await?;
                let windows = beep_mesh::machine::agent_files::on_windows(&client).await?;
                let shell = beep_fleet::PeerShell::new(client, windows).complete_output();
                Ok(folder::tree(&shell, &machine, &start, 2).await?)
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn add_project(
        &self,
        source: ProjectSource,
        machine: String,
        name: String,
        path: String,
    ) -> oneshot::Receiver<Result<()>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result: Result<()> = async {
                let core = inner.live_core().context("Mesh is unavailable")?;
                let folder = (!path.is_empty()).then_some(path.as_str());
                anyhow::ensure!(!name.is_empty(), "Enter a project name or repository");
                match source {
                    ProjectSource::Create => {
                        let folders = folder
                            .into_iter()
                            .map(|value| beep_proto::ProjectFolder {
                                machine_id: machine.clone(),
                                folder: value.to_owned(),
                            })
                            .collect();
                        let created = core
                            .desk
                            .create(&beep_proto::CreateProject {
                                name,
                                repository: None,
                                machine_ids: vec![machine],
                                folders,
                            })
                            .await?;
                        if let Some(failure) = created.failed.first() {
                            anyhow::bail!("{}", failure.why);
                        }
                    }
                    ProjectSource::Clone | ProjectSource::Checkout => {
                        let (folder, parent) = if source == ProjectSource::Checkout {
                            (
                                Some(folder.context("Enter the existing checkout path")?),
                                None,
                            )
                        } else {
                            (None, folder)
                        };
                        core.desk
                            .import(ImportJob {
                                repo: &name,
                                machine_id: Some(&machine),
                                folder,
                                parent,
                                worktrees: &[],
                            })
                            .await?;
                    }
                }
                inner.sync_mesh_snapshot(&core);
                Ok(())
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn import_local_checkout(&self, path: PathBuf) {
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result: Result<()> = async {
                let core = inner.live_core().context("Mesh is unavailable")?;
                let folder = path.to_str().context("Folder name must be UTF-8")?;
                let git = tokio::process::Command::new("git")
                    .arg("-C")
                    .arg(&path)
                    .args(["config", "--local", "--get", "remote.origin.url"])
                    .kill_on_drop(true)
                    .output()
                    .await?;
                anyhow::ensure!(
                    git.status.success(),
                    "Choose a Git checkout with an origin remote"
                );
                let repo = std::str::from_utf8(&git.stdout)?.trim();
                let machine = core.me.to_string();
                core.desk
                    .import(ImportJob {
                        repo,
                        machine_id: Some(&machine),
                        folder: Some(folder),
                        parent: None,
                        worktrees: &[],
                    })
                    .await?;
                inner.sync_mesh_snapshot(&core);
                Ok(())
            }
            .await;
            if let Err(error) = result {
                inner
                    .sink
                    .emit(AppEvent::Error(format!("Could not add project: {error}")));
            }
        });
        self.inner.track_task(task.abort_handle());
    }

    /// Links the discovered checkouts of a repository as a mesh project.
    pub fn import_found_folder(&self, name: String) {
        let Some(core) = self.inner.live_core() else {
            return;
        };
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            import_found_folder_live(&inner, &core, &name).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Sends an inline reply from a Home review card: answers the session's active question when
    /// one is pending, or sends a follow-up prompt otherwise.
    pub fn quick_reply_session(&self, machine_id: String, session_id: String, text: String) {
        let pending_qid = {
            let snap = self.inner.read_snapshot();
            snap.pending_questions
                .get(&(machine_id.clone(), session_id.clone()))
                .map(|q| q.id.clone())
        };

        match pending_qid {
            Some(question_id) => {
                self.answer_question(machine_id, session_id, question_id, text);
            }
            None => {
                self.send_prompt(SendPromptRequest {
                    machine_id,
                    session_id,
                    text,
                    images: Vec::new(),
                });
            }
        }
    }

    /// Legacy composer action.
    pub fn toggle_dictation(&self) {
        self.toggle_voice_dictation();
    }

    /// Starts microphone dictation or stops capture and drains the current stream.
    pub fn toggle_voice_dictation(&self) {
        if self.inner.offline_preview {
            let publish = {
                let mut snap = self.inner.write_snapshot();
                snap.voice_mut().toggle();
                snap.queue_voice_changed()
            };
            self.inner.publish_voice_changes(publish);
            return;
        }

        #[cfg(not(feature = "desktop"))]
        {
            let publish = {
                let mut snap = self.inner.write_snapshot();
                snap.voice_mut().set_unavailable(dictation::UNAVAILABLE);
                snap.queue_voice_changed()
            };
            self.inner.publish_voice_changes(publish);
        }
        #[cfg(feature = "desktop")]
        self.toggle_live_dictation();
    }

    /// Cancels capture and discards the interim transcript.
    pub fn cancel_voice_dictation(&self) {
        let publish = {
            let mut snap = self.inner.write_snapshot();
            #[cfg(feature = "desktop")]
            if let Some(running) = snap.guard.dictation.take() {
                running.task.abort();
            }
            snap.voice_mut().cancel();
            snap.queue_voice_changed()
        };
        self.inner.publish_voice_changes(publish);
    }

    #[cfg(feature = "desktop")]
    fn toggle_live_dictation(&self) {
        let core = self.inner.live_core();
        let mut stop = None;
        let publish = {
            let mut snap = self.inner.write_snapshot();
            if let Some(running) = snap.guard.dictation.as_mut() {
                stop = running.stop.take();
                if stop.is_none() {
                    return;
                }
                snap.voice_mut().begin_transcribing();
            } else if let Some(core) = core {
                if let Some(provider) = dictation::Provider::from_desk(&core.desk) {
                    let id = Uuid::new_v4();
                    let (stop_tx, stop_rx) = oneshot::channel();
                    let voice = snap.voice_mut();
                    voice.toggle();
                    voice.model_label = provider.label().to_owned();

                    let inner = Arc::clone(&self.inner);
                    let task = self.inner.runtime.spawn(async move {
                        run_voice_dictation(inner, id, provider, stop_rx).await;
                    });
                    snap.guard.dictation = Some(RunningDictation {
                        id,
                        stop: Some(stop_tx),
                        task: task.abort_handle(),
                    });
                } else {
                    snap.voice_mut().set_unavailable(
                        "Add an ElevenLabs or Mistral key in Settings to use voice dictation.",
                    );
                }
            } else {
                snap.voice_mut().set_error("The mesh is still opening.");
            }
            snap.queue_voice_changed()
        };
        if let Some(stop) = stop {
            let _ = stop.send(());
        }
        self.inner.publish_voice_changes(publish);
    }

    /// Requests fresh plan limits from online nodes and rereads the voice balance.
    pub fn refresh_usage(&self) {
        if self.inner.offline_preview {
            self.inner.sink.emit(AppEvent::UsageChanged);
        } else if let Some(core) = self.inner.live_core() {
            core.refresh_usage.notify_one();
        }
    }

    /// Refreshes simulators, emulators, and connected devices across online mesh nodes.
    pub fn refresh_devices(&self) {
        if self.inner.offline_preview {
            self.inner.emit_devices_changed();
            return;
        }

        let Some(core) = self.inner.live_core() else {
            return;
        };
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            refresh_devices_live(inner, core).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    pub fn follow_device(
        &self,
        machine: String,
        id: String,
    ) -> Option<tokio::sync::mpsc::Receiver<Result<DeviceScreenFrame>>> {
        let core = self.inner.live_core()?;
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let task = self.inner.runtime.spawn(async move {
            let stream = async {
                let client = core.machines.client(machine.parse::<EndpointId>()?).await?;
                devices::follow_screen(&client, id, &tx).await
            };
            tokio::select! {
                ()=tx.closed()=>{},
                result=stream=>if let Err(error)=result {let _=tx.send(Err(error)).await;}
            }
        });
        self.inner.track_task(task.abort_handle());
        Some(rx)
    }

    /// Executes a power, screenshot, touch, or hardware button action on a device.
    pub fn run_device_action(&self, machine_id: String, device_id: String, action: DeviceAction) {
        let known_dims = {
            let snap = self.inner.read_snapshot();
            if action == DeviceAction::Shutdown
                && snap.devices.iter().any(|d| {
                    d.machine_id == machine_id
                        && d.id == device_id
                        && d.kind == DeviceKind::PhysicalDevice
                })
            {
                drop(snap);
                self.inner.sink.emit(AppEvent::Error(
                    "Physical devices cannot be shut down remotely.".to_owned(),
                ));
                return;
            }
            snap.last_device_frames.get(&device_id).copied()
        };

        if matches!(
            action,
            DeviceAction::Tap { .. } | DeviceAction::Swipe { .. }
        ) && let Err(err) = devices::inputs_for_action(action.clone(), known_dims)
        {
            self.inner.sink.emit(AppEvent::Error(format!("{err:#}")));
            return;
        }

        match action {
            DeviceAction::Boot | DeviceAction::Shutdown if !self.inner.offline_preview => {}
            DeviceAction::Boot | DeviceAction::Shutdown => {
                let target_booted = action == DeviceAction::Boot;
                let mut changed = false;
                {
                    let mut snap = self.inner.write_snapshot();
                    for dev in snap.devices_mut() {
                        if dev.machine_id == machine_id
                            && dev.id == device_id
                            && dev.booted != target_booted
                        {
                            dev.booted = target_booted;
                            changed = true;
                        }
                    }
                }
                if changed || self.inner.offline_preview {
                    self.inner.emit_devices_changed();
                }
            }
            DeviceAction::Screenshot
            | DeviceAction::Tap { .. }
            | DeviceAction::Swipe { .. }
            | DeviceAction::Text(_)
            | DeviceAction::PressHome
            | DeviceAction::PressBack => {
                if self.inner.offline_preview {
                    let frame = DeviceScreenFrame {
                        device_id: device_id.clone(),
                        width: 360,
                        height: 780,
                        png_bytes: devices::sample_preview_png(),
                    };
                    {
                        let mut snap = self.inner.write_snapshot();
                        snap.last_device_frames_mut().insert(device_id, (360, 780));
                    }
                    self.inner.emit_device_frame(frame);
                    return;
                }
            }
        }

        if self.inner.offline_preview {
            return;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            run_device_action_live(inner, machine_id, device_id, action).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    pub fn pending_question(&self, machine: &str, session: &str) -> Option<PendingQuestion> {
        self.inner
            .read_snapshot()
            .pending_questions
            .get(&(machine.to_owned(), session.to_owned()))
            .cloned()
    }

    /// Answers an open session approval or question, clearing `pending_question` optimistically
    /// and forwarding `Request::Answer` to the hosting node when live.
    pub fn answer_question(
        &self,
        machine_id: String,
        session_id: String,
        question_id: String,
        answer: String,
    ) {
        let reply = answer.trim().to_owned();
        if reply.is_empty() {
            self.inner
                .sink
                .emit(AppEvent::Error("Answer cannot be empty.".to_owned()));
            return;
        }

        let now_ms = transcript::now_epoch_ms();
        let note = ChatEntry {
            id: format!("answer-{}", Uuid::new_v4().simple()),
            kind: ChatEntryKind::SystemNote,
            markdown: format!("Answered: {reply}"),
            timestamp_label: Some("just now".to_owned()),
        };

        let (known_agent, notices_changed) = {
            let mut snap = self.inner.write_snapshot();
            if snap
                .pending_questions
                .get(&(machine_id.clone(), session_id.clone()))
                .is_some_and(|q| q.id != question_id)
            {
                drop(snap);
                self.inner.sink.emit(AppEvent::Error(
                    "The question changed. Review it again.".into(),
                ));
                return;
            }
            snap.pending_questions_mut()
                .remove(&(machine_id.clone(), session_id.clone()));

            let mut agent = None;
            let mut cleared_project_id = None;

            snap.mutate_sessions(|sessions| {
                if let Some(row) = sessions
                    .iter_mut()
                    .find(|s| s.machine_id == machine_id && s.id == session_id)
                {
                    if row.status == RowStatus::NeedsYou {
                        cleared_project_id = row.project_id.clone();
                    }
                    row.status = RowStatus::from_facts(RowStatusFacts {
                        working: true,
                        ..Default::default()
                    });
                    row.is_idle = false;
                    row.is_running = true;
                    row.updated_ms = now_ms;
                    row.updated_label = "just now".to_owned();
                    agent = Some(row.agent.clone());
                    true
                } else {
                    false
                }
            });

            if let Some(pid) = cleared_project_id {
                snap.mutate_projects(|projects| {
                    if let Some(proj) = projects.iter_mut().find(|p| p.id == pid) {
                        let next = proj.needs_you_count.saturating_sub(1);
                        if proj.needs_you_count != next {
                            proj.needs_you_count = next;
                            return true;
                        }
                    }
                    false
                });
            }

            snap.update_open_session_if(
                |open| open.row.machine_id == machine_id && open.row.id == session_id,
                |open| {
                    if agent.is_none() {
                        agent = Some(open.row.agent.clone());
                    }
                    open.pending_question = None;
                    open.row.status = RowStatus::Working;
                    open.row.is_idle = false;
                    open.row.is_running = true;
                    open.row.updated_ms = now_ms;
                    open.row.updated_label = "just now".to_owned();
                    open.entries.push(note.clone());
                },
            );

            if self.inner.offline_preview {
                snap.preview_transcripts_mut()
                    .entry((machine_id.clone(), session_id.clone()))
                    .or_default()
                    .0
                    .push(note);
            }

            let notices_changed = snap.recompute_derived(now_ms);
            (agent, notices_changed)
        };

        self.inner
            .settle_question(&(machine_id.clone(), session_id.clone()));
        self.inner.sink.emit(AppEvent::SessionsChanged);
        if notices_changed {
            self.inner.sink.emit(AppEvent::NoticesChanged);
        }
        self.inner.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: machine_id.clone(),
            session_id: session_id.clone(),
        });

        if self.inner.offline_preview {
            return;
        }

        let inner = Arc::clone(&self.inner);
        let sending = inner.sending(&machine_id, &session_id);
        let handle = self.inner.runtime.spawn(async move {
            answer_question_live(
                inner,
                machine_id,
                session_id,
                question_id,
                reply,
                known_agent,
                sending,
            )
            .await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Selects `(machine_id, session_id)` as the active open session, loading its transcript
    /// entries and worktree diff asynchronously.
    pub fn select_session(&self, machine_id: String, session_id: String) {
        self.inner.relist_adopted(&machine_id, &session_id);
        let (row, cwd, preview_data, scope, will_refresh_diff, cleared_diff_without_fetch) = {
            let mut snap = self.inner.write_snapshot();
            let switching = snap
                .open_session
                .as_ref()
                .is_none_or(|open| open.row.machine_id != machine_id || open.row.id != session_id);
            let row = snap
                .sessions
                .iter()
                .find(|s| s.machine_id == machine_id && s.id == session_id)
                .cloned()
                .unwrap_or_else(|| placeholder_row(&machine_id, &session_id));

            let cwd = row.cwd.clone();
            let preview_data = if self.inner.offline_preview {
                Some(
                    snap.preview_transcripts
                        .get(&(machine_id.clone(), session_id.clone()))
                        .cloned()
                        .unwrap_or_default(),
                )
            } else {
                None
            };

            let will_refresh_diff = match (&preview_data, &cwd) {
                (Some(_), Some(dir)) => has_git_marker(dir),
                (Some(_), None) => false,
                (None, Some(_)) => true,
                (None, None) => false,
            };

            let mut cleared_without_fetch = false;
            if switching {
                if preview_data.is_none() || will_refresh_diff {
                    snap.set_open_diff(None);
                }
                if preview_data.is_none() {
                    snap.clear_open_files();
                }
                if will_refresh_diff {
                    snap.set_diff_loading(true);
                } else if preview_data.is_none() {
                    self.inner.diff_seq.fetch_add(1, Ordering::AcqRel);
                    snap.set_diff_loading(false);
                    cleared_without_fetch = true;
                }
            }

            let (entries, todos, load) = match &preview_data {
                Some((entries, todos)) => (entries.clone(), todos.clone(), TranscriptLoad::Loaded),
                None => {
                    let snapshot = &mut *snap.guard;
                    if let Some(previous) = &snapshot.open_session {
                        snapshot.recent_chats.remember(previous);
                    }
                    let entries = snapshot
                        .recent_chats
                        .take(&machine_id, &session_id)
                        .unwrap_or_default();
                    (entries, Vec::new(), TranscriptLoad::Loading)
                }
            };
            let pending_question = snap
                .pending_questions
                .get(&(machine_id.clone(), session_id.clone()))
                .cloned();
            let manual_pick = snap
                .manual_worktrees
                .get(&(machine_id.clone(), session_id.clone()))
                .cloned();

            let (worktrees, active_worktree, manual_worktree, queued_messages) =
                if !switching && let Some(existing) = snap.open_session.as_ref() {
                    (
                        existing.worktrees.clone(),
                        existing.active_worktree.clone(),
                        existing.manual_worktree,
                        existing.queued_messages.clone(),
                    )
                } else {
                    let manual = manual_pick.is_some();
                    let active = manual_pick.or_else(|| cwd.clone());
                    let queued = snap
                        .queued_messages
                        .get(&(machine_id.clone(), session_id.clone()))
                        .cloned()
                        .unwrap_or_default();
                    (Vec::new(), active, manual, queued)
                };

            snap.set_open_session(Some(SessionDetail {
                context_usage: None,
                tokens: 0,
                spent_micros: None,
                row: row.clone(),
                entries,
                todos,
                load,
                can_reply: true,
                pending_question,
                queued_messages,
                worktrees,
                active_worktree,
                manual_worktree,
            }));
            (
                row,
                cwd,
                preview_data,
                snap.diff_scope,
                will_refresh_diff,
                cleared_without_fetch,
            )
        };

        self.inner.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: machine_id.clone(),
            session_id: session_id.clone(),
        });

        if cleared_diff_without_fetch {
            self.inner.sink.emit(AppEvent::DiffUpdated {
                machine_id: machine_id.clone(),
                session_id: session_id.clone(),
            });
        }

        if preview_data.is_some() {
            if will_refresh_diff && let Some(dir) = cwd {
                self.inner
                    .refresh_diff_for(dir, machine_id, session_id, scope);
            }
            return;
        }

        if let Some(ref dir) = cwd {
            self.inner
                .refresh_diff_for(dir.clone(), machine_id.clone(), session_id.clone(), scope);
        }

        self.refresh_models_for_session(machine_id, row.agent.clone());
        self.inner.follow_open(row);
    }

    /// Look up the agent's models on the session host first.
    pub fn refresh_models_for_session(&self, machine_id: String, agent: String) {
        let Some(core) = self.inner.live_core() else {
            return;
        };
        if agent.trim().is_empty() {
            return;
        }

        let preferred = parse_target_machine(&machine_id, core.me).ok();
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            fetch_models_for_agent(&inner, &core, preferred, &agent).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Returns the configured thinking effort for `(machine_id, session_id)`, when known.
    pub fn session_effort(&self, machine_id: &str, session_id: &str) -> Option<String> {
        self.inner
            .read_effort()
            .get(&(machine_id.to_owned(), session_id.to_owned()))
            .cloned()
    }

    pub fn clear_session_effort(&self, machine: &str, session: &str) {
        self.remember_thinking(machine, session, None);
    }

    // Machine IDs cannot be empty. Reserve that namespace for new draft preferences.
    pub fn draft_effort(&self, agent: &str) -> Option<String> {
        self.session_effort("", agent)
    }

    pub fn remember_draft_effort(&self, agent: &str, level: Option<String>) {
        self.remember_thinking("", agent, level);
    }

    fn remember_thinking(&self, machine: &str, session: &str, level: Option<String>) {
        let key = (machine.to_owned(), session.to_owned());
        if let Some(value) = &level {
            self.inner.write_effort().insert(key.clone(), value.clone());
        } else {
            self.inner.write_effort().remove(&key);
        }
        self.inner.save_effort(key, level);
    }

    /// Returns whether fast mode is enabled for `(machine_id, session_id)`, when known.
    pub fn session_fast(&self, machine_id: &str, session_id: &str) -> Option<bool> {
        self.inner
            .read_fast()
            .get(&(machine_id.to_owned(), session_id.to_owned()))
            .copied()
    }

    /// Show the selected model immediately and ask the attached agent to use it next turn.
    pub fn configure_session_model(&self, machine_id: String, session_id: String, model: String) {
        if model.trim().is_empty() {
            return;
        }
        self.configure_session(machine_id, session_id, Some(model), None, None);
    }

    /// Updates model, thinking effort, and/or fast mode optimistically for `(machine_id, session_id)`,
    /// emitting `AppEvent::SessionsChanged` and forwarding `Request::Configure` when live.
    pub fn configure_session(
        &self,
        machine_id: String,
        session_id: String,
        model: Option<String>,
        effort: Option<String>,
        fast: Option<bool>,
    ) {
        if machine_id.trim().is_empty() || session_id.trim().is_empty() {
            return;
        }

        let clean_model = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
        let parsed_effort = parse_effort(effort.as_deref());
        let effort_label = parsed_effort.map(|eff| eff.as_ref().to_owned());

        if clean_model.is_none() && effort_label.is_none() && fast.is_none() {
            return;
        }

        let key = (machine_id.clone(), session_id.clone());
        let prev_effort = if let Some(ref next_effort) = effort_label {
            self.inner
                .write_effort()
                .insert(key.clone(), next_effort.clone())
        } else {
            None
        };
        let prev_fast = if let Some(next_fast) = fast {
            self.inner.write_fast().insert(key.clone(), next_fast)
        } else {
            None
        };

        let (known_agent, prev_model) = {
            let mut snap = self.inner.write_snapshot();
            let existing = snap
                .session_row(&machine_id, &session_id)
                .map(|row| (row.agent.clone(), row.model.clone()));
            if existing.is_none() && effort_label.is_none() && fast.is_none() {
                return;
            }
            if let Some(ref next_model) = clean_model {
                snap.set_session_model(&machine_id, &session_id, Some(next_model.clone()));
            }
            snap.touch_session_config(&machine_id, &session_id);
            match existing {
                Some((agent, prev_model)) => (Some(agent), prev_model),
                None => (None, None),
            }
        };

        self.inner.sink.emit(AppEvent::SessionsChanged);

        if self.inner.offline_preview {
            if effort_label.is_some() {
                self.inner.save_effort(key, effort_label);
            }
            return;
        }
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let request = Request::Configure {
                model: clean_model.clone().map(Into::into),
                effort: parsed_effort,
                fast,
            };
            if let Err(err) =
                send_session_order(&inner, &machine_id, &session_id, known_agent, request).await
            {
                // A later selection may already have replaced this one.
                if let Some(ref attempted_effort) = effort_label {
                    let mut efforts = inner.write_effort();
                    if efforts.get(&key) == Some(attempted_effort) {
                        match prev_effort {
                            Some(prev) => {
                                efforts.insert(key.clone(), prev);
                            }
                            None => {
                                efforts.remove(&key);
                            }
                        }
                    }
                }
                if let Some(attempted_fast) = fast {
                    let mut fasts = inner.write_fast();
                    if fasts.get(&key) == Some(&attempted_fast) {
                        match prev_fast {
                            Some(prev) => {
                                fasts.insert(key.clone(), prev);
                            }
                            None => {
                                fasts.remove(&key);
                            }
                        }
                    }
                }
                {
                    let mut snap = inner.write_snapshot();
                    if let Some(ref attempted_model) = clean_model
                        && snap
                            .session_row(&machine_id, &session_id)
                            .is_some_and(|row| row.model.as_ref() == Some(attempted_model))
                    {
                        snap.set_session_model(&machine_id, &session_id, prev_model);
                    }
                    snap.touch_session_config(&machine_id, &session_id);
                }
                inner.sink.emit(AppEvent::SessionsChanged);
                let msg = if effort_label.is_none() && fast.is_none() {
                    format!("Could not switch model: {err:#}")
                } else {
                    format!("Could not configure session: {err:#}")
                };
                inner.sink.emit(AppEvent::Error(msg));
            } else if effort_label.is_some() {
                inner.save_effort(key, effort_label);
            }
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Computes a fresh unified diff for `cwd` at [`DiffScope::Branch`] and emits `AppEvent::DiffUpdated`.
    pub fn refresh_diff(&self, cwd: PathBuf) {
        let (machine_id, session_id) = {
            let snap = self.inner.read_snapshot();
            snap.open_session
                .as_ref()
                .map(|detail| (detail.row.machine_id.clone(), detail.row.id.clone()))
                .unwrap_or_default()
        };
        self.refresh_session_diff(machine_id, session_id, cwd, DiffScope::Branch);
    }

    /// Computes a fresh unified diff for `(machine_id, session_id, cwd)` at `scope`, querying
    /// the session's mesh node when available and falling back to local `git`.
    pub fn refresh_session_diff(
        &self,
        machine_id: String,
        session_id: String,
        cwd: PathBuf,
        scope: DiffScope,
    ) {
        self.inner.write_snapshot().set_diff_scope(scope);
        self.inner
            .refresh_diff_for(cwd, machine_id, session_id, scope);
    }

    /// Loads the unified diff lines on demand for a single omitted/collapsed `file_path` in the
    /// active session's active worktree, updating that file inside `open_diff`, bumping
    /// `diff_revision`, and emitting [`AppEvent::DiffUpdated`].
    pub fn load_diff_file(&self, file_path: String) {
        let target_path = file_path.trim().to_owned();
        if target_path.is_empty() {
            return;
        }

        let (machine_id, session_id, active_root, scope, expected_seq) = {
            let snap = self.inner.read_snapshot();
            let Some(open) = snap.open_session.as_ref() else {
                return;
            };
            let Some(root) = open
                .active_worktree
                .clone()
                .or_else(|| open.row.cwd.clone())
                .filter(|p| !p.as_os_str().is_empty())
            else {
                return;
            };
            (
                open.row.machine_id.clone(),
                open.row.id.clone(),
                root,
                snap.diff_scope,
                self.inner.diff_seq.load(Ordering::Acquire),
            )
        };

        self.inner.load_diff_file_for(
            machine_id,
            session_id,
            active_root,
            scope,
            target_path,
            expected_seq,
        );
    }

    /// Selects a specific worktree `Some(path)` for the open session, or `None` to automatically
    /// follow the agent's active worktree again, immediately refreshing diff and files.
    pub fn select_worktree(&self, path: Option<PathBuf>) {
        let refresh_target = {
            let mut snap = self.inner.write_snapshot();
            let scope = snap.diff_scope;
            let Some((machine_id, session_id, cwd, known_branch, worktrees, entries)) =
                snap.open_session.as_ref().map(|open| {
                    (
                        open.row.machine_id.clone(),
                        open.row.id.clone(),
                        open.row.cwd.clone(),
                        open.row.branch.clone(),
                        open.worktrees.clone(),
                        open.entries.clone(),
                    )
                })
            else {
                return;
            };

            let (active, manual) = match path {
                Some(picked) => {
                    snap.manual_worktrees_mut()
                        .insert((machine_id.clone(), session_id.clone()), picked.clone());
                    (Some(picked), true)
                }
                None => {
                    snap.manual_worktrees_mut()
                        .remove(&(machine_id.clone(), session_id.clone()));
                    let resolved = cwd.as_deref().map(|base_cwd| {
                        worktree::resolve_active_worktree(
                            base_cwd,
                            known_branch.as_deref(),
                            &worktrees,
                            &entries,
                            None,
                        )
                    });
                    (resolved, false)
                }
            };

            snap.update_open_session_if(
                |open| open.active_worktree != active || open.manual_worktree != manual,
                |open| {
                    open.active_worktree = active.clone();
                    open.manual_worktree = manual;
                },
            );

            let base_cwd = cwd.or_else(|| active.clone());
            active.map(|active_root| {
                (
                    machine_id,
                    session_id,
                    base_cwd.unwrap_or_else(|| active_root.clone()),
                    active_root,
                    scope,
                )
            })
        };

        self.inner.sink.emit(AppEvent::WorktreesUpdated);

        if let Some((machine_id, session_id, base_cwd, active_root, scope)) = refresh_target {
            self.inner
                .refresh_diff_for(base_cwd, machine_id.clone(), session_id, scope);
            self.refresh_files(machine_id, active_root);
        }
    }

    /// Fetches the directory/file tree for `root` on `machine_id` via `sessions::tree` (with a
    /// local directory walk fallback when `root.exists()`), updating `snapshot.open_files` and
    /// emitting [`AppEvent::FilesUpdated`].
    pub fn refresh_files(&self, machine_id: String, root: PathBuf) {
        self.inner.refresh_files_for(machine_id, root);
    }

    /// Applies a file browser mutation (`CreateFile`, `CreateFolder`, `Rename`, `Copy`, `Move`,
    /// or `Delete`) inside `root` on `machine_id`, refreshing `open_files` (emitting
    /// [`AppEvent::FilesUpdated`]) and the active session diff on success, or emitting
    /// [`AppEvent::Error`] on failure.
    pub fn apply_file_action(&self, machine_id: String, root: PathBuf, action: FileBrowserAction) {
        if root.as_os_str().is_empty() || root.to_string_lossy().trim().is_empty() {
            self.inner.sink.emit(AppEvent::Error(
                "File action failed: working directory root cannot be empty.".to_owned(),
            ));
            return;
        }

        let wire_action = match validate_file_browser_action(&action) {
            Ok(validated) => validated,
            Err(err) => {
                self.inner
                    .sink
                    .emit(AppEvent::Error(format!("File action failed: {err:#}")));
                return;
            }
        };

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            apply_file_action_async(inner, machine_id, root, wire_action).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Returns the current thumbnail/cached image state for `(session_id, key)`, checking
    /// `(session_id, key)` first and then the content-addressed `("", key)` fallback.
    pub fn session_image_state(&self, session_id: &str, key: &str) -> SessionImageState {
        self.inner.lock_session_images().state(session_id, key)
    }

    /// Returns cached full-resolution bytes for `(session_id, key)` when available, checking
    /// `(session_id, key)` first and then the content-addressed `("", key)` fallback.
    pub fn session_image_full_bytes(&self, session_id: &str, key: &str) -> Option<Arc<[u8]>> {
        self.inner.lock_session_images().full_bytes(session_id, key)
    }

    /// Requests a session transcript image (`sessions::thumb` when `!full_resolution` with
    /// fallback to `sessions::image`, or `sessions::image` when `full_resolution`), deduplicating
    /// in-flight or already-satisfied entries and emitting [`AppEvent::SessionImageLoaded`].
    pub fn request_session_image(
        &self,
        machine_id: String,
        session_id: String,
        key: String,
        full_resolution: bool,
    ) {
        let clean_key = key.trim().to_owned();
        if clean_key.is_empty() {
            return;
        }

        let generation = {
            let mut cache = self.inner.lock_session_images();
            if !cache.begin_request(&session_id, &clean_key, full_resolution) {
                return;
            }
            cache.connectivity_generation
        };

        if self.inner.offline_preview {
            {
                let mut cache = self.inner.lock_session_images();
                cache.insert_missing(&session_id, &clean_key, full_resolution);
            }
            self.inner.sink.emit(AppEvent::SessionImageLoaded {
                session_id,
                key: clean_key,
            });
            return;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            fetch_session_image_live(
                inner,
                machine_id,
                session_id,
                clean_key,
                full_resolution,
                generation,
            )
            .await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Asynchronously loads full-resolution bytes for `(session_id, key)` on `machine_id`,
    /// returning cached full-resolution bytes immediately when present or fetching via
    /// `sessions::image` and populating the session image cache.
    pub fn load_session_image_full(
        &self,
        machine_id: String,
        session_id: String,
        key: String,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<u8>>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let clean_key = key.trim().to_owned();
        if clean_key.is_empty() {
            let _ = tx.send(Err(anyhow!("session image key cannot be empty")));
            return rx;
        }

        if let Some(bytes) = self.session_image_full_bytes(&session_id, &clean_key) {
            let _ = tx.send(Ok(bytes.to_vec()));
            return rx;
        }

        if self.inner.offline_preview {
            let _ = tx.send(Err(anyhow!(
                "session image {clean_key} is not cached in offline preview"
            )));
            return rx;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let result =
                load_session_image_full_live(inner, machine_id, session_id, clean_key).await;
            let _ = tx.send(result);
        });
        self.inner.track_task(handle.abort_handle());
        rx
    }

    /// Starts an asynchronous file read on `machine_id` via `sessions::read_file` (with local
    /// `std::fs::read` fallback), returning a `oneshot::Receiver` safe to await from any executor.
    pub fn load_file_bytes(
        &self,
        machine_id: String,
        path: String,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<u8>>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let result = read_remote_file_live(inner, machine_id, path).await;
            let _ = tx.send(result);
        });
        self.inner.track_task(handle.abort_handle());
        rx
    }

    /// Reads raw file bytes from `machine_id` via `beep_mesh::machine::sessions::read_file` with
    /// local `std::fs::read` fallback.
    pub async fn read_remote_file(&self, machine_id: String, path: String) -> Result<Vec<u8>> {
        self.load_file_bytes(machine_id, path)
            .await
            .map_err(|_| anyhow!("remote file read task was cancelled"))?
    }

    /// Reads a CSV or TSV page by page on the node that holds it, this computer's own
    /// included, so a large file is never read whole.
    pub fn query_csv(
        &self,
        machine_id: String,
        root: String,
        rel_path: String,
        op: CsvOp,
    ) -> tokio::sync::oneshot::Receiver<Result<CsvReply>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let result = async {
                let core = inner
                    .live_core()
                    .filter(|_| !inner.offline_preview)
                    .context("no node is running to read it")?;
                let machine = parse_target_machine(&machine_id, core.me)?;
                let client = timeout(MACHINE_READ_LIMIT, core.machines.client(machine))
                    .await
                    .context("Machine connection timed out")??;
                match sessions::csv(&client, root, RelPath::try_from(rel_path)?, op).await? {
                    NodeWork::Done(reply) => Ok(reply),
                    NodeWork::Refused(reason) => bail!("{reason}"),
                }
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(handle.abort_handle());
        rx
    }

    /// Saves raw file bytes to `rel_path` inside `root` on `machine_id`, writing locally when
    /// offline or targeting the local machine and streaming over `beep_mesh::machine::sessions`
    /// on live remote machines, returning a `oneshot::Receiver` safe to await from any executor.
    pub fn save_file_bytes(
        &self,
        machine_id: String,
        root: String,
        rel_path: String,
        bytes: Vec<u8>,
    ) -> tokio::sync::oneshot::Receiver<Result<String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if is_local_or_offline_machine(&self.inner, &machine_id) {
            let _ = tx.send(write_local_file_sync(&root, &rel_path, &bytes));
            return rx;
        }
        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let result = write_remote_file_live(inner, machine_id, root, rel_path, bytes).await;
            let _ = tx.send(result);
        });
        self.inner.track_task(handle.abort_handle());
        rx
    }

    /// Writes raw file bytes to `rel_path` inside `root` on `machine_id`.
    pub async fn write_remote_file(
        &self,
        machine_id: String,
        root: String,
        rel_path: String,
        bytes: Vec<u8>,
    ) -> Result<String> {
        if is_local_or_offline_machine(&self.inner, &machine_id) {
            return write_local_file_async(&root, &rel_path, &bytes).await;
        }
        self.save_file_bytes(machine_id, root, rel_path, bytes)
            .await
            .map_err(|_| anyhow!("remote file write task was cancelled"))?
    }

    /// Sends a follow-up prompt or in-turn steer to an existing session, updating optimistic state immediately.
    pub fn send_prompt(&self, req: SendPromptRequest) {
        let text = req.text.trim().to_owned();
        if text.is_empty() && req.images.is_empty() {
            self.inner
                .sink
                .emit(AppEvent::Error("Prompt cannot be empty.".to_owned()));
            return;
        }

        let display_text = prompt_display_text(&text, &req.images);
        let uploads: Vec<Upload> = req.images.iter().cloned().map(Into::into).collect();
        let machine_id = req.machine_id.clone();
        let session_id = req.session_id.clone();
        self.inner
            .cache_uploaded_session_images(&session_id, &uploads);
        let now_ms = transcript::now_epoch_ms();
        let sending = self.inner.sending(&machine_id, &session_id);

        let (known_agent, was_running, notices_changed) = {
            let mut snap = self.inner.write_snapshot();
            let open_is_running = snap
                .open_session
                .as_ref()
                .filter(|open| open.row.machine_id == machine_id && open.row.id == session_id)
                .map(|open| open.row.is_running);
            let was_running = snap
                .session_row(&machine_id, &session_id)
                .is_some_and(|row| row.is_running)
                || open_is_running.unwrap_or(false);
            let mut agent = None;

            snap.mutate_sessions(|sessions| {
                if let Some(row) = sessions
                    .iter_mut()
                    .find(|s| s.machine_id == machine_id && s.id == session_id)
                {
                    if !was_running {
                        row.status = RowStatus::from_facts(RowStatusFacts {
                            working: true,
                            ..Default::default()
                        });
                        row.is_idle = false;
                        row.is_running = true;
                    }
                    row.updated_ms = now_ms;
                    row.updated_label = "just now".to_owned();
                    agent = Some(row.agent.clone());
                    true
                } else {
                    false
                }
            });

            if was_running {
                let queued = steers::listed(req.text.trim(), &req.images);
                snap.queued_messages_mut()
                    .entry((machine_id.clone(), session_id.clone()))
                    .or_default()
                    .push(queued.clone());

                snap.update_open_session_if(
                    |open| open.row.machine_id == machine_id && open.row.id == session_id,
                    |open| {
                        if agent.is_none() {
                            agent = Some(open.row.agent.clone());
                        }
                        open.row.updated_ms = now_ms;
                        open.row.updated_label = "just now".to_owned();
                        open.queued_messages.push(queued);
                    },
                );
            } else {
                let optimistic = ChatEntry {
                    id: format!("local-{}", Uuid::new_v4().simple()),
                    kind: ChatEntryKind::User,
                    markdown: display_text,
                    timestamp_label: Some("just now".to_owned()),
                };

                snap.update_open_session_if(
                    |open| open.row.machine_id == machine_id && open.row.id == session_id,
                    |open| {
                        if agent.is_none() {
                            agent = Some(open.row.agent.clone());
                        }
                        open.row.status = RowStatus::Working;
                        open.row.is_idle = false;
                        open.row.is_running = true;
                        open.row.updated_ms = now_ms;
                        open.row.updated_label = "just now".to_owned();
                        open.entries.push(optimistic.clone());
                    },
                );

                if self.inner.offline_preview {
                    snap.preview_transcripts_mut()
                        .entry((machine_id.clone(), session_id.clone()))
                        .or_default()
                        .0
                        .push(optimistic);
                }
            }

            let notices_changed = snap.recompute_derived(now_ms);
            (agent, was_running, notices_changed)
        };

        if was_running {
            self.inner.steers().record(&req);
        }

        self.inner.sink.emit(AppEvent::SessionsChanged);
        if notices_changed {
            self.inner.sink.emit(AppEvent::NoticesChanged);
        }
        self.inner.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: machine_id.clone(),
            session_id: session_id.clone(),
        });

        if self.inner.offline_preview {
            return;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            inner.take_ended(&steers::key_of(&req)).await;
            send_prompt_live(inner, req, uploads, was_running, known_agent, sending).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Clears all pending queued steers on `(machine_id, session_id)` optimistically and sends
    /// `Request::DropSteers` to the live node.
    pub fn drop_steers(&self, machine_id: String, session_id: String) {
        if machine_id.trim().is_empty() || session_id.trim().is_empty() {
            return;
        }

        let known_agent = {
            let mut snap = self.inner.write_snapshot();
            let agent = snap
                .session_row(&machine_id, &session_id)
                .map(|row| row.agent.clone());
            snap.queued_messages_mut()
                .remove(&(machine_id.clone(), session_id.clone()));
            snap.update_open_session_if(
                |open| open.row.machine_id == machine_id && open.row.id == session_id,
                |open| {
                    open.queued_messages.clear();
                },
            );
            agent
        };

        self.inner.sink.emit(AppEvent::SessionsChanged);
        self.inner.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: machine_id.clone(),
            session_id: session_id.clone(),
        });

        if self.inner.offline_preview {
            return;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            drop_steers_live(inner, machine_id, session_id, known_agent).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Takes the queued message at `index` out; with `edit`, it comes back as
    /// [`AppEvent::SteerTaken`] once the node let go of it. False when it cannot be taken:
    /// this window did not send it, or one is still on its way.
    pub fn take_queued_steer(
        &self,
        machine_id: &str,
        session_id: &str,
        index: usize,
        edit: bool,
    ) -> bool {
        let inner = &self.inner;
        // One still on its way is not in the list, so the drop would lose it.
        if inner
            .live_core()
            .is_some_and(|core| core.is_sending(machine_id, session_id))
        {
            return false;
        }
        let key = (machine_id.to_owned(), session_id.to_owned());
        let held = inner.queue_of(&key);
        let shares = inner.steers().shares_queue(&key, &held, index);
        if shares {
            inner.sink.emit(AppEvent::Error(
                "Another app's message waits too, and taking yours back would drop it.".to_owned(),
            ));
            return false;
        }
        let Some(take) = inner.steers().take(&key, held, index, edit) else {
            return false;
        };
        inner.set_queue(&key, take.queue);
        let Some(waiting) = take.waiting else {
            return true;
        };

        // The sample data has no node to ask.
        if inner.offline_preview {
            let edits = inner.steers().finish(&key);
            inner.give_back(&key, edits);
            return true;
        }

        let inner = Arc::clone(inner);
        let handle = self
            .inner
            .runtime
            .spawn(async move { take_live(inner, key, waiting).await });
        self.inner.track_task(handle.abort_handle());

        true
    }

    /// Takes the newest queued message this window sent back into the field.
    pub fn take_newest_steer(&self, machine_id: &str, session_id: &str) -> bool {
        let key = (machine_id.to_owned(), session_id.to_owned());
        let held = self.inner.queue_of(&key);
        let newest = self.inner.steers().newest(&key, &held);

        newest.is_some_and(|index| self.take_queued_steer(machine_id, session_id, index, true))
    }

    /// Starts a new coding-agent session in a project or directory.
    pub fn start_session(&self, req: StartSessionRequest) {
        self.start_session_with_options(req, None, None);
    }

    /// Starts a new coding-agent session with optional initial thinking `effort` and `fast` mode.
    pub fn start_session_with_options(
        &self,
        req: StartSessionRequest,
        effort: Option<String>,
        fast: Option<bool>,
    ) {
        self.start_from(req, effort, fast, None);
    }

    pub fn continue_session(
        &self,
        source: &SessionRow,
        agent: String,
        model: Option<String>,
        prompt: String,
        images: Vec<ImageAttachment>,
        effort: Option<String>,
    ) {
        self.start_from(
            StartSessionRequest {
                machine_id: source.machine_id.clone(),
                project_id: source.project_id.clone(),
                cwd: source.cwd.clone(),
                agent,
                model,
                prompt,
                images,
                title: None,
            },
            effort,
            None,
            Some(SessionId::from(source.id.as_str())),
        );
    }

    fn start_from(
        &self,
        req: StartSessionRequest,
        effort: Option<String>,
        fast: Option<bool>,
        continues: Option<SessionId>,
    ) {
        let prompt = req.prompt.trim().to_owned();
        if prompt.is_empty() && req.images.is_empty() {
            self.inner
                .sink
                .emit(AppEvent::Error("Prompt cannot be empty.".to_owned()));
            return;
        }
        let parsed_effort = parse_effort(effort.as_deref());
        let display_prompt = prompt_display_text(&prompt, &req.images);
        let uploads: Vec<Upload> = req.images.into_iter().map(Into::into).collect();

        let agent = if req.agent.trim().is_empty() {
            "claude".to_owned()
        } else {
            req.agent.trim().to_owned()
        };
        let pending_id = format!("{PENDING_ID}{}", Uuid::new_v4().simple());
        self.inner
            .cache_uploaded_session_images(&pending_id, &uploads);
        let now_ms = transcript::now_epoch_ms();

        let (resolved_machine_id, resolved_machine_name, resolved_cwd, project_name) = {
            let snap = self.inner.read_snapshot();
            let machine = snap
                .machines
                .iter()
                .find(|m| m.id == req.machine_id)
                .or_else(|| snap.machines.iter().find(|m| m.is_local))
                .or_else(|| snap.machines.first());
            let m_id = if !req.machine_id.trim().is_empty() {
                req.machine_id.clone()
            } else {
                machine
                    .map(|m| m.id.clone())
                    .unwrap_or_else(|| "local".to_owned())
            };
            let m_name = machine
                .map(|m| m.name.clone())
                .unwrap_or_else(identity::computer_name);

            let project = req
                .project_id
                .as_deref()
                .and_then(|pid| snap.projects.iter().find(|p| p.id == pid));
            let cwd = req
                .cwd
                .clone()
                .or_else(|| {
                    req.project_id.as_deref().and_then(|pid| {
                        snap.project_places
                            .iter()
                            .find(|(p, m, _)| p == pid && m == &m_id)
                            .map(|(_, _, folder)| PathBuf::from(folder))
                    })
                })
                .or_else(|| project.and_then(|p| p.local_path.clone()));

            (m_id, m_name, cwd, project.map(|p| p.name.clone()))
        };

        let pending_key = (resolved_machine_id.clone(), pending_id.clone());
        if let Some(eff) = parsed_effort {
            self.inner
                .write_effort()
                .insert(pending_key.clone(), eff.as_ref().to_owned());
        }
        if let Some(is_fast) = fast {
            self.inner.write_fast().insert(pending_key, is_fast);
        }

        let row = SessionRow {
            is_idle: false,
            manager: false,
            id: pending_id.clone(),
            machine_id: resolved_machine_id.clone(),
            machine_name: resolved_machine_name,
            project_id: req.project_id.clone(),
            project_name,
            parent_id: None,
            title: req
                .title
                .clone()
                .unwrap_or_else(|| first_line_title(&display_prompt)),
            agent: agent.clone(),
            model: req.model.clone(),
            status: RowStatus::from_facts(RowStatusFacts {
                working: true,
                ..Default::default()
            }),
            doing: Some("Starting session...".to_owned()),
            updated_label: "just now".to_owned(),
            updated_ms: now_ms,
            changed_files: 0,
            cwd: resolved_cwd.clone(),
            branch: None,
            last_message_preview: Some(transcript::first_preview_line(&display_prompt, 140)),
            last_command: Some("Starting session...".to_owned()),
            is_running: true,
        };

        self.inner.follow_open(row.clone());
        let first_entry = ChatEntry {
            id: format!("local-{}", Uuid::new_v4().simple()),
            kind: ChatEntryKind::User,
            markdown: display_prompt,
            timestamp_label: Some("just now".to_owned()),
        };

        {
            let mut snap = self.inner.write_snapshot();
            snap.mutate_sessions(|sessions| {
                sessions.insert(0, row.clone());
                true
            });
            snap.set_open_session(Some(SessionDetail {
                context_usage: None,
                tokens: 0,
                spent_micros: None,
                row: row.clone(),
                entries: vec![first_entry.clone()],
                todos: Vec::new(),
                load: if self.inner.offline_preview {
                    TranscriptLoad::Loaded
                } else {
                    TranscriptLoad::Loading
                },
                can_reply: true,
                pending_question: None,
                queued_messages: Vec::new(),
                worktrees: Vec::new(),
                active_worktree: resolved_cwd.clone(),
                manual_worktree: false,
            }));
            if self.inner.offline_preview {
                snap.preview_transcripts_mut().insert(
                    (resolved_machine_id.clone(), pending_id.clone()),
                    (vec![first_entry], Vec::new()),
                );
            }
            let _ = snap.recompute_derived(now_ms);
        }

        self.inner.sink.emit(AppEvent::SessionsChanged);
        self.inner.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: resolved_machine_id.clone(),
            session_id: pending_id.clone(),
        });

        if self.inner.offline_preview {
            if let Some(dir) = resolved_cwd
                && dir.exists()
            {
                let scope = self.inner.read_snapshot().diff_scope;
                self.inner
                    .refresh_diff_for(dir, resolved_machine_id, pending_id, scope);
            }
            return;
        }

        let inner = Arc::clone(&self.inner);
        let model = req.model;
        let title = req.title;
        let handle = self.inner.runtime.spawn(async move {
            start_session_live(
                inner,
                pending_id,
                resolved_machine_id,
                agent,
                model,
                parsed_effort,
                fast,
                resolved_cwd,
                continues,
                prompt,
                uploads,
                title,
            )
            .await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Prewarms models and optional worktree diff for a draft composer session.
    pub fn prewarm_draft(&self, cwd: Option<PathBuf>, agent: String) {
        self.inner.cancel_prewarm();

        if self.inner.offline_preview {
            if let Some(dir) = cwd
                && dir.exists()
            {
                self.refresh_diff(dir);
            }
            return;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            if let Some(dir) = cwd
                && dir.exists()
                && let Ok(diff) = git_diff::load_worktree_diff(&dir).await
            {
                let (m_id, s_id) = {
                    let mut snap = inner.write_snapshot();
                    snap.set_open_diff(Some(diff));
                    snap.open_session
                        .as_ref()
                        .map(|s| (s.row.machine_id.clone(), s.row.id.clone()))
                        .unwrap_or_default()
                };
                inner.sink.emit(AppEvent::DiffUpdated {
                    machine_id: m_id,
                    session_id: s_id,
                });
            }

            if let Some(core) = inner.live_core()
                && !agent.trim().is_empty()
            {
                fetch_models_for_agent(&inner, &core, None, &agent).await;
            }
        });

        let mut slot = self
            .inner
            .prewarm
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Some(handle.abort_handle());
    }

    pub fn cancel_prewarm(&self) {
        self.inner.cancel_prewarm();
    }

    #[cfg(feature = "desktop")]
    pub fn collect_report(
        &self,
        period: beep_report::Period,
        version: String,
    ) -> oneshot::Receiver<Result<beep_report::Draft>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = collect_report(&inner, period, version).await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    #[cfg(feature = "desktop")]
    pub fn submit_report(
        &self,
        draft: beep_report::Draft,
        text: String,
    ) -> oneshot::Receiver<Result<String>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = submit_report(&inner, draft, text).await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    #[cfg(feature = "desktop")]
    pub fn setup_desktop(&self, ticket: Option<&str>) -> Result<oneshot::Receiver<Result<()>>> {
        let invite = ticket
            .map(|value| value.trim().parse::<beep_mesh::Invitation>())
            .transpose()
            .map_err(|_| anyhow!("Paste a valid desktop invitation."))?;
        let (reply, rx) = oneshot::channel();
        let sender = self
            .inner
            .setup
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .context("Setup is no longer waiting for a choice.")?;
        sender
            .send(SetupChoice { invite, reply })
            .map_err(|_| anyhow!("Desktop setup stopped."))?;
        Ok(rx)
    }

    #[cfg(feature = "desktop")]
    pub fn agent_sign_in(
        &self,
        machine: String,
        request: crate::sign_in::Request,
    ) -> oneshot::Receiver<Result<crate::sign_in::State>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = async {
                let core = inner
                    .live_core()
                    .context("Connect a machine before signing in.")?;
                let client = timeout(MACHINE_READ_LIMIT, core.machines.client(machine.parse()?))
                    .await
                    .context("Machine connection timed out")??;
                let state = beep_mesh::machine::sign_in(&client, &request).await?;
                if let crate::sign_in::State::Waiting { url, .. } = &state {
                    validate_sign_in_url(url)?;
                }
                Ok(state)
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn project_remote(
        &self,
        project: String,
        op: RemoteOperation,
    ) -> oneshot::Receiver<Result<RemoteReply>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = async {
                let core = inner.live_core().context("Mesh is unavailable")?;
                Ok(match op {
                    RemoteOperation::List => {
                        RemoteReply::List(core.desk.project_remotes(&project).await?)
                    }
                    RemoteOperation::Save(request) => RemoteReply::Changed(
                        core.desk.save_project_remote(&project, &request).await?,
                    ),
                    RemoteOperation::Remove(name) => RemoteReply::Changed(
                        core.desk.remove_project_remote(&project, &name).await?,
                    ),
                })
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn machine_mcp(
        &self,
        machine: String,
        request: crate::mcp_servers::Request,
    ) -> oneshot::Receiver<Result<crate::mcp_servers::Reply>> {
        use crate::mcp_servers::{PROTOCOL, Reply};
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = async {
                let core = inner
                    .live_core()
                    .context("MCP servers require a connected machine")?;
                let client = timeout(MACHINE_READ_LIMIT, core.machines.client(machine.parse()?))
                    .await
                    .context("Machine connection timed out")??;
                match client
                    .call_within(MACHINE_READ_LIMIT, PROTOCOL, &request)
                    .await?
                {
                    Reply::Refused(error) => bail!("{error}"),
                    reply => Ok(reply),
                }
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn history_machines(&self, project: &str) -> Vec<MachineSummary> {
        let snap = self.inner.read_snapshot();
        let mut machines: Vec<_> = snap
            .machines
            .iter()
            .filter(|m| {
                m.online
                    && snap
                        .project_places
                        .iter()
                        .any(|(id, host, _)| id == project && host == &m.id)
            })
            .cloned()
            .collect();
        machines.sort_by_key(|m| !m.is_local);
        machines
    }

    pub fn git_query(
        &self,
        project: String,
        machine: String,
        query: GitQuery,
    ) -> oneshot::Receiver<Result<GitResult>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = run_git_query(&inner, &project, &machine, query).await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn upload_attachment(
        &self,
        machine: String,
        session: Option<String>,
        path: PathBuf,
        destination: UploadDestination,
    ) -> tokio::sync::mpsc::Receiver<AttachmentUpload> {
        let inner = self.inner.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        let task = self.inner.runtime.spawn(async move {
            let result = tokio::select! {
                ()=tx.closed()=>return,
                result=upload_attachment(&inner,&machine,session.as_deref(),&path,destination,&tx)=>result,
            };
            let event = match result {
                Ok(path) => AttachmentUpload::Complete(path),
                Err(error) => AttachmentUpload::Failed(format!("{error:#}")),
            };
            let _ = tx.send(event).await;
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    /// Follows `row`'s session beside the open conversation, until the receiver is dropped.
    pub fn follow_side(&self, row: SessionRow) -> watch::Receiver<SideChat> {
        let (tx, rx) = watch::channel(SideChat {
            loading: true,
            ..SideChat::default()
        });
        // The sample data is all there is to show.
        if self.inner.offline_preview {
            let entries = self
                .inner
                .read_snapshot()
                .preview_transcripts
                .get(&(row.machine_id, row.id))
                .map(|pair| pair.0.clone())
                .unwrap_or_default();
            tx.send_replace(SideChat {
                entries,
                ..SideChat::default()
            });
            return rx;
        }

        let task = self
            .inner
            .runtime
            .spawn(follow_side(Arc::clone(&self.inner), row, tx));
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn session_move(
        &self,
        row: SessionRow,
        action: SessionMoveAction,
    ) -> oneshot::Receiver<Result<SessionMoveStatus>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let result = run_session_move(&inner, &row, action).await;

            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());
        rx
    }

    pub fn close_session(&self, machine_id: String, session_id: String) {
        let Some(row) = self
            .inner
            .read_snapshot()
            .session_row(&machine_id, &session_id)
            .cloned()
        else {
            return;
        };
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            if inner.offline_preview {
                inner.write_snapshot().mutate_sessions(|rows| {
                    rows.retain(|row| row.machine_id != machine_id || row.id != session_id);
                    true
                });
                inner.sink.emit(AppEvent::SessionsChanged);
                return;
            }
            match send_session_order(
                &inner,
                &machine_id,
                &session_id,
                Some(row.agent),
                Request::Close {},
            )
            .await
            {
                Ok(()) => inner.ordered(),
                Err(error) => inner
                    .sink
                    .emit(AppEvent::Error(format!("Could not close session: {error}"))),
            }
        });
        self.inner.track_task(task.abort_handle());
    }

    /// Cancels any active prewarm and stops the running turn on `(machine_id, session_id)`,
    /// sending `Request::Cancel {}` to the hosting mesh node when live.
    pub fn stop_session(&self, machine_id: String, session_id: String) {
        self.cancel_prewarm();

        if machine_id.trim().is_empty() || session_id.trim().is_empty() {
            return;
        }

        if self.inner.offline_preview {
            let now_ms = transcript::now_epoch_ms();
            let notices_changed = {
                let mut snap = self.inner.write_snapshot();
                snap.pending_questions_mut()
                    .remove(&(machine_id.clone(), session_id.clone()));

                let mut affected_project_id = None;
                let mut was_needs_you = false;
                let mut was_active = false;

                snap.mutate_sessions(|sessions| {
                    if let Some(row) = sessions
                        .iter_mut()
                        .find(|s| s.machine_id == machine_id && s.id == session_id)
                    {
                        was_needs_you = row.status == RowStatus::NeedsYou;
                        was_active = row.is_running || row.status != RowStatus::Idle;
                        affected_project_id = row.project_id.clone();
                        row.status = RowStatus::Idle;
                        row.is_idle = true;
                        row.is_running = false;
                        row.doing = None;
                        row.updated_ms = now_ms;
                        row.updated_label = "just now".to_owned();
                        true
                    } else {
                        false
                    }
                });

                if let Some(pid) = affected_project_id
                    && (was_active || was_needs_you)
                {
                    snap.mutate_projects(|projects| {
                        if let Some(proj) = projects.iter_mut().find(|p| p.id == pid) {
                            let next_active = if was_active {
                                proj.active_count.saturating_sub(1)
                            } else {
                                proj.active_count
                            };
                            let next_needs = if was_needs_you {
                                proj.needs_you_count.saturating_sub(1)
                            } else {
                                proj.needs_you_count
                            };
                            if proj.active_count != next_active
                                || proj.needs_you_count != next_needs
                            {
                                proj.active_count = next_active;
                                proj.needs_you_count = next_needs;
                                return true;
                            }
                        }
                        false
                    });
                }

                snap.update_open_session_if(
                    |open| open.row.machine_id == machine_id && open.row.id == session_id,
                    |open| {
                        open.pending_question = None;
                        open.row.status = RowStatus::Idle;
                        open.row.is_idle = true;
                        open.row.is_running = false;
                        open.row.doing = None;
                        open.row.updated_ms = now_ms;
                        open.row.updated_label = "just now".to_owned();
                    },
                );

                snap.recompute_derived(now_ms)
            };

            self.inner.sink.emit(AppEvent::SessionsChanged);
            if notices_changed {
                self.inner.sink.emit(AppEvent::NoticesChanged);
            }
            self.inner.sink.emit(AppEvent::TranscriptUpdated {
                machine_id,
                session_id,
            });
            return;
        }

        let known_agent = self
            .inner
            .read_snapshot()
            .session_row(&machine_id, &session_id)
            .map(|row| row.agent.clone());

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            stop_session_live(inner, machine_id, session_id, known_agent).await;
        });
        self.inner.track_task(handle.abort_handle());
    }

    /// Creates a one-use invitation scoped to the requested device role.
    pub fn mint_pairing_ticket(
        &self,
        target: PairingTarget,
    ) -> tokio::sync::oneshot::Receiver<Result<String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self.inner.offline_preview {
            let preview_code = format!(
                "BEEPJOIN3{}",
                Uuid::new_v4().simple().to_string().to_ascii_uppercase()
            );
            let _ = tx.send(Ok(preview_code));
            return rx;
        }

        let inner = Arc::clone(&self.inner);
        let handle = self.inner.runtime.spawn(async move {
            let result = match inner.live_core() {
                Some(core) => {
                    let ttl = Duration::from_secs(300);
                    match target {
                        PairingTarget::Phone => core.mesh.invite_observer(ttl).await,
                        PairingTarget::Desktop => {
                            core.mesh.invite(beep_mesh::DeviceKind::Desktop, ttl).await
                        }
                        PairingTarget::Node => {
                            core.mesh.invite(beep_mesh::DeviceKind::Node, ttl).await
                        }
                    }
                }
                .map(|ticket| {
                    use iroh_tickets::Ticket as _;
                    beep_mesh::ShortTicket::from(&ticket)
                        .encode_string()
                        .to_ascii_uppercase()
                })
                .context("minting mesh pairing ticket"),
                None => Err(anyhow!("Mesh is still opening; try again in a moment.")),
            };
            let _ = tx.send(result);
        });
        self.inner.track_task(handle.abort_handle());
        rx
    }

    pub fn read_file_text(&self, path: &Path) -> Result<String> {
        Ok(std::fs::read_to_string(path)?)
    }
}

impl Inner {
    fn new(
        paths: AppPaths,
        sink: SharedSink,
        runtime: tokio::runtime::Handle,
        snapshot: Snapshot,
        offline_preview: bool,
        core: Arc<RwLock<Option<Arc<LiveCore>>>>,
        shared: Option<Shared>,
    ) -> Arc<Self> {
        let shared = shared.unwrap_or_else(|| Shared {
            steers: Arc::default(),
            effort: Arc::new(ThinkingPreferences::load(&paths)),
            notes: Arc::new(Notes::load(paths.root().to_path_buf())),
            #[cfg(feature = "desktop")]
            updates: Arc::new(watch::Sender::new(None)),
        });
        Arc::new(Self {
            #[cfg(feature = "desktop")]
            setup: Mutex::new(None),
            paths,
            sink,
            runtime,
            snapshot: RwLock::new(snapshot),
            effort: shared.effort,
            notes: shared.notes,
            #[cfg(feature = "desktop")]
            updates: shared.updates,
            window: Uuid::new_v4(),
            fast: RwLock::new(HashMap::new()),
            session_images: Mutex::new(SessionImageCache::default()),
            core,
            tasks: Mutex::new(Vec::new()),
            prewarm: Mutex::new(None),
            following: Mutex::default(),
            steers: shared.steers,
            history: RwLock::default(),
            history_request: Mutex::default(),
            diff_seq: AtomicU64::new(0),
            files_seq: AtomicU64::new(0),
            diff_loading: AtomicBool::new(false),
            diff_rev: AtomicU64::new(1),
            session_rev: AtomicU64::new(1),
            snapshot_rev: AtomicU64::new(1),
            ui_cache_dirty: AtomicBool::new(false),
            ui_cache_saving: AtomicBool::new(false),
            offline_preview,
            task_lookups: Mutex::default(),
            adopted: Mutex::default(),
        })
    }

    fn lock_task_lookups(&self) -> std::sync::MutexGuard<'_, HashSet<(String, String)>> {
        self.task_lookups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_adopted(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), SessionRow>> {
        self.adopted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read_snapshot(&self) -> RwLockReadGuard<'_, Snapshot> {
        self.snapshot.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_snapshot(&self) -> SnapshotGuard<'_> {
        SnapshotGuard {
            guard: self
                .snapshot
                .write()
                .unwrap_or_else(PoisonError::into_inner),
            inner: self,
            diff_dirty: false,
            session_dirty: false,
            snapshot_dirty: false,
        }
    }

    fn save_effort(&self, key: EffortKey, level: Option<String>) {
        let prefs = self.effort.clone();
        let path = self.paths.root().join("thinking.json");
        let sink = self.sink.clone();
        let write = move || {
            let mut saved = prefs.saved.lock().unwrap_or_else(PoisonError::into_inner);
            if prefs
                .selected
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&key)
                != level.as_ref()
            {
                return;
            }
            if let Some(value) = level {
                saved.insert(key, value);
            } else {
                saved.remove(&key);
            }
            let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
            let result = (|| -> Result<()> {
                std::fs::write(&tmp, serde_json::to_vec(&saved.iter().collect::<Vec<_>>())?)?;
                std::fs::rename(&tmp, path)?;
                Ok(())
            })();
            if let Err(error) = result {
                let _ = std::fs::remove_file(tmp);
                sink.emit(AppEvent::Error(format!(
                    "Could not save thinking level: {error}"
                )));
            }
        };
        if self.offline_preview {
            write();
        } else {
            self.runtime.spawn_blocking(write);
        }
    }

    fn read_effort(&self) -> RwLockReadGuard<'_, HashMap<(String, String), String>> {
        self.effort
            .selected
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn write_effort(&self) -> RwLockWriteGuard<'_, HashMap<(String, String), String>> {
        self.effort
            .selected
            .write()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn read_fast(&self) -> RwLockReadGuard<'_, HashMap<(String, String), bool>> {
        self.fast.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_fast(&self) -> RwLockWriteGuard<'_, HashMap<(String, String), bool>> {
        self.fast.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_session_images(&self) -> std::sync::MutexGuard<'_, SessionImageCache> {
        self.session_images
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn cache_uploaded_session_images(&self, session_id: &str, uploads: &[Upload]) {
        if uploads.is_empty() {
            return;
        }
        let mut cache = self.lock_session_images();
        for upload in uploads {
            let key = beep_proto::image_key(&upload.data);
            let bytes: Arc<[u8]> = Arc::from(upload.data.as_slice());
            if !session_id.is_empty() {
                cache.insert_full_bytes(session_id, &key, Arc::clone(&bytes));
            }
            cache.insert_full_bytes("", &key, bytes);
        }
    }

    fn schedule_ui_cache_save(self: &Arc<Self>) {
        if self.offline_preview {
            return;
        }
        self.ui_cache_dirty.store(true, Ordering::Release);
        if self
            .ui_cache_saving
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let inner = Arc::clone(self);
        let handle = self.runtime.spawn(async move {
            loop {
                if !inner.ui_cache_dirty.swap(false, Ordering::AcqRel) {
                    inner.ui_cache_saving.store(false, Ordering::Release);
                    if inner.ui_cache_dirty.load(Ordering::Acquire)
                        && inner
                            .ui_cache_saving
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        continue;
                    }
                    break;
                }

                let cache = {
                    let snap = inner.read_snapshot();
                    UiStartupCache {
                        machines: snap.machines.to_vec(),
                        projects: snap.projects.to_vec(),
                        sessions: snap
                            .sessions
                            .iter()
                            .filter(|row| !row.id.starts_with(PENDING_ID))
                            .cloned()
                            .collect(),
                    }
                };
                let path = ui_cache_path(&inner.paths);
                let _ =
                    tokio::task::spawn_blocking(move || save_ui_startup_cache_sync(&path, &cache))
                        .await;
            }
        });
        self.track_task(handle.abort_handle());
    }

    fn live_core(&self) -> Option<Arc<LiveCore>> {
        self.core
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn track_task(&self, handle: AbortHandle) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|h| !h.is_finished());
        tasks.push(handle);
    }

    /// Follows `row`'s session into the open conversation, in place of the one before.
    fn follow_open(self: &Arc<Self>, row: SessionRow) {
        let mut following = self
            .following
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(before) = following.take() {
            before.task.abort();
        }

        // One that is still starting has nothing to follow yet.
        if row.id.starts_with(PENDING_ID) {
            return;
        }
        let (machine_id, session_id) = (row.machine_id.clone(), row.id.clone());
        let task = self.runtime.spawn(follow_open(Arc::clone(self), row));
        self.track_task(task.abort_handle());
        *following = Some(Following {
            machine_id,
            session_id,
            task: task.abort_handle(),
        });
    }

    /// Follows the open conversation unless something already does: one that ended is followed no
    /// more until it goes on.
    fn keep_following(self: &Arc<Self>, wanted: impl FnOnce(&SessionRow) -> bool) {
        let row = self
            .read_snapshot()
            .open_session
            .as_ref()
            .filter(|open| wanted(&open.row))
            .map(|open| open.row.clone());
        let Some(row) = row else {
            return;
        };
        let followed = self
            .following
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|now| {
                now.machine_id == row.machine_id
                    && now.session_id == row.id
                    && !now.task.is_finished()
            });

        if !followed {
            self.follow_open(row);
        }
    }

    fn follow_if_ended(self: &Arc<Self>, machine_id: &str, session_id: &str) {
        self.keep_following(|row| row.machine_id == machine_id && row.id == session_id);
    }

    /// Follows an open conversation that ended and that another device started again.
    fn follow_if_running(self: &Arc<Self>) {
        self.keep_following(|row| row.is_running || row.status == RowStatus::NeedsYou);
    }

    fn cancel_prewarm(&self) {
        let mut slot = self.prewarm.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(handle) = slot.take() {
            handle.abort();
        }
    }

    fn set_banner(&self, banner: MeshBanner) {
        let changed = self.write_snapshot().set_banner(banner.clone());
        if changed {
            self.sink.emit(AppEvent::MeshStatusChanged(banner));
        }
    }

    fn emit_devices_changed(&self) {
        #[cfg(feature = "desktop")]
        self.sink.emit(AppEvent::DevicesChanged);
    }

    fn emit_device_frame(&self, frame: DeviceScreenFrame) {
        #[cfg(feature = "desktop")]
        self.sink.emit(AppEvent::DeviceFrameUpdated(frame));
        #[cfg(not(feature = "desktop"))]
        let _ = frame;
    }

    fn publish_voice_changes(&self, publish: bool) {
        #[cfg(feature = "desktop")]
        if publish {
            // One publisher drains in mutation order while callbacks can reenter the controller.
            loop {
                let state = {
                    let mut snap = self.write_snapshot();
                    let Some(state) = snap
                        .guard
                        .voice_events
                        .as_mut()
                        .and_then(VecDeque::pop_front)
                    else {
                        snap.guard.voice_events = None;
                        return;
                    };
                    state
                };
                self.sink.emit(AppEvent::VoiceChanged(state));
            }
        }
        #[cfg(not(feature = "desktop"))]
        let _ = publish;
    }

    fn refresh_files_for(self: &Arc<Self>, machine_id: String, root: PathBuf) {
        let seq = self.files_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let inner = Arc::clone(self);
        let handle = self.runtime.spawn(async move {
            refresh_files_async(&inner, machine_id, root, seq, false).await;
        });
        self.track_task(handle.abort_handle());
    }

    fn refresh_diff_for(
        self: &Arc<Self>,
        cwd: PathBuf,
        machine_id: String,
        session_id: String,
        scope: DiffScope,
    ) -> Option<JoinHandle<()>> {
        // Always anchor worktree enumeration and `resolve_active_worktree` on the open session's
        // canonical `row.cwd` when `cwd` belongs to that session's repo/worktrees, so callers
        // passing `active_worktree` never invert `wt.own` on linked worktrees.
        let cwd = {
            let snap = self.read_snapshot();
            snap.open_session
                .as_ref()
                .filter(|open| {
                    if !session_id.is_empty() {
                        open.row.id == session_id
                            && (machine_id.is_empty() || open.row.machine_id == machine_id)
                    } else {
                        machine_id.is_empty() || open.row.machine_id == machine_id
                    }
                })
                .and_then(|open| {
                    let row_cwd = open
                        .row
                        .cwd
                        .as_ref()
                        .filter(|p| !p.as_os_str().is_empty())?;
                    let belongs_to_open = worktree::paths_match(&cwd, row_cwd)
                        || open
                            .active_worktree
                            .as_deref()
                            .is_some_and(|active| worktree::paths_match(&cwd, active))
                        || open
                            .worktrees
                            .iter()
                            .any(|wt| worktree::paths_match(&cwd, &wt.path))
                        || worktree::path_is_within_norm(
                            &worktree::normalize_path_str(&cwd.to_string_lossy()),
                            &worktree::normalize_path_str(&row_cwd.to_string_lossy()),
                        );
                    belongs_to_open.then(|| row_cwd.clone())
                })
                .unwrap_or(cwd)
        };

        if self.offline_preview && !has_git_marker(&cwd) {
            return None;
        }
        let seq = self.diff_seq.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut snap = self.write_snapshot();
            snap.set_diff_loading(true);
            snap.bump_diff_revision();
        }
        self.sink.emit(AppEvent::DiffUpdated {
            machine_id: machine_id.clone(),
            session_id: session_id.clone(),
        });
        let inner = Arc::clone(self);
        let handle = self.runtime.spawn(async move {
            let mut client_opt = None;
            let mut is_local_machine = false;

            if let Some(core) = inner.live_core()
                && let Ok(machine) = machine_id.parse::<EndpointId>()
            {
                is_local_machine = machine == core.me;
                if let Ok(client) = core.machines.client(machine).await {
                    client_opt = Some(client);
                }
            }

            let worktrees: Vec<WorktreeSummary> = if let Some(ref client) = client_opt {
                let sid_opt =
                    (!session_id.is_empty()).then(|| Into::<SessionId>::into(session_id.as_str()));
                let cwd_str = cwd.to_string_lossy().into_owned();
                match timeout(
                    MACHINE_READ_LIMIT,
                    sessions::worktrees(client, &cwd_str, sid_opt.as_ref()),
                )
                .await
                {
                    Ok(Ok(NodeWork::Done(proto_worktrees))) => proto_worktrees
                        .into_iter()
                        .map(WorktreeSummary::from)
                        .collect(),
                    _ if cwd.exists() => worktree::list_local_worktrees(&cwd).await,
                    _ => Vec::new(),
                }
            } else if cwd.exists() {
                worktree::list_local_worktrees(&cwd).await
            } else {
                Vec::new()
            };

            let (known_branch, entries, manual_pick) = {
                let snap = inner.read_snapshot();
                let open_match = snap
                    .open_session
                    .as_ref()
                    .filter(|open| session_row_matches(&open.row, &machine_id, &session_id, &cwd));

                let branch = open_match
                    .and_then(|open| open.row.branch.clone())
                    .or_else(|| {
                        snap.sessions
                            .iter()
                            .find(|s| session_row_matches(s, &machine_id, &session_id, &cwd))
                            .and_then(|s| s.branch.clone())
                    })
                    .filter(|b| !b.trim().is_empty());

                let entries = if let Some(open) = open_match {
                    open.entries.clone()
                } else if let Some((preview_entries, _)) = snap
                    .preview_transcripts
                    .get(&(machine_id.clone(), session_id.clone()))
                {
                    preview_entries.clone()
                } else {
                    Vec::new()
                };

                let manual = snap
                    .manual_worktrees
                    .get(&(machine_id.clone(), session_id.clone()))
                    .cloned()
                    .or_else(|| {
                        open_match
                            .filter(|open| open.manual_worktree)
                            .and_then(|open| open.active_worktree.clone())
                    });

                (branch, entries, manual)
            };

            let manual_still_valid = manual_pick.as_deref().is_some_and(|pick| {
                !pick.as_os_str().is_empty()
                    && (worktrees.is_empty()
                        || worktrees.iter().any(|wt| {
                            worktree::paths_match(&wt.path, pick)
                                || (wt.own && worktree::paths_match(&cwd, pick))
                        }))
            });
            let effective_manual = manual_still_valid.then_some(manual_pick).flatten();

            let active_worktree = worktree::resolve_active_worktree(
                &cwd,
                known_branch.as_deref(),
                &worktrees,
                &entries,
                effective_manual.as_deref(),
            );

            let active_wt_branch = worktrees
                .iter()
                .find(|wt| {
                    worktree::paths_match(&wt.path, &active_worktree)
                        || (wt.own && worktree::paths_match(&cwd, &active_worktree))
                })
                .and_then(|wt| wt.branch.clone())
                .filter(|b| !b.trim().is_empty());

            if inner.diff_seq.load(Ordering::Acquire) == seq {
                let mut emit_worktrees = false;
                let mut refresh_active_files = false;
                {
                    let mut snap = inner.write_snapshot();
                    if inner.diff_seq.load(Ordering::Acquire) == seq {
                        if !manual_still_valid {
                            snap.manual_worktrees_mut()
                                .remove(&(machine_id.clone(), session_id.clone()));
                        }
                        let matched_open = snap.open_session.as_ref().is_some_and(|open| {
                            session_row_matches(&open.row, &machine_id, &session_id, &cwd)
                        });
                        if matched_open {
                            emit_worktrees = true;
                            if snap.open_files_root.as_ref() != Some(&active_worktree) {
                                refresh_active_files = true;
                            }
                            let active_opt = Some(active_worktree.clone());
                            let wt_changed = snap.open_session.as_ref().is_some_and(|open| {
                                open.worktrees != worktrees
                                    || open.active_worktree != active_opt
                                    || open.manual_worktree != manual_still_valid
                            });
                            if wt_changed {
                                snap.update_open_session_if(
                                    |_| true,
                                    |open| {
                                        open.worktrees = worktrees;
                                        open.active_worktree = active_opt;
                                        open.manual_worktree = manual_still_valid;
                                    },
                                );
                            }
                        }
                    }
                }
                if emit_worktrees {
                    inner.sink.emit(AppEvent::WorktreesUpdated);
                }
                if refresh_active_files {
                    inner.refresh_files_for(machine_id.clone(), active_worktree.clone());
                }
            }

            let mut remote_result: Option<Result<WorktreeDiff>> = None;

            if let Some(ref client) = client_opt {
                let ask = DiffAsk {
                    root: active_worktree.to_string_lossy().into_owned(),
                    base: match scope {
                        DiffScope::Branch => String::new(),
                        DiffScope::Uncommitted => "@".to_owned(),
                    },
                    head: String::new(),
                    only: Vec::new(),
                    lockfiles: false,
                    context: 3,
                };
                match timeout(DIFF_READ_LIMIT, sessions::diff(client, ask)).await {
                    Ok(Ok(NodeWork::Done(work_diff))) => {
                        let branch = match active_wt_branch.clone().or(known_branch) {
                            Some(branch) => Some(branch),
                            None if is_local_machine && active_worktree.exists() => {
                                git_diff::read_branch(&active_worktree).await
                            }
                            None => None,
                        };
                        remote_result = Some(Ok(git_diff::from_proto_work_diff(work_diff, branch)));
                    }
                    Ok(Ok(NodeWork::Refused(reason))) => {
                        remote_result = Some(Err(anyhow!(
                            "diff refused for {}: {reason}",
                            active_worktree.display()
                        )));
                    }
                    Ok(Err(err)) => {
                        remote_result = Some(Err(anyhow!("{err:#}")));
                    }
                    Err(_) => {
                        remote_result = Some(Err(anyhow!(
                            "timed out loading diff for {}",
                            active_worktree.display()
                        )));
                    }
                }
            }

            let outcome = match remote_result {
                Some(Ok(diff)) => Ok(diff),
                Some(Err(_)) if active_worktree.exists() => {
                    git_diff::load_worktree_diff_with_scope(&active_worktree, scope)
                        .await
                        .map(|mut diff| {
                            if let Some(ref wt_branch) = active_wt_branch {
                                diff.branch = Some(wt_branch.clone());
                            }
                            diff
                        })
                }
                Some(Err(err)) => Err(err),
                None if active_worktree.exists() => {
                    git_diff::load_worktree_diff_with_scope(&active_worktree, scope)
                        .await
                        .map(|mut diff| {
                            if let Some(ref wt_branch) = active_wt_branch {
                                diff.branch = Some(wt_branch.clone());
                            }
                            diff
                        })
                }
                None => Err(anyhow!(
                    "working directory is not available locally: {}",
                    active_worktree.display()
                )),
            };

            if inner.diff_seq.load(Ordering::Acquire) != seq {
                return;
            }

            match outcome {
                Ok(diff) => {
                    let changed_files = diff.file_count();
                    let branch = diff.branch.clone();
                    let applied = {
                        let mut snap = inner.write_snapshot();
                        if inner.diff_seq.load(Ordering::Acquire) != seq {
                            false
                        } else {
                            snap.set_diff_loading(false);
                            snap.set_open_diff(Some(diff));
                            snap.update_open_session_if(
                                |open| {
                                    session_row_matches(&open.row, &machine_id, &session_id, &cwd)
                                        && ((scope == DiffScope::Branch
                                            && open.row.changed_files != changed_files)
                                            || (branch.is_some() && open.row.branch != branch))
                                },
                                |open| {
                                    if scope == DiffScope::Branch {
                                        open.row.changed_files = changed_files;
                                    }
                                    if branch.is_some() {
                                        open.row.branch = branch.clone();
                                    }
                                },
                            );
                            snap.mutate_sessions(|sessions| {
                                let mut any = false;
                                for row in sessions {
                                    if session_row_matches(row, &machine_id, &session_id, &cwd) {
                                        if scope == DiffScope::Branch
                                            && row.changed_files != changed_files
                                        {
                                            row.changed_files = changed_files;
                                            any = true;
                                        }
                                        if branch.is_some() && row.branch != branch {
                                            row.branch = branch.clone();
                                            any = true;
                                        }
                                    }
                                }
                                any
                            });
                            true
                        }
                    };
                    if applied {
                        inner.sink.emit(AppEvent::DiffUpdated {
                            machine_id,
                            session_id,
                        });
                    }
                }
                Err(err) => {
                    let cleared_loading = {
                        let mut snap = inner.write_snapshot();
                        if inner.diff_seq.load(Ordering::Acquire) != seq {
                            false
                        } else {
                            snap.set_diff_loading(false);
                            snap.bump_diff_revision();
                            true
                        }
                    };
                    if cleared_loading {
                        tracing::debug!(
                            "worktree diff failed for {}: {err:#}",
                            active_worktree.display()
                        );
                        inner.sink.emit(AppEvent::DiffUpdated {
                            machine_id,
                            session_id,
                        });
                        inner.sink.emit(AppEvent::Error(format!("{err}")));
                    }
                }
            }
        });
        self.track_task(handle.abort_handle());
        Some(handle)
    }

    fn load_diff_file_for(
        self: &Arc<Self>,
        machine_id: String,
        session_id: String,
        active_root: PathBuf,
        scope: DiffScope,
        file_path: String,
        expected_seq: u64,
    ) {
        if self.offline_preview && !has_git_marker(&active_root) {
            return;
        }

        let inner = Arc::clone(self);
        let handle = self.runtime.spawn(async move {
            let mut remote_result: Option<Result<Option<DiffFile>>> = None;

            if let Some(core) = inner.live_core()
                && let Ok(machine) = parse_target_machine(&machine_id, core.me)
                && let Ok(client) = core.machines.client(machine).await
            {
                let ask = DiffAsk {
                    root: active_root.to_string_lossy().into_owned(),
                    base: match scope {
                        DiffScope::Branch => String::new(),
                        DiffScope::Uncommitted => "@".to_owned(),
                    },
                    head: String::new(),
                    only: vec![file_path.clone()],
                    lockfiles: true,
                    context: 3,
                };
                match timeout(DIFF_READ_LIMIT, sessions::diff(&client, ask)).await {
                    Ok(Ok(NodeWork::Done(work_diff))) => {
                        let mut files = git_diff::from_proto_work_diff(work_diff, None).files;
                        let matched = files
                            .iter()
                            .position(|f| f.path == file_path)
                            .map(|idx| files.swap_remove(idx))
                            .or_else(|| files.into_iter().next());
                        remote_result = Some(Ok(matched));
                    }
                    Ok(Ok(NodeWork::Refused(reason))) => {
                        remote_result = Some(Err(anyhow!(
                            "diff refused for {} in {}: {reason}",
                            file_path,
                            active_root.display()
                        )));
                    }
                    Ok(Err(err)) => {
                        remote_result = Some(Err(anyhow!("{err:#}")));
                    }
                    Err(_) => {
                        remote_result = Some(Err(anyhow!(
                            "timed out loading diff for {} in {}",
                            file_path,
                            active_root.display()
                        )));
                    }
                }
            }

            let outcome = match remote_result {
                Some(Ok(loaded)) => Ok(loaded),
                Some(Err(_)) | None if active_root.exists() => {
                    git_diff::load_worktree_file_diff(&active_root, scope, &file_path).await
                }
                Some(Err(err)) => Err(err),
                None => Err(anyhow!(
                    "working directory is not available locally: {}",
                    active_root.display()
                )),
            };

            if inner.diff_seq.load(Ordering::Acquire) != expected_seq {
                return;
            }

            match outcome {
                Ok(loaded) => {
                    let applied = {
                        let mut snap = inner.write_snapshot();
                        let still_same_session = snap.open_session.as_ref().is_some_and(|open| {
                            if !session_id.is_empty() {
                                open.row.id == session_id
                                    && (machine_id.is_empty() || open.row.machine_id == machine_id)
                            } else {
                                machine_id.is_empty() || open.row.machine_id == machine_id
                            }
                        });
                        if inner.diff_seq.load(Ordering::Acquire) != expected_seq
                            || !still_same_session
                        {
                            false
                        } else {
                            snap.update_open_diff_file(&file_path, loaded)
                        }
                    };
                    if applied {
                        inner.sink.emit(AppEvent::DiffUpdated {
                            machine_id,
                            session_id,
                        });
                    }
                }
                Err(err) => {
                    tracing::debug!(
                        "single-file diff failed for {} in {}: {err:#}",
                        file_path,
                        active_root.display()
                    );
                    inner.sink.emit(AppEvent::Error(format!("{err}")));
                }
            }
        });
        self.track_task(handle.abort_handle());
    }

    fn sync_mesh_snapshot(self: &Arc<Self>, core: &LiveCore) {
        let MeshView {
            mut machines,
            mut projects,
            project_groups,
            places,
            banner,
        } = build_mesh_view(core);

        let now_ms = transcript::now_epoch_ms();
        let (banner_changed, machines_changed, projects_changed, notices_changed) = {
            let mut snap = self.write_snapshot();

            // Preserve live status/stats and session counts until their stream or session pass updates.
            for machine in &mut machines {
                if let Some(prev) = snap.machines.iter().find(|m| m.id == machine.id) {
                    machine.running_sessions = prev.running_sessions;
                    if machine.free_disk_bytes.is_none() {
                        machine.free_disk_bytes = prev.free_disk_bytes;
                    }
                    if machine.total_disk_bytes.is_none() {
                        machine.total_disk_bytes = prev.total_disk_bytes;
                    }
                    if machine.platform.is_none() {
                        machine.platform.clone_from(&prev.platform);
                    }
                }
            }
            for project in &mut projects {
                if let Some(prev) = snap.projects.iter().find(|p| p.id == project.id) {
                    project.active_count = prev.active_count;
                    project.needs_you_count = prev.needs_you_count;
                    project.last_activity_ms = prev.last_activity_ms;
                }
            }

            let b_changed = snap.set_banner(banner.clone());
            if machines.iter().any(|machine| {
                machine.online
                    && !snap
                        .machines
                        .iter()
                        .any(|previous| previous.id == machine.id && previous.online)
            }) {
                self.lock_session_images().clear_missing();
            }
            let m_changed = snap.set_machines(machines);
            let proj_changed = snap.set_projects(projects);
            let places_changed = snap.set_project_places(places);
            let groups_changed = snap.set_project_groups(project_groups);
            let found_changed = (m_changed || places_changed) && snap.sync_found_folders(core);
            if places_changed {
                core.relist();
            }
            let p_changed = proj_changed || places_changed || groups_changed || found_changed;

            let n_changed = snap.recompute_derived(now_ms);
            (b_changed, m_changed, p_changed, n_changed)
        };

        if banner_changed {
            self.sink.emit(AppEvent::MeshStatusChanged(banner));
        }
        if machines_changed {
            self.sink.emit(AppEvent::MachinesChanged);
        }
        if projects_changed {
            self.sink.emit(AppEvent::ProjectsChanged);
        }
        if notices_changed {
            self.sink.emit(AppEvent::NoticesChanged);
        }
        if machines_changed || projects_changed {
            self.schedule_ui_cache_save();
        }
    }
}

#[cfg(feature = "desktop")]
struct RunningDictation {
    id: Uuid,
    stop: Option<oneshot::Sender<()>>,
    task: AbortHandle,
}

#[cfg(feature = "desktop")]
async fn run_voice_dictation(
    inner: Arc<Inner>,
    id: Uuid,
    provider: dictation::Provider,
    stop: oneshot::Receiver<()>,
) {
    let mut usage = DictationUsage {
        inner: &inner,
        billed: matches!(provider, dictation::Provider::ElevenLabs(..)),
        ms: 0,
    };
    let outcome = dictation::run(
        provider,
        stop,
        |update| {
            let publish = {
                let mut snap = inner.write_snapshot();
                if !snap
                    .dictation
                    .as_ref()
                    .is_some_and(|running| running.id == id)
                {
                    return;
                }
                let voice = snap.voice_mut();
                match update {
                    dictation::Update::Level(level) => {
                        if voice.status != VoiceStatus::Listening || voice.audio_level == level {
                            return;
                        }
                        voice.audio_level = level;
                    }
                    dictation::Update::Partial(text) => voice.set_partial_transcript(text),
                    dictation::Update::Committed(text) => voice.commit(&text),
                }
                snap.queue_voice_changed()
            };
            inner.publish_voice_changes(publish);
        },
        &mut usage.ms,
    )
    .await;
    if let Some(record) = usage.record() {
        let _ = record.await;
    }

    let publish = {
        let mut snap = inner.write_snapshot();
        if !snap
            .dictation
            .as_ref()
            .is_some_and(|running| running.id == id)
        {
            return;
        }
        snap.guard.dictation = None;
        match outcome {
            Ok(()) => {
                let voice = snap.voice_mut();
                let partial = std::mem::take(&mut voice.partial_transcript);
                voice.finish_transcription(partial);
            }
            Err(error) => snap.voice_mut().set_error(error),
        }
        snap.queue_voice_changed()
    };
    inner.publish_voice_changes(publish);
}

#[cfg(feature = "desktop")]
struct DictationUsage<'a> {
    inner: &'a Arc<Inner>,
    billed: bool,
    ms: u64,
}

#[cfg(feature = "desktop")]
impl DictationUsage<'_> {
    fn record(&mut self) -> Option<tokio::task::JoinHandle<()>> {
        let ms = std::mem::take(&mut self.ms);
        if !self.billed || ms == 0 {
            return None;
        }
        let inner = Arc::clone(self.inner);
        Some(self.inner.runtime.spawn_blocking(move || {
            if let Err(error) = usage::record_dictated_voice_ms(inner.paths.root(), ms) {
                tracing::warn!("Could not save dictation usage: {error}");
                return;
            }
            let (today_ms, month_ms) = usage::load_dictated_voice_ms(inner.paths.root());
            let changed = {
                let mut snap = inner.write_snapshot();
                let mut next = (*snap.usage).clone();
                next.set_dictated_voice_ms(today_ms, month_ms);
                snap.set_usage(next)
            };
            if changed {
                inner.sink.emit(AppEvent::UsageChanged);
            }
            if let Some(core) = inner.live_core() {
                core.refresh_usage.notify_one();
            }
        }))
    }
}

#[cfg(feature = "desktop")]
impl Drop for DictationUsage<'_> {
    fn drop(&mut self) {
        // Cancellation still bills audio already queued to ElevenLabs.
        self.record();
    }
}

fn ui_cache_path(paths: &AppPaths) -> PathBuf {
    paths.root().join(UI_STARTUP_CACHE_FILE)
}

fn load_ui_startup_cache(path: &Path) -> Option<UiStartupCache> {
    let bytes = std::fs::read(path).ok()?;
    beep_proto::lenient::from_slice::<UiStartupCache>(&bytes).ok()
}

fn save_ui_startup_cache_sync(path: &Path, cache: &UiStartupCache) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating ui cache dir {}", parent.display()))?;
    }
    let bytes = rmp_serde::to_vec(cache).context("encoding ui startup cache")?;
    let tmp_path = path.with_file_name(format!(
        ".{UI_STARTUP_CACHE_FILE}.tmp.{}",
        Uuid::new_v4().simple()
    ));
    std::fs::write(&tmp_path, &bytes)
        .with_context(|| format!("writing temp ui cache {}", tmp_path.display()))?;
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| format!("renaming ui cache to {}", path.display()));
    }
    Ok(())
}

fn hydrate_ui_startup_cache(inner: &Inner, cached: UiStartupCache) {
    let now_ms = transcript::now_epoch_ms();
    {
        let mut snap = inner.write_snapshot();
        snap.set_machines(cached.machines);
        snap.set_projects(cached.projects);
        snap.set_sessions(cached.sessions);
        let _ = snap.recompute_derived(now_ms);
    }
    inner.sink.emit(AppEvent::MachinesChanged);
    inner.sink.emit(AppEvent::ProjectsChanged);
    inner.sink.emit(AppEvent::SessionsChanged);
    inner.sink.emit(AppEvent::NoticesChanged);
}

fn parse_effort(raw: Option<&str>) -> Option<Effort> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "off" => Some(Effort::Off),
        "minimal" => Some(Effort::Minimal),
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "xhigh" | "x-high" | "x_high" => Some(Effort::Xhigh),
        "max" => Some(Effort::Max),
        "none" => Some(Effort::None),
        "ultra" => Some(Effort::Ultra),
        _ => lower.parse::<Effort>().ok(),
    }
}

#[cfg(feature = "desktop")]
fn validate_sign_in_url(value: &str) -> Result<()> {
    let url = url::Url::parse(value).context("Invalid sign-in link")?;
    anyhow::ensure!(
        value.starts_with("https://")
            && url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && !value.contains(['\\', '\n', '\r']),
        "Expected a secure sign-in link without credentials"
    );
    Ok(())
}

#[cfg(feature = "desktop")]
async fn setup_desktop(
    inner: &Inner,
    dir: &Path,
    endpoint: &iroh::Endpoint,
    name: &str,
) -> Result<Mesh> {
    loop {
        let (tx, rx) = oneshot::channel();
        *inner.setup.lock().unwrap_or_else(PoisonError::into_inner) = Some(tx);
        inner.set_banner(MeshBanner::Unpaired);
        let choice = rx.await.context("Desktop setup stopped")?;
        let result = match choice.invite {
            None => Mesh::create(dir, endpoint.clone(), name).await,
            Some(invite) => Mesh::join(dir, endpoint.clone(), invite, name).await,
        };
        match result {
            Ok(mesh) => {
                inner.set_banner(MeshBanner::Opening);
                let _ = choice.reply.send(Ok(()));
                return Ok(mesh);
            }
            Err(error) => {
                let _ = choice.reply.send(Err(error.into()));
            }
        }
    }
}

async fn boot_live(inner: Arc<Inner>) {
    if let Err(err) = boot_live_inner(&inner).await {
        let message = format!("{err:#}");
        tracing::warn!("mesh boot failed: {message}");
        inner.set_banner(MeshBanner::Failed(message.clone()));
        inner.sink.emit(AppEvent::Error(message));
    }
}

async fn boot_live_inner(inner: &Arc<Inner>) -> Result<()> {
    // Hydrate cached machines, projects, and sessions first so the UI renders populated in < 5ms
    // before spawning CLI probes, binding sockets, or dialing QUIC peers.
    let ui_cache_file = ui_cache_path(&inner.paths);
    if let Ok(Some(cached_ui)) =
        tokio::task::spawn_blocking(move || load_ui_startup_cache(&ui_cache_file)).await
    {
        hydrate_ui_startup_cache(inner, cached_ui);
    }

    #[cfg(feature = "desktop")]
    let detect_handle = if local_node_disabled() {
        None
    } else {
        let detect_dir = inner.paths.local_node_dir();
        Some(tokio::task::spawn_blocking(move || {
            let _ = std::fs::create_dir_all(&detect_dir);
            beep_node::agents::detect(&[], Some(&detect_dir))
        }))
    };

    // Hydrate cached usage.msgpack, load identity, and query hostname concurrently off async workers.
    let cached_usage_path = inner.paths.usage_file();
    let voice_root = inner.paths.root().to_path_buf();
    let usage_task = tokio::task::spawn_blocking(move || {
        let (today_ms, month_ms) = usage::load_dictated_voice_ms(&voice_root);
        let mut snap = usage::load_cached_usage_file(&cached_usage_path).unwrap_or_default();
        snap.set_dictated_voice_ms(today_ms, month_ms);
        (snap != UsageSnapshot::default()).then_some(snap)
    });
    let key_path = inner.paths.identity_key();
    let identity_task = tokio::task::spawn_blocking(move || identity::load_or_create(&key_path));
    let name_task = tokio::task::spawn_blocking(identity::computer_name);

    let (cached_usage_res, identity_res, name_res) =
        tokio::join!(usage_task, identity_task, name_task);

    if let Ok(Some(cached_usage)) = cached_usage_res {
        let changed = inner.write_snapshot().set_usage(cached_usage);
        if changed {
            inner.sink.emit(AppEvent::UsageChanged);
        }
    }

    let identity = identity_res.context("identity task panicked")??;
    let machine_name = name_res.unwrap_or_else(|_| "Computer".to_owned());

    let endpoint = bind_endpoint(
        identity::secret_key(&identity),
        beep_mesh::transport_config(),
    )
    .await
    .context("binding iroh endpoint")?;
    let me = endpoint.id();
    let mesh_dir = resolve_mesh_dir(&inner.paths, me);
    tokio::fs::create_dir_all(&mesh_dir)
        .await
        .with_context(|| format!("creating mesh directory {}", mesh_dir.display()))?;

    // Open the mesh concurrently with local node CLI detection so remote peers begin QUIC
    // handshakes immediately instead of waiting on PATH subprocess probes.
    #[cfg(feature = "desktop")]
    let (local_node, maybe_mesh) = {
        let local_fut = async {
            match detect_handle {
                Some(detect_handle) => Ok::<_, anyhow::Error>(Some(
                    start_local_node(inner, &endpoint, &machine_name, detect_handle).await?,
                )),
                None => Ok(None),
            }
        };
        let mesh_fut = async {
            let mesh = match Mesh::open(&mesh_dir, endpoint.clone()).await? {
                Some(mesh) => mesh,
                None => setup_desktop(inner, &mesh_dir, &endpoint, &machine_name).await?,
            };
            Ok::<_, anyhow::Error>(Some(mesh))
        };
        let (local_res, mesh_res) = tokio::join!(local_fut, mesh_fut);
        (local_res?, mesh_res?)
    };

    #[cfg(not(feature = "desktop"))]
    let maybe_mesh = Mesh::open(&mesh_dir, endpoint.clone()).await?;

    #[cfg(feature = "desktop")]
    let (local_session, local_peers, mut router) = match local_node {
        Some((session, peers, router)) => (Some(session), Some(peers), Some(router)),
        None => (None, None, None),
    };
    #[cfg(not(feature = "desktop"))]
    let local_session = None;

    let machines = Arc::new(Machines::new(me, local_session));
    let fleet_session = FleetSession::new(
        Arc::clone(&machines),
        FleetOptions {
            usage_file: Some(inner.paths.usage_file()),
            ..FleetOptions::default()
        },
    )
    .context("creating fleet session")?;
    let fleet_changes = fleet_session.changes();
    let (usage_active_tx, usage_active_rx) = watch::channel(true);

    let Some(mesh) = maybe_mesh else {
        machines.set_opened(MeshState::Unpaired);
        inner.set_banner(MeshBanner::Unpaired);
        return Ok(());
    };

    #[cfg(feature = "desktop")]
    if let Some(ref peers) = local_peers {
        if mesh.is_member(me)
            && let Err(err) = mesh.set_desktop_hosting(true).await
        {
            tracing::warn!("could not advertise desktop hosting: {err:#}");
        }
        peers.install(mesh.clone());
    } else {
        let (peer, join) = mesh.protocols();
        router = Some(
            beep_mesh::router(&endpoint)
                .accept(PEER_ALPN, peer)
                .accept(JOIN_ALPN, join)
                .spawn(),
        );
    }

    #[cfg(not(feature = "desktop"))]
    let router = Some(
        beep_fleet::observe(&mesh, beep_mesh::router(&endpoint))
            .await
            .context("starting mobile mesh observer")?,
    );

    machines.set_opened(MeshState::Open(mesh.clone()));

    let desk = Desk::open(Arc::clone(&machines)).await?;
    let core = Arc::new(LiveCore {
        #[cfg(feature = "desktop")]
        endpoint: endpoint.clone(),
        me,
        machine_name,
        machines,
        mesh,
        fleet_session,
        desk,
        _usage_active: usage_active_tx,
        #[cfg(feature = "desktop")]
        nodes: updates::Nodes::default(),
        refresh_usage: Notify::new(),
        refresh_found: Notify::new(),
        relist: watch::channel(0).0,
        ordered: watch::channel(0).0,
        sending: Mutex::default(),
        #[cfg(feature = "desktop")]
        forwards: forwards::Forwards::default(),
        _router: router,
        #[cfg(feature = "desktop")]
        _local_peers: local_peers,
    });

    {
        let mut slot = inner.core.write().unwrap_or_else(PoisonError::into_inner);
        *slot = Some(Arc::clone(&core));
    }

    inner.lock_session_images().clear_missing();
    inner.sync_mesh_snapshot(&core);
    // Ensure initial snapshots are always delivered even if counts matched defaults.
    inner.sink.emit(AppEvent::MachinesChanged);
    inner.sink.emit(AppEvent::ProjectsChanged);

    let follow_usage_session = Arc::clone(&core.fleet_session);
    let follow_usage_handle = inner.runtime.spawn(async move {
        follow_usage_session.follow_usage(usage_active_rx).await;
    });
    inner.track_task(follow_usage_handle.abort_handle());

    if let Some(changes_rx) = fleet_changes {
        let fleet_watch_inner = Arc::clone(inner);
        let fleet_watch_core = Arc::clone(&core);
        let fleet_watch_handle = inner.runtime.spawn(async move {
            watch_fleet_changes(fleet_watch_inner, fleet_watch_core, changes_rx).await;
        });
        inner.track_task(fleet_watch_handle.abort_handle());
    }

    let usage_inner = Arc::clone(inner);
    let usage_core = Arc::clone(&core);
    let usage_handle = inner.runtime.spawn(async move {
        watch_usage(usage_inner, usage_core).await;
    });
    inner.track_task(usage_handle.abort_handle());

    let found_inner = Arc::clone(inner);
    let found_core = Arc::clone(&core);
    let found_handle = inner.runtime.spawn(async move {
        follow_found_folders(found_inner, found_core).await;
    });
    inner.track_task(found_handle.abort_handle());

    let terminals_inner = Arc::clone(inner);
    let terminals_core = Arc::clone(&core);
    let terminals_handle = inner.runtime.spawn(async move {
        refresh_terminals_live(terminals_inner, terminals_core).await;
    });
    inner.track_task(terminals_handle.abort_handle());

    let notices_inner = Arc::clone(inner);
    let notices_core = Arc::clone(&core);
    let notices_handle = inner.runtime.spawn(async move {
        refresh_git_notices_live(notices_inner, notices_core).await;
    });
    inner.track_task(notices_handle.abort_handle());

    let models_inner = Arc::clone(inner);
    let models_core = Arc::clone(&core);
    let models_handle = inner.runtime.spawn(async move {
        refresh_all_models(models_inner, models_core).await;
    });
    inner.track_task(models_handle.abort_handle());

    let devices_inner = Arc::clone(inner);
    let devices_core = Arc::clone(&core);
    let devices_handle = inner.runtime.spawn(async move {
        refresh_devices_live(devices_inner, devices_core).await;
    });
    inner.track_task(devices_handle.abort_handle());

    let watch_inner = Arc::clone(inner);
    let watch_core = Arc::clone(&core);
    let watch_handle = inner.runtime.spawn(async move {
        watch_mesh(watch_inner, watch_core).await;
    });
    inner.track_task(watch_handle.abort_handle());

    let notes_handle = inner
        .runtime
        .spawn(notes::follow_notes(Arc::clone(inner), Arc::clone(&core)));
    inner.track_task(notes_handle.abort_handle());

    #[cfg(feature = "desktop")]
    {
        let updates_handle = inner.runtime.spawn(updates::follow_updates(
            Arc::clone(inner),
            Arc::clone(&core),
        ));
        inner.track_task(updates_handle.abort_handle());

        let watch_handle = inner
            .runtime
            .spawn(watch_notes::follow(Arc::clone(inner), Arc::clone(&core)));
        inner.track_task(watch_handle.abort_handle());
    }

    Ok(())
}

/// Resolves the mesh state directory matching Beep desktop (`<data_dir>/node`) and mobile
/// observer (`<data_dir>/workspace/<endpoint_id>`) on-disk layouts.
fn resolve_mesh_dir(paths: &AppPaths, me: EndpointId) -> PathBuf {
    #[cfg(feature = "desktop")]
    {
        let _ = me;
        paths.local_node_dir()
    }

    #[cfg(not(feature = "desktop"))]
    {
        paths.root().join("workspace").join(me.to_string())
    }
}

#[cfg(feature = "desktop")]
fn local_node_disabled() -> bool {
    std::env::var("BEEP_DISABLE_LOCAL_NODE")
        .ok()
        .is_some_and(|val| matches!(val.trim(), "1" | "true" | "TRUE" | "yes"))
}

#[cfg(feature = "desktop")]
const LATER_NODE_PROTOCOLS: [&str; 4] = [
    beep_proto::node::sync::PROTOCOL,
    beep_proto::node::sync::CONTROLS,
    beep_proto::node::sync::RESCAN,
    beep_proto::node::transfer::PROTOCOL,
];

#[cfg(feature = "desktop")]
struct SettleLocalTransfers<'a> {
    late: &'a beep_node::files::transfer::Late,
    peers: &'a beep_node::link::peers::Peers,
}

#[cfg(feature = "desktop")]
impl Drop for SettleLocalTransfers<'_> {
    fn drop(&mut self) {
        self.late.fail();
        self.peers.settle();
    }
}

#[cfg(feature = "desktop")]
async fn start_local_node(
    inner: &Arc<Inner>,
    endpoint: &iroh::Endpoint,
    machine_name: &str,
    detect_handle: tokio::task::JoinHandle<Vec<beep_node::agents::AgentKind>>,
) -> Result<(beep_mesh::SessionFn, beep_node::link::peers::Peers, Router)> {
    use beep_node::{
        agents::{Parts, skills::Skills},
        files::{
            Folders,
            transfer::{Late, Transfers},
        },
        link::{self, Offers, peers::Peers},
        machine::provision::{self, Provision},
        tools,
    };

    let node_dir = inner.paths.local_node_dir();
    tokio::fs::create_dir_all(&node_dir)
        .await
        .with_context(|| format!("creating local node directory {}", node_dir.display()))?;

    let mcp = tools::bind(&node_dir);
    let provision = Provision::new(&node_dir);
    let kinds = detect_handle.await.context("agent detection panicked")?;
    let parts = Parts {
        kinds,
        node_dir: Some(node_dir.clone()),
        launch: mcp.as_ref().map(tools::Socket::launch),
        skills_dir: provision::skills_dir(),
        search: Some(node_dir.join("search.sqlite")),
        ..Parts::default()
    };
    let mut offers =
        Offers::local(parts, provision.clone()).bound(endpoint, &node_dir, machine_name);
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        offers.skills = Skills::under(home.into());
    }

    let peers = Peers::new(offers.clone()).await;
    peers.expect(&LATER_NODE_PROTOCOLS);
    let home_dirs: Vec<PathBuf> = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(Into::into)
        .into_iter()
        .collect();
    let folders = Folders::new(&home_dirs);
    if !folders.is_empty() {
        peers.offer(Arc::new(folders.clone()));
    }

    let late = Arc::new(Late::default());
    let router = late
        .add_to(link::mount(&peers, beep_mesh::router(endpoint)))
        .spawn();
    let local_session = link::local_session(&peers);

    let xfer_endpoint = endpoint.clone();
    let xfer_blobs_dir = node_dir.join("blobs");
    let xfer_peers = peers.clone();
    let xfer_late = Arc::clone(&late);
    let xfer_handle = inner.runtime.spawn(async move {
        let mut _kept_transfers = None;
        {
            let _settle = SettleLocalTransfers {
                late: &xfer_late,
                peers: &xfer_peers,
            };
            if !folders.is_empty() {
                match Transfers::start_shared(
                    &xfer_endpoint,
                    &xfer_blobs_dir,
                    folders,
                    xfer_peers.membership(),
                    xfer_peers.occupancy(),
                )
                .await
                {
                    Ok((transfers, served)) => {
                        xfer_late.serve(served);
                        xfer_peers.offer(Arc::new(transfers.syncs()));
                        xfer_peers.offer(Arc::new(transfers.clone()));
                        xfer_peers.serve_transfers(transfers.clone());
                        _kept_transfers = Some(transfers);
                    }
                    Err(err) => {
                        tracing::warn!("not offering transfers: {err:#}");
                    }
                }
            }
        }
        if _kept_transfers.is_some() {
            std::future::pending::<()>().await;
        }
    });
    inner.track_task(xfer_handle.abort_handle());

    let bg_offers = offers.clone();
    let bg_provision = provision;
    let bg_handle = inner.runtime.spawn(async move {
        let _provision = bg_provision.start();
        let _upkeep = bg_offers.agents.start_upkeep();
        let _events = bg_offers.agents.events.forward_system();
        let _mcp = mcp.map(|socket| tools::serve(socket, tools::Node::of(&bg_offers)));
        std::future::pending::<()>().await;
    });
    inner.track_task(bg_handle.abort_handle());

    Ok((local_session, peers, router))
}

struct MeshView {
    machines: Vec<MachineSummary>,
    projects: Vec<ProjectSummary>,
    project_groups: Vec<ProjectGroupSummary>,
    places: Vec<(String, String, String)>,
    banner: MeshBanner,
}

fn build_mesh_view(core: &LiveCore) -> MeshView {
    let hosts_local = core.machines.hosts();
    let mut machines: Vec<MachineSummary> = core
        .mesh
        .machines()
        .into_iter()
        .map(|status| {
            let id = status.device.id;
            let is_local = id == core.me;
            let is_observer = core.mesh.is_observer(id);
            let online = if is_local {
                status.online || hosts_local
            } else {
                status.online
            };
            let platform = core
                .machines
                .last_env(id)
                .and_then(|env| normalize_platform(&env.os))
                .or_else(|| {
                    if is_local {
                        normalize_platform(std::env::consts::OS)
                    } else if is_observer {
                        infer_observer_platform(&status.device.name)
                    } else {
                        None
                    }
                });
            let color_index = deterministic_color_index(&status.device.name);

            MachineSummary {
                id: id.to_string(),
                name: status.device.name,
                online,
                is_local,
                running_sessions: 0,
                free_disk_bytes: None,
                total_disk_bytes: None,
                platform,
                color_index,
                agents: core
                    .machines
                    .last_env(id)
                    .map(|env| crate::machines::installed_agents(&env)),
                node: None,
            }
        })
        .collect();
    #[cfg(feature = "desktop")]
    updates::show_nodes(core, &mut machines);
    machines.sort_by(|a, b| {
        b.is_local
            .cmp(&a.is_local)
            .then_with(|| b.online.cmp(&a.online))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });

    let sync_enabled = core.desk.project_sync_enabled();
    let groups = core.desk.groups();
    let mut project_groups: Vec<_> = groups.iter().map(project_index::group_summary).collect();

    let mut pin_timestamps: HashMap<String, u64> = HashMap::new();
    for (key, bytes) in core.mesh.scan("pin/") {
        if let Key::Pin(project_name) = key {
            let at_ms = beep_proto::lenient::from_slice::<MeshPinRecord>(&bytes)
                .map(|pin| pin.at_ms)
                .unwrap_or(0);
            pin_timestamps.insert(project_name.to_ascii_lowercase(), at_ms);
        }
    }

    let mut projects_with_pin: Vec<(Option<u64>, ProjectSummary)> = Vec::new();
    let mut all_places = Vec::new();
    let mut names = beep_fleet::project_names(&core.mesh);
    names.sort();

    for name in names {
        let id = beep_fleet::project_id(&name).to_string();
        let places = beep_fleet::places(&core.mesh, &name);
        let machine_count = places.len();
        let primary_machine_name = machines
            .iter()
            .find(|machine| places.iter().any(|(id, _)| id.to_string() == machine.id))
            .map(|machine| machine.name.clone());
        let synced = sync_enabled
            && core
                .mesh
                .get(&Key::Sync(name.clone()))
                .and_then(|bytes| SyncSpec::from_bytes(&bytes).ok())
                .is_some_and(|spec| !spec.paused && !spec.folders.is_empty());
        let mut local_path = None;
        let mut checkout_folders = Vec::with_capacity(machine_count);

        for (machine, folder) in places {
            if machine == core.me {
                local_path = Some(PathBuf::from(&folder));
            }
            checkout_folders.push(folder.clone());
            all_places.push((id.clone(), machine.to_string(), folder));
        }

        let group = match project_index::matching_group(&name, &checkout_folders, &groups) {
            Some(index) => {
                project_groups[index].projects.push(id.clone());
                Some(project_groups[index].name.clone())
            }
            None => name.split_once('/').map(|(org, _)| org.to_owned()),
        };
        let pin_at = pin_timestamps.get(&name.to_ascii_lowercase()).copied();
        let color_index = deterministic_color_index(&name);

        projects_with_pin.push((
            pin_at,
            ProjectSummary {
                id,
                name,
                local_path,
                group,
                active_count: 0,
                needs_you_count: 0,
                pinned: pin_at.is_some(),
                color_index,
                machine_count,
                primary_machine_name,
                synced,
                last_activity_ms: 0,
            },
        ));
    }

    projects_with_pin.sort_by(|(pin_a, proj_a), (pin_b, proj_b)| match (pin_a, pin_b) {
        (Some(at_a), Some(at_b)) => at_a.cmp(at_b).then_with(|| {
            proj_a
                .name
                .to_ascii_lowercase()
                .cmp(&proj_b.name.to_ascii_lowercase())
        }),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => proj_a
            .name
            .to_ascii_lowercase()
            .cmp(&proj_b.name.to_ascii_lowercase())
            .then_with(|| proj_a.name.cmp(&proj_b.name)),
    });
    let projects: Vec<ProjectSummary> = projects_with_pin.into_iter().map(|(_, p)| p).collect();

    let online_machines = machines.iter().filter(|m| m.online).count();
    let banner = MeshBanner::Ready {
        machine_name: core.machine_name.clone(),
        online_machines,
    };

    MeshView {
        machines,
        projects,
        project_groups,
        places: all_places,
        banner,
    }
}

fn normalize_platform(raw_os: &str) -> Option<String> {
    let trimmed = raw_os.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = match trimmed.to_ascii_lowercase().as_str() {
        "macos" | "darwin" => "macos",
        "linux" => "linux",
        "windows" => "windows",
        "ios" => "ios",
        "android" => "android",
        other => return Some(other.to_owned()),
    };
    Some(normalized.to_owned())
}

fn infer_observer_platform(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("iphone") || lower.contains("ipad") || lower.contains("ios") {
        Some("ios".to_owned())
    } else if lower.contains("android") || lower.contains("pixel") {
        Some("android".to_owned())
    } else {
        None
    }
}

#[derive(Default)]
/// The streams of each online machine: how it does and what its sessions do.
struct MachineStreams(HashMap<EndpointId, AbortHandle>);

impl MachineStreams {
    fn sync(&mut self, online: &HashSet<EndpointId>, inner: &Arc<Inner>, core: &Arc<LiveCore>) {
        self.0.retain(|id, handle| {
            let keep = online.contains(id) && !handle.is_finished();
            if !keep {
                handle.abort();
            }
            keep
        });

        for &machine in online {
            self.0.entry(machine).or_insert_with(|| {
                let inner_ref = Arc::clone(inner);
                let core_ref = Arc::clone(core);
                tokio::spawn(async move {
                    tokio::join!(
                        follow_machine_status(&inner_ref, &core_ref, machine),
                        follow_sessions(Arc::clone(&inner_ref), Arc::clone(&core_ref), machine),
                    );
                })
                .abort_handle()
            });
        }
    }
}

impl Drop for MachineStreams {
    fn drop(&mut self) {
        for handle in self.0.values() {
            handle.abort();
        }
    }
}

async fn follow_machine_status(inner: &Inner, core: &LiveCore, machine: EndpointId) {
    loop {
        // A node that restarts ends its status stream, so its version is read again.
        #[cfg(feature = "desktop")]
        tokio::join!(
            updates::read_version(core, machine),
            read_machine_status(inner, core, machine)
        );
        #[cfg(not(feature = "desktop"))]
        read_machine_status(inner, core, machine).await;
        sleep(RETRY).await;
    }
}

async fn read_machine_status(inner: &Inner, core: &LiveCore, machine: EndpointId) {
    let Ok(client) = core.machines.client(machine).await else {
        return;
    };
    let (_tx, mut rx) = match client.open(STATUS_PROTOCOL).await {
        Ok(stream) => stream,
        Err(err) => {
            tracing::debug!("no status/1 stream from {}: {err}", machine.fmt_short());
            return;
        }
    };

    let machine_id_str = machine.to_string();
    while let Ok(Some(report)) = rx.recv::<StatusReport>().await {
        match report {
            StatusReport::Offers(offers) => {
                core.machines.set_offers(machine, offers);
            }
            StatusReport::Env(env) => {
                let next_platform = normalize_platform(&env.os);
                let agents = Some(crate::machines::installed_agents(&env));
                core.machines.set_env(machine, env);
                let changed = {
                    let mut snap = inner.write_snapshot();
                    snap.mutate_machines(|machines| {
                        let Some(summary) = machines.iter_mut().find(|m| m.id == machine_id_str)
                        else {
                            return false;
                        };
                        let mut changed = false;
                        if next_platform.is_some() && summary.platform != next_platform {
                            summary.platform = next_platform;
                            changed = true;
                        }
                        if summary.agents != agents {
                            summary.agents = agents;
                            changed = true;
                        }

                        changed
                    })
                };
                if changed {
                    inner.sink.emit(AppEvent::MachinesChanged);
                }
            }
            StatusReport::Stats(stats) => {
                let (free_bytes, total_bytes) = match stats.disks.first() {
                    Some(disk) => (Some(disk.free_bytes), Some(disk.total_bytes)),
                    None => (None, None),
                };
                let changed = {
                    let mut snap = inner.write_snapshot();
                    snap.mutate_machines(|machines| {
                        if let Some(summary) = machines.iter_mut().find(|m| m.id == machine_id_str)
                            && (summary.free_disk_bytes != free_bytes
                                || summary.total_disk_bytes != total_bytes)
                        {
                            summary.free_disk_bytes = free_bytes;
                            summary.total_disk_bytes = total_bytes;
                            true
                        } else {
                            false
                        }
                    })
                };
                if changed {
                    inner.sink.emit(AppEvent::MachinesChanged);
                }
            }
            StatusReport::Traffic(_) | _ => {}
        }
    }
}

async fn watch_mesh(inner: Arc<Inner>, core: Arc<LiveCore>) {
    let mut updates = core.mesh.updates();
    let mut changes = core.mesh.changes();
    let mut last_online: HashSet<EndpointId> = online_code_hosts(&core).into_iter().collect();
    let mut streams = MachineStreams::default();
    streams.sync(&last_online, &inner, &core);
    prune_offline_sessions(&inner, &last_online);

    loop {
        tokio::select! {
            changed = updates.changed() => {
                if changed.is_err() {
                    return;
                }
                watched::read_and_update(&mut updates, |_| ());
                inner.sync_mesh_snapshot(&core);

                let now_online: HashSet<EndpointId> = online_code_hosts(&core).into_iter().collect();
                streams.sync(&now_online, &inner, &core);
                if now_online != last_online {
                    last_online = now_online;
                    core.refresh_found.notify_one();
                    prune_offline_sessions(&inner, &last_online);
                    refresh_terminals_live(Arc::clone(&inner), Arc::clone(&core)).await;
                    refresh_devices_live(Arc::clone(&inner), Arc::clone(&core)).await;
                    refresh_usage_live(&inner, &core, false).await;
                }
            }
            change = changes.recv() => match change {
                Ok(key) => {
                    let key_str = key.to_string();
                    if matches!(key, Key::SkillSync | Key::Flsh | Key::InstructionVersion(_) | Key::SkillLibrary(_) | Key::Harness(_)) || key_str.starts_with("credential/") {
                        inner.sink.emit(AppEvent::SettingsChanged);
                    }
                    if key_str.starts_with("project/")
                        || key_str.starts_with("group/")
                        || key_str.starts_with("pin/")
                        || key_str.starts_with("machine-name/")
                        || matches!(key, Key::Sync(_) | Key::ProjectSync)
                    {
                        inner.sync_mesh_snapshot(&core);
                        if key_str.starts_with("project/") {
                            refresh_git_notices_live(Arc::clone(&inner), Arc::clone(&core)).await;
                        }
                    } else if key_str.starts_with("terminal/") {
                        refresh_terminals_live(Arc::clone(&inner), Arc::clone(&core)).await;
                    } else if key_str.starts_with("credential/") {
                        core.fleet_session.forget();
                        refresh_git_notices_live(Arc::clone(&inner), Arc::clone(&core)).await;
                    } else if key_str.starts_with("agent-title/") {
                        core.relist();
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    inner.sync_mesh_snapshot(&core);
                    inner.sink.emit(AppEvent::SettingsChanged);
                    core.relist();
                    refresh_terminals_live(Arc::clone(&inner), Arc::clone(&core)).await;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }
}

async fn watch_fleet_changes(
    inner: Arc<Inner>,
    core: Arc<LiveCore>,
    mut changes: mpsc::UnboundedReceiver<Changed>,
) {
    while let Some(changed) = changes.recv().await {
        match changed {
            Changed::Usage => {
                refresh_usage_live(&inner, &core, false).await;
            }
            Changed::Project { .. } => {
                refresh_git_notices_live(Arc::clone(&inner), Arc::clone(&core)).await;
            }
            Changed::Sync => {}
        }
    }
}

async fn watch_usage(inner: Arc<Inner>, core: Arc<LiveCore>) {
    let mut changes = core.mesh.changes();
    let mut held: Option<SecretString> = None;
    let mut manual = false;
    refresh_usage_live(&inner, &core, false).await;

    loop {
        // A refresh or credential change can interrupt a slow subscription request.
        let sync = sync_voice_balance(&inner, &core, &mut held, manual);
        tokio::pin!(sync);
        let mut finished = false;

        let refresh_requested = loop {
            tokio::select! {
                _ = core.refresh_usage.notified() => break true,
                event = changes.recv() => match event {
                    Ok(Key::Credential(_)) | Err(broadcast::error::RecvError::Lagged(_)) => break false,
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Closed) => return,
                },
                changed = &mut sync, if !finished => {
                    finished = true;
                    if manual || changed {
                        inner.sink.emit(AppEvent::UsageChanged);
                    }
                }
            }
        };

        if refresh_requested {
            refresh_usage_live(&inner, &core, true).await;
        }
        manual = refresh_requested || (manual && !finished);
    }
}

async fn sync_voice_balance(
    inner: &Inner,
    core: &LiveCore,
    held: &mut Option<SecretString>,
    refresh: bool,
) -> bool {
    let Ok(desk) = core.fleet_session.desk().await else {
        return false;
    };
    let key = desk.api_key_secret(ApiKey::ElevenLabs);
    if held.as_ref().map(ExposeSecret::expose_secret)
        != key.as_ref().map(ExposeSecret::expose_secret)
    {
        *held = None;
        if replace_voice_balance(inner, None) {
            inner.sink.emit(AppEvent::UsageChanged);
        }
    } else if !refresh {
        return false;
    }

    let Some(key) = key else {
        return false;
    };
    let Ok(balance) = usage::voice_balance(&key).await else {
        return false;
    };
    if desk
        .api_key_secret(ApiKey::ElevenLabs)
        .is_none_or(|current| current.expose_secret() != key.expose_secret())
    {
        return false;
    }

    *held = Some(key);
    replace_voice_balance(inner, balance)
}

fn replace_voice_balance(inner: &Inner, balance: Option<usage::VoiceReading>) -> bool {
    let (today_ms, month_ms) = usage::load_dictated_voice_ms(inner.paths.root());
    let mut snapshot = inner.write_snapshot();
    let mut next = (*snapshot.usage).clone();
    next.set_voice_balance(balance);
    next.set_dictated_voice_ms(today_ms, month_ms);
    snapshot.set_usage(next)
}

async fn refresh_usage_live(inner: &Inner, core: &LiveCore, refresh: bool) {
    let Ok(report) = core.fleet_session.spend(refresh).await else {
        return;
    };
    let (today_ms, month_ms) = usage::load_dictated_voice_ms(inner.paths.root());
    let mut next = usage::snapshot_from_spend(&report);
    next.set_dictated_voice_ms(today_ms, month_ms);
    if next == UsageSnapshot::default() {
        return;
    }

    let changed = {
        let mut snapshot = inner.write_snapshot();
        if let Some(credit) = snapshot
            .usage
            .credits
            .iter()
            .find(|row| row.provider == "elevenlabs")
            .cloned()
        {
            let voice = snapshot
                .usage
                .voice
                .clone()
                .unwrap_or(crate::state::UsageVoiceDetail {
                    provider: "elevenlabs".to_owned(),
                    provider_label: "ElevenLabs".to_owned(),
                    tier_label: credit.scope_label.clone(),
                    as_of_label: None,
                    characters_used: None,
                    characters_limit: None,
                    used_percent: credit.percent_used,
                    reset_label: credit.resets_label.clone(),
                    dictated_today_ms: today_ms,
                    dictated_month_ms: month_ms,
                });
            next.set_voice_balance(Some(usage::VoiceReading { credit, voice }));
            next.set_dictated_voice_ms(today_ms, month_ms);
        }
        snapshot.set_usage(next)
    };
    if changed {
        inner.sink.emit(AppEvent::UsageChanged);
    }
}

async fn refresh_git_notices_live(inner: Arc<Inner>, core: Arc<LiveCore>) {
    let Ok(desk) = core.fleet_session.desk().await else {
        return;
    };
    let prev_kept = inner.read_snapshot().git_kept.clone();
    let (tx, mut rx) = mpsc::channel::<beep_projects::git_items::board::OpenedItems>(8);

    let inner_progress = Arc::clone(&inner);
    let forward = tokio::spawn(async move {
        while let Some(opened) = rx.recv().await {
            apply_opened_git_items(&inner_progress, &opened, None);
        }
    });

    if let Ok(update) = desk.git_items_with(prev_kept, Some(&tx)).await {
        drop(tx);
        let _ = forward.await;
        apply_opened_git_items(&inner, &update.items, Some(update.kept));
        inner.forge_notes(&update.items.items);
    } else {
        drop(tx);
        let _ = forward.await;
    }
}

fn apply_opened_git_items(
    inner: &Inner,
    opened: &beep_projects::git_items::board::OpenedItems,
    kept: Option<GitKept>,
) {
    let now_ms = transcript::now_epoch_ms();
    let notices_changed = {
        let mut snap = inner.write_snapshot();
        let git_notices =
            notices::git_items_to_notices(&opened.items, &opened.opened_at, &snap.projects);
        snap.set_git_notices(git_notices, kept);
        snap.recompute_derived(now_ms)
    };
    if notices_changed {
        inner.sink.emit(AppEvent::NoticesChanged);
    }
}

pub struct TerminalConnection {
    pub input: mpsc::Sender<TerminalInput>,
    pub output: mpsc::Receiver<Result<Vec<u8>>>,
}

pub enum TerminalInput {
    Keys(Vec<u8>),
    Resize(u16, u16),
}

impl AppController {
    /// Stops the terminal `id` when it still runs, and takes it off the list. One of a machine
    /// that left the mesh is only taken off.
    pub fn close_terminal(&self, id: String) {
        let inner = Arc::clone(&self.inner);

        if inner.offline_preview {
            let mut rows = inner.read_snapshot().terminals.to_vec();
            rows.retain(|row| row.id != id);
            if inner.write_snapshot().set_terminals(rows) {
                inner.sink.emit(AppEvent::TerminalsChanged);
            }
            return;
        }

        let Some(core) = inner.live_core() else {
            return;
        };
        self.inner.runtime.spawn(async move {
            if let Err(error) = stop_terminal(&core, &id).await {
                inner.sink.emit(AppEvent::Error(format!(
                    "Could not close the terminal: {error:#}"
                )));
            }
            refresh_terminals_live(inner, core).await;
        });
    }
}

async fn stop_terminal(core: &LiveCore, id: &str) -> Result<()> {
    let key = Key::Terminal(id.to_owned());
    let client = async |machine: EndpointId| {
        timeout(MACHINE_READ_LIMIT, core.machines.client(machine))
            .await
            .context("the machine did not answer in time")?
            .map_err(anyhow::Error::from)
    };

    if let Some(bytes) = core.mesh.get(&key) {
        let record = TerminalRecord::from_bytes(&bytes)?;
        if core.mesh.is_member(record.machine) {
            let kept = KeptTerminal {
                task: record.task,
                pty: record.pty,
                command: &record.command,
            };
            let client = client(record.machine).await?;
            timeout(MACHINE_READ_LIMIT, mesh_terminals::stop(&client, &kept))
                .await
                .context("the machine did not answer in time")??;
        }
        core.mesh.set(key, None).await?;
        return Ok(());
    }

    // A shell no app keeps a record of, named by its machine and number.
    let (machine, task) = id.split_once(":pty:").context("it is no longer there")?;
    let (machine, task) = (machine.parse::<EndpointId>()?, task.parse::<u32>()?);
    let client = client(machine).await?;
    let stopping = async {
        let running = mesh_terminals::list_ptys_fresh(&client).await?;
        let Some(shell) = running.iter().find(|shell| shell.id == TaskId(task)) else {
            return Ok(());
        };
        let kept = KeptTerminal {
            task,
            pty: true,
            command: &shell.command,
        };
        mesh_terminals::stop(&client, &kept).await
    };
    timeout(MACHINE_READ_LIMIT, stopping)
        .await
        .context("the machine did not answer in time")??;

    Ok(())
}

async fn follow_terminal(
    core: Arc<LiveCore>,
    row: TerminalSummary,
    size: Size,
    mut input: mpsc::Receiver<TerminalInput>,
    output: &mpsc::Sender<Result<Vec<u8>>>,
) -> Result<()> {
    let machine = row.machine_id.parse::<EndpointId>()?;
    let (task, command) = if let Some(bytes) = core.mesh.get(&Key::Terminal(row.id.clone())) {
        let record = TerminalRecord::from_bytes(&bytes)?;
        anyhow::ensure!(
            record.machine == machine && record.pty,
            "This task does not have an interactive terminal"
        );
        (TaskId(record.task), record.command)
    } else {
        let prefix = format!("{machine}:pty:");
        let id = row
            .id
            .strip_prefix(&prefix)
            .context("Terminal no longer exists")?
            .parse()?;
        (TaskId(id), row.title)
    };
    let client = core.machines.client(machine).await?;
    let listed = mesh_terminals::list_ptys_fresh(&client).await?;
    let kept = KeptTerminal {
        task: task.0,
        pty: true,
        command: &command,
    };
    anyhow::ensure!(
        matches!(
            mesh_terminals::state_of(&kept, &listed),
            TerminalState::Running {}
        ),
        "Terminal is no longer running"
    );
    let (mut tx, mut rx) = mesh_terminals::attach(&client, task, 0, size).await?;
    let writer = async move {
        while let Some(event) = input.recv().await {
            match event {
                TerminalInput::Keys(data) => {
                    for chunk in data.chunks(MAX_INPUT) {
                        tx.send(&TerminalRequest::Input {
                            data: chunk.to_vec().into(),
                        })
                        .await?;
                    }
                }
                TerminalInput::Resize(cols, rows) => {
                    tx.send(&TerminalRequest::Resize {
                        size: Size::clamped(cols.into(), rows.into()),
                    })
                    .await?
                }
            }
        }
        Ok::<(), anyhow::Error>(())
    };
    let reader = async {
        while let Some(reply) = rx.recv::<TerminalReply>().await? {
            match reply {
                TerminalReply::Output { data, .. } => {
                    if output.send(Ok(data.into_vec())).await.is_err() {
                        break;
                    }
                }
                TerminalReply::Ended { .. } => break,
                TerminalReply::Error { message } => anyhow::bail!("{message}"),
                _ => {}
            }
        }
        Ok(())
    };
    tokio::select! { result = writer => result, result = reader => result }
}

async fn refresh_terminals_live(inner: Arc<Inner>, core: Arc<LiveCore>) {
    let mut records: Vec<(String, TerminalRecord)> = Vec::new();
    for (key, bytes) in core.mesh.scan("terminal/") {
        if let Key::Terminal(id) = key
            && let Ok(record) = TerminalRecord::from_bytes(&bytes)
        {
            records.push((id, record));
        }
    }

    #[derive(Default)]
    struct MachineTerminalLists {
        tasks: Option<Vec<NodeProcessTask>>,
        ptys: Option<Vec<NodeProcessTask>>,
    }

    let targets = online_code_hosts(&core);
    let slots = Arc::new(Semaphore::new(LIST_CONCURRENCY));
    let mut set = JoinSet::new();

    for machine in targets {
        let permit_pool = Arc::clone(&slots);
        let core_ref = Arc::clone(&core);
        set.spawn(async move {
            let Ok(_permit) = permit_pool.acquire_owned().await else {
                return (machine, MachineTerminalLists::default());
            };
            let asked = async {
                let Ok(client) = core_ref.machines.client(machine).await else {
                    return MachineTerminalLists::default();
                };
                let (tasks, ptys) = tokio::join!(
                    async { mesh_terminals::list_tasks(&client).await.ok() },
                    async { mesh_terminals::list_ptys_fresh(&client).await.ok() },
                );
                MachineTerminalLists { tasks, ptys }
            };
            let lists = timeout(MACHINE_READ_LIMIT, asked).await.unwrap_or_default();
            (machine, lists)
        });
    }

    let mut by_machine: HashMap<EndpointId, MachineTerminalLists> = HashMap::new();
    while let Some(joined) = set.join_next().await {
        if let Ok((machine, lists)) = joined {
            by_machine.insert(machine, lists);
        }
    }

    let mut covered_ptys: HashSet<(EndpointId, u32)> = HashSet::new();
    let mut summaries: Vec<TerminalSummary> = Vec::new();

    for (id, record) in records {
        let kept = KeptTerminal {
            task: record.task,
            pty: record.pty,
            command: &record.command,
        };
        let state = by_machine
            .get(&record.machine)
            .and_then(|lists| {
                if record.pty {
                    lists.ptys.as_ref()
                } else {
                    lists.tasks.as_ref()
                }
            })
            .map_or(TerminalState::Offline {}, |list| {
                mesh_terminals::state_of(&kept, list)
            });

        if mesh_terminals::ended_for_good(&kept, &state) {
            continue;
        }
        if record.pty {
            covered_ptys.insert((record.machine, record.task));
        }

        let title = if !record.name.trim().is_empty() {
            record.name
        } else if !record.command.trim().is_empty() {
            record.command
        } else {
            "Terminal".to_owned()
        };
        let cwd = (!record.cwd.trim().is_empty()).then_some(record.cwd);

        summaries.push(TerminalSummary {
            id,
            machine_id: record.machine.to_string(),
            machine_name: core.machines.name_of(record.machine),
            title,
            cwd,
            running: matches!(state, TerminalState::Running {}),
        });
    }

    for (machine, lists) in by_machine {
        let Some(ptys) = lists.ptys else {
            continue;
        };
        let machine_id = machine.to_string();
        let machine_name = core.machines.name_of(machine);
        for pty in ptys {
            if !matches!(pty.state, TaskState::Running)
                || covered_ptys.contains(&(machine, pty.id.0))
            {
                continue;
            }
            let title = if pty.command.trim().is_empty() {
                "Shell".to_owned()
            } else {
                pty.command
            };
            summaries.push(TerminalSummary {
                id: format!("{machine_id}:pty:{}", pty.id.0),
                machine_id: machine_id.clone(),
                machine_name: machine_name.clone(),
                title,
                cwd: None,
                running: true,
            });
        }
    }

    summaries.sort_by(|a, b| {
        b.running
            .cmp(&a.running)
            .then_with(|| a.machine_name.cmp(&b.machine_name))
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.id.cmp(&b.id))
    });

    let changed = inner.write_snapshot().set_terminals(summaries);
    if changed {
        inner.sink.emit(AppEvent::TerminalsChanged);
    }
}

async fn persist_project_pin_live(inner: Arc<Inner>, project_name: String, pinned: bool) {
    let Some(core) = inner.live_core() else {
        return;
    };

    let outcome: Result<()> = async {
        match core.fleet_session.desk().await {
            Ok(desk) => {
                desk.pin(&project_name, pinned).await?;
            }
            Err(_) => {
                let key = Key::Pin(project_name);
                if pinned {
                    let bytes = MeshPinRecord {
                        at_ms: beep_proto::now_ms(),
                    }
                    .to_bytes()
                    .map_err(anyhow::Error::from)?;
                    core.mesh.set(key, Some(bytes)).await?;
                } else {
                    core.mesh.set(key, None).await?;
                }
            }
        }
        Ok(())
    }
    .await;

    if let Err(err) = outcome {
        inner.sink.emit(AppEvent::Error(format!(
            "Could not save project pin: {err:#}"
        )));
    }
}

fn group_paths_for_projects(
    selected: &[String],
    projects: &[ProjectSummary],
    places: &[(String, String, String)],
) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    for selection in selected {
        let project = projects
            .iter()
            .find(|project| {
                project.id == *selection || project.name.eq_ignore_ascii_case(selection)
            })
            .ok_or_else(|| anyhow!("A selected project is no longer available."))?;
        let start = paths.len();
        paths.extend(
            places
                .iter()
                .filter(|(id, _, _)| id == &project.id)
                .map(|(_, _, folder)| folder.clone()),
        );
        if paths.len() == start {
            paths.push(project.name.clone());
        }
    }
    Ok(paths)
}

fn grouped_found(
    core: &LiveCore,
    held: &HashMap<EndpointId, MachineFound>,
) -> Vec<beep_proto::FoundProject> {
    let found = core
        .mesh
        .code_hosts()
        .into_iter()
        .filter_map(|status| {
            let mut found = held.get(&status.device.id)?.clone();
            found.machine_name = status.device.name;
            Some(found)
        })
        .collect();
    core.desk.group_found(found)
}

async fn follow_found_folders(inner: Arc<Inner>, core: Arc<LiveCore>) {
    const FOLDER_LIMIT: u32 = 200;

    loop {
        core.refresh_found.notified().await;
        let slots = Arc::new(Semaphore::new(LIST_CONCURRENCY));
        let mut reads = JoinSet::new();
        for machine in online_code_hosts(&core) {
            let slots = Arc::clone(&slots);
            let machines = Arc::clone(&core.machines);
            reads.spawn(async move {
                let _permit = slots.acquire_owned().await.ok()?;
                let client = machines.client(machine).await.ok()?;
                let folders = sessions::found_folders(&client, FOLDER_LIMIT).await.ok()?;
                Some((machine, folders))
            });
        }

        while let Some(result) = reads.join_next().await {
            let Ok(Some((machine, folders))) = result else {
                continue;
            };
            let changed = {
                let mut snap = inner.write_snapshot();
                snap.guard.found_checkouts.insert(
                    machine,
                    MachineFound {
                        machine_id: machine.to_string(),
                        machine_name: String::new(),
                        folders,
                    },
                );
                snap.sync_found_folders(&core)
            };
            if changed {
                inner.sink.emit(AppEvent::ProjectsChanged);
            }
        }
    }
}

async fn import_found_folder_live(inner: &Arc<Inner>, core: &LiveCore, name: &str) {
    let found = {
        let snap = inner.read_snapshot();
        grouped_found(core, &snap.found_checkouts)
    };
    let Some(found) = found
        .into_iter()
        .find(|found| found.project.eq_ignore_ascii_case(name.trim()))
    else {
        inner.sink.emit(AppEvent::Error(
            "That folder is no longer available to import.".into(),
        ));
        return;
    };

    let mut failures = Vec::new();
    for place in found.places {
        let job = ImportJob {
            repo: &found.remote,
            machine_id: Some(&place.machine_id),
            folder: Some(&place.folder),
            parent: None,
            worktrees: &[],
        };
        if let Err(error) = core.desk.import(job).await {
            failures.push(format!("{}: {error}", place.machine_name));
        }
    }

    inner.sync_mesh_snapshot(core);
    if !failures.is_empty() {
        inner.sink.emit(AppEvent::Error(format!(
            "Could not link every checkout. {}",
            failures.join(". ")
        )));
    }
}

fn online_code_hosts(core: &LiveCore) -> Vec<EndpointId> {
    let hosts_local = core.machines.hosts();
    core.mesh
        .code_hosts()
        .into_iter()
        .filter(|status| status.online || (status.device.id == core.me && hosts_local))
        .map(|status| status.device.id)
        .collect()
}

type RawMachineSession = (
    MachineSession,
    Option<beep_proto::node::agent::ParentLink>,
    Vec<String>,
);

/// The folders of the shared projects on `machine`.
fn folders_on(inner: &Inner, machine: EndpointId) -> Vec<String> {
    let machine_id = machine.to_string();
    let mut folders: Vec<String> = inner
        .read_snapshot()
        .project_places
        .iter()
        .filter(|(_, id, _)| *id == machine_id)
        .map(|(_, _, folder)| folder.clone())
        .collect();
    folders.sort();
    folders.dedup();

    folders
}

fn prune_offline_sessions(inner: &Arc<Inner>, online: &HashSet<EndpointId>) {
    let online: HashSet<String> = online.iter().map(ToString::to_string).collect();
    prune_stale_machine_sessions(inner, &online, transcript::now_epoch_ms());
    inner.schedule_ui_cache_save();
}

#[derive(Default)]
struct MachineSessionBatch {
    rows: Vec<SessionRow>,
    questions: HashMap<(String, String), PendingQuestion>,
    /// Messages waiting for a turn to end; `None` from a list that leaves them out.
    queued: Option<HashMap<(String, String), Vec<String>>>,
}

fn build_machine_session_rows(
    mesh: &Mesh,
    collected: Vec<RawMachineSession>,
    projects: &[ProjectSummary],
    places: &[(String, String, String)],
    now_ms: i64,
) -> MachineSessionBatch {
    let mut questions: HashMap<(String, String), PendingQuestion> = HashMap::new();
    let mut queued: HashMap<(String, String), Vec<String>> = HashMap::new();
    let rows = collected
        .into_iter()
        .map(|(mut session, parent, queued_messages)| {
            beep_fleet::session_titles::apply(mesh, &mut session);
            let key = (session.machine_id.clone(), session.id.to_string());
            if let Some(q) = session.question.as_ref() {
                questions.insert(key.clone(), PendingQuestion::from(q));
            }
            if !queued_messages.is_empty() {
                queued.insert(key, queued_messages);
            }
            transcript::session_row(&session, parent.as_ref(), projects, places, false, now_ms)
        })
        .collect();
    MachineSessionBatch {
        rows,
        questions,
        queued: Some(queued),
    }
}

fn reconcile_session_counts(snap: &mut SnapshotGuard<'_>, rows: &[SessionRow]) -> (bool, bool) {
    let mut running_by_machine: HashMap<&str, usize> = HashMap::new();
    let mut active_by_project: HashMap<&str, usize> = HashMap::new();
    let mut needs_by_project: HashMap<&str, usize> = HashMap::new();
    let mut activity_by_project: HashMap<&str, i64> = HashMap::new();

    for row in rows {
        if matches!(row.status, RowStatus::Working | RowStatus::NeedsYou) {
            *running_by_machine
                .entry(row.machine_id.as_str())
                .or_default() += 1;
        }
        if let Some(pid) = row.project_id.as_deref() {
            let last = activity_by_project.entry(pid).or_default();
            *last = (*last).max(row.updated_ms);
            if matches!(row.status, RowStatus::Working | RowStatus::NeedsYou) {
                *active_by_project.entry(pid).or_default() += 1;
            }
            if row.status == RowStatus::NeedsYou {
                *needs_by_project.entry(pid).or_default() += 1;
            }
        }
    }

    let machines_changed = snap.mutate_machines(|machines| {
        let mut any = false;
        for machine in machines {
            let next = running_by_machine
                .get(machine.id.as_str())
                .copied()
                .unwrap_or(0);
            if machine.running_sessions != next {
                machine.running_sessions = next;
                any = true;
            }
        }
        any
    });
    let projects_changed = snap.mutate_projects(|projects| {
        let mut any = false;
        for project in projects {
            let next_active = active_by_project
                .get(project.id.as_str())
                .copied()
                .unwrap_or(0);
            let next_needs = needs_by_project
                .get(project.id.as_str())
                .copied()
                .unwrap_or(0);
            let last_activity_ms = activity_by_project
                .get(project.id.as_str())
                .copied()
                .unwrap_or(project.last_activity_ms)
                .max(project.last_activity_ms);
            if project.active_count != next_active
                || project.needs_you_count != next_needs
                || project.last_activity_ms != last_activity_ms
            {
                project.active_count = next_active;
                project.needs_you_count = next_needs;
                project.last_activity_ms = last_activity_ms;
                any = true;
            }
        }
        any
    });
    (machines_changed, projects_changed)
}

/// Shows what `machine_id` runs. Until its lists are `complete`, the sessions shown before stay.
fn apply_machine_session_rows(
    inner: &Arc<Inner>,
    machine_id: &str,
    batch: MachineSessionBatch,
    complete: bool,
    now_ms: i64,
) {
    let MachineSessionBatch {
        rows: mut machine_rows,
        questions: machine_questions,
        queued: machine_queued,
    } = batch;
    let (
        sessions_changed,
        listed_changed,
        machines_changed,
        projects_changed,
        notices_changed,
        open_transcript_changed,
    ) = {
        let mut snap = inner.write_snapshot();
        // Preserve already-computed file change counts per session (falling back to matching cwd).
        let prev_by_session: HashMap<(String, String), usize> = snap
            .sessions
            .iter()
            .map(|row| ((row.machine_id.clone(), row.id.clone()), row.changed_files))
            .collect();
        let prev_by_cwd: HashMap<PathBuf, usize> = snap
            .sessions
            .iter()
            .filter_map(|row| Some((row.cwd.clone()?, row.changed_files)))
            .collect();
        for row in &mut machine_rows {
            if let Some(&count) = prev_by_session.get(&(row.machine_id.clone(), row.id.clone())) {
                row.changed_files = count;
            } else if let Some(cwd) = &row.cwd
                && let Some(&count) = prev_by_cwd.get(cwd)
            {
                row.changed_files = count;
            }
        }

        let incoming_ids: HashSet<&str> = machine_rows.iter().map(|r| r.id.as_str()).collect();
        let mut rows: Vec<SessionRow> = snap
            .sessions
            .iter()
            .filter(|row| {
                row.machine_id != machine_id
                    || ((!complete || row.id.starts_with(PENDING_ID))
                        && !incoming_ids.contains(row.id.as_str()))
            })
            .cloned()
            .collect();
        rows.extend(machine_rows);
        rows.sort_by(|a, b| {
            b.updated_ms
                .cmp(&a.updated_ms)
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut questions = snap.pending_questions.clone();
        questions.retain(|(m_id, s_id), _| m_id != machine_id || s_id.starts_with(PENDING_ID));
        questions.extend(machine_questions);
        let mut queued = snap.queued_messages.clone();
        if let Some(machine_queued) = machine_queued {
            queued.retain(|(m_id, s_id), _| m_id != machine_id || s_id.starts_with(PENDING_ID));
            queued.extend(machine_queued);
        }
        let asked_changed = snap.pending_questions != questions || snap.queued_messages != queued;
        if asked_changed {
            *snap.pending_questions_mut() = questions;
            *snap.queued_messages_mut() = queued;
        }

        let (m_changed, p_changed) = reconcile_session_counts(&mut snap, &rows);

        let mut open_queued_updated: Option<(String, String)> = None;
        if let Some((fresh_row, fresh_q, fresh_q_msgs, queued_changed)) =
            snap.open_session.as_ref().and_then(|open| {
                if open.row.machine_id != machine_id {
                    return None;
                }
                let fresh = rows
                    .iter()
                    .find(|r| r.machine_id == open.row.machine_id && r.id == open.row.id)?;
                let key = (fresh.machine_id.clone(), fresh.id.clone());
                let next_q = snap.pending_questions.get(&key).cloned();
                let next_queued = snap.queued_messages.get(&key).cloned().unwrap_or_default();
                let queued_changed = open.queued_messages != next_queued;
                (&open.row != fresh || open.pending_question != next_q || queued_changed)
                    .then(|| (fresh.clone(), next_q, next_queued, queued_changed))
            })
        {
            if queued_changed {
                open_queued_updated = Some((fresh_row.machine_id.clone(), fresh_row.id.clone()));
            }
            snap.update_open_session_if(
                |_| true,
                |open| {
                    open.row = fresh_row;
                    open.pending_question = fresh_q;
                    open.queued_messages = fresh_q_msgs;
                },
            );
        }

        // What a session does changes all the time. The startup cache only needs which sessions
        // there are and how they stand.
        let standing = |rows: &[SessionRow]| {
            rows.iter()
                .map(|row| (row.id.clone(), row.status, row.is_idle, row.title.clone()))
                .collect::<HashSet<_>>()
        };
        let listed_changed = standing(&snap.sessions) != standing(&rows);
        let s_changed = snap.set_sessions(rows) || asked_changed;
        let n_changed = s_changed && snap.recompute_derived(now_ms);
        (
            s_changed,
            listed_changed,
            m_changed,
            p_changed,
            n_changed,
            open_queued_updated,
        )
    };

    if sessions_changed {
        inner.sink.emit(AppEvent::SessionsChanged);
    }
    if listed_changed {
        inner.schedule_ui_cache_save();
    }
    if machines_changed {
        inner.sink.emit(AppEvent::MachinesChanged);
    }
    if projects_changed {
        inner.sink.emit(AppEvent::ProjectsChanged);
    }
    if notices_changed {
        inner.sink.emit(AppEvent::NoticesChanged);
    }
    if let Some((machine_id, session_id)) = open_transcript_changed {
        inner.sink.emit(AppEvent::TranscriptUpdated {
            machine_id,
            session_id,
        });
    }
}

fn prune_stale_machine_sessions(inner: &Inner, keep_machines: &HashSet<String>, now_ms: i64) {
    let (sessions_changed, machines_changed, projects_changed, notices_changed) = {
        let mut snap = inner.write_snapshot();
        let mut rows: Vec<SessionRow> = snap
            .sessions
            .iter()
            .filter(|row| keep_machines.contains(&row.machine_id) || row.id.starts_with(PENDING_ID))
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.updated_ms
                .cmp(&a.updated_ms)
                .then_with(|| a.id.cmp(&b.id))
        });

        snap.pending_questions_mut()
            .retain(|(m_id, s_id), _| keep_machines.contains(m_id) || s_id.starts_with(PENDING_ID));
        snap.queued_messages_mut()
            .retain(|(m_id, s_id), _| keep_machines.contains(m_id) || s_id.starts_with(PENDING_ID));

        let (m_changed, p_changed) = reconcile_session_counts(&mut snap, &rows);
        let s_changed = snap.set_sessions(rows);
        let n_changed = if s_changed {
            snap.recompute_derived(now_ms)
        } else {
            false
        };
        (s_changed, m_changed, p_changed, n_changed)
    };

    if sessions_changed {
        inner.sink.emit(AppEvent::SessionsChanged);
    }
    if machines_changed {
        inner.sink.emit(AppEvent::MachinesChanged);
    }
    if projects_changed {
        inner.sink.emit(AppEvent::ProjectsChanged);
    }
    if notices_changed {
        inner.sink.emit(AppEvent::NoticesChanged);
    }
}

/// One read of everything `machine` lists; `None` when it did not answer in time.
async fn fetch_machine_sessions(
    core: &LiveCore,
    machine: EndpointId,
    folders: Vec<String>,
) -> Option<Vec<RawMachineSession>> {
    let host = core.host_of(machine);

    let fetch = async {
        let client = core.machines.client(machine).await.ok()?;
        let history = async {
            if folders.is_empty() {
                return None;
            }
            listing::project_history_rows(&client, &host, folders).await
        };
        let (owned, outside, history) = tokio::join!(
            timeout(listing::NODE_LIMIT, sessions::list(&client)),
            listing::outside_sessions(&client, &host),
            timeout(listing::NODE_LIMIT, history),
        );

        Some(merge_sessions(
            &host,
            owned.ok()?.ok()?,
            outside,
            history.ok().flatten(),
        ))
    };

    timeout(MACHINE_READ_LIMIT, fetch).await.ok().flatten()
}

/// The sessions Beep runs, those started outside it and the projects' past ones, each once.
fn merge_sessions(
    host: &Host,
    owned: Vec<SessionInfo>,
    outside: Vec<MachineSession>,
    history: Option<Vec<MachineSession>>,
) -> Vec<RawMachineSession> {
    let mut queued_by_key: HashMap<(String, SessionId), Vec<String>> = HashMap::new();
    let mut parent_by_key = HashMap::new();
    let owned: Vec<Linked> = owned
        .into_iter()
        .map(|info| {
            let parent = info.parent.clone();
            let reviewer = info.reviewer;
            let queued = info.state.queued_messages.clone();
            let session = beep_session(host, info);
            let key = (session.agent.clone(), session.id.clone());
            if let Some(parent) = &parent {
                parent_by_key.insert(key.clone(), parent.clone());
            }
            if !queued.is_empty() {
                queued_by_key.insert(key, queued);
            }
            Linked {
                session,
                parent,
                reviewer,
            }
        })
        .collect();

    let mut seen: HashSet<(String, SessionId)> = HashSet::new();
    let mut merged: Vec<MachineSession> = Vec::new();
    let mut add = |session: MachineSession| {
        if seen.insert((session.agent.clone(), session.id.clone())) {
            merged.push(session);
        }
    };

    owned
        .iter()
        .filter(|linked| {
            !linked.reviewer && linked.parent.as_ref().is_none_or(|link| !link.background)
        })
        .for_each(|linked| add(linked.session.clone()));
    outside.into_iter().for_each(&mut add);
    listing::merge_owned(history.unwrap_or_default(), owned)
        .into_iter()
        .for_each(&mut add);

    merged
        .into_iter()
        .map(|session| {
            let key = (session.agent.clone(), session.id.clone());
            let parent = parent_by_key.remove(&key);
            let queued = queued_by_key.remove(&key).unwrap_or_default();
            (session, parent, queued)
        })
        .collect()
}

fn set_open_load_failed(inner: &Inner, machine_id: &str, session_id: &str, msg: &str) {
    {
        let mut snap = inner.write_snapshot();
        snap.update_open_session_if(
            |open| open.row.machine_id == machine_id && open.row.id == session_id,
            |open| {
                open.load = TranscriptLoad::Failed(msg.to_owned());
            },
        );
    }
    inner.sink.emit(AppEvent::TranscriptUpdated {
        machine_id: machine_id.to_owned(),
        session_id: session_id.to_owned(),
    });
    inner.sink.emit(AppEvent::Error(msg.to_owned()));
}

fn prompt_display_text(text: &str, images: &[ImageAttachment]) -> String {
    if !text.is_empty() {
        return text.to_owned();
    }
    images
        .iter()
        .map(|img| {
            let name = img.name.trim();
            if name.is_empty() {
                "[Image]".to_owned()
            } else {
                format!("[Image: {name}]")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn session_info_is_running(info: &SessionInfo) -> bool {
    match info.state.status {
        NodeSessionStatus::Starting => true,
        NodeSessionStatus::Asking | NodeSessionStatus::Idle => info.state.subagents > 0,
        NodeSessionStatus::Ended => false,
        _ => true,
    }
}

async fn order_with_steer_fallback(
    opened: &mut beep_mesh::machine::Opened,
    request: Request,
) -> Result<()> {
    let fallback = queued_instead(&request);
    match (order(opened, request, ORDER_WAIT).await, fallback) {
        (Err(err), Some(prompt_req)) if format!("{err:#}").contains("unknown request") => {
            order(opened, prompt_req, ORDER_WAIT)
                .await
                .map_err(|e| anyhow!("{e:#}"))
        }
        (res, _) => res.map_err(|e| anyhow!("{e:#}")),
    }
}

impl Inner {
    fn steers(&self) -> std::sync::MutexGuard<'_, steers::Steers> {
        self.steers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until no take of the session's steers is under way.
    async fn take_ended(&self, key: &steers::Key) {
        loop {
            let ended = self.steers().ended();
            let mut ended = std::pin::pin!(ended.notified());
            ended.as_mut().enable();
            if !self.steers().taking(key) {
                return;
            }
            ended.await;
        }
    }

    fn queue_of(&self, key: &steers::Key) -> Vec<String> {
        let snap = self.read_snapshot();
        snap.open_session
            .as_ref()
            .filter(|open| open.row.machine_id == key.0 && open.row.id == key.1)
            .map(|open| open.queued_messages.clone())
            .or_else(|| snap.queued_messages.get(key).cloned())
            .unwrap_or_default()
    }

    fn set_queue(&self, key: &steers::Key, queue: Vec<String>) {
        {
            let mut snap = self.write_snapshot();
            if queue.is_empty() {
                snap.queued_messages_mut().remove(key);
            } else {
                snap.queued_messages_mut()
                    .insert(key.clone(), queue.clone());
            }
            snap.update_open_session_if(
                |open| open.row.machine_id == key.0 && open.row.id == key.1,
                |open| open.queued_messages = queue,
            );
        }

        self.sink.emit(AppEvent::SessionsChanged);
        self.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: key.0.clone(),
            session_id: key.1.clone(),
        });
    }

    fn give_back(&self, key: &steers::Key, edits: Vec<steers::Steer>) {
        for steer in edits {
            self.sink.emit(AppEvent::SteerTaken(SendPromptRequest {
                machine_id: key.0.clone(),
                session_id: key.1.clone(),
                text: steer.words,
                images: steer.images,
            }));
        }
    }

    /// The machine took an order: its push shows what came of it.
    fn ordered(&self) {
        if let Some(core) = self.live_core() {
            core.ordered();
        }
    }

    /// Marks a message as on its way until what this returns is dropped.
    fn sending(&self, machine_id: &str, session_id: &str) -> Option<Sending> {
        Some(self.live_core()?.send_to(machine_id, session_id))
    }

    /// A session taken over from outside Beep runs on under the id `id`: the window goes with it.
    fn continue_as(self: &Arc<Self>, machine_id: &str, session_id: &str, id: &SessionId) {
        let row = {
            let mut snap = self.write_snapshot();
            let moved = snap.update_open_session_if(
                |open| open.row.machine_id == machine_id && open.row.id == session_id,
                |open| open.row.id = id.to_string(),
            );
            snap.open_session
                .as_ref()
                .filter(|_| moved)
                .map(|open| open.row.clone())
        };
        let Some(row) = row else {
            return;
        };

        self.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: row.machine_id.clone(),
            session_id: row.id.clone(),
        });
        self.follow_open(row);
    }

    /// Takes a refused message out of the conversation, where it showed as sent or waiting.
    fn take_back(&self, request: &SendPromptRequest) {
        let shown = prompt_display_text(request.text.trim(), &request.images);
        let queued = steers::listed(request.text.trim(), &request.images);
        let drop_last = |waiting: &mut Vec<String>| {
            if let Some(at) = waiting.iter().rposition(|text| *text == queued) {
                waiting.remove(at);
            }
        };

        let mut snap = self.write_snapshot();
        let key = (request.machine_id.clone(), request.session_id.clone());
        if let Some(waiting) = snap.queued_messages_mut().get_mut(&key) {
            drop_last(waiting);
        }
        snap.update_open_session_if(
            |open| open.row.machine_id == key.0 && open.row.id == key.1,
            |open| {
                drop_last(&mut open.queued_messages);
                if let Some(at) = open
                    .entries
                    .iter()
                    .rposition(|entry| entry.id.starts_with("local-") && entry.markdown == shown)
                {
                    open.entries.remove(at);
                }
            },
        );
        drop(snap);

        self.sink.emit(AppEvent::TranscriptUpdated {
            machine_id: key.0,
            session_id: key.1,
        });
    }

    /// The machine refused an order: shows the sessions as they are, not as the order would have
    /// left them.
    fn refused(&self, message: String) {
        if let Some(core) = self.live_core() {
            core.relist();
        }
        self.sink.emit(AppEvent::Error(message));
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_prompt_live(
    inner: Arc<Inner>,
    request: SendPromptRequest,
    images: Vec<Upload>,
    was_running: bool,
    known_agent: Option<String>,
    sending: Option<Sending>,
) {
    let (machine_id, session_id) = (request.machine_id.clone(), request.session_id.clone());
    let text = request.text.trim().to_owned();
    let result: Result<Option<SessionId>> = async {
        if !images.is_empty() {
            check_agent_images(&images).map_err(|e| anyhow!("{e}"))?;
        }
        let core = inner
            .live_core()
            .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
        let machine = parse_target_machine(&machine_id, core.me)?;
        let client = core.machines.client(machine).await?;
        let sid: SessionId = Into::<SessionId>::into(session_id.as_str());

        let agent = match known_agent {
            Some(agent) if !agent.is_empty() => agent,
            _ => {
                let listed = timeout(MACHINE_READ_LIMIT, sessions::list_all(&client))
                    .await
                    .context("timed out listing sessions")??;
                listed
                    .into_iter()
                    .find(|info| info.id == sid)
                    .map(|info| info.agent)
                    .ok_or_else(|| anyhow!("Session {session_id} was not found on machine."))?
            }
        };

        let attach = Request::Attach {
            session: sid.clone(),
        };
        let resumed = match open_agent(&client, &agent, attach).await {
            Ok(mut opened) => {
                if was_running || session_info_is_running(&opened.info) {
                    if !was_running {
                        inner.steers().record(&request);
                    }
                    order_with_steer_fallback(&mut opened, Request::Steer { text, images }).await?;
                } else if !images.is_empty() {
                    order(
                        &mut opened,
                        Request::PromptImages { text, images },
                        ORDER_WAIT,
                    )
                    .await?;
                } else {
                    order(&mut opened, Request::Prompt { text }, ORDER_WAIT).await?;
                }
                None
            }
            Err(_) => {
                let id = if images.is_empty() {
                    let resume = Request::Resume {
                        session: sid.clone(),
                        prompt: (!text.is_empty()).then_some(text),
                        model: None,
                    };
                    open_agent(&client, &agent, resume).await?.info.id
                } else {
                    let resume = Request::Resume {
                        session: sid.clone(),
                        prompt: None,
                        model: None,
                    };
                    let mut opened = open_agent(&client, &agent, resume).await?;
                    order(
                        &mut opened,
                        Request::PromptImages { text, images },
                        ORDER_WAIT,
                    )
                    .await?;
                    opened.info.id
                };
                (id != sid).then_some(id)
            }
        };

        Ok(resumed)
    }
    .await;
    drop(sending);

    match result {
        Ok(resumed) => {
            inner.ordered();
            if let Some(id) = resumed {
                inner.continue_as(&machine_id, &session_id, &id);
                return;
            }
            inner.follow_if_ended(&machine_id, &session_id);
        }
        Err(err) => {
            inner.steers().forget(&request);
            inner.take_back(&request);
            inner.refused(format!("Could not send prompt: {err:#}"));
            inner.sink.emit(AppEvent::PromptRefused(request));
        }
    }
}

async fn drop_steers_live(
    inner: Arc<Inner>,
    machine_id: String,
    session_id: String,
    known_agent: Option<String>,
) {
    let result = send_session_order(
        &inner,
        &machine_id,
        &session_id,
        known_agent,
        Request::DropSteers {
            waiting: Vec::new(),
        },
    )
    .await;
    match result {
        Ok(()) => {
            inner.ordered();
            inner.follow_if_ended(&machine_id, &session_id);
        }
        Err(err) => {
            inner.refused(format!("Could not drop queued messages: {err:#}"));
        }
    }
}

async fn take_live(inner: Arc<Inner>, key: steers::Key, waiting: Vec<String>) {
    let opened: Result<_> = async {
        let core = inner.live_core().context("Mesh is not open yet.")?;
        let machine = parse_target_machine(&key.0, core.me)?;
        let client = core.machines.client(machine).await?;
        let session = SessionId::from(key.1.as_str());
        let agent = inner
            .read_snapshot()
            .session_row(&key.0, &key.1)
            .map(|row| row.agent.clone())
            .filter(|agent| !agent.is_empty())
            .ok_or_else(|| anyhow!("Session {} was not found on machine.", key.1))?;

        timeout(
            MACHINE_READ_LIMIT,
            open_agent(&client, &agent, Request::Attach { session }),
        )
        .await
        .context("the machine did not answer in time")?
        .map_err(|error| anyhow!("{error:#}"))
    }
    .await;
    let dropped = match opened {
        Ok(mut opened) => {
            match order(&mut opened, Request::DropSteers { waiting }, ORDER_WAIT).await {
                Ok(()) => Ok(opened),
                // The answer was lost, not the order: sending them again could double them.
                Err(error) if error.is_transport() => {
                    let lost = inner.steers().lost(&key);
                    inner.give_back(&key, lost);
                    inner.refused(
                    "The machine did not say whether it let go of your messages. They are back in \
                     the message field: look at the conversation before you send them again."
                        .to_owned(),
                );
                    return;
                }
                Err(error) => Err(anyhow!("{error:#}")),
            }
        }
        Err(error) => Err(error),
    };

    let mut opened = match dropped {
        Ok(opened) => opened,
        Err(error) => {
            let before = inner.steers().refused(&key);
            if let Some(before) = before {
                inner.set_queue(&key, before);
            }
            let said = format!("{error:#}");
            inner.refused(if said.contains("unknown request") {
                "beep-node on that machine is too old to take a message back. Update it.".to_owned()
            } else {
                said
            });
            return;
        }
    };

    let Some((again, edits)) = inner.steers().dropped(&key) else {
        return;
    };
    inner.give_back(&key, edits);

    for steer in again {
        let request = Request::Steer {
            text: steer.words.clone(),
            images: steer.images.iter().cloned().map(Into::into).collect(),
        };
        match order_with_steer_fallback(&mut opened, request).await {
            Ok(()) => inner.steers().keep(key.clone(), steer),
            Err(error) => {
                inner.refused(format!("Could not send prompt: {error:#}"));
                inner.sink.emit(AppEvent::PromptRefused(SendPromptRequest {
                    machine_id: key.0.clone(),
                    session_id: key.1.clone(),
                    text: steer.words,
                    images: steer.images,
                }));
            }
        }
    }

    inner.steers().finish(&key);
    inner.ordered();
    inner.follow_if_ended(&key.0, &key.1);
}

#[allow(clippy::too_many_arguments)]
async fn start_session_live(
    inner: Arc<Inner>,
    pending_id: String,
    machine_id: String,
    agent: String,
    model: Option<String>,
    effort: Option<Effort>,
    fast: Option<bool>,
    cwd: Option<PathBuf>,
    continues: Option<SessionId>,
    prompt: String,
    images: Vec<Upload>,
    title: Option<String>,
) {
    let result: Result<(String, SessionRow, Vec<String>)> = async {
        if !images.is_empty() {
            check_agent_images(&images).map_err(|e| anyhow!("{e}"))?;
        }
        let core = inner
            .live_core()
            .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
        let machine: EndpointId = if machine_id.is_empty() || machine_id == "local" {
            core.me
        } else {
            machine_id
                .parse()
                .with_context(|| format!("invalid machine id {machine_id}"))?
        };
        let client = core.machines.client(machine).await?;
        let first = Request::Start {
            cwd: cwd.map(|p| p.to_string_lossy().into_owned()),
            prompt,
            model,
            effort,
            fast,
            checkout: None,
            images,
            assistant: false,
            continues,
        };
        let opened = open_agent_staged(&client, &agent, first)
            .await
            .map_err(|err| anyhow!("{err:#}"))?;
        let live_queued = opened.info.state.queued_messages.clone();
        let host = Host {
            id: machine.to_string(),
            name: core.machines.name_of(machine),
        };
        let mut ms = beep_session(&host, opened.info);
        if let Some(title) = title {
            // The session runs either way. Without its name only finding it again is harder.
            if let Err(error) = beep_fleet::session_titles::save(
                &core.mesh,
                &ms.machine_id,
                &ms.agent,
                &ms.id,
                &title,
            )
            .await
            {
                tracing::warn!("the session was not named: {error}");
            }
        }
        beep_fleet::session_titles::apply(&core.mesh, &mut ms);

        let (projects, places) = {
            let snap = inner.read_snapshot();
            (snap.projects.clone(), snap.project_places.clone())
        };
        let row = transcript::session_row(
            &ms,
            None,
            &projects,
            &places,
            false,
            transcript::now_epoch_ms(),
        );
        Ok((machine.to_string(), row, live_queued))
    }
    .await;

    match result {
        Ok((real_machine_id, row, live_queued)) => {
            let real_id = row.id.clone();
            let pending_key = (machine_id.clone(), pending_id.clone());
            let real_key = (real_machine_id.clone(), real_id.clone());
            {
                let mut efforts = inner.write_effort();
                if let Some(saved_effort) = efforts.remove(&pending_key) {
                    efforts.insert(real_key.clone(), saved_effort);
                } else if let Some(eff) = effort {
                    efforts.insert(real_key.clone(), eff.as_ref().to_owned());
                }
            }
            {
                let chosen = inner.read_effort().get(&real_key).cloned();
                if chosen.is_some() {
                    inner.save_effort(real_key.clone(), chosen);
                }
                let mut fasts = inner.write_fast();
                if let Some(saved_fast) = fasts.remove(&pending_key) {
                    fasts.insert(real_key, saved_fast);
                } else if let Some(is_fast) = fast {
                    fasts.insert(real_key, is_fast);
                }
            }
            let now_ms = transcript::now_epoch_ms();
            let notices_changed = {
                let mut snap = inner.write_snapshot();
                if !live_queued.is_empty() {
                    snap.queued_messages_mut().insert(
                        (real_machine_id.clone(), real_id.clone()),
                        live_queued.clone(),
                    );
                }
                snap.mutate_sessions(|sessions| {
                    sessions.retain(|s| s.id != pending_id && s.id != real_id);
                    sessions.insert(0, row.clone());
                    true
                });
                snap.update_open_session_if(
                    |open| open.row.id == pending_id,
                    |open| {
                        open.row = row.clone();
                        open.load = TranscriptLoad::Loaded;
                        open.queued_messages = live_queued;
                    },
                );
                snap.recompute_derived(now_ms)
            };
            let session_cwd = row.cwd.clone();
            inner.sink.emit(AppEvent::SessionsChanged);
            if notices_changed {
                inner.sink.emit(AppEvent::NoticesChanged);
            }
            inner.sink.emit(AppEvent::TranscriptUpdated {
                machine_id: real_machine_id.clone(),
                session_id: real_id.clone(),
            });
            inner.schedule_ui_cache_save();
            inner.follow_if_ended(&real_machine_id, &real_id);
            if let Some(cwd) = session_cwd {
                let scope = inner.read_snapshot().diff_scope;
                inner.refresh_diff_for(cwd, real_machine_id, real_id, scope);
            }
        }
        Err(err) => {
            let pending_key = (machine_id.clone(), pending_id.clone());
            inner.write_effort().remove(&pending_key);
            inner.write_fast().remove(&pending_key);
            let msg = format!("Could not start session: {err:#}");
            let now_ms = transcript::now_epoch_ms();
            let notices_changed = {
                let mut snap = inner.write_snapshot();
                snap.mutate_sessions(|sessions| {
                    if let Some(row) = sessions.iter_mut().find(|s| s.id == pending_id) {
                        row.status = RowStatus::from_facts(RowStatusFacts {
                            failed: true,
                            ..Default::default()
                        });
                        row.is_running = false;
                        row.doing = Some("Failed to start".to_owned());
                        true
                    } else {
                        false
                    }
                });
                snap.update_open_session_if(
                    |open| open.row.id == pending_id,
                    |open| {
                        open.row.status = RowStatus::Failed;
                        open.row.is_running = false;
                        open.load = TranscriptLoad::Failed(msg.clone());
                    },
                );
                snap.recompute_derived(now_ms)
            };
            inner.sink.emit(AppEvent::SessionsChanged);
            if notices_changed {
                inner.sink.emit(AppEvent::NoticesChanged);
            }
            inner.sink.emit(AppEvent::TranscriptUpdated {
                machine_id,
                session_id: pending_id,
            });
            inner.sink.emit(AppEvent::Error(msg));
        }
    }
}

async fn refresh_all_models(inner: Arc<Inner>, core: Arc<LiveCore>) {
    for agent in MODEL_AGENTS {
        fetch_models_for_agent(&inner, &core, None, agent).await;
    }
}

async fn answer_question_live(
    inner: Arc<Inner>,
    machine_id: String,
    session_id: String,
    question_id: String,
    reply: String,
    known_agent: Option<String>,
    sending: Option<Sending>,
) {
    let result: Result<()> = async {
        let core = inner
            .live_core()
            .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
        let machine: EndpointId = machine_id
            .parse()
            .with_context(|| format!("invalid machine id {machine_id}"))?;
        let client = core.machines.client(machine).await?;
        let sid: SessionId = Into::<SessionId>::into(session_id.as_str());

        let agent = match known_agent {
            Some(agent) if !agent.is_empty() => agent,
            _ => {
                let listed = timeout(MACHINE_READ_LIMIT, sessions::list_all(&client))
                    .await
                    .context("timed out listing sessions")??;
                listed
                    .into_iter()
                    .find(|info| info.id == sid)
                    .map(|info| info.agent)
                    .ok_or_else(|| anyhow!("Session {session_id} was not found on machine."))?
            }
        };

        let mut opened = open_agent(
            &client,
            &agent,
            Request::Attach {
                session: sid.clone(),
            },
        )
        .await
        .map_err(|err| anyhow!("{err:#}"))?;

        let question = match question_id.trim().parse::<u32>() {
            Ok(id) => id,
            Err(_) => opened
                .info
                .question
                .as_ref()
                .map(|q| q.id)
                .ok_or_else(|| anyhow!("No active question on session {session_id}."))?,
        };

        order(&mut opened, Request::Answer { question, reply }, ORDER_WAIT).await?;
        Ok(())
    }
    .await;
    drop(sending);

    match result {
        Ok(()) => {
            inner.ordered();
            inner.follow_if_ended(&machine_id, &session_id);
        }
        Err(err) => {
            inner.refused(format!("Could not answer question: {err:#}"));
        }
    }
}

async fn run_session_move(
    inner: &Inner,
    row: &SessionRow,
    action: SessionMoveAction,
) -> Result<SessionMoveStatus> {
    use beep_proto::node::agent::MovePhase;
    let core = inner.live_core().context("Mesh unavailable")?;
    let from = row.machine_id.parse::<EndpointId>()?;
    let id = SessionId::from(row.id.as_str());
    let existing = core.desk.moves().into_iter().find(|m| m.id == id);
    if let SessionMoveAction::Start(target) = &action {
        let to = target.parse::<EndpointId>()?;
        anyhow::ensure!(to != from, "Choose a different machine");
        if let Some(record) = &existing {
            anyhow::ensure!(
                record.to == from
                    && record.agent == row.agent.as_str()
                    && matches!(core.desk.move_state(&id).await?,beep_fleet::MoveState::Known(progress) if progress.phase==MovePhase::Done),
                "A move already exists. Refresh its status first."
            );
        }
        anyhow::ensure!(
            core.desk.takes_moves(to).await?,
            "The destination needs a node update"
        );
        let client = core.machines.client(from).await?;
        let info = timeout(MACHINE_READ_LIMIT, sessions::list_all(&client))
            .await
            .context("Timed out reading the source session")??
            .into_iter()
            .find(|info| info.id == id && info.agent == row.agent)
            .context("Source session is no longer available")?;
        core.desk
            .move_session(beep_fleet::MoveAsk {
                agent: &info.agent,
                id: &id,
                from,
                to,
                project: row
                    .project_name
                    .as_deref()
                    .context("Import this session's project first")?,
                cwd: &info.cwd,
                mode: info.mode,
                model: info.model,
                worktrees: info.worktrees,
                stop: false,
            })
            .await?;
        return Ok(SessionMoveStatus {
            message: "Move requested. The current turn can finish first.".into(),
            can_cancel: true,
            destination: None,
        });
    }
    let Some(record) = existing.filter(|m| m.from == from && m.agent == row.agent.as_str()) else {
        return Ok(SessionMoveStatus {
            message: "Choose a machine with a checkout of this project.".into(),
            can_cancel: false,
            destination: None,
        });
    };
    let mut can_cancel = true;
    let mut destination = None;
    let message = match core.desk.move_state(&id).await? {
        beep_fleet::MoveState::Unknown => "Waiting for the destination".into(),
        beep_fleet::MoveState::NeedsUpdate => "The destination needs a node update".into(),
        beep_fleet::MoveState::Known(progress) => {
            can_cancel = progress.phase != MovePhase::Done;
            if !can_cancel {
                destination = Some(record.to.to_string());
            }
            let stage = match progress.phase {
                MovePhase::Waiting => "Waiting for the source",
                MovePhase::Conversation => "Copying conversation",
                MovePhase::Files => "Preparing checkouts",
                MovePhase::Resuming => "Resuming",
                MovePhase::Done => "Session moved",
                MovePhase::Cancelled => "Move cancelled",
                MovePhase::Failed => "Move failed",
            };
            if let Some(reason) = progress.reason {
                format!("{stage}. {reason}")
            } else if progress.total > 0 {
                format!("{stage} ({} of {} bytes)", progress.copied, progress.total)
            } else {
                stage.to_owned()
            }
        }
    };
    if matches!(action, SessionMoveAction::Cancel) && can_cancel {
        anyhow::ensure!(
            core.desk
                .moves()
                .iter()
                .any(|m| m.id == id && m.at == record.at && m.from == from && m.to == record.to),
            "Move changed. Refresh first."
        );
        core.desk.cancel_move(&id).await?;
        return Ok(SessionMoveStatus {
            message: "Move cancelled".into(),
            can_cancel: false,
            destination: None,
        });
    }
    Ok(SessionMoveStatus {
        message,
        can_cancel,
        destination,
    })
}

async fn send_session_order(
    inner: &Inner,
    machine_id: &str,
    session_id: &str,
    known_agent: Option<String>,
    request: Request,
) -> Result<()> {
    let core = inner
        .live_core()
        .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
    let machine: EndpointId = machine_id
        .parse()
        .with_context(|| format!("invalid machine id {machine_id}"))?;
    let client = core.machines.client(machine).await?;
    let sid: SessionId = Into::<SessionId>::into(session_id);

    let agent = match known_agent {
        Some(agent) if !agent.is_empty() => agent,
        _ => {
            let listed = timeout(MACHINE_READ_LIMIT, sessions::list_all(&client))
                .await
                .context("timed out listing sessions")??;
            listed
                .into_iter()
                .find(|info| info.id == sid)
                .map(|info| info.agent)
                .ok_or_else(|| anyhow!("Session {session_id} was not found on machine."))?
        }
    };

    let mut opened = open_agent(&client, &agent, Request::Attach { session: sid })
        .await
        .map_err(|err| anyhow!("{err:#}"))?;

    order(&mut opened, request, ORDER_WAIT).await?;
    Ok(())
}

async fn stop_session_live(
    inner: Arc<Inner>,
    machine_id: String,
    session_id: String,
    known_agent: Option<String>,
) {
    let result = send_session_order(
        &inner,
        &machine_id,
        &session_id,
        known_agent,
        Request::Cancel {},
    )
    .await;
    match result {
        Ok(()) => {
            inner.ordered();
            inner.follow_if_ended(&machine_id, &session_id);
        }
        Err(err) => {
            inner.refused(format!("Could not stop session: {err:#}"));
        }
    }
}

async fn refresh_devices_live(inner: Arc<Inner>, core: Arc<LiveCore>) {
    let targets = online_code_hosts(&core);
    let slots = Arc::new(Semaphore::new(LIST_CONCURRENCY));
    let mut set = JoinSet::new();

    for machine in targets {
        let permit_pool = Arc::clone(&slots);
        let core_ref = Arc::clone(&core);
        set.spawn(async move {
            let Ok(_permit) = permit_pool.acquire_owned().await else {
                return Vec::new();
            };
            let Ok(client) = core_ref.machines.client(machine).await else {
                return Vec::new();
            };
            let machine_id = machine.to_string();
            let machine_name = core_ref.machines.name_of(machine);
            devices::list_machine_devices(&client, &machine_id, &machine_name).await
        });
    }

    let mut collected = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok(items) = joined {
            collected.extend(items);
        }
    }

    let local_id = core.me.to_string();
    collected.sort_by(|a, b| {
        let a_local = a.machine_id == local_id;
        let b_local = b.machine_id == local_id;
        b_local
            .cmp(&a_local)
            .then_with(|| a.machine_name.cmp(&b.machine_name))
            .then_with(|| b.booted.cmp(&a.booted))
            .then_with(|| a.name.cmp(&b.name))
    });

    {
        let mut snap = inner.write_snapshot();
        snap.set_devices(collected);
    }
    inner.emit_devices_changed();
}

async fn run_device_action_live(
    inner: Arc<Inner>,
    machine_id: String,
    device_id: String,
    action: DeviceAction,
) {
    let refresh_devices = matches!(action, DeviceAction::Boot | DeviceAction::Shutdown);
    let outcome: Result<(Arc<LiveCore>, Option<DeviceScreenFrame>)> = async {
        let core = inner
            .live_core()
            .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
        let machine: EndpointId = if machine_id.is_empty() || machine_id == "local" {
            core.me
        } else {
            machine_id
                .parse()
                .with_context(|| format!("invalid machine id {machine_id}"))?
        };
        let client = core.machines.client(machine).await?;
        let frame = devices::execute_live_action(&client, &device_id, action).await?;
        Ok((core, frame))
    }
    .await;

    match outcome {
        Ok((core, maybe_frame)) => {
            if let Some(frame) = maybe_frame {
                {
                    let mut snap = inner.write_snapshot();
                    snap.last_device_frames_mut()
                        .insert(frame.device_id.clone(), (frame.width, frame.height));
                }
                inner.emit_device_frame(frame);
            }
            if refresh_devices {
                refresh_devices_live(inner, core).await;
            }
        }
        Err(err) => {
            inner
                .sink
                .emit(AppEvent::Error(format!("Device action failed: {err:#}")));
            if refresh_devices && let Some(core) = inner.live_core() {
                refresh_devices_live(inner, core).await;
            }
        }
    }
}

async fn fetch_models_for_agent(
    inner: &Inner,
    core: &LiveCore,
    preferred_machine: Option<EndpointId>,
    agent: &str,
) {
    let targets = preferred_machine
        .into_iter()
        .chain(core.machines.hosts().then_some(core.me))
        .chain(online_code_hosts(core));
    let mut tried = HashSet::new();
    // What the first machine with no list said, for when none has one.
    let mut unlisted = None;
    for machine in targets.filter(|id| tried.insert(*id)) {
        let Ok(client) = core.machines.client(machine).await else {
            continue;
        };
        let Ok(Ok(list)) = timeout(MODEL_READ_LIMIT, sessions::models(&client, agent)).await else {
            continue;
        };
        if list.models.is_empty() {
            unlisted.get_or_insert(match list.pick {
                ModelPick::Fixed => ModelNaming::Fixed,
                _ => ModelNaming::Named,
            });
            continue;
        }
        let naming = match list.pick {
            ModelPick::Fixed => ModelNaming::Fixed,
            ModelPick::Named => ModelNaming::Named,
            _ => ModelNaming::Listed { others: list.named },
        };

        let new_choices: Vec<ModelChoice> = list
            .models
            .into_iter()
            .map(|model| ModelChoice {
                agent: agent.to_owned(),
                model_id: model.id.clone(),
                label: if model.name.is_empty() {
                    model.id
                } else {
                    model.name
                },
            })
            .collect();

        let changed = {
            let mut snap = inner.write_snapshot();
            // Don't let a slower startup request replace the active host's catalog.
            if let Some(open) = &snap.open_session
                && open.row.agent == agent
                && let Ok(active) = parse_target_machine(&open.row.machine_id, core.me)
                && preferred_machine != Some(active)
                && machine != active
            {
                return;
            }
            let mut models = snap.models.to_vec();
            let index = models
                .iter()
                .position(|m| m.agent == agent)
                .unwrap_or(models.len());
            models.retain(|m| m.agent != agent);
            models.splice(index..index, new_choices);
            let named = snap.set_model_naming(agent, naming);
            snap.set_models(models) || named
        };
        if changed {
            inner.sink.emit(AppEvent::SessionsChanged);
        }
        return;
    }

    let changed =
        unlisted.is_some_and(|naming| inner.write_snapshot().set_model_naming(agent, naming));
    if changed {
        inner.sink.emit(AppEvent::SessionsChanged);
    }
}

fn has_git_marker(cwd: &Path) -> bool {
    cwd.ancestors().any(|dir| dir.join(".git").exists())
}

fn parse_target_machine(machine_id: &str, me: EndpointId) -> Result<EndpointId> {
    let trimmed = machine_id.trim();
    if trimmed.is_empty() || trimmed == "local" {
        Ok(me)
    } else {
        trimmed
            .parse::<EndpointId>()
            .with_context(|| format!("invalid machine id: {trimmed}"))
    }
}

fn session_row_matches(row: &SessionRow, machine_id: &str, session_id: &str, cwd: &Path) -> bool {
    if !session_id.is_empty() {
        row.id == session_id && (machine_id.is_empty() || row.machine_id == machine_id)
    } else {
        row.cwd.as_deref() == Some(cwd) && (machine_id.is_empty() || row.machine_id == machine_id)
    }
}

async fn read_remote_file_live(
    inner: Arc<Inner>,
    machine_id: String,
    path: String,
) -> Result<Vec<u8>> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        bail!("file path cannot be empty");
    }

    let (primary_root, session_cwd, candidate_roots) = {
        let snap = inner.read_snapshot();
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut push_unique = |p: Option<&PathBuf>| {
            if let Some(buf) = p
                && !buf.as_os_str().is_empty()
                && !roots
                    .iter()
                    .any(|existing| worktree::paths_match(existing, buf))
            {
                roots.push(buf.clone());
            }
        };

        let open_match = snap.open_session.as_ref().filter(|open| {
            machine_id.is_empty() || machine_id == "local" || open.row.machine_id == machine_id
        });

        let primary = open_match
            .and_then(|open| open.active_worktree.clone())
            .or_else(|| snap.open_files_root.clone())
            .or_else(|| open_match.and_then(|open| open.row.cwd.clone()));
        let s_cwd = open_match.and_then(|open| open.row.cwd.clone());

        push_unique(primary.as_ref());
        push_unique(snap.open_files_root.as_ref());
        if let Some(open) = open_match {
            push_unique(open.active_worktree.as_ref());
            for wt in &open.worktrees {
                push_unique(Some(&wt.path));
            }
            push_unique(open.row.cwd.as_ref());
        }
        for row in snap.sessions.iter() {
            if machine_id.is_empty() || machine_id == "local" || row.machine_id == machine_id {
                push_unique(row.cwd.as_ref());
            }
        }
        for (_, place_machine, folder) in &snap.project_places {
            if machine_id.is_empty() || place_machine == &machine_id {
                let buf = PathBuf::from(folder);
                push_unique(Some(&buf));
            }
        }

        (primary, s_cwd, roots)
    };

    let is_abs = trimmed.starts_with('/') || Path::new(trimmed).is_absolute();
    let work_root_and_rel: Option<(String, String)> = if is_abs {
        let path_norm = worktree::normalize_path_str(trimmed);
        candidate_roots
            .iter()
            .filter_map(|root| {
                let root_norm = worktree::normalize_path_str(&root.to_string_lossy());
                (path_norm.len() > root_norm.len()
                    && worktree::path_is_within_norm(&path_norm, &root_norm))
                .then(|| {
                    let rel = path_norm[root_norm.len() + 1..].to_owned();
                    (root_norm, rel)
                })
            })
            .max_by_key(|(root_norm, _)| root_norm.len())
    } else {
        let rel_clean = trimmed
            .trim_start_matches("./")
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();
        let matched_via_session_cwd = session_cwd.as_ref().and_then(|scwd| {
            let scwd_norm = worktree::normalize_path_str(&scwd.to_string_lossy());
            let joined = format!("{scwd_norm}/{rel_clean}");
            candidate_roots
                .iter()
                .filter_map(|root| {
                    let root_norm = worktree::normalize_path_str(&root.to_string_lossy());
                    (root_norm.len() > scwd_norm.len()
                        && joined.len() > root_norm.len()
                        && worktree::path_is_within_norm(&joined, &root_norm))
                    .then(|| {
                        let rel = joined[root_norm.len() + 1..].to_owned();
                        (root_norm, rel)
                    })
                })
                .max_by_key(|(root_norm, _)| root_norm.len())
        });

        matched_via_session_cwd.or_else(|| {
            primary_root
                .as_ref()
                .or_else(|| candidate_roots.first())
                .map(|root| {
                    (
                        worktree::normalize_path_str(&root.to_string_lossy()),
                        rel_clean,
                    )
                })
        })
    };

    let mut remote_err: Option<anyhow::Error> = None;

    if let Some(core) = inner.live_core()
        && let Ok(machine) = parse_target_machine(&machine_id, core.me)
    {
        match core.machines.client(machine).await {
            Ok(client) => {
                if let Some((ref root_str, ref rel_str)) = work_root_and_rel
                    && !rel_str.is_empty()
                {
                    match read_work_file_chunks(&client, root_str, rel_str).await {
                        Ok(bytes) => return Ok(bytes),
                        Err(err) => remote_err = Some(err),
                    }
                }
                if is_abs {
                    match read_media_file_chunks(&client, trimmed).await {
                        Ok(bytes) => return Ok(bytes),
                        Err(err) => {
                            if remote_err.is_none() {
                                remote_err = Some(err);
                            }
                        }
                    }
                }
            }
            Err(err) => {
                remote_err = Some(anyhow!("{err:#}"));
            }
        }
    }

    if !inner.offline_preview && !machine_is_local(&inner, &machine_id) {
        return Err(remote_err.unwrap_or_else(|| anyhow!("Remote file unavailable")));
    }

    let mut local_candidates: Vec<PathBuf> = Vec::new();
    if is_abs {
        local_candidates.push(PathBuf::from(trimmed));
    } else {
        if let Some(ref p) = primary_root {
            local_candidates.push(p.join(trimmed));
        }
        if let Some(ref scwd) = session_cwd {
            local_candidates.push(scwd.join(trimmed));
        }
        for root in &candidate_roots {
            local_candidates.push(root.join(trimmed));
        }
    }

    let trimmed_owned = trimmed.to_owned();
    let local_res = tokio::task::spawn_blocking(move || -> Option<Result<Vec<u8>>> {
        for candidate in local_candidates {
            if candidate.is_file() {
                let meta = match std::fs::metadata(&candidate) {
                    Ok(meta) => meta,
                    Err(err) => return Some(Err(err.into())),
                };
                if meta.len() > MAX_REMOTE_FILE_BYTES {
                    return Some(Err(anyhow!(
                        "file {} exceeds 16 MiB preview limit ({} bytes)",
                        trimmed_owned,
                        meta.len()
                    )));
                }
                return Some(std::fs::read(&candidate).map_err(Into::into));
            }
        }
        None
    })
    .await
    .context("local file read task panicked")?;

    match local_res {
        Some(result) => result,
        None => Err(remote_err.unwrap_or_else(|| anyhow!("file not found: {trimmed}"))),
    }
}

async fn read_work_file_chunks(
    client: &beep_mesh::PeerClient,
    root: &str,
    rel_path: &str,
) -> Result<Vec<u8>> {
    let chunk_len = u32::try_from(AGENT_FILE_CHUNK).unwrap_or(4 * 1024 * 1024);
    let mut out = Vec::new();
    let mut offset = 0u64;

    loop {
        let reply = timeout(
            MACHINE_READ_LIMIT,
            sessions::read_file(
                client,
                WorkRead {
                    root,
                    path: rel_path,
                    offset,
                    len: chunk_len,
                },
            ),
        )
        .await
        .with_context(|| format!("timed out reading {rel_path}"))??;

        match reply {
            NodeFile::Chunk { size, data, .. } => {
                if size > MAX_REMOTE_FILE_BYTES {
                    bail!("file {rel_path} exceeds 16 MiB preview limit ({size} bytes)");
                }
                let got = data.len();
                out.extend_from_slice(&data);
                if got == 0 || (out.len() as u64) >= size {
                    return Ok(out);
                }
                offset = out.len() as u64;
            }
            NodeFile::Missing => bail!("file not found on remote node: {rel_path}"),
            NodeFile::Refused(reason) => bail!("remote node refused reading {rel_path}: {reason}"),
        }
    }
}

async fn read_media_file_chunks(client: &beep_mesh::PeerClient, path: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut offset = 0u64;

    loop {
        let reply = timeout(MACHINE_READ_LIMIT, sessions::media(client, path, offset))
            .await
            .with_context(|| format!("timed out reading {path}"))??;

        match reply {
            NodeFile::Chunk { size, data, .. } => {
                if size > MAX_REMOTE_FILE_BYTES {
                    bail!("file {path} exceeds 16 MiB preview limit ({size} bytes)");
                }
                let got = data.len();
                out.extend_from_slice(&data);
                if got == 0 || (out.len() as u64) >= size {
                    return Ok(out);
                }
                offset = out.len() as u64;
            }
            NodeFile::Missing => bail!("file not found on remote node: {path}"),
            NodeFile::Refused(reason) => bail!("remote node refused reading {path}: {reason}"),
        }
    }
}

fn is_local_or_offline_machine(inner: &Inner, machine_id: &str) -> bool {
    if inner.offline_preview {
        return true;
    }
    let Some(core) = inner.live_core() else {
        return true;
    };
    let trimmed = machine_id.trim();
    if trimmed.is_empty() || trimmed == "local" {
        return true;
    }
    parse_target_machine(trimmed, core.me).is_ok_and(|target| target == core.me)
}

fn resolve_safe_local_write_path(root: &str, rel_path: &str) -> Result<PathBuf> {
    let rel_trimmed = rel_path.trim();
    if rel_trimmed.is_empty() {
        bail!("file path cannot be empty");
    }
    let rel_p = Path::new(rel_trimmed);
    if rel_p
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("file path cannot traverse parent directories: {rel_trimmed}");
    }

    let root_trimmed = root.trim();
    if rel_p.is_absolute() {
        if !root_trimmed.is_empty() {
            let root_norm = worktree::normalize_path_str(root_trimmed);
            let path_norm = worktree::normalize_path_str(rel_trimmed);
            if !root_norm.is_empty()
                && !(path_norm.len() > root_norm.len()
                    && worktree::path_is_within_norm(&path_norm, &root_norm))
            {
                bail!("file path {rel_trimmed} is outside root {root_trimmed}");
            }
        }
        return Ok(rel_p.to_path_buf());
    }

    if root_trimmed.is_empty() {
        bail!("file root cannot be empty for relative path: {rel_trimmed}");
    }
    Ok(Path::new(root_trimmed).join(rel_p))
}

fn write_local_file_sync(root: &str, rel_path: &str, bytes: &[u8]) -> Result<String> {
    let target = resolve_safe_local_write_path(root, rel_path)?;
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    std::fs::write(&target, bytes)
        .with_context(|| format!("failed to write {}", target.display()))?;
    Ok(target.to_string_lossy().into_owned())
}

async fn write_local_file_async(root: &str, rel_path: &str, bytes: &[u8]) -> Result<String> {
    let target = resolve_safe_local_write_path(root, rel_path)?;
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    tokio::fs::write(&target, bytes)
        .await
        .with_context(|| format!("failed to write {}", target.display()))?;
    Ok(target.to_string_lossy().into_owned())
}

async fn write_remote_file_live(
    inner: Arc<Inner>,
    machine_id: String,
    root: String,
    rel_path: String,
    bytes: Vec<u8>,
) -> Result<String> {
    let Some(core) = inner.live_core() else {
        return write_local_file_async(&root, &rel_path, &bytes).await;
    };
    let machine = parse_target_machine(&machine_id, core.me)?;
    if machine == core.me {
        return write_local_file_async(&root, &rel_path, &bytes).await;
    }

    let rel_trimmed = rel_path.trim();
    if rel_trimmed.is_empty() {
        bail!("file path cannot be empty");
    }
    if Path::new(rel_trimmed)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("file path cannot traverse parent directories: {rel_trimmed}");
    }

    let root_trimmed = root.trim();
    let (remote_root, remote_rel) =
        if rel_trimmed.starts_with('/') || Path::new(rel_trimmed).is_absolute() {
            let path_norm = worktree::normalize_path_str(rel_trimmed);
            if !root_trimmed.is_empty() {
                let root_norm = worktree::normalize_path_str(root_trimmed);
                if !(path_norm.len() > root_norm.len()
                    && worktree::path_is_within_norm(&path_norm, &root_norm))
                {
                    bail!("file path {rel_trimmed} is outside root {root_trimmed}");
                }
                let rel = path_norm[root_norm.len() + 1..].to_owned();
                (root_norm, rel)
            } else {
                let candidate_roots = {
                    let snap = inner.read_snapshot();
                    let mut roots: Vec<PathBuf> = Vec::new();
                    if let Some(open) = snap
                        .open_session
                        .as_ref()
                        .filter(|o| o.row.machine_id == machine_id)
                    {
                        if let Some(ref wt) = open.active_worktree {
                            roots.push(wt.clone());
                        }
                        for wt in &open.worktrees {
                            roots.push(wt.path.clone());
                        }
                        if let Some(ref cwd) = open.row.cwd {
                            roots.push(cwd.clone());
                        }
                    }
                    if let Some(ref ofr) = snap.open_files_root {
                        roots.push(ofr.clone());
                    }
                    for (_, place_machine, folder) in &snap.project_places {
                        if place_machine == &machine_id {
                            roots.push(PathBuf::from(folder));
                        }
                    }
                    roots
                };
                candidate_roots
                    .iter()
                    .filter_map(|cand| {
                        let root_norm = worktree::normalize_path_str(&cand.to_string_lossy());
                        (path_norm.len() > root_norm.len()
                            && worktree::path_is_within_norm(&path_norm, &root_norm))
                        .then(|| {
                            let rel = path_norm[root_norm.len() + 1..].to_owned();
                            (root_norm, rel)
                        })
                    })
                    .max_by_key(|(root_norm, _)| root_norm.len())
                    .ok_or_else(|| anyhow!("cannot resolve remote work root for {rel_trimmed}"))?
            }
        } else {
            if root_trimmed.is_empty() {
                bail!("remote file root cannot be empty for relative path: {rel_trimmed}");
            }
            let clean = rel_trimmed
                .trim_start_matches("./")
                .replace('\\', "/")
                .trim_start_matches('/')
                .to_owned();
            if clean.is_empty() {
                bail!("file path cannot be empty");
            }
            (root_trimmed.to_owned(), clean)
        };

    let client = core.machines.client(machine).await?;

    if let Ok(text) = std::str::from_utf8(&bytes)
        && let Ok(rel) = RelPath::try_from(remote_rel.clone())
        && !rel.is_root()
    {
        match sessions::edit_files(
            &client,
            remote_root.clone(),
            FileAction::Write {
                path: rel,
                text: text.to_owned(),
            },
        )
        .await
        {
            Ok(NodeWork::Done(())) => return Ok(remote_rel),
            Ok(NodeWork::Refused(reason))
                if reason.contains("no longer a file")
                    || reason.contains("No such file")
                    || reason.contains("not found") => {}
            Ok(NodeWork::Refused(reason)) => {
                bail!("remote node refused saving {remote_rel}: {reason}");
            }
            Err(_) => {}
        }
    }

    write_work_file_chunks(&client, &remote_root, &remote_rel, &bytes).await
}

async fn refresh_files_async(
    inner: &Arc<Inner>,
    machine_id: String,
    root: PathBuf,
    seq: u64,
    always_emit: bool,
) {
    let mut remote_result: Option<Result<Vec<RemoteFileEntry>>> = None;

    if let Some(core) = inner.live_core()
        && let Ok(machine) = parse_target_machine(&machine_id, core.me)
    {
        match core.machines.client(machine).await {
            Ok(client) => {
                let list = ListWorkTree {
                    machine_id: machine.to_string(),
                    root: root.to_string_lossy().into_owned(),
                    path: String::new(),
                    ignored: false,
                    depth: MAX_TREE_DEPTH,
                };
                match timeout(
                    MACHINE_READ_LIMIT,
                    sessions::tree(&client, &list, sessions::Reading::Once),
                )
                .await
                {
                    Ok(Ok(NodeWork::Done(tree))) => {
                        remote_result = Some(Ok(worktree::flatten_work_tree(&tree)));
                    }
                    Ok(Ok(NodeWork::Refused(reason))) => {
                        remote_result = Some(Err(anyhow!(
                            "file tree refused for {}: {reason}",
                            root.display()
                        )));
                    }
                    Ok(Err(err)) => {
                        remote_result = Some(Err(anyhow!("{err:#}")));
                    }
                    Err(_) => {
                        remote_result = Some(Err(anyhow!(
                            "timed out loading file tree for {}",
                            root.display()
                        )));
                    }
                }
            }
            Err(err) => {
                remote_result = Some(Err(anyhow!("{err:#}")));
            }
        }
    }

    let entries = match remote_result {
        Some(Ok(entries)) => entries,
        Some(Err(_)) | None if root.exists() => worktree::walk_local_files(&root).await,
        Some(Err(err)) => {
            tracing::debug!("remote file tree failed for {}: {err:#}", root.display());
            Vec::new()
        }
        None => Vec::new(),
    };

    if inner.files_seq.load(Ordering::Relaxed) != seq {
        if always_emit {
            inner.sink.emit(AppEvent::FilesUpdated);
        }
        return;
    }

    {
        let mut snap = inner.write_snapshot();
        snap.set_open_files(Some(root), entries);
    }
    inner.sink.emit(AppEvent::FilesUpdated);
}

fn parse_required_rel_path(raw: &str) -> Result<RelPath> {
    if raw.trim().is_empty() {
        bail!("path cannot be empty");
    }
    if Path::new(raw).is_absolute() {
        bail!("path must be relative: {raw}");
    }
    let rel = RelPath::try_from(raw).map_err(|err| anyhow!("{err}"))?;
    if rel.is_root() {
        bail!("target path cannot refer to the working folder root");
    }
    if rel.parts().any(|part| part.eq_ignore_ascii_case(".git")) {
        bail!("Git metadata (.git) cannot be modified");
    }
    Ok(rel)
}

fn parse_dest_dir_rel_path(raw: &str) -> Result<RelPath> {
    if raw.trim().is_empty() {
        return Ok(RelPath::default());
    }
    if Path::new(raw).is_absolute() {
        bail!("destination directory must be relative: {raw}");
    }
    let rel = RelPath::try_from(raw).map_err(|err| anyhow!("{err}"))?;
    if rel.parts().any(|part| part.eq_ignore_ascii_case(".git")) {
        bail!("Git metadata (.git) cannot be modified");
    }
    Ok(rel)
}

fn validate_file_browser_action(action: &FileBrowserAction) -> Result<FileAction> {
    match action {
        FileBrowserAction::CreateFile { rel_path } => Ok(FileAction::CreateFile {
            path: parse_required_rel_path(rel_path)?,
        }),
        FileBrowserAction::CreateFolder { rel_path } => Ok(FileAction::CreateFolder {
            path: parse_required_rel_path(rel_path)?,
        }),
        FileBrowserAction::Rename { from_rel, to_rel } => {
            let path = parse_required_rel_path(from_rel)?;
            let to = parse_required_rel_path(to_rel)?;
            if to == path {
                bail!("destination {to} already exists");
            }
            if PathBuf::from(&to).starts_with(PathBuf::from(&path)) {
                bail!("cannot move {path} into itself");
            }
            Ok(FileAction::Rename { path, to })
        }
        FileBrowserAction::Copy {
            rel_paths,
            dest_dir_rel,
        } => {
            if rel_paths.is_empty() {
                bail!("no source paths provided for copy");
            }
            let paths = rel_paths
                .iter()
                .map(|p| parse_required_rel_path(p))
                .collect::<Result<Vec<_>>>()?;
            let folder = parse_dest_dir_rel_path(dest_dir_rel)?;
            Ok(FileAction::Copy { paths, folder })
        }
        FileBrowserAction::Move {
            rel_paths,
            dest_dir_rel,
        } => {
            if rel_paths.is_empty() {
                bail!("no source paths provided for move");
            }
            let paths = rel_paths
                .iter()
                .map(|p| parse_required_rel_path(p))
                .collect::<Result<Vec<_>>>()?;
            let folder = parse_dest_dir_rel_path(dest_dir_rel)?;
            Ok(FileAction::Move { paths, folder })
        }
        FileBrowserAction::Delete { rel_paths } => {
            if rel_paths.is_empty() {
                bail!("no paths provided for delete");
            }
            let paths = rel_paths
                .iter()
                .map(|p| parse_required_rel_path(p))
                .collect::<Result<Vec<_>>>()?;
            Ok(FileAction::Delete { paths })
        }
    }
}

fn split_rel_parent_and_name(rel: &RelPath) -> Result<(Vec<&str>, &str)> {
    let parts: Vec<&str> = rel.parts().collect();
    let Some((&name, parent_parts)) = parts.split_last() else {
        bail!("target path cannot be empty");
    };
    Ok((parent_parts.to_vec(), name))
}

fn resolve_dir_parts_in_root(
    canon_root: &Path,
    parts: &[&str],
    create_missing: bool,
) -> Result<PathBuf> {
    let mut cur = canon_root.to_path_buf();
    for &part in parts {
        let next = cur.join(part);
        match std::fs::symlink_metadata(&next) {
            Ok(_) => {
                let real = std::fs::canonicalize(&next)
                    .with_context(|| format!("cannot resolve directory {}", next.display()))?;
                if !real.starts_with(canon_root) {
                    bail!("path escapes working folder");
                }
                if !real.is_dir() {
                    bail!("{part} is not a directory");
                }
                cur = real;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound && create_missing => {
                std::fs::create_dir(&next)
                    .with_context(|| format!("failed to create directory {}", next.display()))?;
                let real = std::fs::canonicalize(&next)
                    .with_context(|| format!("cannot resolve directory {}", next.display()))?;
                if !real.starts_with(canon_root) {
                    bail!("path escapes working folder");
                }
                cur = real;
            }
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("directory {} does not exist", next.display()));
            }
        }
    }
    Ok(cur)
}

fn ensure_parts_not_inside_dir(
    canon_root: &Path,
    parts: &[&str],
    forbidden_dir: &Path,
) -> Result<()> {
    let mut probe = canon_root.to_path_buf();
    for &part in parts {
        let next = probe.join(part);
        if let Ok(real) = std::fs::canonicalize(&next) {
            if real == forbidden_dir || real.starts_with(forbidden_dir) {
                bail!("cannot place a directory inside itself or a descendant");
            }
            probe = real;
        } else {
            break;
        }
    }
    Ok(())
}

fn collapse_descendant_rel_paths(paths: &[RelPath]) -> Vec<RelPath> {
    let all_bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let lookup: HashSet<PathBuf> = all_bufs.iter().cloned().collect();
    let mut seen = HashSet::new();
    paths
        .iter()
        .zip(all_bufs)
        .filter(|(_, buf)| !buf.ancestors().skip(1).any(|anc| lookup.contains(anc)))
        .filter(|(_, buf)| seen.insert(buf.clone()))
        .map(|(rel, _)| rel.clone())
        .collect()
}

fn copy_tree_recursive(canon_root: &Path, src: &Path, dst: &Path, depth: usize) -> Result<()> {
    if depth > 128 {
        bail!("directory nesting exceeds 128 levels");
    }
    let meta = std::fs::symlink_metadata(src)
        .with_context(|| format!("cannot inspect {}", src.display()))?;
    if meta.file_type().is_symlink() {
        let real = std::fs::canonicalize(src)
            .with_context(|| format!("broken symlink {}", src.display()))?;
        if !real.starts_with(canon_root) {
            bail!("symlink {} escapes working folder", src.display());
        }
        if real.is_dir() {
            bail!("symlinked directories cannot be copied recursively");
        }
        std::fs::copy(&real, dst).with_context(|| format!("failed to copy {}", src.display()))?;
        return Ok(());
    }
    if meta.is_dir() {
        std::fs::create_dir(dst)
            .with_context(|| format!("failed to create directory {}", dst.display()))?;
        for entry in std::fs::read_dir(src)
            .with_context(|| format!("failed to read directory {}", src.display()))?
        {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().eq_ignore_ascii_case(".git") {
                continue;
            }
            copy_tree_recursive(canon_root, &entry.path(), &dst.join(&name), depth + 1)?;
        }
    } else if meta.is_file() {
        std::fs::copy(src, dst).with_context(|| format!("failed to copy {}", src.display()))?;
    } else {
        bail!("unsupported special file {}", src.display());
    }
    Ok(())
}

fn apply_local_file_action_sync(root: &Path, action: &FileAction) -> Result<()> {
    let canon_root = std::fs::canonicalize(root)
        .with_context(|| format!("working folder {} is not accessible", root.display()))?;
    if !canon_root.is_dir() {
        bail!("working folder {} is not a directory", root.display());
    }

    match action {
        FileAction::CreateFile { path } => {
            let (parent_parts, file_name) = split_rel_parent_and_name(path)?;
            let parent_dir = resolve_dir_parts_in_root(&canon_root, &parent_parts, true)?;
            let target = parent_dir.join(file_name);
            if std::fs::symlink_metadata(&target).is_ok() {
                bail!("destination {path} already exists");
            }
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .with_context(|| format!("failed to create file {path}"))?;
        }
        FileAction::CreateFolder { path } => {
            let (parent_parts, folder_name) = split_rel_parent_and_name(path)?;
            let parent_dir = resolve_dir_parts_in_root(&canon_root, &parent_parts, true)?;
            let target = parent_dir.join(folder_name);
            if std::fs::symlink_metadata(&target).is_ok() {
                bail!("destination {path} already exists");
            }
            std::fs::create_dir(&target)
                .with_context(|| format!("failed to create folder {path}"))?;
            let real = std::fs::canonicalize(&target)?;
            if !real.starts_with(&canon_root) {
                bail!("path {path} escapes working folder");
            }
        }
        FileAction::Rename { path, to } => {
            let (src_parent_parts, src_name) = split_rel_parent_and_name(path)?;
            let src_parent = resolve_dir_parts_in_root(&canon_root, &src_parent_parts, false)?;
            let src_path = src_parent.join(src_name);
            let src_meta = std::fs::symlink_metadata(&src_path)
                .with_context(|| format!("source {path} does not exist"))?;
            let canon_src = std::fs::canonicalize(&src_path)
                .with_context(|| format!("cannot resolve source {path}"))?;
            if !canon_src.starts_with(&canon_root) || canon_src == canon_root {
                bail!("source {path} escapes working folder");
            }

            let (dst_parent_parts, dst_name) = split_rel_parent_and_name(to)?;
            if src_meta.is_dir() {
                ensure_parts_not_inside_dir(&canon_root, &dst_parent_parts, &canon_src)?;
            }
            let dst_parent = resolve_dir_parts_in_root(&canon_root, &dst_parent_parts, true)?;
            if src_meta.is_dir() && (dst_parent == canon_src || dst_parent.starts_with(&canon_src))
            {
                bail!("cannot move folder {path} into itself");
            }
            let dst_path = dst_parent.join(dst_name);
            if std::fs::symlink_metadata(&dst_path).is_ok() {
                bail!("destination {to} already exists");
            }
            std::fs::rename(&src_path, &dst_path)
                .with_context(|| format!("failed to rename {path} to {to}"))?;
        }
        FileAction::Copy { paths, folder } | FileAction::Move { paths, folder } => {
            let is_copy = matches!(action, FileAction::Copy { .. });
            let collapsed = collapse_descendant_rel_paths(paths);
            let dest_parts: Vec<&str> = folder.parts().collect();
            let dest_rel_buf = PathBuf::from(folder);

            struct ValidatedTransfer {
                rel: RelPath,
                src_path: PathBuf,
                canon_src: PathBuf,
                is_dir: bool,
                basename: String,
            }

            let mut items = Vec::with_capacity(collapsed.len());
            let mut seen_basenames = HashSet::new();
            for rel in &collapsed {
                let (src_parent_parts, src_name) = split_rel_parent_and_name(rel)?;
                let src_rel_buf = PathBuf::from(rel);
                let target_rel_buf = dest_rel_buf.join(src_name);
                if target_rel_buf == src_rel_buf {
                    bail!("destination {} already exists", target_rel_buf.display());
                }
                if target_rel_buf.starts_with(&src_rel_buf) {
                    bail!("cannot place directory {rel} inside itself or a descendant");
                }
                if !seen_basenames.insert(src_name.to_owned()) {
                    bail!("duplicate destination item name {src_name}");
                }

                let src_parent = resolve_dir_parts_in_root(&canon_root, &src_parent_parts, false)?;
                let src_path = src_parent.join(src_name);
                let src_meta = std::fs::symlink_metadata(&src_path)
                    .with_context(|| format!("source {rel} does not exist"))?;
                let canon_src = std::fs::canonicalize(&src_path)
                    .with_context(|| format!("cannot resolve source {rel}"))?;
                if !canon_src.starts_with(&canon_root) || canon_src == canon_root {
                    bail!("source {rel} escapes working folder");
                }
                let is_dir = src_meta.is_dir();
                if is_dir {
                    ensure_parts_not_inside_dir(&canon_root, &dest_parts, &canon_src)?;
                }

                items.push(ValidatedTransfer {
                    rel: rel.clone(),
                    src_path,
                    canon_src,
                    is_dir,
                    basename: src_name.to_owned(),
                });
            }

            let dest_dir = resolve_dir_parts_in_root(&canon_root, &dest_parts, true)?;
            for item in &items {
                if item.is_dir
                    && (dest_dir == item.canon_src || dest_dir.starts_with(&item.canon_src))
                {
                    bail!(
                        "cannot place directory {} inside itself or a descendant",
                        item.rel
                    );
                }
                let dst_item = dest_dir.join(&item.basename);
                if std::fs::symlink_metadata(&dst_item).is_ok() {
                    bail!("destination {} already exists", item.basename);
                }
            }

            for item in &items {
                let dst_item = dest_dir.join(&item.basename);
                if is_copy {
                    copy_tree_recursive(&canon_root, &item.src_path, &dst_item, 0)?;
                } else {
                    std::fs::rename(&item.src_path, &dst_item)
                        .with_context(|| format!("failed to move {}", item.rel))?;
                }
            }
        }
        FileAction::Delete { paths } => {
            // Verify every requested path exists and stays inside `canon_root` before deleting.
            for rel in paths {
                let (parent_parts, name) = split_rel_parent_and_name(rel)?;
                let parent_dir = resolve_dir_parts_in_root(&canon_root, &parent_parts, false)?;
                let target = parent_dir.join(name);
                let meta = std::fs::symlink_metadata(&target)
                    .with_context(|| format!("{rel} does not exist"))?;
                if target == canon_root {
                    bail!("refusing to delete working folder root");
                }
                if !meta.file_type().is_symlink() {
                    let canon_target = std::fs::canonicalize(&target)?;
                    if canon_target == canon_root || !canon_target.starts_with(&canon_root) {
                        bail!("path {rel} escapes working folder");
                    }
                }
            }

            let collapsed = collapse_descendant_rel_paths(paths);
            for rel in &collapsed {
                let (parent_parts, name) = split_rel_parent_and_name(rel)?;
                let parent_dir = resolve_dir_parts_in_root(&canon_root, &parent_parts, false)?;
                let target = parent_dir.join(name);
                let meta = std::fs::symlink_metadata(&target)
                    .with_context(|| format!("{rel} does not exist"))?;
                if meta.file_type().is_dir() {
                    std::fs::remove_dir_all(&target)
                        .with_context(|| format!("failed to delete folder {rel}"))?;
                } else {
                    std::fs::remove_file(&target)
                        .with_context(|| format!("failed to delete file {rel}"))?;
                }
            }
        }
        FileAction::Write { path, text } => write_in_root(&canon_root, path, text.as_bytes())?,
        FileAction::WriteBytes { path, data } => write_in_root(&canon_root, path, data)?,
    }

    Ok(())
}

fn write_in_root(canon_root: &Path, path: &RelPath, data: &[u8]) -> Result<()> {
    let (parent_parts, file_name) = split_rel_parent_and_name(path)?;
    let parent_dir = resolve_dir_parts_in_root(canon_root, &parent_parts, true)?;

    std::fs::write(parent_dir.join(file_name), data)
        .with_context(|| format!("failed to write {path}"))
}

fn machine_is_local(inner: &Inner, machine_id: &str) -> bool {
    let trimmed = machine_id.trim();
    if trimmed.is_empty() || trimmed == "local" {
        return true;
    }
    if let Some(core) = inner.live_core()
        && parse_target_machine(trimmed, core.me).is_ok_and(|id| id == core.me)
    {
        return true;
    }
    inner
        .read_snapshot()
        .machines
        .iter()
        .any(|m| m.id == trimmed && m.is_local)
}

fn machines_refer_to_same_host(inner: &Inner, a: &str, b: &str) -> bool {
    if a.trim() == b.trim() {
        return true;
    }
    machine_is_local(inner, a) && machine_is_local(inner, b)
}

async fn apply_file_action_async(
    inner: Arc<Inner>,
    machine_id: String,
    root: PathBuf,
    wire_action: FileAction,
) {
    let use_local = inner.offline_preview
        || match inner.live_core() {
            None => machine_is_local(&inner, &machine_id),
            Some(_) => machine_is_local(&inner, &machine_id) && root.exists(),
        };

    let outcome: Result<()> = if use_local {
        let local_root = root.clone();
        let local_action = wire_action;
        tokio::task::spawn_blocking(move || {
            apply_local_file_action_sync(&local_root, &local_action)
        })
        .await
        .context("local file mutation task panicked")
        .and_then(|res| res)
    } else {
        async {
            let core = inner
                .live_core()
                .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
            let machine = parse_target_machine(&machine_id, core.me)?;
            let client = core.machines.client(machine).await?;
            let root_str = root.to_string_lossy().into_owned();
            match sessions::edit_files(&client, root_str, wire_action).await? {
                NodeWork::Done(()) => Ok(()),
                NodeWork::Refused(reason) => bail!("{reason}"),
            }
        }
        .await
    };

    if let Err(err) = outcome {
        inner
            .sink
            .emit(AppEvent::Error(format!("File action failed: {err:#}")));
        return;
    }

    let seq = inner.files_seq.fetch_add(1, Ordering::Relaxed) + 1;
    refresh_files_async(&inner, machine_id.clone(), root.clone(), seq, true).await;

    let diff_target = {
        let snap = inner.read_snapshot();
        snap.open_session.as_ref().and_then(|open| {
            if !machines_refer_to_same_host(&inner, &open.row.machine_id, &machine_id) {
                return None;
            }
            let root_norm = worktree::normalize_path_str(&root.to_string_lossy());
            let matches_path = |p: &Path| {
                let p_norm = worktree::normalize_path_str(&p.to_string_lossy());
                !p_norm.is_empty()
                    && (worktree::path_is_within_norm(&root_norm, &p_norm)
                        || worktree::path_is_within_norm(&p_norm, &root_norm))
            };
            let related = open.active_worktree.as_deref().is_some_and(matches_path)
                || open.row.cwd.as_deref().is_some_and(matches_path)
                || open.worktrees.iter().any(|wt| matches_path(&wt.path))
                || snap.open_files_root.as_deref().is_some_and(matches_path);
            if !related {
                return None;
            }
            let diff_cwd = open
                .row
                .cwd
                .clone()
                .or_else(|| open.active_worktree.clone())
                .unwrap_or_else(|| root.clone());
            Some((
                diff_cwd,
                open.row.machine_id.clone(),
                open.row.id.clone(),
                snap.diff_scope,
            ))
        })
    };

    if let Some((diff_cwd, open_machine_id, open_session_id, scope)) = diff_target {
        inner.refresh_diff_for(diff_cwd, open_machine_id, open_session_id, scope);
    }
}

enum FetchedSessionImage {
    Thumb(Arc<[u8]>),
    Full(Arc<[u8]>),
    Missing,
}

async fn fetch_session_image_live(
    inner: Arc<Inner>,
    machine_id: String,
    session_id: String,
    key: String,
    full_resolution: bool,
    generation: u64,
) {
    let outcome: Result<FetchedSessionImage> = async {
        let core = inner
            .live_core()
            .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
        let machine = parse_target_machine(&machine_id, core.me)?;
        let client = core.machines.client(machine).await?;
        let sid: SessionId = Into::<SessionId>::into(session_id.as_str());

        if !full_resolution {
            match sessions::thumb(&client, &sid, &key).await {
                Ok(Some(pic)) => return Ok(FetchedSessionImage::Thumb(Arc::from(pic.data))),
                Ok(None) => return Ok(FetchedSessionImage::Missing),
                Err(err) => {
                    tracing::debug!(
                        "sessions::thumb failed for {session_id}/{key}, falling back to full image: {err:#}"
                    );
                }
            }
        }

        match sessions::image(&client, &sid, &key).await? {
            Some(pic) => Ok(FetchedSessionImage::Full(Arc::from(pic.data))),
            None => Ok(FetchedSessionImage::Missing),
        }
    }
    .await;

    {
        let mut cache = inner.lock_session_images();
        match outcome {
            Ok(FetchedSessionImage::Thumb(bytes)) => {
                cache.insert_thumb_bytes(&session_id, &key, bytes);
            }
            Ok(FetchedSessionImage::Full(bytes)) => {
                cache.insert_full_bytes(&session_id, &key, bytes);
            }
            Ok(FetchedSessionImage::Missing) => {
                cache.insert_missing(&session_id, &key, full_resolution);
            }
            Err(err) => {
                tracing::debug!(
                    "failed loading session image {session_id}/{key} (full={full_resolution}): {err:#}"
                );
                if cache.connectivity_generation == generation {
                    cache.insert_missing(&session_id, &key, full_resolution);
                } else {
                    cache
                        .in_flight
                        .remove(&(session_id.clone(), key.clone(), full_resolution));
                }
            }
        }
    }

    inner
        .sink
        .emit(AppEvent::SessionImageLoaded { session_id, key });
}

async fn load_session_image_full_live(
    inner: Arc<Inner>,
    machine_id: String,
    session_id: String,
    key: String,
) -> Result<Vec<u8>> {
    let core = inner
        .live_core()
        .ok_or_else(|| anyhow!("Mesh is not open yet."))?;
    let machine = parse_target_machine(&machine_id, core.me)?;
    let client = core.machines.client(machine).await?;
    let sid: SessionId = Into::<SessionId>::into(session_id.as_str());

    match sessions::image(&client, &sid, &key).await? {
        Some(pic) => {
            let bytes: Arc<[u8]> = Arc::from(pic.data.as_slice());
            {
                let mut cache = inner.lock_session_images();
                cache.insert_full_bytes(&session_id, &key, bytes);
            }
            inner
                .sink
                .emit(AppEvent::SessionImageLoaded { session_id, key });
            Ok(pic.data)
        }
        None => {
            {
                let mut cache = inner.lock_session_images();
                cache.insert_missing(&session_id, &key, true);
            }
            inner.sink.emit(AppEvent::SessionImageLoaded {
                session_id,
                key: key.clone(),
            });
            bail!("session image not found: {key}")
        }
    }
}

#[cfg(feature = "desktop")]
async fn collect_report(
    inner: &Inner,
    period: beep_report::Period,
    version: String,
) -> Result<beep_report::Draft> {
    use futures::{StreamExt as _, stream};
    let core = inner
        .live_core()
        .context("Reports require a connected desktop")?;
    let since = period.since_now();
    let targets = stream::iter(core.mesh.code_hosts())
        .map(|status| {
            let core = &core;
            async move {
                let device = status.device;
                let client =
                    match timeout(MACHINE_READ_LIMIT, core.machines.client(device.id)).await {
                        Ok(result) => result.map_err(|error| error.to_string()),
                        Err(_) => Err("Connection timed out".into()),
                    };
                beep_report::Target {
                    id: device.id,
                    name: device.name,
                    kind: device.kind,
                    client,
                }
            }
        })
        .buffered(LIST_CONCURRENCY)
        .collect()
        .await;
    let shares = beep_report::collect(targets, since).await;
    let sender = beep_report::Sender {
        id: core.me,
        mesh: Some(core.mesh.id()),
        app: "desktop",
        app_version: version,
    };
    Ok(
        tokio::task::spawn_blocking(move || beep_report::draft("", period, since, sender, shares))
            .await??,
    )
}

#[cfg(feature = "desktop")]
async fn submit_report(
    inner: &Inner,
    mut draft: beep_report::Draft,
    text: String,
) -> Result<String> {
    let core = inner.live_core().context("Mesh unavailable")?;
    anyhow::ensure!(
        draft.manifest.mesh == Some(core.mesh.id()),
        "Mesh changed. Collect a new report."
    );
    let body = tokio::task::spawn_blocking(move || -> Result<_> {
        draft.manifest.text = beep_report::redact(&text)?;
        Ok(beep_report::zip(&draft)?)
    })
    .await??;
    let url = beep_report::server_url()?;
    Ok(beep_report::send(&url, body, core.endpoint.secret_key())
        .await?
        .reference)
}

async fn run_git_query(
    inner: &Inner,
    project: &str,
    machine: &str,
    query: GitQuery,
) -> Result<GitResult> {
    use beep_projects::history;
    let core = inner.live_core().context("Mesh unavailable")?;
    let (folder, windows) = {
        let snap = inner.read_snapshot();
        let (_, _, folder) = snap
            .project_places
            .iter()
            .find(|(id, host, _)| id == project && host == machine)
            .context("No checkout on this machine")?;
        let windows = snap
            .machines
            .iter()
            .find(|m| m.id == machine)
            .and_then(|m| m.platform.as_deref())
            .is_some_and(|p| p.eq_ignore_ascii_case("windows"));
        (folder.clone(), windows)
    };
    let client = core.machines.client(machine.parse::<EndpointId>()?).await?;
    let shell = beep_fleet::PeerShell::new(client, windows).complete_output();
    match query {
        GitQuery::History {
            revision,
            offset,
            search,
        } => {
            let script = history::history_script(&history::HistoryAsk {
                folder: &folder,
                revision: revision.as_ref(),
                offset,
                search: &search,
            });
            let parts = history::run(&shell, &script).await?;
            Ok(GitResult::History(history::parse_history(parts, offset)?))
        }
        GitQuery::Patch(id) => {
            let script = history::patch_context_script(&folder, &id, &[], 3);
            let mut parts = history::run(&shell, &script).await?;
            let patch = parts.remove("patch").context("Missing commit patch")?;
            Ok(GitResult::Patch(crate::diff::parse_unified_diff(
                &patch,
                Some(id.as_ref()[..10].to_owned()),
            )))
        }
    }
}

async fn upload_attachment(
    inner: &Inner,
    machine: &str,
    session: Option<&str>,
    path: &Path,
    destination: UploadDestination,
    progress: &tokio::sync::mpsc::Sender<AttachmentUpload>,
) -> Result<String> {
    use tokio::io::AsyncReadExt;
    let core = inner.live_core().context("Mesh unavailable")?;
    let endpoint = machine.parse::<EndpointId>()?;
    anyhow::ensure!(
        session.is_some() || destination == UploadDestination::Temporary,
        "Select a session folder first"
    );
    let (agent, sid, root) = match session {
        Some(id) => {
            let snap = inner.read_snapshot();
            let row = snap
                .session_row(machine, id)
                .context("Session is no longer available")?;
            let root = row
                .cwd
                .as_deref()
                .and_then(Path::to_str)
                .context("Session folder unavailable")?;
            (row.agent.clone(), SessionId::from(id), root.to_owned())
        }
        None => (
            "draft".into(),
            SessionId::from(Uuid::new_v4().to_string()),
            String::new(),
        ),
    };
    let mut name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid attachment name")?
        .to_owned();
    let meta = tokio::fs::symlink_metadata(path).await?;
    anyhow::ensure!(meta.is_file(), "Choose a regular file");
    let mut file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    anyhow::ensure!(
        size <= 512 * 1024 * 1024,
        "Attachments must be 512 MB or smaller"
    );
    let client = core.machines.client(endpoint).await?;
    let mut offset = 0u64;
    loop {
        let len = usize::try_from((size - offset).min(u64::try_from(AGENT_FILE_CHUNK)?))?;
        let mut data = vec![0; len];
        file.read_exact(&mut data)
            .await
            .context("Attachment changed during upload")?;
        let write = WorkWrite {
            root: root.clone(),
            path: name,
            offset,
            size,
            data,
        };
        let reply = timeout(ORDER_WAIT, async {
            match destination {
                UploadDestination::Temporary => {
                    sessions::upload_file(&client, agent.clone(), sid.clone(), write).await
                }
                UploadDestination::SessionFolder => sessions::write_file(&client, write).await,
            }
        })
        .await
        .context("Upload timed out")??;
        name = match reply {
            NodeWork::Done(path) => path,
            NodeWork::Refused(reason) => bail!("{reason}"),
        };
        offset += u64::try_from(len)?;
        if offset == size {
            return Ok(name);
        }
        progress
            .send(AttachmentUpload::Progress {
                done: offset,
                total: size,
            })
            .await
            .context("Upload cancelled")?;
    }
}

async fn write_work_file_chunks(
    client: &beep_mesh::PeerClient,
    root: &str,
    rel_path: &str,
    bytes: &[u8],
) -> Result<String> {
    let total_size = bytes.len() as u64;
    let chunks: Vec<&[u8]> = if bytes.is_empty() {
        vec![&[]]
    } else {
        bytes.chunks(REMOTE_WRITE_CHUNK_BYTES).collect()
    };

    let mut offset = 0u64;
    let mut written_path = rel_path.to_owned();
    for chunk in chunks {
        let reply = timeout(
            ORDER_WAIT,
            sessions::write_file(
                client,
                WorkWrite {
                    root: root.to_owned(),
                    path: written_path.clone(),
                    offset,
                    size: total_size,
                    data: chunk.to_vec(),
                },
            ),
        )
        .await
        .with_context(|| format!("timed out writing {rel_path} at offset {offset}"))??;

        match reply {
            NodeWork::Done(path) => {
                written_path = path;
            }
            NodeWork::Refused(reason) => {
                bail!("remote node refused writing {rel_path}: {reason}");
            }
        }
        offset += chunk.len() as u64;
    }

    Ok(written_path)
}

fn placeholder_row(machine_id: &str, session_id: &str) -> SessionRow {
    SessionRow {
        is_idle: false,
        manager: false,
        id: session_id.to_owned(),
        machine_id: machine_id.to_owned(),
        machine_name: machine_id.to_owned(),
        project_id: None,
        project_name: None,
        parent_id: None,
        title: format!("Session {session_id}"),
        agent: "claude".to_owned(),
        model: None,
        status: RowStatus::Idle,
        doing: None,
        updated_label: "now".to_owned(),
        updated_ms: transcript::now_epoch_ms(),
        changed_files: 0,
        cwd: None,
        branch: None,
        last_message_preview: None,
        last_command: None,
        is_running: false,
    }
}

fn first_line_title(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("New session");
    let mut out = String::new();
    for ch in line.chars().take(64) {
        out.push(ch);
    }
    if line.chars().count() > 64 {
        out.push_str("...");
    }
    out
}

#[cfg(all(test, unix, feature = "desktop"))]
#[path = "tests/live_sessions.rs"]
mod live_sessions;
#[cfg(test)]
#[path = "tests/controller.rs"]
mod tests;

#[cfg(test)]
mod session_control_tests {
    use super::*;
    use crate::events::UiSink;
    use tempfile::TempDir;

    #[derive(Default)]
    struct EventCollector {
        events: Mutex<Vec<AppEvent>>,
    }

    impl EventCollector {
        fn clear(&self) {
            self.events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }

        fn take(&self) -> Vec<AppEvent> {
            self.events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    impl UiSink for EventCollector {
        fn emit(&self, event: AppEvent) {
            self.events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event);
        }
    }

    #[tokio::test]
    async fn configure_session_model_updates_only_the_target_and_notifies_views() {
        let dir = TempDir::new().expect("temp dir");
        let sink = Arc::new(EventCollector::default());
        let ctrl = AppController::start_offline_preview(
            AppPaths::new(dir.path().to_path_buf()).expect("paths"),
            sink.clone(),
            tokio::runtime::Handle::current(),
        )
        .expect("offline preview");
        let mut rows = ctrl.sessions();
        let target = &mut rows[0];
        ctrl.select_session(target.machine_id.clone(), target.id.clone());
        let revisions = (ctrl.session_revision(), ctrl.snapshot_revision());
        sink.clear();

        ctrl.configure_session_model(
            target.machine_id.clone(),
            target.id.clone(),
            "next-model".into(),
        );
        target.model = Some("next-model".into());
        assert_eq!(&ctrl.open_session_arc().expect("selected").row, target);
        assert_eq!(ctrl.sessions(), rows);
        assert!(ctrl.session_revision() > revisions.0);
        assert!(ctrl.snapshot_revision() > revisions.1);
        assert!(sink.take().contains(&AppEvent::SessionsChanged));
    }

    #[tokio::test]
    async fn offline_stop_session_transitions_working_session_to_idle() {
        let dir = TempDir::new().expect("temp dir");
        let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
        let sink = Arc::new(EventCollector::default());
        let ctrl = AppController::start_offline_preview(
            paths,
            sink.clone(),
            tokio::runtime::Handle::current(),
        )
        .expect("offline preview starts");

        let working = ctrl
            .sessions()
            .into_iter()
            .find(|s| s.status == RowStatus::Working)
            .expect("preview seed includes a Working session");
        let machine_id = working.machine_id.clone();
        let session_id = working.id.clone();

        ctrl.select_session(machine_id.clone(), session_id.clone());
        assert_eq!(
            ctrl.open_session().map(|open| open.row.status),
            Some(RowStatus::Working)
        );

        sink.clear();
        ctrl.stop_session(machine_id.clone(), session_id.clone());

        let stopped_row = ctrl
            .sessions()
            .into_iter()
            .find(|s| s.machine_id == machine_id && s.id == session_id)
            .expect("stopped session remains in sessions list");
        assert_eq!(stopped_row.status, RowStatus::Idle);
        assert!(!stopped_row.is_running);

        let open = ctrl.open_session().expect("open session remains selected");
        assert_eq!(open.row.id, session_id);
        assert_eq!(open.row.status, RowStatus::Idle);
        assert!(!open.row.is_running);

        let events = sink.take();
        assert!(events.contains(&AppEvent::SessionsChanged));
        assert!(events.contains(&AppEvent::TranscriptUpdated {
            machine_id,
            session_id,
        }));
    }

    #[tokio::test]
    async fn local_save_file_bytes_writes_overwrites_and_truncates_utf8_text() {
        let dir = TempDir::new().expect("temp dir");
        let work = TempDir::new().expect("work dir");
        let paths = AppPaths::new(dir.path().to_path_buf()).expect("paths");
        let sink = Arc::new(EventCollector::default());
        let ctrl =
            AppController::start_offline_preview(paths, sink, tokio::runtime::Handle::current())
                .expect("offline preview starts");

        let root_str = work.path().to_string_lossy().into_owned();
        let rel = "src/example.rs".to_owned();
        let expected_path = work.path().join("src/example.rs");

        // Initial UTF-8 write creates parent folder and writes content cleanly.
        let written = ctrl
            .save_file_bytes(
                "local".to_owned(),
                root_str.clone(),
                rel.clone(),
                b"fn main() {\n    println!(\"v1\");\n}\n".to_vec(),
            )
            .await
            .expect("oneshot rx")
            .expect("initial save");
        assert_eq!(PathBuf::from(&written), expected_path);
        assert_eq!(
            std::fs::read_to_string(&expected_path).expect("read v1"),
            "fn main() {\n    println!(\"v1\");\n}\n"
        );

        // Overwrite existing file with shorter UTF-8 content via write_remote_file.
        ctrl.write_remote_file(
            "local".to_owned(),
            root_str.clone(),
            rel.clone(),
            "fn main() {}\n".as_bytes().to_vec(),
        )
        .await
        .expect("overwrite save");
        assert_eq!(
            std::fs::read_to_string(&expected_path).expect("read v2"),
            "fn main() {}\n"
        );

        // Truncate existing file to empty bytes.
        ctrl.save_file_bytes("local".to_owned(), root_str.clone(), rel, Vec::new())
            .await
            .expect("oneshot rx")
            .expect("empty save");
        assert_eq!(
            std::fs::read_to_string(&expected_path).expect("read empty"),
            ""
        );

        // Reject path traversal outside root.
        let traversal = ctrl
            .save_file_bytes(
                "local".to_owned(),
                root_str,
                "../escape.txt".to_owned(),
                b"nope".to_vec(),
            )
            .await
            .expect("oneshot rx");
        assert!(traversal.is_err());
    }
}
