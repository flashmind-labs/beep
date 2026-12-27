//! UniFFI-safe data transfer types mirroring `beep_controller` domain state.

use beep_controller::{
    AppEvent, ChatEntry, ChatEntryKind, DiffFile, DiffLine, DiffLineKind, MachineSummary,
    PendingQuestion, ProjectSummary, QuestionOption, RowStatus, SessionDetail, SessionRow,
    TranscriptLoad, WorktreeDiff,
    state::{MeshBanner, ModelChoice, TodoItem, TodoStatus, ToolStep},
};
use std::path::PathBuf;

fn u32_count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn path_string(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

/// Errors returned across the UniFFI boundary when starting or operating `BeepMobileCore`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum MobileError {
    #[error("invalid data directory: {reason}")]
    InvalidDataDir { reason: String },
    #[error("failed to initialize async runtime: {reason}")]
    RuntimeInit { reason: String },
    #[error("failed to initialize app controller: {reason}")]
    ControllerInit { reason: String },
}

/// Single-slot status indicator state shared by desktop and mobile rows.
/// Precedence: `NeedsYou` > `Working` > `Failed` > `Unread` > `Idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, uniffi::Enum)]
pub enum MobileRowStatus {
    NeedsYou,
    Working,
    Failed,
    Unread,
    #[default]
    Idle,
}

impl From<RowStatus> for MobileRowStatus {
    fn from(value: RowStatus) -> Self {
        match value {
            RowStatus::NeedsYou => Self::NeedsYou,
            RowStatus::Working => Self::Working,
            RowStatus::Failed => Self::Failed,
            RowStatus::Unread => Self::Unread,
            RowStatus::Idle => Self::Idle,
        }
    }
}

impl From<MobileRowStatus> for RowStatus {
    fn from(value: MobileRowStatus) -> Self {
        match value {
            MobileRowStatus::NeedsYou => Self::NeedsYou,
            MobileRowStatus::Working => Self::Working,
            MobileRowStatus::Failed => Self::Failed,
            MobileRowStatus::Unread => Self::Unread,
            MobileRowStatus::Idle => Self::Idle,
        }
    }
}

/// Current connectivity status of the local mobile observer in the Beep mesh.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Enum)]
pub enum MobileMeshBanner {
    #[default]
    Opening,
    Ready {
        machine_name: String,
        online_machines: u32,
    },
    Unpaired,
    Failed {
        reason: String,
    },
}

impl From<MeshBanner> for MobileMeshBanner {
    fn from(value: MeshBanner) -> Self {
        match value {
            MeshBanner::Opening => Self::Opening,
            MeshBanner::Ready {
                machine_name,
                online_machines,
            } => Self::Ready {
                machine_name,
                online_machines: u32_count(online_machines),
            },
            MeshBanner::Unpaired => Self::Unpaired,
            MeshBanner::Failed(reason) => Self::Failed { reason },
        }
    }
}

/// Summary of a paired machine in the mesh.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileMachine {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub is_local: bool,
    pub running_sessions: u32,
}

impl From<MachineSummary> for MobileMachine {
    fn from(value: MachineSummary) -> Self {
        Self {
            id: value.id,
            name: value.name,
            online: value.online,
            is_local: value.is_local,
            running_sessions: u32_count(value.running_sessions),
        }
    }
}

/// Summary of a project shown in the project list and switcher.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileProject {
    pub id: String,
    pub name: String,
    pub local_path: Option<String>,
    pub group: Option<String>,
    pub active_count: u32,
    pub needs_you_count: u32,
}

impl From<ProjectSummary> for MobileProject {
    fn from(value: ProjectSummary) -> Self {
        Self {
            name: value.label().to_owned(),
            id: value.id,
            local_path: value.local_path.map(path_string),
            group: value.group,
            active_count: u32_count(value.active_count),
            needs_you_count: u32_count(value.needs_you_count),
        }
    }
}

/// One session row in the mobile sessions list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileSessionRow {
    pub id: String,
    pub machine_id: String,
    pub machine_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub agent: String,
    pub model: Option<String>,
    pub status: MobileRowStatus,
    pub doing: Option<String>,
    pub updated_label: String,
    pub updated_ms: i64,
    pub changed_files: u32,
    pub cwd: Option<String>,
    pub branch: Option<String>,
}

impl From<SessionRow> for MobileSessionRow {
    fn from(value: SessionRow) -> Self {
        Self {
            id: value.id,
            machine_id: value.machine_id,
            machine_name: value.machine_name,
            project_id: value.project_id,
            project_name: value.project_name,
            parent_id: value.parent_id,
            title: value.title,
            agent: value.agent,
            model: value.model,
            status: MobileRowStatus::from(value.status),
            doing: value.doing,
            updated_label: value.updated_label,
            updated_ms: value.updated_ms,
            changed_files: u32_count(value.changed_files),
            cwd: value.cwd.map(path_string),
            branch: value.branch,
        }
    }
}

/// One tool invocation step folded inside an assistant turn.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileToolStep {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    pub running: bool,
    pub failed: bool,
}

impl From<ToolStep> for MobileToolStep {
    fn from(value: ToolStep) -> Self {
        Self {
            id: value.id,
            label: value.label,
            detail: value.detail,
            running: value.running,
            failed: value.failed,
        }
    }
}

/// Status of an item in the session todo dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MobileTodoStatus {
    Pending,
    InProgress,
    Completed,
}

impl From<TodoStatus> for MobileTodoStatus {
    fn from(value: TodoStatus) -> Self {
        match value {
            TodoStatus::Pending => Self::Pending,
            TodoStatus::InProgress => Self::InProgress,
            TodoStatus::Completed => Self::Completed,
        }
    }
}

/// One checklist item in the session todo dock.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileTodoItem {
    pub text: String,
    pub status: MobileTodoStatus,
}

impl From<TodoItem> for MobileTodoItem {
    fn from(value: TodoItem) -> Self {
        Self {
            text: value.text,
            status: MobileTodoStatus::from(value.status),
        }
    }
}

/// Discriminator and metadata for a transcript entry.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MobileChatEntryKind {
    User,
    Assistant {
        agent: String,
        model: Option<String>,
        tools: Vec<MobileToolStep>,
    },
    SystemNote,
    Error,
}

impl From<ChatEntryKind> for MobileChatEntryKind {
    fn from(value: ChatEntryKind) -> Self {
        match value {
            ChatEntryKind::User => Self::User,
            ChatEntryKind::Assistant {
                agent,
                model,
                tools,
            } => Self::Assistant {
                agent,
                model,
                tools: tools.into_iter().map(MobileToolStep::from).collect(),
            },
            ChatEntryKind::SystemNote => Self::SystemNote,
            ChatEntryKind::Error => Self::Error,
        }
    }
}

/// One rendered message block inside a session transcript.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileChatEntry {
    pub id: String,
    pub kind: MobileChatEntryKind,
    pub markdown: String,
    pub timestamp_label: Option<String>,
}

impl From<ChatEntry> for MobileChatEntry {
    fn from(value: ChatEntry) -> Self {
        Self {
            id: value.id,
            kind: MobileChatEntryKind::from(value.kind),
            markdown: value.markdown,
            timestamp_label: value.timestamp_label,
        }
    }
}

/// Loading state for the active session transcript.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Enum)]
pub enum MobileTranscriptLoad {
    #[default]
    Idle,
    Loading,
    Loaded,
    Failed {
        reason: String,
    },
}

impl From<TranscriptLoad> for MobileTranscriptLoad {
    fn from(value: TranscriptLoad) -> Self {
        match value {
            TranscriptLoad::Idle => Self::Idle,
            TranscriptLoad::Loading => Self::Loading,
            TranscriptLoad::Loaded => Self::Loaded,
            TranscriptLoad::Failed(reason) => Self::Failed { reason },
        }
    }
}

/// One selectable choice presented for a [`MobilePendingQuestion`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileQuestionOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

impl From<QuestionOption> for MobileQuestionOption {
    fn from(value: QuestionOption) -> Self {
        Self {
            id: value.id,
            label: value.label,
            description: value.description,
        }
    }
}

/// An open permission approval or clarifying question waiting for user input on a session.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobilePendingQuestion {
    pub id: String,
    pub text: String,
    pub detail: Option<String>,
    pub options: Vec<MobileQuestionOption>,
    pub allow_free_text: bool,
}

impl From<PendingQuestion> for MobilePendingQuestion {
    fn from(value: PendingQuestion) -> Self {
        Self {
            id: value.id,
            text: value.text,
            detail: value.detail,
            options: value
                .options
                .into_iter()
                .map(MobileQuestionOption::from)
                .collect(),
            allow_free_text: value.allow_free_text,
        }
    }
}

/// Full active session view state.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileSessionDetail {
    pub row: MobileSessionRow,
    pub entries: Vec<MobileChatEntry>,
    pub todos: Vec<MobileTodoItem>,
    pub load: MobileTranscriptLoad,
    pub can_reply: bool,
    pub pending_question: Option<MobilePendingQuestion>,
}

impl From<SessionDetail> for MobileSessionDetail {
    fn from(value: SessionDetail) -> Self {
        Self {
            row: MobileSessionRow::from(value.row),
            entries: value
                .entries
                .into_iter()
                .map(MobileChatEntry::from)
                .collect(),
            todos: value.todos.into_iter().map(MobileTodoItem::from).collect(),
            load: MobileTranscriptLoad::from(value.load),
            can_reply: value.can_reply,
            pending_question: value.pending_question.map(MobilePendingQuestion::from),
        }
    }
}

/// Line classification inside a unified diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MobileDiffLineKind {
    Context,
    Added,
    Removed,
    HunkHeader,
}

impl From<DiffLineKind> for MobileDiffLineKind {
    fn from(value: DiffLineKind) -> Self {
        match value {
            DiffLineKind::Context => Self::Context,
            DiffLineKind::Added => Self::Added,
            DiffLineKind::Removed => Self::Removed,
            DiffLineKind::HunkHeader => Self::HunkHeader,
        }
    }
}

/// One line inside a parsed diff file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileDiffLine {
    pub kind: MobileDiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

impl From<DiffLine> for MobileDiffLine {
    fn from(value: DiffLine) -> Self {
        Self {
            kind: MobileDiffLineKind::from(value.kind),
            old_line: value.old_line,
            new_line: value.new_line,
            text: value.text,
        }
    }
}

/// One changed file in a session worktree diff.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileDiffFile {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
    pub lines: Vec<MobileDiffLine>,
}

impl From<DiffFile> for MobileDiffFile {
    fn from(value: DiffFile) -> Self {
        Self {
            path: value.path,
            additions: u32_count(value.additions),
            deletions: u32_count(value.deletions),
            lines: value.lines.into_iter().map(MobileDiffLine::from).collect(),
        }
    }
}

/// Aggregated worktree diff for the active session.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct MobileWorktreeDiff {
    pub branch: Option<String>,
    pub files: Vec<MobileDiffFile>,
    pub total_additions: u32,
    pub total_deletions: u32,
}

impl From<WorktreeDiff> for MobileWorktreeDiff {
    fn from(value: WorktreeDiff) -> Self {
        Self {
            branch: value.branch,
            files: value.files.into_iter().map(MobileDiffFile::from).collect(),
            total_additions: u32_count(value.total_additions),
            total_deletions: u32_count(value.total_deletions),
        }
    }
}

/// Model option offered in the mobile composer picker.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileModelChoice {
    pub agent: String,
    pub model_id: String,
    pub label: String,
}

impl From<ModelChoice> for MobileModelChoice {
    fn from(value: ModelChoice) -> Self {
        Self {
            agent: value.agent,
            model_id: value.model_id,
            label: value.label,
        }
    }
}

/// Push notification delivered from `BeepMobileCore` to `MobileUiListener`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MobileAppEvent {
    MeshStatusChanged {
        banner: MobileMeshBanner,
    },
    ProjectsChanged,
    SessionsChanged,
    MachinesChanged,
    TranscriptUpdated {
        machine_id: String,
        session_id: String,
    },
    DiffUpdated {
        machine_id: String,
        session_id: String,
    },
    Notice {
        message: String,
    },
    Error {
        message: String,
    },
}

impl MobileAppEvent {
    /// Converts a controller [`AppEvent`] into a mobile FFI notification, returning `None` for
    /// desktop-only events when workspace feature unification enables `beep-controller/desktop`.
    pub fn from_app_event(value: AppEvent) -> Option<Self> {
        match value {
            AppEvent::MeshStatusChanged(banner) => Some(Self::MeshStatusChanged {
                banner: MobileMeshBanner::from(banner),
            }),
            AppEvent::ProjectsChanged => Some(Self::ProjectsChanged),
            AppEvent::SessionsChanged => Some(Self::SessionsChanged),
            AppEvent::MachinesChanged => Some(Self::MachinesChanged),
            AppEvent::TranscriptUpdated {
                machine_id,
                session_id,
            } => Some(Self::TranscriptUpdated {
                machine_id,
                session_id,
            }),
            AppEvent::DiffUpdated {
                machine_id,
                session_id,
            } => Some(Self::DiffUpdated {
                machine_id,
                session_id,
            }),
            AppEvent::Notice(message) => Some(Self::Notice { message }),
            AppEvent::Error(message) => Some(Self::Error { message }),
            AppEvent::UsageChanged
            | AppEvent::NoticesChanged
            | AppEvent::NotesChanged
            | AppEvent::Notify { .. }
            | AppEvent::PromptRefused(_)
            | AppEvent::SteerTaken(_)
            | AppEvent::TerminalsChanged
            | AppEvent::WorktreesUpdated
            | AppEvent::FilesUpdated
            | AppEvent::SessionImageLoaded { .. } => None,
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }
}

impl TryFrom<AppEvent> for MobileAppEvent {
    type Error = ();

    fn try_from(value: AppEvent) -> Result<Self, ()> {
        Self::from_app_event(value).ok_or(())
    }
}
