//! What this host keeps on disk beside the backend's own stores, and its window labels.

pub(crate) mod window_label;
#[cfg(desktop)]
pub(crate) mod window_session;
