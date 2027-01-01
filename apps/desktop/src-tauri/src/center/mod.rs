//! The command center: its windows, its app menu and the view each opens on.

#[cfg(desktop)]
pub(crate) mod app_menu;
pub(crate) mod home_frame;
#[cfg(all(target_os = "macos", debug_assertions))]
pub(crate) mod live;
pub(crate) mod targets;
pub(crate) mod window;

pub(crate) use targets::{Pending, open_on};
#[cfg(desktop)]
pub(crate) use window::open_at_launch;
pub(crate) use window::{closed, hide_on_close, is_center, open};
