//! One synced project on this node: its list, what its folder held at the
//! last scan, and the task (`task::run`) that keeps the two in step.

mod apply;
mod fetch;
mod git;
mod list;
mod scanning;
mod shared;
mod state;
mod task;

pub(super) use shared::Shared;
pub(super) use state::{Cursor, renew_replica};
pub(super) use task::{run, tag_name};

#[cfg(test)]
#[path = "../../../tests/files_sync_project.rs"]
mod tests;
