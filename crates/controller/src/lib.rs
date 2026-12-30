//! Shared Beep app controller without any UI framework coupling.

pub mod approvals;
pub mod controller;
pub mod devices;
#[cfg(feature = "desktop")]
mod dictation;
pub mod diff;
#[cfg(not(feature = "desktop"))]
mod dictation {
    pub(crate) const UNAVAILABLE: &str = "Voice dictation is available on desktop.";
}
pub mod events;
mod git_diff;
pub mod identity;
pub mod machines;
#[cfg(feature = "desktop")]
pub mod mcp_command;
mod notes;
mod notices;
pub mod paths;
mod preview;
mod project_index;
#[cfg(feature = "desktop")]
pub mod sheets;
pub mod state;
pub mod status;
mod transcript;
pub mod usage;
pub mod voice;
pub mod worktree;

pub use approvals::{PendingQuestion, QuestionOption};
pub use beep_projects::history::{CommitId, History};
pub use beep_proto::node::agent::RoutineView;
pub use beep_proto::node::agent::{CsvOp, CsvReply, StopReason};
pub use beep_proto::node::mesh_state::{LibrarySkill, Pick, SkillLibrary};
pub use beep_proto::node::sync::IgnoredSync;
pub use beep_proto::node::{mcp_servers, sign_in};
pub use beep_proto::{
    FlshQuantization, FlshSort, HostedRun, HostedRuns, ModelId, ProjectRunDetail, RunState,
    SecretText, Service,
};
#[cfg(feature = "desktop")]
pub use beep_report::{Draft as ReportDraft, Period as ReportPeriod};
pub use controller::{
    AppController, AttachmentUpload, ControllerHandle, DesktopSetting, DesktopSettings, GitQuery,
    GitResult, HistoryRequest, MachineFailure, MachinePage, MachineProblem, PairingTarget,
    ProjectHistory, ProjectIndexSnapshot, ProjectSource, SearchReply, SessionHit,
    SessionMoveAction, SessionMoveStatus, SessionSearch, SharedChange, SideChat,
    TerminalConnection, TerminalInput, TimelineHistory, UploadDestination, problem_line,
};
pub use devices::{DeviceAction, DeviceKind, DeviceScreenFrame, DeviceSummary};
pub use diff::{DiffFile, DiffLine, DiffLineKind, DiffScope, WorktreeDiff};
pub use events::{AppEvent, NullSink, UiSink};
pub use notes::{Note, NoteKind, NoteTarget};
pub use paths::AppPaths;
pub use state::{
    AppSnapshot, ChatEntry, ChatEntryKind, FileBrowserAction, ForgeItemState, ForgeNotice,
    ForgeNoticeKind, ForgeReview, FoundFolderAgent, FoundFolderPlace, FoundFolderSummary,
    ImageAttachment, MachineRoutines, MachineSummary, MeshBanner, ModelChoice, ModelNaming,
    ModelRules, ProjectGroupSummary, ProjectLibraries, ProjectRoutine, ProjectSummary,
    RemoteFileEntry, RemoteTreeEntry, SavedCredential, SendPromptRequest, SessionDetail,
    SessionImageState, SessionRow, StartSessionRequest, TerminalSummary, TimelineEntry, TodoItem,
    TodoStatus, ToolStep, TranscriptLoad, UsageCreditDetail, UsageHarnessSpend, UsageHourSpend,
    UsagePeriodDetail, UsagePill, UsagePlanDetail, UsageSnapshot, UsageSpendCell, UsageTone,
    UsageWindowDetail, WorktreeSummary, deterministic_color_index,
};
pub use status::{RowStatus, RowStatusFacts};
pub use voice::{VoiceState, VoiceStatus};
pub use worktree::{list_local_worktrees, parse_worktree_porcelain, resolve_active_worktree};

pub use beep_fleet::{
    ProjectRemotes, PushOutcome, RemoteOutcomeStatus, RemoteSource, RenameRepositoryTarget,
    RepositoryRename, RepositoryRenameResult, SaveRemoteRequest,
};

pub use beep_proto::MachineFolder;
