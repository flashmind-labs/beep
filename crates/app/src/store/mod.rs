//! What the app keeps on disk for the next launch, and which windows are on
//! screen to receive live updates. Nothing here depends on a feature.

pub mod on_screen;
pub mod ui_storage;
pub mod view_cache;
pub mod view_memory;

pub use crate::disk::{lock, spawn_worker, write_part};
pub use view_cache::{cache_view, kept};
