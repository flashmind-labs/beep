//! Deleting an ended session: the agent's own files and the node's record.

use super::{
    listings::Listings,
    reopen::Reopen,
    routines::Routines,
    search::Opener,
    session::{Command, Session, ended_for_good},
    sessions::{self, Sessions},
    timeline::TimelineLog,
};
use crate::logs::found::Agent;
use crate::occupancy::Occupancy;
use crate::text::valid_id;
use anyhow::{Context, Result, bail, ensure};
use beep_proto::SessionId;
use beep_proto::node::agent::Status;
use beep_proto::watched;
use futures::{StreamExt, stream::FuturesUnordered};
use std::sync::{Arc, Mutex};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender},
    task::spawn_blocking,
};

/// A background child that closed for good.
pub(super) struct Closed {
    agent: String,
    pub(super) id: SessionId,
}

/// Deletes ended sessions, the agent's files and the node's record of them,
/// and the background children that closed for good.
pub(crate) struct Delete {
    /// Where closed background children report.
    pub(super) closed_tx: UnboundedSender<Closed>,
    /// The end that deletes them, taken once by the upkeep.
    pub(super) closed_rx: Mutex<Option<UnboundedReceiver<Closed>>>,
    pub(super) sessions: Arc<Sessions>,
    pub(super) reopen: Arc<Reopen>,
    pub(super) listings: Arc<Listings>,
    pub(super) occupancy: Occupancy,
    pub(super) search: Arc<Opener>,
    pub(super) timeline: Arc<TimelineLog>,
    pub(super) routines: Arc<Routines>,
}

impl Delete {
    /// The receiver of the closed background children, for the one task that
    /// deletes them; `None` once taken.
    pub(super) fn take_closed(&self) -> Option<UnboundedReceiver<Closed>> {
        crate::lock(&self.closed_rx).take()
    }

    /// Deletes a background child that closed for good, all those that did
    /// together. One that cannot be deleted is still dropped from the node's
    /// sessions.
    pub(super) async fn delete_closed_background(&self, mut closed: UnboundedReceiver<Closed>) {
        let mut deleting = FuturesUnordered::new();

        loop {
            tokio::select! {
                Some(Closed { agent, id }) = closed.recv() => deleting.push(async move {
                    if let Err(e) = self.delete_session(&agent, &id).await {
                        log::warn!("background child {id} was not deleted: {e:#}");
                        self.sessions.remove(std::slice::from_ref(&id));
                    }
                }),
                Some(()) = deleting.next() => crate::events::open_changed(),
                else => return,
            }
        }
    }

    /// Has `session`, a background child, say when it closes for good.
    pub(super) fn tidy_when_closed(&self, session: &Session) {
        let (closed, mut live) = (self.closed_tx.clone(), session.live.clone());
        let (agent, id) = (session.agent.clone(), session.id.clone());
        let task = tokio::spawn(async move {
            if watched::wait_for(&mut live, ended_for_good).await.is_ok() {
                let _ = closed.send(Closed { agent, id });
            }
        });
        session.keep(task);
    }

    /// Deletes session `id` of the harness `agent`, the agent's own id or
    /// this node's. It refuses one that runs here, ends the process that has it open,
    /// and the harnesses that keep sessions in a database. The agent's
    /// files go first, then the node's record of it, so a failure leaves
    /// the session listed. What it spent stays in the spend totals.
    pub(super) async fn delete_session(&self, agent: &str, id: &SessionId) -> Result<()> {
        let store = self.sessions.store_of(id);
        let _store = store.lock().await;
        let which = agent
            .parse::<Agent>()
            .ok()
            .with_context(|| format!("this node has no agent {agent}"))?;
        if matches!(which, Agent::Flsh | Agent::OpenCode | Agent::Agy) {
            bail!("{agent} keeps its sessions in a database, which Beep does not edit");
        }

        ensure!(valid_id(id.as_ref()), "{id:?} is not a session id");
        let agent_id = match sessions::find_session(&self.sessions.read(), id) {
            Some(ours) => {
                ensure!(ours.agent == agent, "session {id} runs {}", ours.agent);
                watched::read(&ours.live, |live| live.agent_session.clone())
            }
            None => Some(id.clone()),
        };

        if let Some(agent_id) = &agent_id {
            ensure!(
                valid_id(agent_id.as_ref()),
                "{agent_id:?} is not a session id"
            );
        }

        let records: Vec<(SessionId, bool)> = self
            .sessions
            .read()
            .iter()
            .filter(|(key, session)| {
                session.agent == agent
                    && (*key == id
                        || agent_id.is_some()
                            && watched::read(&session.live, |live| live.agent_session == agent_id))
            })
            .map(|(key, session)| {
                let ended = watched::read(&session.live, |live| live.status() == Status::Ended);
                (key.clone(), ended)
            })
            .collect();
        ensure!(
            records.iter().all(|(_, ended)| *ended),
            "session {id} still runs here; close it first"
        );
        let removed = match &agent_id {
            Some(agent_id) => {
                self.delete_files(which, agent_id, !records.is_empty())
                    .await?
            }
            None => false,
        };
        ensure!(
            removed || !records.is_empty(),
            "there is no {agent} session {id} on this machine"
        );
        // A read of the stores that began before the delete still lists it.
        self.occupancy.forget_reading();
        // Children in other projects outlive this one, with what they started.
        let moved = self.reopen.orphan(agent_id.as_ref().unwrap_or(id));
        for (child, link) in &moved {
            let Some(live) = sessions::find_session(&self.sessions.read(), child) else {
                continue;
            };
            let mut ordered = live.order(Command::SetParent(None)).await;
            if let (Ok(()), Some(link)) = (&ordered, link) {
                ordered = live.order(Command::SetParent(Some(link.clone()))).await;
            }

            let Err(error) = ordered else {
                continue;
            };
            // An ended one takes no order: its kept note says where it is now.
            if watched::read(&live.live, |live| live.status()) == Status::Ended {
                self.sessions.remove(std::slice::from_ref(&live.id));
            } else {
                log::warn!("session {child} kept its deleted root: {error}");
            }
        }
        // Last, so no note written meanwhile puts an old link back.
        self.reopen.keep_moved(&moved);
        let attachment_agent = agent.to_owned();
        let attachment_id = agent_id.unwrap_or_else(|| id.clone());
        let indexed = attachment_id.clone();
        self.reopen.forget_saved(&indexed);
        spawn_blocking(move || super::uploads::remove(&attachment_agent, &attachment_id)).await??;

        self.sessions.remove(
            &records
                .iter()
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>(),
        );
        // The restart note is written again without it.
        crate::events::open_changed();
        self.routines.forget(&indexed);

        for (key, _) in &records {
            self.timeline.delete_session(key, &moved);
        }
        self.timeline.delete_session(&indexed, &moved);

        if let Some(index) = self.search.get() {
            for (key, _) in records.into_iter().filter(|(key, _)| *key != indexed) {
                index.forget(key).await;
            }
            index.forget(indexed).await;
        }

        Ok(())
    }

    /// Checks that no process has `agent`'s files of its session `id` open.
    /// `ours` says this node ran the session and it ended, so a recent write
    /// is not a sign of life.
    pub(super) async fn check_closed_files(
        &self,
        agent: Agent,
        id: &SessionId,
        ours: bool,
    ) -> Result<()> {
        let mut owned = self.sessions.owned();
        owned.remove(id);
        let mut found = self.listings.find_external(agent, id, owned).await?;

        if let Some(found) = &mut found {
            // Deleting cannot be undone: for Claude Code a recent write still
            // counts, in case a process Beep cannot see is writing it.
            if agent != Agent::Claude {
                found.presence = self.occupancy.presence_of(agent, found).await;
            }

            let live = found.pid.is_some() || (found.presence.is_live() && !ours);

            if live {
                bail!(
                    "session {id} is open in a terminal or IDE (it is {}). \
                     Exit it there, then delete it.",
                    found.presence
                );
            }
        }

        Ok(())
    }

    /// Ends the process that has the session's files open, so the delete
    /// that follows finds them closed. Nothing happens for a session no
    /// process is known to hold.
    async fn end_holder(&self, agent: Agent, id: &SessionId) -> Result<()> {
        let mut owned = self.sessions.owned();
        owned.remove(id);

        if let Some(pid) = self
            .listings
            .find_external(agent, id, owned)
            .await?
            .and_then(|found| found.pid)
        {
            end_process(pid).await?;
        }

        Ok(())
    }

    async fn delete_files(&self, agent: Agent, id: &SessionId, ours: bool) -> Result<bool> {
        self.end_holder(agent, id).await?;
        self.check_closed_files(agent, id, ours).await?;

        match agent {
            Agent::Claude => self.listings.external().delete(id).await,
            other => {
                let stores = self.listings.stores().clone();
                let id = id.clone();
                spawn_blocking(move || stores.delete(other, &id)).await?
            }
        }
    }
}

/// Asks process `pid` to exit and waits for it; kills it when it does not.
#[cfg(unix)]
async fn end_process(pid: u32) -> Result<()> {
    use crate::events::exits::Exit;
    use rustix::process::{Pid, Signal, kill_process};
    use std::time::Duration;
    use tokio::time::timeout;

    /// How long a process gets to exit after being asked to.
    const EXIT_WAIT: Duration = Duration::from_secs(5);

    let target = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .with_context(|| format!("{pid} is not a process id"))?;
    // Watched before the signal, so its exit cannot come first.
    let exit = Exit::watch(pid)?;

    if kill_process(target, Signal::TERM).is_err() {
        return Ok(());
    }

    if timeout(EXIT_WAIT, exit.wait()).await.is_err() {
        let _ = kill_process(target, Signal::KILL);
        let _ = timeout(EXIT_WAIT, exit.wait()).await;
    }

    Ok(())
}

/// Ends process `pid` and its children with `taskkill`.
#[cfg(windows)]
async fn end_process(pid: u32) -> Result<()> {
    let status = tokio::process::Command::from(crate::process::background_command("taskkill"))
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .status()
        .await
        .context("could not run taskkill")?;
    ensure!(status.success(), "could not end process {pid}");

    Ok(())
}

#[cfg(all(test, unix))]
#[path = "../tests/agents_delete.rs"]
mod tests;
