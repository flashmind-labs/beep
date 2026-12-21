//! What the app keeps on disk for the next launch, and which windows are on
//! screen to receive live updates. Nothing here depends on a feature.

mod disk;
pub(crate) mod on_screen;
pub(crate) mod ui_storage;
pub(crate) mod view_cache;
pub(crate) mod view_memory;
pub(crate) mod window_label;
#[cfg(desktop)]
pub(crate) mod window_session;

pub(crate) use disk::{lock, spawn_worker, write_part};
pub(crate) use view_cache::{cache_view, kept};
