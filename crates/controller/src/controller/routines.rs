//! The routines of a project's chats, as each machine pushes them, and cancelling one.

use super::{
    inner::{AppController, LiveCore},
    live::follow_topic,
};
use crate::{
    state::{MachineRoutines, ProjectRoutine, ProjectSummary, SessionRow},
    transcript,
};
use anyhow::{Context as _, Result, anyhow};
use beep_mesh::MeshError;
use beep_proto::{
    RoutineId, SessionId,
    node::{
        agent::{RoutineView, SESSIONS_PROTOCOL, SessionsReply, SessionsRequest},
        events::{ROUTINE_LIST_TOPIC, Value},
    },
};
use iroh::EndpointId;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::timeout,
};

/// Follows every machine's routines until it is dropped.
pub struct RoutineWatch {
    pub pushes: mpsc::UnboundedReceiver<MachineRoutines>,
    _tasks: JoinSet<()>,
}

/// The routines of the chats in `project` (or all projects when `None`), the soonest first.
pub(crate) fn project_rows(
    project: Option<&str>,
    pushed: &BTreeMap<String, Vec<RoutineView>>,
    sessions: &[SessionRow],
    machines: &[(String, String)],
    projects: &[ProjectSummary],
    places: &[(String, String, String)],
) -> Vec<ProjectRoutine> {
    let mut rows = Vec::new();

    for (machine_id, routines) in pushed {
        for routine in routines {
            let chat = sessions
                .iter()
                .find(|row| &row.machine_id == machine_id && row.id == routine.session.as_ref());
            if let Some(project) = project {
                let held = chat.and_then(|row| row.project_id.clone()).or_else(|| {
                    let cwd = chat
                        .and_then(|row| row.cwd.as_deref())
                        .map_or(routine.cwd.clone(), |cwd| {
                            cwd.to_string_lossy().into_owned()
                        });
                    transcript::match_project(machine_id, &cwd, projects, places).0
                });
                if held.as_deref() != Some(project) {
                    continue;
                }
            }

            let machine_name = machines
                .iter()
                .find(|(id, _)| id == machine_id)
                .map_or(machine_id, |(_, name)| name)
                .clone();
            rows.push(ProjectRoutine {
                machine_id: machine_id.clone(),
                machine_name,
                routine: routine.clone(),
                chat_title: chat
                    .map(|row| row.title.clone())
                    .filter(|title| !title.is_empty()),
            });
        }
    }

    rows.sort_by_key(|row| row.routine.next);
    rows
}

impl AppController {
    /// Follows the routines every machine pushes. Offline and older machines push none.
    pub fn watch_routines(&self) -> RoutineWatch {
        let (tx, pushes) = mpsc::unbounded_channel();
        let mut tasks = JoinSet::new();
        let inner = &self.inner;

        if inner.offline_preview {
            for pushed in crate::preview::preview_routines() {
                let _ = tx.send(pushed);
            }
        } else if let Some(core) = inner.live_core() {
            for status in core.mesh.machines() {
                let id = status.device.id;
                if !core.mesh.is_observer(id) {
                    tasks.spawn_on(follow(core.clone(), id, tx.clone()), &inner.runtime);
                }
            }
        }

        RoutineWatch {
            pushes,
            _tasks: tasks,
        }
    }

    /// The rows of project `project` among what the machines pushed.
    pub fn project_routines(
        &self,
        project: &str,
        pushed: &BTreeMap<String, Vec<RoutineView>>,
    ) -> Vec<ProjectRoutine> {
        let snap = self.inner.read_snapshot();
        let machines: Vec<_> = snap
            .machines
            .iter()
            .map(|machine| (machine.id.clone(), machine.name.clone()))
            .collect();

        project_rows(
            Some(project),
            pushed,
            &snap.sessions,
            &machines,
            &snap.projects,
            &snap.project_places,
        )
    }

    /// Every routine across all machines and projects, soonest first.
    pub fn all_routines(&self, pushed: &BTreeMap<String, Vec<RoutineView>>) -> Vec<ProjectRoutine> {
        let snap = self.inner.read_snapshot();
        let machines: Vec<_> = snap
            .machines
            .iter()
            .map(|machine| (machine.id.clone(), machine.name.clone()))
            .collect();

        project_rows(
            None,
            pushed,
            &snap.sessions,
            &machines,
            &snap.projects,
            &snap.project_places,
        )
    }

    /// Cancels routine `id` of `session` on its machine. Its row leaves with the next push.
    pub fn cancel_routine(
        &self,
        machine_id: &str,
        session: SessionId,
        id: RoutineId,
    ) -> oneshot::Receiver<Result<()>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let machine = machine_id.parse::<EndpointId>();
        let task = self.inner.runtime.spawn(async move {
            let result = async {
                if inner.offline_preview {
                    return Ok(());
                }
                let machine = machine.context("The session's machine is not in the mesh.")?;
                let core = inner.live_core().context("Mesh is unavailable")?;
                cancel(&core, machine, session, id).await
            }
            .await;
            let _ = tx.send(result);
        });
        self.inner.track_task(task.abort_handle());

        rx
    }
}

async fn follow(
    core: Arc<LiveCore>,
    machine: EndpointId,
    tx: mpsc::UnboundedSender<MachineRoutines>,
) {
    follow_topic(&core, machine, ROUTINE_LIST_TOPIC, |value| {
        let routines = match value {
            Value::Missing => Vec::new(),
            Value::Sessions(reply) => match *reply {
                SessionsReply::Routines { routines } => routines,
                _ => return true,
            },
            _ => return true,
        };
        tx.send((machine.to_string(), routines)).is_ok()
    })
    .await;
}

async fn cancel(
    core: &LiveCore,
    machine: EndpointId,
    session: SessionId,
    id: RoutineId,
) -> Result<()> {
    let name = core.mesh.name_of(machine);
    let client = timeout(Duration::from_secs(3), core.machines.client(machine))
        .await
        .map_err(|_| anyhow!("{name} did not answer in time."))??;
    let reply = client
        .call_within::<_, SessionsReply>(
            Duration::from_secs(5),
            SESSIONS_PROTOCOL,
            &SessionsRequest::CancelRoutine { session, id },
        )
        .await;
    let too_old = || anyhow!("Update beep-node on {name} to cancel routines.");

    match reply {
        Ok(SessionsReply::RoutineCancelled {}) => Ok(()),
        Ok(SessionsReply::Error { message }) => Err(anyhow!(message)),
        Ok(_) => Err(too_old()),
        // A node from before it closes the stream.
        Err(MeshError::Link(e)) if e.downcast_ref::<tokio::time::error::Elapsed>().is_none() => {
            Err(too_old())
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
#[path = "../tests/controller_routines.rs"]
mod tests;
