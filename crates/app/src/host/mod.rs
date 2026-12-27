//! What stands between a host, such as the Tauri app, and the backend: the app's
//! state and windows, and a command's call and reply.

mod app;
mod call;
mod channel;
mod event;
mod notice;
mod view;

pub use app::{App, Capabilities, Dirs, HostFacts, State};
pub use call::{Call, FromCall, Reply};
pub use channel::{Body, Channel, ChannelMaker};
pub use event::{Answer, HostEvent, OpenTarget};
pub use notice::{Buttons, Notice, WaitingRow};
pub use view::{Sink, View};

#[cfg(test)]
#[path = "../tests/host.rs"]
mod tests;
