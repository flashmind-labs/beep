//! What every part of the controller works on: the snapshot the windows read, the open mesh and
//! the tasks behind them. It knows none of the parts, which act on it from above.

use super::steers::Steers;
#[cfg(feature = "desktop")]
use super::{
    forwards::Forwards,
    nodes::{Nodes, SharedPrefs, show_nodes},
};
use crate::{
    approvals::PendingQuestion,
    devices::DeviceSummary,
    diff::{DiffFile, DiffScope, WorktreeDiff},
    events::{AppEvent, SharedSink},
    git_diff,
    notes::Notes,
    notices,
    paths::AppPaths,
    project_index,
    state::{
        ChatEntry, ChatEntryKind, ForgeNotice, FoundFolderSummary, MachineSummary, MeshBanner,
        ModelChoice, ModelRules, ProjectGroupSummary, ProjectSummary, RemoteFileEntry,
        SessionDetail, SessionImageState, SessionRow, TerminalSummary, TimelineEntry, TodoItem,
        ToolStep, TranscriptLoad, UsageSnapshot, WorktreeSummary, deterministic_color_index,
    },
    status::RowStatus,
    transcript,
    voice::VoiceState,
    worktree,
};
use anyhow::{Context, Result, anyhow};
use beep_fleet::{Desk, GitKept, Machines, Session as FleetSession};
use beep_mesh::{
    Key, Mesh,
    machine::{
        Host, NodeWork, beep_session,
        listing::{self, Linked},
        sessions,
    },
};
use beep_projects::imports::found::MachineFound;
use beep_proto::{
    ListWorkTree, MAX_TREE_DEPTH, MachineSession, SessionId,
    node::{
        agent::{DiffAsk, Effort, SessionInfo, Status as NodeSessionStatus},
        mesh_state::{ProjectRecord, StateValue, SyncSpec},
    },
};
use iroh::{EndpointId, protocol::Router};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Deref,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
#[cfg(feature = "desktop")]
use tokio::sync::oneshot;
use tokio::{
    sync::{Notify, watch},
    task::{AbortHandle, JoinHandle},
    time::timeout,
};
use uuid::Uuid;

/// The start of the id a session has until its machine gave it one.
pub(super) const PENDING_ID: &str = "pending-";

#[derive(Default)]
pub struct TimelineHistory {
    pub revision: u64,
    pub turns: HashMap<String, HashMap<String, Vec<beep_proto::node::agent::TimelineTurn>>>,
}

pub(super) const MACHINE_READ_LIMIT: Duration = Duration::from_secs(6);
/// How many past sessions one read of a machine's history takes, the most a machine gives.
pub(super) const HISTORY_PAGE: u32 = 50;

pub(super) const DIFF_READ_LIMIT: Duration = Duration::from_secs(20);

pub(super) const MAX_TRANSCRIPT_ENTRIES: u32 = 200;

pub(super) const UI_STARTUP_CACHE_FILE: &str = "ui-cache.msgpack";

pub(super) const MAX_SESSION_IMAGE_CACHE_ENTRIES: usize = 256;

#[derive(Debug, Clone)]
pub(super) enum CachedImageEntry {
    Thumb(Arc<[u8]>),
    Full { thumb: Arc<[u8]>, full: Arc<[u8]> },
    Missing,
}

#[derive(Default)]
pub(super) struct SessionImageCache {
    pub(super) entries: HashMap<(String, String), CachedImageEntry>,
    pub(super) order: VecDeque<(String, String)>,
    pub(super) in_flight: HashSet<(String, String, bool)>,
    pub(super) connectivity_generation: u64,
}

impl SessionImageCache {
    pub(super) fn clear_missing(&mut self) {
        self.entries
            .retain(|_, entry| !matches!(entry, CachedImageEntry::Missing));
        self.order.retain(|key| self.entries.contains_key(key));
        self.connectivity_generation = self.connectivity_generation.wrapping_add(1);
    }

    pub(super) fn put_entry(&mut self, cache_key: (String, String), entry: CachedImageEntry) {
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

    pub(super) fn insert_full_bytes(&mut self, session_id: &str, key: &str, bytes: Arc<[u8]>) {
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

    pub(super) fn insert_thumb_bytes(&mut self, session_id: &str, key: &str, bytes: Arc<[u8]>) {
        let pair = (session_id.to_owned(), key.to_owned());
        self.in_flight
            .remove(&(session_id.to_owned(), key.to_owned(), false));
        if matches!(self.entries.get(&pair), Some(CachedImageEntry::Full { .. })) {
            return;
        }
        self.put_entry(pair, CachedImageEntry::Thumb(bytes));
    }

    pub(super) fn insert_missing(&mut self, session_id: &str, key: &str, full_resolution: bool) {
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

    pub(super) fn state(&self, session_id: &str, key: &str) -> SessionImageState {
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

    pub(super) fn full_bytes(&self, session_id: &str, key: &str) -> Option<Arc<[u8]>> {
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

    pub(super) fn begin_request(
        &mut self,
        session_id: &str,
        key: &str,
        full_resolution: bool,
    ) -> bool {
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
pub(super) struct UiStartupCache {
    #[serde(default)]
    pub(super) machines: Vec<MachineSummary>,
    #[serde(default)]
    pub(super) projects: Vec<ProjectSummary>,
    #[serde(default)]
    pub(super) sessions: Vec<SessionRow>,
}

/// Replicated pinned-project record (`pin/<project>`), matching `beep_fleet::records::PinRecord`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct MeshPinRecord {
    #[serde(default)]
    pub(super) at_ms: u64,
}

impl StateValue for MeshPinRecord {}

pub(super) type PreviewTranscriptMap = HashMap<(String, String), (Vec<ChatEntry>, Vec<TodoItem>)>;

/// Keep only a small recent tail for instant display while the host refreshes it.
/// Never cache controls, pending approvals, or the user's queued prompts here.
#[derive(Default)]
pub(super) struct RecentChats(VecDeque<CachedTail>);

pub(super) struct CachedTail {
    pub(super) machine: String,
    pub(super) session: String,
    pub(super) entries: Vec<ChatEntry>,
}

impl RecentChats {
    pub(super) fn remember(&mut self, detail: &SessionDetail) {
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

    pub(super) fn take(&mut self, machine: &str, session: &str) -> Option<Vec<ChatEntry>> {
        let index = self
            .0
            .iter()
            .position(|tail| tail.machine == machine && tail.session == session)?;
        self.0.remove(index).map(|tail| tail.entries)
    }
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) banner: MeshBanner,
    pub(super) machines: Arc<[MachineSummary]>,
    pub(super) projects: Arc<[ProjectSummary]>,
    pub(super) project_groups: Vec<ProjectGroupSummary>,
    pub(super) found_folders: Vec<FoundFolderSummary>,
    pub(super) found_checkouts: HashMap<EndpointId, MachineFound>,
    /// `(project_id, machine_id, folder)` places learned from the mesh.
    pub(super) project_places: Vec<(String, String, String)>,
    pub(super) sessions: Arc<[SessionRow]>,
    pub(super) open_session: Option<Arc<SessionDetail>>,
    pub(super) recent_chats: RecentChats,
    pub(super) open_diff: Option<Arc<WorktreeDiff>>,
    pub(super) diff_scope: DiffScope,
    pub(super) open_files: Vec<RemoteFileEntry>,
    pub(super) open_files_root: Option<PathBuf>,
    pub(super) manual_worktrees: HashMap<(String, String), PathBuf>,
    pub(super) models: Arc<[ModelChoice]>,
    pub(super) model_rules: Arc<HashMap<String, ModelRules>>,
    pub(super) usage: Arc<UsageSnapshot>,
    pub(super) git_notices: Vec<ForgeNotice>,
    pub(super) forge_notices: Arc<[ForgeNotice]>,
    pub(super) git_kept: Option<GitKept>,
    pub(super) terminals: Arc<[TerminalSummary]>,
    pub(super) timeline: Arc<[TimelineEntry]>,
    pub(super) preview_transcripts: PreviewTranscriptMap,
    pub(super) pending_questions: HashMap<(String, String), PendingQuestion>,
    pub(super) queued_messages: HashMap<(String, String), Vec<String>>,
    pub(super) devices: Vec<DeviceSummary>,
    pub(super) last_device_frames: HashMap<String, (u32, u32)>,
    pub(super) voice: VoiceState,
    #[cfg(feature = "desktop")]
    pub(super) dictation: Option<RunningDictation>,
    #[cfg(feature = "desktop")]
    pub(super) voice_events: Option<VecDeque<VoiceState>>,
}

impl Snapshot {
    pub(super) fn copy_catalog(&mut self, source: &Self, event: Option<&AppEvent>) {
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
            self.model_rules = source.model_rules.clone();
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

    pub(super) fn session_row(&self, machine: &str, session: &str) -> Option<&SessionRow> {
        let matches = |row: &SessionRow| row.machine_id == machine && row.id == session;
        self.open_session
            .as_ref()
            .map(|open| &open.row)
            .filter(|row| matches(row))
            .or_else(|| self.sessions.iter().find(|row| matches(row)))
    }

    /// Recomputes merged `forge_notices` (including live `NeedsYou` session approvals) and
    /// `timeline`, returning `(notices_changed, timeline_changed)`.
    pub(super) fn recompute_derived_raw(&mut self, now_ms: i64) -> (bool, bool) {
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
pub(super) struct SnapshotGuard<'a> {
    pub(super) guard: RwLockWriteGuard<'a, Snapshot>,
    pub(super) inner: &'a Inner,
    pub(super) diff_dirty: bool,
    pub(super) session_dirty: bool,
    pub(super) snapshot_dirty: bool,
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
    pub(super) fn set_open_diff(&mut self, diff: Option<WorktreeDiff>) {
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

    pub(super) fn set_diff_scope(&mut self, scope: DiffScope) {
        if self.guard.diff_scope != scope {
            self.guard.diff_scope = scope;
            self.diff_dirty = true;
        }
    }

    pub(super) fn set_diff_loading(&mut self, loading: bool) {
        if self.inner.diff_loading.swap(loading, Ordering::AcqRel) != loading {
            self.diff_dirty = true;
        }
    }

    pub(super) fn bump_diff_revision(&mut self) {
        self.diff_dirty = true;
    }

    pub(super) fn update_open_diff_file(
        &mut self,
        file_path: &str,
        loaded: Option<DiffFile>,
    ) -> bool {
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

    pub(super) fn set_open_session(&mut self, session: Option<SessionDetail>) {
        match (&self.guard.open_session, session) {
            (None, None) => {}
            (_, next) => {
                self.guard.open_session = next.map(Arc::new);
                self.session_dirty = true;
            }
        }
    }

    pub(super) fn update_open_session_if(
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

    pub(super) fn set_machines(&mut self, next: Vec<MachineSummary>) -> bool {
        if self.guard.machines.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.machines = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    pub(super) fn mutate_machines(
        &mut self,
        mutate: impl FnOnce(&mut Vec<MachineSummary>) -> bool,
    ) -> bool {
        let mut items = self.guard.machines.to_vec();
        if mutate(&mut items) {
            self.guard.machines = Arc::from(items);
            self.snapshot_dirty = true;
            true
        } else {
            false
        }
    }

    pub(super) fn set_projects(&mut self, next: Vec<ProjectSummary>) -> bool {
        if self.guard.projects.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.projects = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    pub(super) fn set_project_groups(&mut self, next: Vec<ProjectGroupSummary>) -> bool {
        if self.guard.project_groups == next {
            return false;
        }
        self.guard.project_groups = next;
        self.snapshot_dirty = true;
        true
    }

    pub(super) fn sync_found_folders(&mut self, core: &LiveCore) -> bool {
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

    pub(super) fn mutate_projects(
        &mut self,
        mutate: impl FnOnce(&mut Vec<ProjectSummary>) -> bool,
    ) -> bool {
        let mut items = self.guard.projects.to_vec();
        if mutate(&mut items) {
            self.guard.projects = Arc::from(items);
            self.snapshot_dirty = true;
            true
        } else {
            false
        }
    }

    pub(super) fn set_sessions(&mut self, next: Vec<SessionRow>) -> bool {
        if self.guard.sessions.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.sessions = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    pub(super) fn mutate_sessions(
        &mut self,
        mutate: impl FnOnce(&mut Vec<SessionRow>) -> bool,
    ) -> bool {
        let mut items = self.guard.sessions.to_vec();
        if mutate(&mut items) {
            self.guard.sessions = Arc::from(items);
            self.snapshot_dirty = true;
            true
        } else {
            false
        }
    }

    pub(super) fn set_session_model(
        &mut self,
        machine: &str,
        session: &str,
        model: Option<String>,
    ) {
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

    pub(super) fn touch_session_config(&mut self, machine: &str, session: &str) {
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

    pub(super) fn set_models(&mut self, next: Vec<ModelChoice>) -> bool {
        if self.guard.models.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.models = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    pub(super) fn set_model_rules(&mut self, agent: &str, rules: ModelRules) -> bool {
        if self.guard.model_rules.get(agent) == Some(&rules) {
            false
        } else {
            Arc::make_mut(&mut self.guard.model_rules).insert(agent.to_owned(), rules);
            self.snapshot_dirty = true;
            true
        }
    }

    pub(super) fn set_usage(&mut self, next: UsageSnapshot) -> bool {
        if *self.guard.usage == next {
            false
        } else {
            self.guard.usage = Arc::new(next);
            self.snapshot_dirty = true;
            true
        }
    }

    pub(super) fn set_terminals(&mut self, next: Vec<TerminalSummary>) -> bool {
        if self.guard.terminals.as_ref() == next.as_slice() {
            false
        } else {
            self.guard.terminals = Arc::from(next);
            self.snapshot_dirty = true;
            true
        }
    }

    pub(super) fn recompute_derived(&mut self, now_ms: i64) -> bool {
        let (notices_changed, timeline_changed) = self.guard.recompute_derived_raw(now_ms);
        if notices_changed || timeline_changed {
            self.snapshot_dirty = true;
        }
        notices_changed
    }

    pub(super) fn set_banner(&mut self, banner: MeshBanner) -> bool {
        if self.guard.banner == banner {
            false
        } else {
            self.guard.banner = banner;
            true
        }
    }

    pub(super) fn set_project_places(&mut self, places: Vec<(String, String, String)>) -> bool {
        if self.guard.project_places == places {
            false
        } else {
            self.guard.project_places = places;
            true
        }
    }

    pub(super) fn set_open_files(&mut self, root: Option<PathBuf>, files: Vec<RemoteFileEntry>) {
        self.guard.open_files_root = root;
        self.guard.open_files = files;
    }

    pub(super) fn clear_open_files(&mut self) {
        self.guard.open_files.clear();
        self.guard.open_files_root = None;
    }

    pub(super) fn manual_worktrees_mut(&mut self) -> &mut HashMap<(String, String), PathBuf> {
        &mut self.guard.manual_worktrees
    }

    pub(super) fn set_git_notices(&mut self, notices: Vec<ForgeNotice>, kept: Option<GitKept>) {
        if let Some(saved_kept) = kept {
            self.guard.git_kept = Some(saved_kept);
        }
        self.guard.git_notices = notices;
    }

    pub(super) fn preview_transcripts_mut(&mut self) -> &mut PreviewTranscriptMap {
        &mut self.guard.preview_transcripts
    }

    pub(super) fn pending_questions_mut(
        &mut self,
    ) -> &mut HashMap<(String, String), PendingQuestion> {
        &mut self.guard.pending_questions
    }

    pub(super) fn queued_messages_mut(&mut self) -> &mut HashMap<(String, String), Vec<String>> {
        &mut self.guard.queued_messages
    }

    pub(super) fn set_devices(&mut self, next: Vec<DeviceSummary>) {
        self.guard.devices = next;
    }

    pub(super) fn devices_mut(&mut self) -> &mut Vec<DeviceSummary> {
        &mut self.guard.devices
    }

    pub(super) fn last_device_frames_mut(&mut self) -> &mut HashMap<String, (u32, u32)> {
        &mut self.guard.last_device_frames
    }

    pub(super) fn voice_mut(&mut self) -> &mut VoiceState {
        &mut self.guard.voice
    }

    pub(super) fn queue_voice_changed(&mut self) -> bool {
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
pub(super) struct LiveCore {
    #[cfg(feature = "desktop")]
    pub(super) endpoint: iroh::Endpoint,
    pub(super) me: EndpointId,
    pub(super) machine_name: String,
    pub(super) machines: Arc<Machines>,
    pub(super) mesh: Mesh,
    pub(super) fleet_session: Arc<FleetSession>,
    pub(super) desk: Desk,
    pub(super) _usage_active: watch::Sender<bool>,
    #[cfg(feature = "desktop")]
    pub(super) nodes: Nodes,
    pub(super) refresh_usage: Notify,
    pub(super) refresh_found: Notify,
    /// Has the session lists read and shown again: a title changed, a project moved or an order
    /// was refused.
    pub(super) relist: watch::Sender<u64>,
    /// A machine took an order. Only one that cannot push its sessions has to be asked again.
    pub(super) ordered: watch::Sender<u64>,
    /// Messages on their way to their machine, by session. Their sessions show as working.
    pub(super) sending: Mutex<HashMap<(String, String), usize>>,
    #[cfg(feature = "desktop")]
    pub(super) forwards: Forwards,
    pub(super) _router: Option<Router>,
    #[cfg(feature = "desktop")]
    pub(super) _local_peers: Option<beep_node::link::peers::Peers>,
}

impl LiveCore {
    pub(super) fn host_of(&self, machine: EndpointId) -> Host {
        Host {
            id: machine.to_string(),
            name: self.machines.name_of(machine),
        }
    }

    pub(super) fn relist(&self) {
        self.relist
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    pub(super) fn ordered(&self) {
        self.ordered
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    /// Whether a message or an answer to the session is on its way.
    pub(super) fn is_sending(&self, machine_id: &str, session_id: &str) -> bool {
        self.sending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&(machine_id.to_owned(), session_id.to_owned()))
    }

    /// Shows `row` as working while a message to it is on its way, which its machine cannot
    /// know yet.
    pub(super) fn show_sending(&self, row: &mut SessionRow) {
        if self.is_sending(&row.machine_id, &row.id) {
            row.status = RowStatus::Working;
            row.is_running = true;
            row.is_idle = false;
        }
    }

    pub(super) fn send_to(self: &Arc<Self>, machine_id: &str, session_id: &str) -> Sending {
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
pub(super) struct Sending {
    pub(super) core: Arc<LiveCore>,
    pub(super) key: (String, String),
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
pub(super) struct SetupChoice {
    pub(super) invite: Option<beep_mesh::Invitation>,
    pub(super) reply: oneshot::Sender<Result<()>>,
}

pub(super) type EffortKey = (String, String);

#[derive(Default)]
pub(super) struct ThinkingPreferences {
    pub(super) selected: RwLock<HashMap<EffortKey, String>>,
    pub(super) saved: Mutex<HashMap<EffortKey, String>>,
}

impl ThinkingPreferences {
    pub(super) fn load(paths: &AppPaths) -> Self {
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

pub(super) struct Following {
    pub(super) machine_id: String,
    pub(super) session_id: String,
    pub(super) task: AbortHandle,
}

/// What the windows of one app share.
pub(super) struct Shared {
    pub(super) steers: Arc<Mutex<Steers>>,
    pub(super) effort: Arc<ThinkingPreferences>,
    pub(super) notes: Arc<Notes>,
    #[cfg(feature = "desktop")]
    pub(super) updates: SharedPrefs,
}

pub(super) struct Inner {
    #[cfg(feature = "desktop")]
    pub(super) setup: Mutex<Option<oneshot::Sender<SetupChoice>>>,
    pub(super) paths: AppPaths,
    pub(super) sink: SharedSink,
    pub(super) runtime: tokio::runtime::Handle,
    pub(super) snapshot: RwLock<Snapshot>,
    pub(super) effort: Arc<ThinkingPreferences>,
    /// The bell's notes, one list for every window.
    pub(super) notes: Arc<Notes>,
    /// The update settings, one for every window.
    #[cfg(feature = "desktop")]
    pub(super) updates: SharedPrefs,
    /// Names this window to `notes`.
    pub(super) window: Uuid,
    pub(super) fast: RwLock<HashMap<(String, String), bool>>,
    pub(super) session_images: Mutex<SessionImageCache>,
    pub(super) core: Arc<RwLock<Option<Arc<LiveCore>>>>,
    pub(super) tasks: Mutex<Vec<AbortHandle>>,
    pub(super) prewarm: Mutex<Option<AbortHandle>>,
    /// The follow of the open conversation.
    pub(super) following: Mutex<Option<Following>>,
    /// The steers the windows of this app sent.
    pub(super) steers: Arc<Mutex<Steers>>,
    pub(super) history: RwLock<Arc<TimelineHistory>>,
    pub(super) history_request: Mutex<Option<AbortHandle>>,
    pub(super) diff_seq: AtomicU64,
    pub(super) files_seq: AtomicU64,
    pub(super) diff_loading: AtomicBool,
    pub(super) diff_rev: AtomicU64,
    pub(super) session_rev: AtomicU64,
    pub(super) snapshot_rev: AtomicU64,
    pub(super) ui_cache_dirty: AtomicBool,
    pub(super) ui_cache_saving: AtomicBool,
    pub(super) offline_preview: bool,
    /// The task session lookups under way, by project and title.
    pub(super) task_lookups: Mutex<HashSet<(String, String)>>,
    /// The sessions opened from history or search, by machine and session.
    pub(super) adopted: Mutex<HashMap<(String, String), SessionRow>>,
}

impl Inner {
    pub(super) fn new(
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

    pub(super) fn lock_task_lookups(&self) -> std::sync::MutexGuard<'_, HashSet<(String, String)>> {
        self.task_lookups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn lock_adopted(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<(String, String), SessionRow>> {
        self.adopted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn read_snapshot(&self) -> RwLockReadGuard<'_, Snapshot> {
        self.snapshot.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn write_snapshot(&self) -> SnapshotGuard<'_> {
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

    pub(super) fn lock_session_images(&self) -> std::sync::MutexGuard<'_, SessionImageCache> {
        self.session_images
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn schedule_ui_cache_save(self: &Arc<Self>) {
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

    pub(super) fn live_core(&self) -> Option<Arc<LiveCore>> {
        self.core
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn track_task(&self, handle: AbortHandle) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|h| !h.is_finished());
        tasks.push(handle);
    }

    pub(super) fn set_banner(&self, banner: MeshBanner) {
        let changed = self.write_snapshot().set_banner(banner.clone());
        if changed {
            self.sink.emit(AppEvent::MeshStatusChanged(banner));
        }
    }

    pub(super) fn refresh_files_for(self: &Arc<Self>, machine_id: String, root: PathBuf) {
        let seq = self.files_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let inner = Arc::clone(self);
        let handle = self.runtime.spawn(async move {
            refresh_files_async(&inner, machine_id, root, seq, false).await;
        });
        self.track_task(handle.abort_handle());
    }

    pub(super) fn refresh_diff_for(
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

    pub(super) fn sync_mesh_snapshot(self: &Arc<Self>, core: &LiveCore) {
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

    pub(super) fn steers(&self) -> std::sync::MutexGuard<'_, Steers> {
        self.steers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The machine took an order: its push shows what came of it.
    pub(super) fn ordered(&self) {
        if let Some(core) = self.live_core() {
            core.ordered();
        }
    }

    /// Marks a message as on its way until what this returns is dropped.
    pub(super) fn sending(&self, machine_id: &str, session_id: &str) -> Option<Sending> {
        Some(self.live_core()?.send_to(machine_id, session_id))
    }
}

/// Owns the Beep mesh/node runtime and pushes updates through `UiSink`.
pub struct AppController {
    pub(super) inner: Arc<Inner>,
}

#[cfg(feature = "desktop")]
pub(super) struct RunningDictation {
    pub(super) id: Uuid,
    pub(super) stop: Option<oneshot::Sender<()>>,
    pub(super) task: AbortHandle,
}

pub(super) fn ui_cache_path(paths: &AppPaths) -> PathBuf {
    paths.root().join(UI_STARTUP_CACHE_FILE)
}

pub(super) fn save_ui_startup_cache_sync(path: &Path, cache: &UiStartupCache) -> Result<()> {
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

pub(super) fn parse_effort(raw: Option<&str>) -> Option<Effort> {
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

pub(super) struct MeshView {
    pub(super) machines: Vec<MachineSummary>,
    pub(super) projects: Vec<ProjectSummary>,
    pub(super) project_groups: Vec<ProjectGroupSummary>,
    pub(super) places: Vec<(String, String, String)>,
    pub(super) banner: MeshBanner,
}

pub(super) fn build_mesh_view(core: &LiveCore) -> MeshView {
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
    show_nodes(&core.nodes, &core.machines, core.me, &mut machines);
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
        let record = core
            .mesh
            .get(&Key::Project(name.clone()))
            .and_then(|bytes| beep_proto::lenient::from_slice::<ProjectRecord>(&bytes).ok())
            .unwrap_or_default();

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
                display_name: record.display_name,
                url: Some(record.url).filter(|url| !url.is_empty()),
                harnesses: record.harnesses.map(|agents| {
                    agents
                        .iter()
                        .map(|agent| agent.as_ref().to_owned())
                        .collect()
                }),
            },
        ));
    }

    projects_with_pin.sort_by(|(pin_a, proj_a), (pin_b, proj_b)| match (pin_a, pin_b) {
        (Some(at_a), Some(at_b)) => at_a.cmp(at_b).then_with(|| {
            proj_a
                .label()
                .to_ascii_lowercase()
                .cmp(&proj_b.label().to_ascii_lowercase())
        }),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => proj_a
            .label()
            .to_ascii_lowercase()
            .cmp(&proj_b.label().to_ascii_lowercase())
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

pub(super) fn normalize_platform(raw_os: &str) -> Option<String> {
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

pub(super) fn infer_observer_platform(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("iphone") || lower.contains("ipad") || lower.contains("ios") {
        Some("ios".to_owned())
    } else if lower.contains("android") || lower.contains("pixel") {
        Some("android".to_owned())
    } else {
        None
    }
}

pub(super) fn grouped_found(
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

pub(super) fn online_code_hosts(core: &LiveCore) -> Vec<EndpointId> {
    let hosts_local = core.machines.hosts();
    core.mesh
        .code_hosts()
        .into_iter()
        .filter(|status| status.online || (status.device.id == core.me && hosts_local))
        .map(|status| status.device.id)
        .collect()
}

pub(super) type RawMachineSession = (
    MachineSession,
    Option<beep_proto::node::agent::ParentLink>,
    Vec<String>,
);

/// The folders of the shared projects on `machine`.
pub(super) fn folders_on(inner: &Inner, machine: EndpointId) -> Vec<String> {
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

#[derive(Default)]
pub(super) struct MachineSessionBatch {
    pub(super) rows: Vec<SessionRow>,
    pub(super) questions: HashMap<(String, String), PendingQuestion>,
    /// Messages waiting for a turn to end; `None` from a list that leaves them out.
    pub(super) queued: Option<HashMap<(String, String), Vec<String>>>,
}

pub(super) fn build_machine_session_rows(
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

pub(super) fn reconcile_session_counts(
    snap: &mut SnapshotGuard<'_>,
    rows: &[SessionRow],
) -> (bool, bool) {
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
pub(super) fn apply_machine_session_rows(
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

/// One read of everything `machine` lists; `None` when it did not answer in time.
pub(super) async fn fetch_machine_sessions(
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
            listing::project_history_page(&client, &host, folders, HISTORY_PAGE, None).await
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
            history
                .ok()
                .flatten()
                .map_or_else(Vec::new, |page| page.rows),
        ))
    };

    timeout(MACHINE_READ_LIMIT, fetch).await.ok().flatten()
}

/// The sessions Beep runs, those started outside it and the projects' past ones, each once.
pub(super) fn merge_sessions(
    host: &Host,
    owned: Vec<SessionInfo>,
    outside: Vec<MachineSession>,
    history: Vec<MachineSession>,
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
    listing::merge_owned(history, owned)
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

pub(super) fn set_open_load_failed(inner: &Inner, machine_id: &str, session_id: &str, msg: &str) {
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

pub(super) fn session_info_is_running(info: &SessionInfo) -> bool {
    match info.state.status {
        NodeSessionStatus::Starting => true,
        NodeSessionStatus::Asking | NodeSessionStatus::Idle => info.state.subagents > 0,
        NodeSessionStatus::Ended => false,
        _ => true,
    }
}

pub(super) fn has_git_marker(cwd: &Path) -> bool {
    cwd.ancestors().any(|dir| dir.join(".git").exists())
}

pub(super) fn parse_target_machine(machine_id: &str, me: EndpointId) -> Result<EndpointId> {
    let trimmed = machine_id.trim();
    if trimmed.is_empty() || trimmed == "local" {
        Ok(me)
    } else {
        trimmed
            .parse::<EndpointId>()
            .with_context(|| format!("invalid machine id: {trimmed}"))
    }
}

pub(super) fn session_row_matches(
    row: &SessionRow,
    machine_id: &str,
    session_id: &str,
    cwd: &Path,
) -> bool {
    if !session_id.is_empty() {
        row.id == session_id && (machine_id.is_empty() || row.machine_id == machine_id)
    } else {
        row.cwd.as_deref() == Some(cwd) && (machine_id.is_empty() || row.machine_id == machine_id)
    }
}

pub(super) async fn refresh_files_async(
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
