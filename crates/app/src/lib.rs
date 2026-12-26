//! The backend of Beep's app, for any host. It does not know Tauri.

pub mod agents;
pub mod beep;
mod commands;
mod disk;
pub mod error;
pub mod files;
pub mod fleet;
pub mod home;
pub mod host;
pub mod machines;
pub mod markdown;
pub mod notes;
pub mod notices;
pub mod palette;
pub mod palette_store;
pub mod platform;
pub mod projects;
pub mod settings;
mod start;
pub mod store;
pub mod targets;
#[cfg(all(desktop, any(test, feature = "test-support")))]
#[path = "tests/mac.rs"]
pub mod test_mac;
pub mod usage;
pub mod views;
pub mod voice_usage;

pub use commands::{Ran, known, run, unmanaged};
pub use host::{
    Answer, App, Body, Call, Channel, ChannelMaker, Dirs, FromCall, HostEvent, HostFacts,
    OpenTarget, Reply, Sink, State, View,
};
pub use start::{Capabilities, Parts, Running, closed, prepare, start};
