//! Installing patch releases of the node's tools and npm coding agents on
//! its own, once no agent runs a turn. Minor and major releases wait for the
//! user. The shared `settings/tool-updates` switch turns it off.

use crate::{
    agents::{Reopen, catalog::Catalog},
    machine::provision::Provision,
    membership::Membership,
};
use beep_mesh::{Key, Mesh};
use beep_proto::node::{
    harness::{HarnessInfo, harness, is_patch},
    mesh_state::{StateValue, ToolUpdateSettings},
    tool_update::{Available, Tool},
};
use beep_proto::watched;
use std::{collections::HashSet, sync::Arc};
use tokio::sync::{broadcast, broadcast::error::RecvError, watch};

/// One install the node owes, at the release it was planned for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Due {
    Tool { tool: Tool, latest: String },
    Agent { agent: String, latest: String },
}

impl Due {
    /// What the install is told by, with its release: how a failure is kept.
    fn key(&self) -> (String, String) {
        match self {
            Due::Tool { tool, latest } => (tool.to_string(), latest.clone()),
            Due::Agent { agent, latest } => (agent.clone(), latest.clone()),
        }
    }
}

/// The patch installs to make now. flsh comes from `tools` only, the agents
/// from `harnesses` when npm publishes them and both versions are known. A
/// release that tried before is not tried again.
pub(crate) fn plan(
    enabled: bool,
    tools: &[Available],
    harnesses: &[HarnessInfo],
    tried: &HashSet<(String, String)>,
) -> Vec<Due> {
    if !enabled {
        return Vec::new();
    }

    let tools = tools
        .iter()
        .filter(|found| is_patch(&found.latest, &found.version))
        .map(|found| Due::Tool {
            tool: found.tool,
            latest: found.latest.clone(),
        });
    let agents = harnesses.iter().filter_map(|info| {
        let (version, latest) = (info.version.as_ref()?, info.latest.as_ref()?);

        (info.installed
            && harness(&info.agent).is_some_and(|known| known.npm.is_some())
            && is_patch(latest, version))
        .then(|| Due::Agent {
            agent: info.agent.clone(),
            latest: latest.clone(),
        })
    });

    tools
        .chain(agents)
        .filter(|due| !tried.contains(&due.key()))
        .collect()
}

/// Whether the shared switch allows it: on until turned off, and on without
/// a mesh.
fn enabled(mesh: Option<&Mesh>) -> bool {
    mesh.and_then(|mesh| mesh.get(&Key::ToolUpdates))
        .and_then(|bytes| ToolUpdateSettings::from_bytes(&bytes).ok())
        .and_then(|settings| settings.patches)
        .unwrap_or(true)
}

/// What can change the plan.
struct Wakes {
    tools: watch::Receiver<Option<Vec<Available>>>,
    releases: watch::Receiver<u64>,
    membership: watch::Receiver<Option<Mesh>>,
    /// The key changes of the mesh now held, if any.
    keys: Option<broadcast::Receiver<Key>>,
}

impl Wakes {
    /// Finishes at the next change that can matter. `false` when a source
    /// ended and the node is stopping.
    async fn next(&mut self) -> bool {
        loop {
            tokio::select! {
                changed = self.tools.changed() => return changed.is_ok(),
                changed = self.releases.changed() => return changed.is_ok(),
                changed = self.membership.changed() => {
                    if changed.is_err() {
                        return false;
                    }

                    self.keys = watched::read_and_update(&mut self.membership, |mesh| {
                        mesh.as_ref().map(Mesh::changes)
                    });
                    return true;
                }
                key = recv(&mut self.keys) => match key {
                    Ok(Key::ToolUpdates) | Err(RecvError::Lagged(_)) => return true,
                    Ok(_) => {}
                    Err(RecvError::Closed) => self.keys = None,
                },
            }
        }
    }
}

async fn recv(keys: &mut Option<broadcast::Receiver<Key>>) -> Result<Key, RecvError> {
    match keys {
        Some(keys) => keys.recv().await,
        None => std::future::pending().await,
    }
}

/// Installs the patches that come, until the node stops. Every install waits
/// for the agents to be idle, then plans again, as versions and the switch
/// may have moved meanwhile.
pub(crate) async fn follow(
    provision: Arc<Provision>,
    catalog: Arc<Catalog>,
    reopen: Arc<Reopen>,
    membership: Membership,
) {
    let mut wakes = Wakes {
        tools: provision.updates(),
        releases: catalog.releases_checked(),
        membership: membership.subscribe(),
        keys: None,
    };
    wakes.keys = watched::read_and_update(&mut wakes.membership, |mesh| {
        mesh.as_ref().map(Mesh::changes)
    });
    let mut tried = HashSet::new();
    let planned = || async {
        let mesh = membership.get();
        let tools = provision.updatable().unwrap_or_default();
        let on = enabled(mesh.as_ref());
        let harnesses = if on {
            catalog.harnesses(false).await.harnesses
        } else {
            Vec::new()
        };

        (on, tools, harnesses)
    };

    loop {
        let (on, tools, harnesses) = planned().await;

        if plan(on, &tools, &harnesses, &tried).is_empty() {
            if !wakes.next().await {
                return;
            }

            continue;
        }

        tokio::select! {
            () = reopen.until_idle() => {}
            more = wakes.next() => {
                if !more {
                    return;
                }

                continue;
            }
        }

        let (on, tools, harnesses) = planned().await;

        for due in plan(on, &tools, &harnesses, &tried) {
            if let Err(e) = install(&due, &provision, &catalog).await {
                log::warn!("{} not updated: {e:#}", due.key().0);
            }

            // Also after a success: the tool check may still list the old
            // version until it runs again.
            tried.insert(due.key());
        }
    }
}

async fn install(due: &Due, provision: &Provision, catalog: &Catalog) -> anyhow::Result<()> {
    match due {
        Due::Tool { tool, latest } => provision.update(*tool, latest).await,
        Due::Agent { agent, .. } => catalog.update_harness(agent).await,
    }
}

#[cfg(test)]
#[path = "../tests/upkeep_tool_patches.rs"]
mod tests;
