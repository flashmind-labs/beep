//! The machines running beep-node, as Settings lists them: the machines of
//! the mesh, each with its live status.

use crate::{
    App, State,
    beep::{epoch_ms, state::Prefs},
    error::{DesktopError, Result},
    files::{file_name, free_name},
    fleet::{ClockOff, Fleet, Machines},
    platform::saves_dir,
    store::lock,
};
use beep_projects::imports::found::MachineFound;
use beep_proto::{
    Machine, MachineEnv, Terminal, TerminalState, node::AdapterInstall, node::device::PROTOCOL,
};
use futures::future::BoxFuture;
use iroh::EndpointId;
use serde::Serialize;
use std::{
    fs,
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::{self, error::TrySendError};
use uuid::Uuid;

/// One terminal as the window shows it.
#[derive(Clone, Debug, Serialize)]
pub struct TerminalRow {
    pub id: Uuid,
    /// `org/repo`, or empty for a terminal of no project.
    pub project: String,
    pub machine_id: String,
    pub machine_name: String,
    pub name: String,
    pub command: String,
    pub cwd: String,
    /// `running`, `exited`, `stopped`, `offline` or `gone`.
    pub state: &'static str,
    /// How it exited, when it did on its own.
    pub code: Option<i32>,
    /// In milliseconds since the Unix epoch.
    pub started_at: u64,
    /// The coding agent session whose pane owns this terminal, when opened from one.
    pub session_id: Option<String>,
}

impl From<Terminal> for TerminalRow {
    fn from(t: Terminal) -> Self {
        let code = match t.state {
            TerminalState::Exited { code } => code,
            _ => None,
        };
        Self {
            id: t.id,
            project: t.project,
            machine_id: t.machine_id,
            machine_name: t.machine_name,
            name: t.name,
            command: t.command,
            cwd: t.cwd,
            state: t.state.into(),
            code,
            started_at: epoch_ms(t.started_at),
            session_id: None,
        }
    }
}

/// A machine that serves `device/1`.
#[derive(Debug, Serialize)]
pub struct DeviceHost {
    machine_id: String,
    machine_name: String,
}

/// The machines that are on and serve `device/1`, as last reported; no
/// machine is asked.
pub fn device_hosts(fleet: Machines) -> Vec<DeviceHost> {
    let mut hosts: Vec<DeviceHost> = fleet
        .status()
        .offering(PROTOCOL)
        .into_iter()
        .map(|machine| DeviceHost {
            machine_id: machine.to_string(),
            machine_name: fleet.name_of(machine),
        })
        .collect();
    hosts.sort_by(|a, b| a.machine_name.cmp(&b.machine_name));
    hosts
}

/// A machine as the bar shows it.
#[derive(Debug, Serialize)]
pub struct MachineView {
    id: String,
    name: String,
    online: bool,
    can_host: bool,
    /// True for paired external companions (observer nodes).
    companion: bool,
    /// When it last connected or reported, in milliseconds since the Unix
    /// epoch.
    seen_at: u64,
    version: String,
    /// `None` until its first report.
    env: Option<MachineEnv>,
    /// Removed after a day offline, such as a container.
    temporary: bool,
    /// The agents whose ACP adapter it is installing or could not install.
    adapters: Vec<AdapterInstall>,
}

impl From<Machine> for MachineView {
    fn from(machine: Machine) -> Self {
        Self {
            id: machine.id,
            name: machine.name,
            online: machine.online,
            can_host: true,
            companion: false,
            seen_at: epoch_ms(machine.seen_at),
            version: machine.version,
            env: machine.env,
            temporary: false,
            adapters: Vec::new(),
        }
    }
}

struct HeldState<T> {
    list: Vec<T>,
    refresh: Option<mpsc::Sender<BoxFuture<'static, ()>>>,
}

/// What the machines last listed for one request. Read at once, and
/// refreshed in the background, so a slow machine delays nothing.
pub struct Held<T> {
    state: Mutex<HeldState<T>>,
}

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self {
            state: Mutex::new(HeldState {
                list: Vec::new(),
                refresh: None,
            }),
        }
    }
}

impl<T: Clone + Send + 'static> Held<T> {
    fn last(&self) -> Vec<T> {
        lock(&self.state).list.clone()
    }

    /// The worker runs one refresh at a time. Further requests share the queued pass.
    fn queue_refresh(&self, refresh: BoxFuture<'static, ()>) {
        let mut held = lock(&self.state);
        let refresh = match &held.refresh {
            Some(queue) => match queue.try_send(refresh) {
                Ok(()) | Err(TrySendError::Full(_)) => return,
                Err(TrySendError::Closed(refresh)) => refresh,
            },
            None => refresh,
        };

        let (queue, mut requests) = mpsc::channel(1);
        held.refresh = Some(queue);
        drop(held);
        // Only the individual requests hold the app or list. Closing the queue ends the worker.
        tokio::spawn(async move {
            refresh.await;
            while let Some(refresh) = requests.recv().await {
                refresh.await;
            }
        });
    }

    /// Keeps `listed`; a list that could not be read keeps the last one.
    /// Whether the list changed in a way `same` tells apart, which leaves
    /// out values that move on every read.
    fn finish(&self, listed: Result<Vec<T>>, same: impl Fn(&T, &T) -> bool) -> bool {
        match listed {
            Ok(listed) => {
                let mut held = lock(&self.state);
                let changed = held.list.len() != listed.len()
                    || held
                        .list
                        .iter()
                        .zip(&listed)
                        .any(|(old, new)| !same(old, new));
                held.list = listed;
                changed
            }
            Err(e) => {
                log::debug!("a list was not read again: {e}");
                false
            }
        }
    }

    /// Reads the list again with `ask` in the background, one at a time;
    /// the windows redraw when `same` tells the new list from the last.
    fn refresh_with(
        self: &Arc<Self>,
        app: &App,
        ask: impl Future<Output = Result<Vec<T>>> + Send + 'static,
        same: fn(&T, &T) -> bool,
    ) {
        let (held, app) = (self.clone(), app.clone());
        self.queue_refresh(Box::pin(async move {
            if !held.finish(ask.await, same) {
                return;
            }

            crate::fleet::view_signal::poke_home(&app);
        }));
    }

    /// Asks now, keeps the answer and gives the list, the last held when `ask` fails.
    pub async fn read_now(
        &self,
        app: &App,
        ask: impl Future<Output = Result<Vec<T>>>,
        same: fn(&T, &T) -> bool,
    ) -> Vec<T> {
        if self.finish(ask.await, same) {
            crate::fleet::view_signal::poke_home(app);
        }

        self.last()
    }

    /// What `ask` listed last, at once, and `ask` run again in the
    /// background for the next call.
    pub fn refreshed(
        self: &Arc<Self>,
        app: &App,
        ask: impl Future<Output = Result<Vec<T>>> + Send + 'static,
        same: fn(&T, &T) -> bool,
    ) -> Vec<T> {
        self.refresh_with(app, ask, same);
        self.last()
    }

    /// Replaces the rows `of` picks with `rows`, for a change that one machine
    /// sent; the others stay as held.
    pub fn replace(&self, rows: Vec<T>, of: impl Fn(&T) -> bool) {
        let mut held = lock(&self.state);
        held.list.retain(|row| !of(row));
        held.list.extend(rows);
    }
}

/// What the machines of the mesh last listed, per kind of list. Their
/// sessions are the session mirror's.
#[derive(Default)]
pub struct MachineLists {
    /// The terminals on the other machines of the mesh, as they stand.
    pub terminals: Arc<Held<TerminalRow>>,
    /// The checkouts each machine of the mesh named last.
    found: Mutex<Vec<MachineFound>>,
}

impl MachineLists {
    /// What each machine named last when asked for its checkouts.
    pub fn found_last(&self) -> Vec<MachineFound> {
        lock(&self.found).clone()
    }

    /// Keeps `found` in place of what its machine named before.
    pub fn keep_found(&self, found: MachineFound) {
        let mut all = lock(&self.found);
        all.retain(|known| known.machine_id != found.machine_id);
        all.push(found);
    }
}

pub async fn list_machines(fleet: State<Arc<Fleet>>) -> Result<Vec<MachineView>> {
    let machines = fleet.status().machines();
    let temporary = fleet
        .mesh()
        .map(|mesh| mesh.temporaries())
        .unwrap_or_default();
    Ok(machines
        .into_iter()
        .map(MachineView::from)
        .map(|view| {
            let id = view.id.parse::<EndpointId>().ok();
            MachineView {
                can_host: id
                    .is_none_or(|id| !fleet.mesh().is_some_and(|mesh| mesh.is_observer(id))),
                companion: id
                    .is_some_and(|id| fleet.mesh().is_some_and(|mesh| mesh.is_companion(id))),
                temporary: id.is_some_and(|id| temporary.contains(&id)),
                adapters: id
                    .and_then(|id| fleet.reach().last_env(id))
                    .map(|env| env.adapters)
                    .unwrap_or_default(),
                ..view
            }
        })
        .collect())
}

/// The machines that are on with a clock far enough off to warn about.
pub async fn machine_clocks(fleet: State<Arc<Fleet>>) -> Result<Vec<ClockOff>> {
    Ok(fleet.status().clocks_off())
}

/// Removes a machine of the mesh by its id as text.
pub async fn remove_machine(fleet: State<Arc<Fleet>>, id: String) -> Result<()> {
    fleet.remove(member(&fleet, &id)?).await
}

/// Renames a machine of the mesh by its id as text; an empty name restores its own.
pub async fn rename_machine(fleet: State<Arc<Fleet>>, id: String, name: String) -> Result<()> {
    fleet.rename(member(&fleet, &id)?, &name).await
}

/// The machine of the mesh whose id `id` spells.
fn member(fleet: &Fleet, id: &str) -> Result<EndpointId> {
    id.parse::<EndpointId>()
        .ok()
        .filter(|machine| fleet.machines().iter().any(|m| m.device.id == *machine))
        .ok_or_else(|| DesktopError::BadRequest("that is not a machine".into()))
}

/// The newest beep-node release, looked up at most hourly; `None` while the
/// releases cannot be reached, and the page then goes by the machines alone.
pub async fn node_release(fleet: Machines, prefs: State<Prefs>) -> Result<Option<String>> {
    Ok(fleet
        .releases()
        .latest_node(prefs.node_release_channel())
        .await)
}

/// Saves a machine's log to Downloads for a report and returns where it went.
pub fn save_machine_log(app: App, name: String, text: String) -> Result<PathBuf> {
    let to = free_name(&saves_dir(&app)?, &file_name(&format!("{name}.log")));
    fs::write(&to, text).map_err(anyhow::Error::from)?;
    Ok(to)
}

#[cfg(test)]
#[path = "../tests/machines_list.rs"]
mod tests;
