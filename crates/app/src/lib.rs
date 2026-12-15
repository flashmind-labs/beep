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
pub mod paths;
mod preview;
pub mod state;
pub mod status;
mod transcript;
pub mod voice;

pub use approvals::{PendingQuestion, QuestionOption};
pub use controller::{AppController, ControllerHandle};
pub use devices::{DeviceAction, DeviceKind, DeviceScreenFrame, DeviceSummary};
pub use diff::{DiffFile, DiffLine, DiffLineKind, WorktreeDiff};
pub use events::{AppEvent, NullSink, UiSink};
pub use paths::AppPaths;
pub use state::{
    ChatEntry, ChatEntryKind, MachineSummary, ProjectSummary, SessionDetail, SessionRow,
    TranscriptLoad,
};
pub use status::{RowStatus, RowStatusFacts};
pub use voice::{VoiceState, VoiceStatus};
