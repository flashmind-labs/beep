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
pub mod store;
pub mod targets;
#[cfg(all(test, desktop))]
#[path = "tests/mac.rs"]
mod test_mac;
pub mod usage;
pub mod views;
pub mod voice_usage;

pub use commands::{Ran, known, run};
pub use host::{
    Answer, App, Body, Call, Channel, ChannelMaker, Dirs, FromCall, HostEvent, OpenTarget, Reply,
    Sink, State, View,
};
