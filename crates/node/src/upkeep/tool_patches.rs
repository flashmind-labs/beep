//! Installing patch releases of the node's tools and npm coding agents on
//! its own, once no agent runs a turn. Minor and major releases wait for the
//! user. The shared `settings/tool-updates` switch turns it off.

use crate::{
    agents::{AgentVersion, Agents, Reopen, catalog::Catalog},
    machine::provision::Provision,
    membership::Membership,
};
use beep_mesh::{Key, Mesh};
use beep_proto::node::{
    harness::is_patch,
    mesh_state::{StateValue, ToolUpdateSettings},
    tool_update::{Available, Tool},
};
use beep_proto::watched;
use std::{collections::HashSet, sync::Arc};
use tokio::sync::{broadcast, broadcast::error::RecvError, watch};
use tokio_util::task::AbortOnDropHandle;

/// One install the node owes, at the release it was planned for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Due {
    Tool { tool: Tool, latest: String },
    Agent { agent: String, latest: String },
}

impl Due {
    /// What the install is told by, with its release: how it is remembered.
    fn key(&self) -> (String, String) {
        match self {
            Due::Tool { tool, latest } => (tool.to_string(), latest.clone()),
            Due::Agent { agent, latest } => (agent.clone(), latest.clone()),
        }
    }
}

/// A tool with a newer release, and whether the node may update it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolRelease {
    pub available: Available,
    /// It has a release for this machine and the copy in use is the node's own.
    pub own: bool,
}

/// Releases already installed or failed, by name and release.
#[derive(Default)]
struct Remembered {
    /// Never installed again.
    done: HashSet<(String, String)>,
    /// Installed again after the next check.
    failed: HashSet<(String, String)>,
}

/// What the plan reads.
pub(crate) struct Stock<'a> {
    pub enabled: bool,
    pub tools: &'a [ToolRelease],
    pub agents: &'a [AgentVersion],
    /// The agents with a live session, whose program a patch must not replace.
    pub held: &'a HashSet<String>,
}

/// The next patch install, one at a time, as the stock stands. flsh comes
/// from `tools` only. An agent needs npm to have installed it, and on
/// Windows no live session. A release already installed or failed is left.
fn plan(stock: &Stock<'_>, remembered: &Remembered) -> Option<Due> {
    if !stock.enabled {
        return None;
    }

    let tools = stock
        .tools
        .iter()
        .filter(|found| found.own)
        .map(|found| &found.available)
        .filter(|found| is_patch(&found.latest, &found.version))
        .map(|found| Due::Tool {
            tool: found.tool,
            latest: found.latest.clone(),
        });
    let agents = stock
        .agents
        .iter()
        .filter(|found| found.npm && is_patch(&found.latest, &found.version))
        .filter(|found| !stock.held.contains(&found.agent))
        .map(|found| Due::Agent {
            agent: found.agent.clone(),
            latest: found.latest.clone(),
        });

    tools.chain(agents).find(|due| {
        let key = due.key();

        !remembered.done.contains(&key) && !remembered.failed.contains(&key)
    })
}

/// Whether the shared switch allows it: on until turned off, and on without
/// a mesh.
fn enabled(mesh: Option<&Mesh>) -> bool {
    mesh.and_then(|mesh| mesh.get(&Key::ToolUpdates))
        .and_then(|bytes| ToolUpdateSettings::from_bytes(&bytes).ok())
        .and_then(|settings| settings.patches)
        .unwrap_or(true)
}

/// What woke the follower.
enum Wake {
    /// A new look at the releases: failures may be tried again.
    Check,
    /// The switch may have changed.
    Setting,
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
    /// Finishes at the next change that can matter. `None` when a source
    /// ended and the node is stopping.
    async fn next(&mut self) -> Option<Wake> {
        loop {
            tokio::select! {
                changed = self.tools.changed() => return changed.ok().map(|()| Wake::Check),
                changed = self.releases.changed() => return changed.ok().map(|()| Wake::Check),
                changed = self.membership.changed() => {
                    changed.ok()?;
                    self.keys = watched::read_and_update(&mut self.membership, |mesh| {
                        mesh.as_ref().map(Mesh::changes)
                    });

                    return Some(Wake::Setting);
                }
                key = recv(&mut self.keys) => match key {
                    Ok(Key::ToolUpdates) | Err(RecvError::Lagged(_)) => return Some(Wake::Setting),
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

/// Starts the follower for a node's `agents` and `mesh`. Dropping the handle
/// stops it.
pub(crate) fn start(
    provision: Arc<Provision>,
    agents: &Agents,
    mesh: &Membership,
) -> AbortOnDropHandle<()> {
    AbortOnDropHandle::new(tokio::spawn(follow(
        provision,
        agents.catalog.clone(),
        agents.reopen.clone(),
        mesh.clone(),
    )))
}

/// Installs the patches that come, one per pass, until the node stops. The
/// first waits for the sessions open before a restart to run again and for
/// the shared settings. Each waits for the agents to be idle, then plans
/// again, as versions and the switch may have moved meanwhile.
async fn follow(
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
    let mut remembered = Remembered::default();
    let mut ready = false;

    loop {
        if next_due(&provision, &catalog, &reopen, &membership, &remembered)
            .await
            .is_none()
        {
            match wakes.next().await {
                Some(Wake::Check) => remembered.failed.clear(),
                Some(Wake::Setting) => {}
                None => return,
            }

            continue;
        };

        if !ready {
            reopen.until_reopened().await;
            catalog.settings_came().await;
            ready = true;
        }

        tokio::select! {
            () = reopen.until_idle() => {}
            wake = wakes.next() => {
                match wake {
                    Some(Wake::Check) => remembered.failed.clear(),
                    Some(Wake::Setting) => {}
                    None => return,
                }

                continue;
            }
        }

        // Planned again: what was due may have changed while it waited.
        let Some(due) = next_due(&provision, &catalog, &reopen, &membership, &remembered).await
        else {
            continue;
        };

        match install(&due, &provision, &catalog).await {
            Ok(()) => remembered.done.insert(due.key()),
            Err(e) => {
                log::warn!("{} not updated: {e:#}", due.key().0);
                remembered.failed.insert(due.key())
            }
        };
    }
}

/// The plan, from the stock as it is now.
async fn next_due(
    provision: &Provision,
    catalog: &Catalog,
    reopen: &Reopen,
    membership: &Membership,
    remembered: &Remembered,
) -> Option<Due> {
    let enabled = enabled(membership.get().as_ref());

    if !enabled {
        return None;
    }

    let tools: Vec<ToolRelease> = provision
        .updatable()
        .unwrap_or_default()
        .into_iter()
        .map(|available| ToolRelease {
            own: provision.owns(available.tool),
            available,
        })
        .collect();
    let agents = catalog.agent_versions().await;
    // A program in use cannot be replaced on Windows, idle sessions too.
    let held = if cfg!(windows) {
        agents
            .iter()
            .filter(|found| reopen.has_live(&found.agent))
            .map(|found| found.agent.clone())
            .collect()
    } else {
        HashSet::new()
    };

    plan(
        &Stock {
            enabled,
            tools: &tools,
            agents: &agents,
            held: &held,
        },
        remembered,
    )
}

async fn install(due: &Due, provision: &Provision, catalog: &Catalog) -> anyhow::Result<()> {
    match due {
        Due::Tool { tool, latest } => provision.update(*tool, latest).await,
        Due::Agent { agent, latest } => catalog.update_harness(agent, Some(latest)).await,
    }
}

#[cfg(test)]
#[path = "../tests/upkeep_tool_patches.rs"]
mod tests;
