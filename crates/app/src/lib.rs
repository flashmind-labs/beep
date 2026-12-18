//! Shared Beep app controller without any UI framework coupling.

pub mod approvals;
pub mod controller;
pub mod devices;
pub mod diff;
pub mod events;
mod git_diff;
pub mod identity;
#[cfg(feature = "desktop")]
pub mod mcp_command;
mod notices;
pub mod paths;
mod preview;
pub mod state;
pub mod status;
mod transcript;
pub mod usage;
pub mod voice;
pub mod worktree;

pub use approvals::{PendingQuestion, QuestionOption};
pub use controller::{AppController, ControllerHandle};
pub use devices::{DeviceAction, DeviceKind, DeviceScreenFrame, DeviceSummary};
pub use diff::{DiffFile, DiffLine, DiffLineKind, DiffScope, WorktreeDiff};
pub use events::{AppEvent, NullSink, UiSink};
pub use paths::AppPaths;
pub use state::{
    AppSnapshot, ChatEntry, ChatEntryKind, FileBrowserAction, ForgeNotice, ForgeNoticeKind,
    ImageAttachment, MachineSummary, MeshBanner, ModelChoice, ProjectSummary, RemoteFileEntry,
    RemoteTreeEntry, SendPromptRequest, SessionDetail, SessionImageState, SessionRow,
    StartSessionRequest, TerminalSummary, TimelineEntry, TodoItem, TodoStatus, ToolStep,
    TranscriptLoad, UsageCreditDetail, UsageHarnessSpend, UsagePeriodDetail, UsagePill,
    UsagePlanDetail, UsageSnapshot, UsageTone, UsageWindowDetail, WorktreeSummary,
    deterministic_color_index,
};
pub use status::{RowStatus, RowStatusFacts};
pub use voice::{VoiceState, VoiceStatus};
pub use worktree::{list_local_worktrees, parse_worktree_porcelain, resolve_active_worktree};
