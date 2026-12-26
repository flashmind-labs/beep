//! The account's machines, from the shared crate, with what only this app does: controlling
//! this Mac's desktop and updating nodes.

pub(crate) use beep_app::machines::*;

pub(crate) mod desktop;
#[cfg(desktop)]
pub(crate) mod node_updates;
