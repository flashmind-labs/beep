//! Keeping the node itself going: updating it (`update`), watching the CI
//! runs of pinned projects (`ci`), what carries over a restart and the wait
//! for idle (`restart`), installing patch releases of tools
//! (`tool_patches`), offering the API keys the agents here are signed in
//! with to a desktop (`shared_keys`), merging the shared pi settings
//! into pi's file and offering its edits (`pi_settings`), and asking a running node how it stands
//! (`local_status`).

pub(crate) mod ci;
#[cfg(feature = "cli")]
mod local_status;
pub(crate) mod pi_settings;
pub(crate) mod restart;
pub(crate) mod shared_keys;
pub(crate) mod tool_patches;
#[cfg(feature = "cli")]
pub mod update;

#[cfg(feature = "cli")]
pub use local_status::local_status;
