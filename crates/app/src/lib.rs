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

pub use approvals::{PendingQuestion, QuestionOption};
pub use controller::{AppController, ControllerHandle};
pub use devices::{DeviceAction, DeviceKind, DeviceScreenFrame, DeviceSummary};
pub use diff::{DiffFile, DiffLine, DiffLineKind, DiffScope, WorktreeDiff};
pub use events::{AppEvent, NullSink, UiSink};
pub use paths::AppPaths;
pub use state::{
    AppSnapshot, ChatEntry, ChatEntryKind, ForgeNotice, ForgeNoticeKind, MachineSummary,
    MeshBanner, ModelChoice, ProjectSummary, SendPromptRequest, SessionDetail, SessionRow,
    StartSessionRequest, TerminalSummary, TimelineEntry, TodoItem, TodoStatus, ToolStep,
    TranscriptLoad, UsagePill, UsageSnapshot, UsageTone, deterministic_color_index,
};
pub use status::{RowStatus, RowStatusFacts};
pub use voice::{VoiceState, VoiceStatus};
