//! The Custom agents list of a project page: the named agents the coding
//! agent harnesses define in the project's folder on one machine, and the
//! user's own there.

use crate::fleet::Fleet;
use crate::host::State;
use crate::{error::Result, fleet::agents as direct};
use beep_proto::CustomAgent;
use serde::Serialize;
use std::sync::Arc;

/// One custom agent, for the page.
#[derive(Debug, Serialize)]
pub struct CustomAgentRow {
    name: String,
    /// `claude`, `opencode`, `codex`, `pi` or `flsh`.
    harness: &'static str,
    /// `project` or `user`.
    scope: &'static str,
    description: String,
    model: Option<String>,
    tools: Vec<String>,
    color: Option<String>,
    path: String,
    prompt: String,
    prompt_cut: bool,
    error: Option<String>,
}

impl From<CustomAgent> for CustomAgentRow {
    fn from(a: CustomAgent) -> Self {
        Self {
            name: a.name,
            harness: Into::<&'static str>::into(a.harness),
            scope: Into::<&'static str>::into(a.scope),
            description: a.description,
            model: a.model,
            tools: a.tools,
            color: a.color,
            path: a.path,
            prompt: a.prompt,
            prompt_cut: a.prompt_cut,
            error: a.error,
        }
    }
}

pub async fn custom_agents(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    folder: String,
) -> Result<Vec<CustomAgentRow>> {
    let machine = fleet.machine(&machine_id)?;
    let fleet_arc = fleet.inner().clone();
    let folder_key = folder.clone();
    let agents = fleet
        .projections()
        .custom_agents
        .read(
            (machine, folder_key),
            PartialEq::eq,
            || {},
            move || async move { direct::custom_agents(&fleet_arc, machine, &folder).await },
        )
        .await?;
    Ok(agents.into_iter().map(CustomAgentRow::from).collect())
}
