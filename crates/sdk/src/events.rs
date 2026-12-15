//! Push-backed live event stream over mesh updates and per-node `peer-subscriptions/1`.

use crate::error::{CompanionError, Result};
use crate::types::{CompanionEvent, MachineInfo, SessionSummary, machines_of, projects_of};
use beep_mesh::{Key, Mesh, PeerClient};
use beep_proto::SessionId;
use beep_proto::node::{
    LinkRx, LinkTx,
    agent::{SessionsReply, Status},
    events::{HeldSessions, Topic, Value as EventValue},
    subscriptions::{self, Open as SubsOpen, Reply as SubsReply, Request as SubsRequest},
};
use iroh::EndpointId;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

/// Backoff before reopening a dropped per-node subscription while the node stays online.
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// Timeout waiting for a node's subscription handshake.
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
/// Idle read timeout waiting for a snapshot or heartbeat on an open subscription stream.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(35);

/// Asynchronous stream of push events from the Beep mesh.
pub struct EventStream {
    rx: mpsc::Receiver<CompanionEvent>,
    _task: AbortOnDropHandle<()>,
}

impl EventStream {
    /// Returns the next pushed event, or `None` when the mesh closes.
    pub async fn next(&mut self) -> Option<CompanionEvent> {
        self.rx.recv().await
    }
}

pub(crate) fn subscribe(mesh: Mesh, cancel: CancellationToken) -> EventStream {
    let (tx, rx) = mpsc::channel(256);
    let task = AbortOnDropHandle::new(tokio::spawn(run_events(mesh, cancel, tx)));
    EventStream { rx, _task: task }
}

/// Opens a `peer-subscriptions/1` stream watching `agents` on `peer`.
pub(crate) async fn open_agents_watch(
    mesh: &Mesh,
    peer: EndpointId,
    deltas: bool,
) -> Result<(LinkTx, LinkRx)> {
    let client = PeerClient::over(mesh.clone(), peer);
    let (mut tx, mut rx) = client.open(subscriptions::PROTOCOL).await?;
    let wants_compress = !rx.is_zstd();
    tx.send(&SubsOpen {
        compress: wants_compress,
    })
    .await
    .map_err(CompanionError::Other)?;

    match timeout(OPEN_TIMEOUT, rx.recv::<SubsReply>())
        .await
        .map_err(|_| CompanionError::Timeout("subscription open".into()))?
        .map_err(CompanionError::Other)?
    {
        Some(SubsReply::Ready) => {}
        Some(SubsReply::ReadyCompressed) => {
            tx.enable_zstd();
            rx.enable_zstd();
        }
        Some(SubsReply::Error { reason, .. }) => return Err(CompanionError::NodeRefused(reason)),
        other => {
            return Err(CompanionError::Other(anyhow::anyhow!(
                "unexpected subscription open reply: {other:?}"
            )));
        }
    }

    tx.send(&SubsRequest::Watch {
        id: 1,
        topic: Topic::new("agents"),
        queries: Vec::new(),
        deltas,
        query_deltas: false,
    })
    .await
    .map_err(CompanionError::Other)?;

    Ok((tx, rx))
}

struct Follower {
    _task: AbortOnDropHandle<()>,
    seen_sessions: Arc<Mutex<Vec<SessionId>>>,
}

async fn run_events(mesh: Mesh, cancel: CancellationToken, tx: mpsc::Sender<CompanionEvent>) {
    let mut updates = mesh.updates();
    let mut changes = mesh.changes();
    let mut known_machines = BTreeMap::<EndpointId, MachineInfo>::new();
    let mut known_projects = projects_of(&mesh);
    let mut followers = HashMap::<EndpointId, Follower>::new();

    sync_machines(&mesh, &tx, &mut known_machines, &mut followers).await;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tx.closed() => break,
            changed = updates.changed() => {
                if changed.is_err() {
                    break;
                }
                sync_machines(&mesh, &tx, &mut known_machines, &mut followers).await;
                let next_projects = projects_of(&mesh);
                if next_projects != known_projects {
                    known_projects = next_projects.clone();
                    if tx
                        .send(CompanionEvent::ProjectsChanged {
                            projects: next_projects,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
            change = changes.recv() => match change {
                Ok(Key::Project(_) | Key::Sync(_) | Key::MachineName(_)) => {
                    let next_projects = projects_of(&mesh);
                    if next_projects != known_projects {
                        known_projects = next_projects.clone();
                        if tx
                            .send(CompanionEvent::ProjectsChanged {
                                projects: next_projects,
                            })
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let next_projects = projects_of(&mesh);
                    if next_projects != known_projects {
                        known_projects = next_projects.clone();
                        if tx
                            .send(CompanionEvent::ProjectsChanged {
                                projects: next_projects,
                            })
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
        }
    }

    drop(followers);
}

async fn sync_machines(
    mesh: &Mesh,
    tx: &mpsc::Sender<CompanionEvent>,
    known: &mut BTreeMap<EndpointId, MachineInfo>,
    followers: &mut HashMap<EndpointId, Follower>,
) {
    let current = machines_of(mesh);
    let mut present = BTreeMap::<EndpointId, MachineInfo>::new();
    let mut active_hosts = BTreeMap::<EndpointId, MachineInfo>::new();

    for machine in current {
        present.insert(machine.id, machine.clone());
        let changed = known.get(&machine.id) != Some(&machine);
        if changed {
            known.insert(machine.id, machine.clone());
            if tx
                .send(CompanionEvent::MachineChanged {
                    machine: machine.clone(),
                })
                .await
                .is_err()
            {
                return;
            }
        }
        if machine.can_host && machine.online {
            active_hosts.insert(machine.id, machine);
        }
    }

    let removed_ids: Vec<EndpointId> = known
        .keys()
        .copied()
        .filter(|id| !present.contains_key(id))
        .collect();
    for id in removed_ids {
        known.remove(&id);
        if tx
            .send(CompanionEvent::MachineRemoved { machine_id: id })
            .await
            .is_err()
        {
            return;
        }
    }

    let dropped_hosts: Vec<EndpointId> = followers
        .keys()
        .copied()
        .filter(|id| !active_hosts.contains_key(id))
        .collect();
    for id in dropped_hosts {
        if let Some(follower) = followers.remove(&id) {
            let ids = follower
                .seen_sessions
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            for session_id in ids {
                if tx
                    .send(CompanionEvent::SessionRemoved {
                        machine_id: id,
                        session_id,
                    })
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    }

    for (id, host) in active_hosts {
        followers.entry(id).or_insert_with(|| {
            let seen_sessions = Arc::new(Mutex::new(Vec::new()));
            let task = AbortOnDropHandle::new(tokio::spawn(follow_node_sessions(
                mesh.clone(),
                host.id,
                seen_sessions.clone(),
                tx.clone(),
            )));
            Follower {
                _task: task,
                seen_sessions,
            }
        });
    }
}

async fn follow_node_sessions(
    mesh: Mesh,
    host_id: EndpointId,
    seen_sessions: Arc<Mutex<Vec<SessionId>>>,
    tx: mpsc::Sender<CompanionEvent>,
) {
    let mut previous = BTreeMap::<SessionId, SessionSummary>::new();
    let mut first_snapshot = true;

    loop {
        if tx.is_closed() {
            return;
        }

        match follow_once(
            &mesh,
            host_id,
            &seen_sessions,
            &tx,
            &mut previous,
            &mut first_snapshot,
        )
        .await
        {
            Ok(()) => return,
            Err(err) => {
                let name = mesh.name_of(host_id);
                tracing::debug!(machine = %name, "session subscription dropped: {err}");
                sleep(RETRY_DELAY).await;
            }
        }
    }
}

async fn follow_once(
    mesh: &Mesh,
    host_id: EndpointId,
    seen_sessions: &Arc<Mutex<Vec<SessionId>>>,
    tx: &mpsc::Sender<CompanionEvent>,
    previous: &mut BTreeMap<SessionId, SessionSummary>,
    first_snapshot: &mut bool,
) -> anyhow::Result<()> {
    let (_send, mut recv) = open_agents_watch(mesh, host_id, true).await?;
    let mut held = HeldSessions::default();

    loop {
        let Some(reply) = timeout(READ_TIMEOUT, recv.recv::<SubsReply>()).await?? else {
            anyhow::bail!("subscription stream closed");
        };

        let rows = match reply {
            SubsReply::Watching { .. }
            | SubsReply::Pong { .. }
            | SubsReply::Ready
            | SubsReply::ReadyCompressed => continue,
            SubsReply::Snapshot(snapshot) => {
                let Some(snapshot) = held.hear(*snapshot) else {
                    anyhow::bail!("missed session delta revision; reconnecting");
                };
                match snapshot.value {
                    EventValue::Sessions(reply) => match *reply {
                        SessionsReply::Sessions { sessions } => sessions,
                        SessionsReply::Error { message } => anyhow::bail!("{message}"),
                        _ => continue,
                    },
                    _ => continue,
                }
            }
            SubsReply::SnapshotError { reason, .. } | SubsReply::Error { reason, .. } => {
                anyhow::bail!("{reason}");
            }
        };

        let host_name = mesh.name_of(host_id);
        let next: BTreeMap<SessionId, SessionSummary> = rows
            .into_iter()
            .map(|info| {
                let summary = SessionSummary::from_info(host_id, host_name.clone(), info);
                (summary.id.clone(), summary)
            })
            .collect();

        {
            let mut seen = seen_sessions.lock().unwrap_or_else(PoisonError::into_inner);
            *seen = next.keys().cloned().collect();
        }

        if *first_snapshot {
            *first_snapshot = false;
            if tx
                .send(CompanionEvent::SessionsSnapshot {
                    machine_id: host_id,
                    machine_name: host_name,
                    sessions: next.values().cloned().collect(),
                })
                .await
                .is_err()
            {
                return Ok(());
            }
            for session in next.values() {
                if session.status == Status::Asking
                    && tx
                        .send(CompanionEvent::AlertWaiting {
                            session: session.clone(),
                        })
                        .await
                        .is_err()
                {
                    return Ok(());
                }
            }
            *previous = next;
            continue;
        }

        for (id, session) in &next {
            let prior = previous.get(id);
            let changed = prior.is_none_or(|old| old != session);

            if changed
                && tx
                    .send(CompanionEvent::SessionChanged {
                        session: session.clone(),
                    })
                    .await
                    .is_err()
            {
                return Ok(());
            }

            let became_asking = session.status == Status::Asking
                && prior.is_none_or(|old| {
                    old.status != Status::Asking
                        || old.question.as_ref().map(|q| q.id)
                            != session.question.as_ref().map(|q| q.id)
                });
            if became_asking
                && tx
                    .send(CompanionEvent::AlertWaiting {
                        session: session.clone(),
                    })
                    .await
                    .is_err()
            {
                return Ok(());
            }

            if is_session_settled(prior, session)
                && tx
                    .send(CompanionEvent::SessionSettled {
                        session: session.clone(),
                    })
                    .await
                    .is_err()
            {
                return Ok(());
            }
        }

        for id in previous.keys() {
            if !next.contains_key(id)
                && tx
                    .send(CompanionEvent::SessionRemoved {
                        machine_id: host_id,
                        session_id: id.clone(),
                    })
                    .await
                    .is_err()
            {
                return Ok(());
            }
        }

        *previous = next;
    }
}

fn is_session_settled(prior: Option<&SessionSummary>, session: &SessionSummary) -> bool {
    match session.status {
        Status::Ended => prior.is_none_or(|old| old.status != Status::Ended),
        Status::Idle => prior.is_none_or(|old| {
            matches!(
                old.status,
                Status::Starting | Status::Working | Status::Asking
            ) || (old.status == Status::Idle && session.turns > old.turns)
        }),
        _ => false,
    }
}

#[cfg(test)]
#[path = "tests/events.rs"]
mod tests;
