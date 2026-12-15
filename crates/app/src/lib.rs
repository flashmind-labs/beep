//! Shared Beep app controller without any UI framework coupling.

pub mod controller;
pub mod diff;
pub mod events;
mod git_diff;
pub mod identity;
pub mod paths;
mod preview;
pub mod state;
pub mod status;
mod transcript;

pub use controller::{AppController, ControllerHandle};
pub use diff::{DiffFile, DiffLine, DiffLineKind, WorktreeDiff};
pub use events::{AppEvent, NullSink, UiSink};
pub use paths::AppPaths;
pub use state::{
    ChatEntry, ChatEntryKind, MachineSummary, ProjectSummary, SessionDetail, SessionRow,
    TranscriptLoad,
};
pub use status::{RowStatus, RowStatusFacts};
