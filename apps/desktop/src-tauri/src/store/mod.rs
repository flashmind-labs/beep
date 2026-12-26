//! What this host keeps on disk beside the backend's own stores, and its window labels.

pub(crate) use beep_app::store::{
    cache_view, kept, lock, on_screen, spawn_worker, view_cache, write_part,
};
pub(crate) mod window_label;
#[cfg(desktop)]
pub(crate) mod window_session;
