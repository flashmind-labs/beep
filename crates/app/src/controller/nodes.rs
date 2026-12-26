//! What is known of the beep-node each machine runs, for the updates to act on and the rows to
//! show.

use crate::{
    machines::{BeepNode, NodeUpdate, node_behind, offered_node},
    state::MachineSummary,
};
use beep_fleet::Machines;
use beep_mesh::machine::releases::ToolReleases;
use beep_proto::node::{
    harness::is_newer,
    update::{self, ReleaseChannel},
};
use iroh::EndpointId;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::watch;

/// What Settings says about updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct UpdatePrefs {
    pub(super) auto: bool,
    pub(super) channel: ReleaseChannel,
}

/// The settings of every window; `None` until a window said them, and nothing is updated or
/// looked up before.
pub(super) type SharedPrefs = Arc<watch::Sender<Option<UpdatePrefs>>>;

/// What is known of each machine's beep-node.
pub(super) struct Nodes {
    pub(super) releases: ToolReleases,
    pub(super) released: Mutex<Option<String>>,
    pub(super) versions: Mutex<HashMap<EndpointId, String>>,
    pub(super) updates: Mutex<HashMap<EndpointId, NodeUpdate>>,
    pub(super) changed: watch::Sender<u64>,
}

impl Default for Nodes {
    fn default() -> Self {
        Self {
            releases: ToolReleases::default(),
            released: Mutex::default(),
            versions: Mutex::default(),
            updates: Mutex::default(),
            changed: watch::Sender::new(0),
        }
    }
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Nodes {
    pub(super) fn changed(&self) {
        self.changed
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    pub(super) fn set_update(&self, machine: EndpointId, update: Option<NodeUpdate>) {
        {
            let mut updates = lock(&self.updates);
            match update {
                Some(update) => updates.insert(machine, update),
                None => updates.remove(&machine),
            };
        }
        self.changed();
    }

    /// Whether `machine` says it runs `to` or newer.
    pub(super) fn runs(&self, machine: EndpointId, to: &str) -> bool {
        lock(&self.versions)
            .get(&machine)
            .is_some_and(|version| !version.is_empty() && !is_newer(to, version))
    }
}

/// Fills in what the rows say of each machine's beep-node.
pub(super) fn show_nodes(
    nodes: &Nodes,
    mesh: &Machines,
    me: EndpointId,
    machines: &mut [MachineSummary],
) {
    let versions = lock(&nodes.versions).clone();
    let updates = lock(&nodes.updates).clone();
    let released = lock(&nodes.released).clone();
    let rows: Vec<_> = machines
        .iter()
        .map(|row| {
            let id = row.id.parse::<EndpointId>().ok()?;
            let version = versions.get(&id).cloned().unwrap_or_default();
            let updatable = row.online && mesh.offers_protocol(id, update::PROTOCOL);
            Some((id, version, updatable))
        })
        .collect();
    let newest = offered_node(
        released.as_deref(),
        rows.iter()
            .flatten()
            .filter(|(_, _, updatable)| *updatable)
            .map(|(_, version, _)| version.as_str()),
    )
    .map(str::to_owned);

    for (machine, row) in machines.iter_mut().zip(&rows) {
        let Some((id, version, updatable)) = row else {
            continue;
        };
        let behind = newest
            .clone()
            .filter(|_| *id != me && node_behind(version, newest.as_deref()));
        machine.node = Some(BeepNode {
            version: version.clone(),
            behind,
            updatable: *updatable,
            update: updates.get(id).cloned(),
        });
    }
}
