//! The backend of Beep's app, for any host. It does not know Tauri.

pub mod agents;
pub mod beep;
mod commands;
mod disk;
pub mod error;
pub mod files;
pub mod fleet;
pub(crate) mod home;
pub(crate) mod host;
pub mod machines;
pub(crate) mod markdown;
pub(crate) mod notes;
pub mod notices;
pub(crate) mod palette;
pub mod palette_store;
pub mod platform;
mod plugins;
pub(crate) mod projects;
mod report;
/// The commands on projects and their checkouts, for a host's own callers that have no window.
pub mod project_commands {
    pub use crate::projects::{
        branches::project_branches,
        file_sync::project_sync_detail,
        git_sync::project_git_state,
        history::{commit_diff, project_git_history},
        page::project_add_to_machine,
        runs::{center_project_lists, center_project_run, center_project_runs},
    };
}
#[cfg(test)]
#[path = "tests/scratch_home.rs"]
mod scratch_home;
pub mod settings;
mod start;
pub mod store;
pub mod targets;
#[cfg(all(desktop, any(test, feature = "test-support")))]
#[path = "tests/mac.rs"]
pub mod test_mac;
pub(crate) mod usage;
pub(crate) mod views;
#[cfg(desktop)]
pub(crate) mod voice;
pub mod voice_usage;

#[cfg(desktop)]
pub use beep_plugins::Reach;
pub use commands::{Ran, known, run, unmanaged};
pub use host::{
    Answer, App, Body, Buttons, Call, Capabilities, Channel, ChannelMaker, Dirs, FromCall,
    HostEvent, HostFacts, Notice, OpenTarget, Reply, Sink, State, View, WaitingRow,
};
pub use start::{Parts, Running, closed, left, prepare, reloaded, start};
