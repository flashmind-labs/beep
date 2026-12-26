//! The backend of Beep's app, for any host. It does not know Tauri.

pub mod beep;
mod commands;
mod disk;
pub mod error;
pub mod fleet;
pub mod host;
pub mod markdown;
pub mod store;
pub mod targets;

pub use commands::{Ran, known, run};
pub use host::{
    App, Body, Call, Channel, ChannelMaker, Dirs, FromCall, HostEvent, Reply, Sink, State, View,
};
