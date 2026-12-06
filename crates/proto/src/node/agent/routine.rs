//! Routines: prompts a session sends itself on a schedule, kept by the
//! node that runs it.

use crate::{RoutineId, SessionId};
use serde::{Deserialize, Serialize};

/// One routine of a session, as `SessionsRequest::Routines` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineView {
    pub id: RoutineId,
    pub session: SessionId,
    pub prompt: String,
    /// The schedule in words, such as `every 5h`.
    pub schedule: String,
    /// Unix seconds of the next run.
    pub next: u64,
    pub created_at: u64,
    /// The harness of the session, such as `claude`.
    #[serde(default)]
    pub agent: String,
    /// The folder the session worked in when it made the routine.
    #[serde(default)]
    pub cwd: String,
    /// Whether it runs in a subagent of the session.
    #[serde(default)]
    pub subagent: bool,
}
