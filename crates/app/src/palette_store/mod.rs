//! What the palette searches, kept below the areas that write or read it. A write to the lists
//! bumps a revision the palette follows.

#[cfg(desktop)]
pub(crate) mod copies;
pub(crate) mod lists;
pub(crate) mod places;
mod store;

use beep_proto::{AgentStatus, MachineSession, SessionId, node::agent::SearchSession};
use std::time::{Duration, UNIX_EPOCH};

pub use store::PaletteStore;

/// Builds an ended `MachineSession` from an indexed search entry.
pub fn indexed_session(
    machine_id: String,
    machine_name: String,
    session: &SessionId,
    activity_ms: u64,
    metadata: &SearchSession,
) -> Option<MachineSession> {
    Some(MachineSession {
        machine_id,
        machine_name,
        id: metadata.managed.clone().unwrap_or_else(|| session.clone()),
        agent: metadata.agent.clone(),
        title: metadata.title.clone(),
        cwd: metadata.cwd.clone(),
        status: AgentStatus::Ended {},
        doing: None,
        started_at: UNIX_EPOCH.checked_add(Duration::from_secs(metadata.started_at))?,
        last_activity: UNIX_EPOCH.checked_add(Duration::from_millis(activity_ms))?,
        external: metadata.managed.is_none(),
        question: None,
        subagents: 0,
        model: None,
        assistant: false,
        reply: None,
        changes: None,
        account: None,
        persona: None,
        place: None,
        continues: None,
    })
}
