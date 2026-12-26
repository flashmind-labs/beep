//! Coding agents, from the shared crate, with what only this app does: opening their files on
//! the user's own computer, the voice window's tools and the `beepview:` protocol.

pub(crate) use beep_app::agents::*;

pub(crate) mod artifacts;
pub(crate) mod local_file;
#[cfg(desktop)]
pub(crate) mod voice_tools;
