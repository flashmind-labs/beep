//! Projects imported onto the user's machines: the sidebar's rows, the Add a
//! project sheet, a project's page and its branches, threads, runs and sync.

#[cfg(desktop)]
pub mod agent;
pub mod branches;
pub mod create;
pub mod diff_view;
pub mod file_sync;
pub mod forge_notices;
pub mod git_items;
pub mod git_sync;
pub mod groups;
pub mod history;
pub mod import;
pub mod list;
pub mod live;
pub mod page;
pub mod runs;
pub mod team;
pub mod team_live;
pub mod threads;

use crate::error::DesktopError;
use beep_proto::ApiError;

/// What an older machine answers a request it does not know.
const UNKNOWN_OP: &str = "unknown op";

/// The machine did not know the request.
pub fn unknown_op(e: &DesktopError) -> bool {
    matches!(e, DesktopError::Api(ApiError::BadRequest { message }) if message.starts_with(UNKNOWN_OP))
}

/// `None` from a machine too old to know the request.
pub fn known<T>(result: Result<T, DesktopError>) -> Result<Option<T>, DesktopError> {
    match result {
        Ok(found) => Ok(Some(found)),
        Err(e) if unknown_op(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
#[path = "../tests/projects.rs"]
mod tests;
