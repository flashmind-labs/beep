//! Who calls a tool of this machine, and what it lets them do.

use crate::{
    agents::Agents,
    files::transfer::{Sharing, Transfers},
    machine::service::logs::Logs,
    membership::Membership,
    run::tasks::Table,
    status::Own,
    team::link::TeamLink,
};
use beep_mesh::Mesh;
use beep_proto::node::tools::Reply;
use futures::future::BoxFuture;
use std::sync::Arc;

/// What the desktop app gives its node to answer `Tool::Projects`.
pub trait ProjectTools: Send + Sync {
    /// The reply to one call, from its arguments as JSON text with the
    /// action under `action`.
    fn call(&self, args: String) -> BoxFuture<'_, Reply>;
    /// Sets one setting, from `{"key": .., "value": ..}` as JSON text, which
    /// the user approved. Writes it to the mesh, or applies it in the app for
    /// a key this desktop keeps for itself.
    fn settings(&self, args: String) -> BoxFuture<'_, Reply>;
    /// Saves the API keys a node's coding agents are signed in with, from
    /// `ImportKeysArgs` as JSON text, the ones the mesh lacks.
    fn import_keys(&self, args: String) -> BoxFuture<'_, Reply>;
    /// Saves the pi settings a node's file holds that the mesh lacks, from `ImportPiSettingsArgs`
    /// as JSON text. Fails when the mesh's record changed since the node read it.
    fn import_pi_settings(&self, args: String) -> BoxFuture<'_, Reply>;
}

/// What the tools read of this node, which `link` builds from what it
/// serves: the sessions, the mesh and the node's own values.
#[derive(Clone)]
pub struct Node {
    pub(crate) agents: Arc<Agents>,
    pub(crate) mesh: Membership,
    pub(crate) transfers: Sharing,
    pub(crate) team: TeamLink,
    pub(crate) project_tools: Option<Arc<dyn ProjectTools>>,
    pub(crate) own: Own,
    /// The node's log, which `beep_logs` reads through the report targets.
    pub(crate) log: Logs,
}

/// `text` without surrounding blanks, or none when nothing else is left.
pub(super) fn trimmed(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

/// Who calls, and what this device lets them do.
#[derive(Clone)]
pub(crate) struct Caller {
    /// The tasks the caller's jobs live in and can see.
    pub table: Table,
    /// The device of the mesh this call came from over tools/1; None for this node's own agent.
    pub from: Option<iroh::EndpointId>,
    /// Whether this device is a desktop, used for team roster and invite writes.
    pub desktop_here: bool,
    /// Why a node may not run commands or start agents here, if the host
    /// does not share this machine with other devices.
    pub commands_off: Option<String>,
    /// This node's synced projects and transfers, when it shares folders.
    pub transfers: Option<Transfers>,
    /// This node's coding agents, which another node's agents may start
    /// agents among.
    pub agents: Option<Arc<Agents>>,
    /// This machine's answer to the assistant's project tools, when it is a
    /// desktop.
    pub project_tools: Option<Arc<dyn ProjectTools>>,
    /// This device's team link: for its own desktops' joins, and the team
    /// tools of the mesh's sessions.
    pub team: Option<TeamLink>,
    /// The mesh this device is in.
    pub mesh: Option<Mesh>,
}

impl Caller {
    /// Whether this call arrived over `tools/1` from a paired companion observer.
    pub(crate) fn is_companion(&self) -> bool {
        matches!(
            (&self.from, &self.mesh),
            (Some(peer), Some(mesh)) if mesh.is_companion(*peer)
        )
    }

    /// This node's own agent calling it.
    pub(crate) fn of(node: &Node) -> Self {
        Self {
            table: Table::Shared,
            from: None,
            desktop_here: false,
            commands_off: None,
            transfers: node.transfers.get(),
            agents: Some(node.agents.clone()),
            project_tools: node.project_tools.clone(),
            team: Some(node.team.clone()),
            mesh: node.mesh.get(),
        }
    }
}
