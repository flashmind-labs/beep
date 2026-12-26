//! The jobs queued for each machine, and what the desktop shows while they
//! wait.

use crate::disk::lock;
use beep_proto::{
    SessionId,
    node::{
        device::DeviceId,
        mcp_servers::{Harness as McpHarness, NativeServer},
    },
};
use iroh::EndpointId;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

/// Default fast window for interactive mutations before handing off to the node actor.
pub const FAST_JOB_WAIT: Duration = Duration::from_millis(250);
/// Default TTL for queued node jobs if a machine stays offline.
const DEFAULT_JOB_TTL: Duration = Duration::from_secs(600);
/// Shorter TTL for transient process signals.
const PROCESS_JOB_TTL: Duration = Duration::from_secs(60);
/// What the waiters of a job hear when sending it panicked.
pub(super) const JOB_FAILED: &str = "the job failed";
/// What a job's waiters hear when it was not delivered before its time ran out.
const NOT_SENT: &str = "the machine did not take it in time";

/// Outbound node-level mutation handled asynchronously by a machine's actor.
#[derive(Clone, Debug)]
pub enum JobKind {
    TerminalStop {
        id: uuid::Uuid,
        task: u32,
        pty: bool,
        command: String,
    },
    DeleteSession {
        agent: String,
        session: SessionId,
    },
    RelocateSession {
        agent: String,
        session: SessionId,
        folder: String,
    },
    StopProcess {
        session: SessionId,
        pid: u32,
    },
    DevicePower {
        id: DeviceId,
        boot: bool,
    },
    InstallAdapters,
    SetSearch {
        search: String,
    },
    ApplyMcpServer {
        harness: McpHarness,
        server: NativeServer,
    },
}

/// What runs in order on a machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Lane {
    Session(SessionId),
    TerminalStop(uuid::Uuid),
    StopProcess(SessionId, u32),
    DevicePower(DeviceId),
    InstallAdapters,
    SetSearch,
    ApplyMcpServer(String, String),
}

impl JobKind {
    fn same_target(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other) && self.lane() == other.lane()
    }

    /// The jobs of one lane run one after another; those of different lanes together. A
    /// session's delete and move share a lane, so they keep the order they were asked in.
    pub(super) fn lane(&self) -> Lane {
        match self {
            Self::DeleteSession { session, .. } | Self::RelocateSession { session, .. } => {
                Lane::Session(session.clone())
            }
            Self::TerminalStop { id, .. } => Lane::TerminalStop(*id),
            Self::StopProcess { session, pid } => Lane::StopProcess(session.clone(), *pid),
            Self::DevicePower { id, .. } => Lane::DevicePower(id.clone()),
            Self::InstallAdapters => Lane::InstallAdapters,
            Self::SetSearch { .. } => Lane::SetSearch,
            Self::ApplyMcpServer { harness, server } => {
                Lane::ApplyMcpServer(harness.as_ref().to_owned(), server.name.clone())
            }
        }
    }

    fn ttl(&self) -> Duration {
        match self {
            Self::StopProcess { .. } => PROCESS_JOB_TTL,
            _ => DEFAULT_JOB_TTL,
        }
    }
}

/// Whether a submitted node job settled during the fast window or stayed queued for retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobOutcome {
    Delivered,
    Queued,
}

type JobWaiter = oneshot::Sender<std::result::Result<(), String>>;

struct QueuedJob {
    id: u64,
    kind: JobKind,
    sending: bool,
    attempts: u32,
    deadline: Instant,
    waiters: Vec<JobWaiter>,
}

#[derive(Default)]
struct HeldOps {
    queues: HashMap<EndpointId, Vec<QueuedJob>>,
    /// The lanes a worker runs now.
    running: HashSet<(EndpointId, Lane)>,
    deleting: HashSet<(EndpointId, SessionId)>,
    relocating: HashMap<(EndpointId, SessionId), String>,
    closing_terminals: HashSet<uuid::Uuid>,
}

/// Per-machine outbound mutation actor: coalesces duplicate actions, gives healthy nodes a
/// fast completion window, and retries degraded or offline nodes in the background.
#[derive(Default)]
pub struct NodeOps {
    next_id: AtomicU64,
    held: Mutex<HeldOps>,
}

pub(super) enum JobFailure {
    Transport,
    Refused(String),
}

impl NodeOps {
    pub fn is_deleting_session(&self, machine_id: &str, session: &SessionId) -> bool {
        let Ok(machine) = machine_id.parse::<EndpointId>() else {
            return false;
        };
        self.is_deleting_session_on(machine, session)
    }

    pub fn is_deleting_session_on(&self, machine: EndpointId, session: &SessionId) -> bool {
        lock(&self.held)
            .deleting
            .contains(&(machine, session.clone()))
    }

    pub fn relocated_folder(&self, machine_id: &str, session: &SessionId) -> Option<String> {
        let machine = machine_id.parse::<EndpointId>().ok()?;
        lock(&self.held)
            .relocating
            .get(&(machine, session.clone()))
            .cloned()
    }

    pub fn is_closing_terminal(&self, id: uuid::Uuid) -> bool {
        lock(&self.held).closing_terminals.contains(&id)
    }

    /// Queues `kind`; true when its lane has no worker, which the caller starts.
    pub(super) fn push_job(
        &self,
        machine: EndpointId,
        kind: JobKind,
        waiter: Option<JobWaiter>,
    ) -> bool {
        let mut held = lock(&self.held);

        match &kind {
            JobKind::TerminalStop { id, .. } => {
                held.closing_terminals.insert(*id);
            }
            JobKind::DeleteSession { session, .. } => {
                held.deleting.insert((machine, session.clone()));
                held.relocating.remove(&(machine, session.clone()));
            }
            JobKind::RelocateSession {
                session, folder, ..
            } => {
                held.relocating
                    .insert((machine, session.clone()), folder.clone());
            }
            _ => {}
        }

        let lane = kind.lane();
        let deadline = Instant::now() + kind.ttl();
        let queue = held.queues.entry(machine).or_default();

        // A delete is idempotent: a second one while the first is sending shares its outcome
        // instead of asking for a session the node has already removed. Not when another job of
        // the session was queued after it: that job runs on the deleted session, as it was asked to.
        let joins_sending = matches!(kind, JobKind::DeleteSession { .. });
        let joined = queue.iter().position(|job| {
            job.kind.same_target(&kind)
                && (!job.sending || (joins_sending && !queue_after_has_lane(queue, job.id, &lane)))
        });

        if let Some(existing) = joined.map(|pos| &mut queue[pos]) {
            existing.kind = kind;
            existing.deadline = deadline;
            if let Some(waiter) = waiter {
                existing.waiters.push(waiter);
            }
        } else {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
            queue.push(QueuedJob {
                id,
                kind,
                sending: false,
                attempts: 0,
                deadline,
                waiters: waiter.into_iter().collect(),
            });
        }

        held.running.insert((machine, lane))
    }

    /// The next job of `lane` to send, and the jobs of it that waited in the queue past their
    /// time, which are settled as failed: their waiters hear of it and the caller tells the
    /// windows. With none left to send the lane has no worker.
    pub(super) fn next_due(
        &self,
        machine: EndpointId,
        lane: &Lane,
    ) -> (Option<(u64, JobKind, u32)>, Vec<JobKind>) {
        let mut held = lock(&self.held);
        let now = Instant::now();
        let mut expired = Vec::new();

        if let Some(queue) = held.queues.get_mut(&machine) {
            let mut kept = Vec::new();

            for job in std::mem::take(queue) {
                if job.kind.lane() == *lane && !job.sending && now >= job.deadline {
                    for waiter in job.waiters {
                        let _ = waiter.send(Err(NOT_SENT.to_owned()));
                    }
                    expired.push(job.kind);
                } else {
                    kept.push(job);
                }
            }

            *queue = kept;
        }

        for kind in &expired {
            clear_optimistic(&mut held, machine, kind);
        }

        if let Some(job) = held
            .queues
            .get_mut(&machine)
            .and_then(|queue| queue.iter_mut().find(|job| job.kind.lane() == *lane))
        {
            job.sending = true;
            return (Some((job.id, job.kind.clone(), job.attempts)), expired);
        }

        if held.queues.get(&machine).is_some_and(Vec::is_empty) {
            held.queues.remove(&machine);
        }

        held.running.remove(&(machine, lane.clone()));
        (None, expired)
    }

    pub(super) fn settle_job(
        &self,
        machine: EndpointId,
        id: u64,
        result: std::result::Result<(), JobFailure>,
    ) -> Option<(JobKind, std::result::Result<(), String>)> {
        let mut held = lock(&self.held);
        let queue = held.queues.get_mut(&machine)?;
        let pos = queue.iter().position(|job| job.id == id)?;

        match result {
            Ok(()) => {
                let job = queue.remove(pos);
                clear_optimistic(&mut held, machine, &job.kind);
                for waiter in job.waiters {
                    let _ = waiter.send(Ok(()));
                }
                Some((job.kind, Ok(())))
            }
            Err(JobFailure::Refused(why)) => {
                let job = queue.remove(pos);
                clear_optimistic(&mut held, machine, &job.kind);
                for waiter in job.waiters {
                    let _ = waiter.send(Err(why.clone()));
                }
                Some((job.kind, Err(why)))
            }
            Err(JobFailure::Transport) => {
                let job = &mut queue[pos];
                job.sending = false;
                job.attempts = job.attempts.saturating_add(1);
                // Releasing waiters lets `submit` return `Queued` immediately when offline.
                job.waiters.clear();
                if Instant::now() >= job.deadline {
                    let expired = queue.remove(pos);
                    clear_optimistic(&mut held, machine, &expired.kind);
                    return Some((expired.kind, Err(NOT_SENT.to_owned())));
                }
                None
            }
        }
    }
}

/// Whether a job of `lane` was queued after the job `id`.
fn queue_after_has_lane(queue: &[QueuedJob], id: u64, lane: &Lane) -> bool {
    queue
        .iter()
        .skip_while(|job| job.id != id)
        .skip(1)
        .any(|job| job.kind.lane() == *lane)
}

fn clear_optimistic(held: &mut HeldOps, machine: EndpointId, kind: &JobKind) {
    match kind {
        JobKind::TerminalStop { id, .. } => {
            held.closing_terminals.remove(id);
        }
        JobKind::DeleteSession { session, .. } => {
            held.deleting.remove(&(machine, session.clone()));
        }
        JobKind::RelocateSession { session, .. } => {
            held.relocating.remove(&(machine, session.clone()));
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/fleet_jobs.rs"]
mod tests;
