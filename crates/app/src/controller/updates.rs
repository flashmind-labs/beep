//! beep-node versions and updates: what each machine runs, the Update button, and the
//! automatic update of machines behind the newest release. The first controller follows; the
//! rows of every window show the same state.

use super::{AppController, Inner, LiveCore};
use crate::{
    events::AppEvent,
    machines::{Asked, BeepNode, NodeUpdate, node_behind, offered_node},
    state::MachineSummary,
};
use beep_mesh::machine::{releases::ToolReleases, update_node};
use beep_proto::node::{
    harness::is_newer,
    update::{self, ReleaseChannel},
    version::{self, Version},
};
use beep_proto::watched;
use iroh::EndpointId;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    select,
    sync::watch,
    time::{Instant, MissedTickBehavior, interval_at, timeout_at},
};

/// Long enough after launch for the machines to say their versions.
const FIRST_CHECK: Duration = Duration::from_secs(2 * 60);
/// As often as the newest release is looked up.
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long a restarting node may take, and how much longer when its sessions finish first.
const RESTART_WITHIN: Duration = Duration::from_secs(3 * 60);
const IDLE_WITHIN: Duration = Duration::from_secs(33 * 60);
/// What a node says when an update is under way, which another desktop asked.
const ALREADY_RUNNING: &str = "already running";

/// What Settings says about updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct UpdatePrefs {
    auto: bool,
    channel: ReleaseChannel,
}

/// The settings of every window; `None` until a window said them, and nothing is updated or
/// looked up before.
pub(super) type SharedPrefs = Arc<watch::Sender<Option<UpdatePrefs>>>;

/// What is known of each machine's beep-node.
pub(super) struct Nodes {
    releases: ToolReleases,
    released: Mutex<Option<String>>,
    versions: Mutex<HashMap<EndpointId, String>>,
    updates: Mutex<HashMap<EndpointId, NodeUpdate>>,
    changed: watch::Sender<u64>,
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Nodes {
    fn changed(&self) {
        self.changed
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    fn set_update(&self, machine: EndpointId, update: Option<NodeUpdate>) {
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
    fn runs(&self, machine: EndpointId, to: &str) -> bool {
        lock(&self.versions)
            .get(&machine)
            .is_some_and(|version| !version.is_empty() && !is_newer(to, version))
    }
}

/// Fills in what the rows say of each machine's beep-node.
pub(super) fn show_nodes(core: &LiveCore, machines: &mut [MachineSummary]) {
    let versions = lock(&core.nodes.versions).clone();
    let updates = lock(&core.nodes.updates).clone();
    let released = lock(&core.nodes.released).clone();
    let rows: Vec<_> = machines
        .iter()
        .map(|row| {
            let id = row.id.parse::<EndpointId>().ok()?;
            let version = versions.get(&id).cloned().unwrap_or_default();
            let updatable = row.online && core.machines.offers_protocol(id, update::PROTOCOL);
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
            .filter(|_| *id != core.me && node_behind(version, newest.as_deref()));
        machine.node = Some(BeepNode {
            version: version.clone(),
            behind,
            updatable: *updatable,
            update: updates.get(id).cloned(),
        });
    }
}

/// Reads the beep-node `machine` runs. A node from before `version/1` says nothing.
pub(super) async fn read_version(core: &LiveCore, machine: EndpointId) {
    let Ok(client) = core.machines.client(machine).await else {
        return;
    };
    let Ok((_tx, mut rx)) = client.open(version::PROTOCOL).await else {
        return;
    };
    let Ok(Some(Version { version, .. })) = rx.recv::<Version>().await else {
        return;
    };

    let before = lock(&core.nodes.versions).insert(machine, version.clone());
    if before.as_ref() != Some(&version) {
        core.nodes.changed();
    }
}

impl AppController {
    /// Takes the update settings: whether machines update by themselves, and whether they
    /// take every release.
    pub fn set_node_updates(&self, auto: bool, developer: bool) {
        let channel = if developer {
            ReleaseChannel::All
        } else {
            ReleaseChannel::Minor
        };
        let next = Some(UpdatePrefs { auto, channel });
        self.inner.updates.send_if_modified(|prefs| {
            let changed = *prefs != next;
            *prefs = next;
            changed
        });
    }

    /// Has a machine update its beep-node and restart once its agent sessions are idle.
    pub fn update_machine(&self, machine_id: &str) {
        let Ok(machine) = machine_id.parse::<EndpointId>() else {
            return;
        };
        if self.inner.offline_preview {
            return;
        }
        let Some(core) = self.inner.live_core() else {
            return;
        };
        let channel = watched::read_sent(&self.inner.updates, |prefs| {
            prefs.map_or(ReleaseChannel::Minor, |prefs| prefs.channel)
        });
        if lock(&core.nodes.updates)
            .get(&machine)
            .is_some_and(NodeUpdate::running)
        {
            return;
        }

        core.nodes.set_update(machine, Some(NodeUpdate::Updating));
        self.inner.runtime.spawn(run_update(core, machine, channel));
    }
}

/// Asks for the update, then waits for the node to come back on the new version.
async fn run_update(core: Arc<LiveCore>, machine: EndpointId, channel: ReleaseChannel) {
    let update = match ask(&core, machine, channel).await {
        Ok(update) => update,
        Err(error) => NodeUpdate::Failed(error),
    };
    let restarting = match &update {
        NodeUpdate::Restarting { to, note } => Some((to.clone(), note.is_empty())),
        _ => None,
    };
    let mut changes = core.nodes.changed.subscribe();
    let mut mesh = core.mesh.updates();
    core.nodes.set_update(machine, Some(update));

    let Some((to, at_once)) = restarting else {
        return;
    };
    let within = if at_once { RESTART_WITHIN } else { IDLE_WITHIN };
    let back = timeout_at(Instant::now() + within, async {
        loop {
            let online = core
                .mesh
                .machines()
                .iter()
                .any(|status| status.device.id == machine && status.online);
            if online && core.nodes.runs(machine, &to) {
                return;
            }

            select! {
                changed = changes.changed() => if changed.is_err() { return },
                changed = mesh.changed() => if changed.is_err() { return },
            }
        }
    })
    .await;

    let failed = back.is_err().then(|| {
        NodeUpdate::Failed(format!(
            "It did not come back on beep-node {to} yet. Check the machine."
        ))
    });
    core.nodes.set_update(machine, failed);
}

async fn ask(
    core: &LiveCore,
    machine: EndpointId,
    channel: ReleaseChannel,
) -> Result<NodeUpdate, String> {
    let client = core
        .machines
        .client(machine)
        .await
        .map_err(|error| error.to_string())?;
    let done = update_node(&client, false, channel)
        .await
        .map_err(|error| format!("{error:#}"))?;

    Ok(NodeUpdate::installed(
        &done.from,
        &done.to,
        done.restarting,
        &done.note,
    ))
}

/// The machines that are on, not this one, take updates and run an older beep-node than
/// `latest`, with their names.
fn behind(core: &LiveCore, latest: &str) -> Vec<(EndpointId, String)> {
    let versions = lock(&core.nodes.versions).clone();

    core.mesh
        .machines()
        .into_iter()
        .filter(|status| {
            let id = status.device.id;
            status.online
                && id != core.me
                && core.machines.offers_protocol(id, update::PROTOCOL)
                && node_behind(versions.get(&id).map_or("", String::as_str), Some(latest))
        })
        .map(|status| (status.device.id, status.device.name))
        .collect()
}

/// Looks the newest release up, shows each machine's beep-node and updates the machines that
/// are behind as they are seen online. With automatic updates off, says each new release once.
pub(super) async fn follow_updates(inner: Arc<Inner>, core: Arc<LiveCore>) {
    let mut prefs = inner.updates.subscribe();
    let mut nodes = core.nodes.changed.subscribe();
    let mut mesh = core.mesh.updates();
    // The releases are outside Beep, which gets no push of them.
    let mut checks = interval_at(Instant::now() + FIRST_CHECK, CHECK_EVERY);
    checks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let asked = Arc::new(Mutex::new(Asked::default()));
    let mut announced = None;
    let mut look_up = true;
    let mut announce = false;

    loop {
        let now = watched::read_and_update(&mut prefs, |prefs| *prefs);
        if let Some(UpdatePrefs { auto, channel }) = now {
            if look_up {
                let released = core.nodes.releases.latest_node(channel).await;
                *lock(&core.nodes.released) = released;
                look_up = false;
            }
            let released = lock(&core.nodes.released).clone();

            if let Some(latest) = released {
                let behind = behind(&core, &latest);
                if auto {
                    update_each(&inner, &core, &asked, behind, &latest, channel);
                } else if announce && !behind.is_empty() && announced.as_ref() != Some(&latest) {
                    let names: Vec<&str> = behind.iter().map(|(_, name)| name.as_str()).collect();
                    inner.sink.emit(AppEvent::Notify {
                        title: format!("beep-node {latest} is ready"),
                        body: format!("Older on {}.", names.join(", ")),
                        agent: false,
                    });
                    announced = Some(latest);
                }
            }
        }
        announce = false;
        inner.sync_mesh_snapshot(&core);

        select! {
            _ = checks.tick() => {
                look_up = true;
                announce = true;
            }
            changed = prefs.changed() => {
                if changed.is_err() {
                    return;
                }
                look_up = true;
            }
            changed = nodes.changed() => if changed.is_err() { return },
            changed = mesh.changed() => if changed.is_err() { return },
        }
    }
}

/// Asks each machine that is behind and was not asked already.
fn update_each(
    inner: &Inner,
    core: &Arc<LiveCore>,
    asked: &Arc<Mutex<Asked<EndpointId>>>,
    behind: Vec<(EndpointId, String)>,
    latest: &str,
    channel: ReleaseChannel,
) {
    lock(asked).seen(&behind.iter().map(|(id, _)| *id).collect());

    for (machine, name) in behind {
        if !lock(asked).claim(machine, latest) {
            continue;
        }

        let (core, asked, latest) = (core.clone(), asked.clone(), latest.to_owned());
        inner.runtime.spawn(async move {
            let taken = match ask(&core, machine, channel).await {
                Ok(_) => true,
                Err(error) => {
                    tracing::info!("updating {name} to beep-node {latest}: {error}");
                    error.contains(ALREADY_RUNNING)
                }
            };
            lock(&asked).finish(machine, &latest, taken);
        });
    }
}
