//! What coding agent sessions on this machine spent (`Spend`), read from the
//! agents' own logs, sessions started outside Beep included, for the caller's
//! `FollowUsage` stream.

use anyhow::Result;
use beep_proto::SessionId;
use beep_proto::node::usage::{SessionSpend, SpendCursor};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::{
        broadcast,
        broadcast::error::{RecvError, TryRecvError},
        watch,
    },
    task::spawn_blocking,
    time::{Instant, sleep_until},
};
use tokio_util::task::AbortOnDropHandle;

use crate::logs::spend::{
    Roots, databases,
    ledger::{Database, LogFile, Stamp},
    scan,
    store::{Store, Write},
};
pub(crate) use crate::logs::spend::{grok_session_cost, pi_session_cost};

use crate::{agents::limits::SPEND_GAP, events::Change, lock, logs::found::Agent, logs::unix_now};

/// How far back a caller that keeps nothing is told of: a month and a bit.
const RECENT_SECS: u64 = 35 * 24 * 3600;
/// The rest between passes while logs are left to read, for a session that
/// arrives meanwhile to be marked.
const MORE_GAP: Duration = Duration::from_millis(200);
/// The most sessions read from the store at once.
const BATCH: usize = 64;

/// Tells the scan the agents' logs changed: the rings of the agents' event
/// hub, while the file watcher behind them runs.
pub(crate) struct LogChanges {
    rings: broadcast::Receiver<Change>,
    _watching: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

impl LogChanges {
    /// Follows `rings`, keeping `watching` (the watcher that makes them) alive.
    pub(crate) fn new(
        rings: broadcast::Receiver<Change>,
        watching: Option<Arc<dyn std::any::Any + Send + Sync>>,
    ) -> Self {
        Self {
            rings,
            _watching: watching,
        }
    }

    /// Returns once a log changed since the last call; rings missed count.
    async fn changed(&mut self) {
        loop {
            match self.rings.recv().await {
                Ok(change) if change.topic.name() != "agent" && change.topic.name() != "*" => {}
                Ok(_) | Err(RecvError::Lagged(_)) => return,
                // The hub lives as long as the node.
                Err(RecvError::Closed) => std::future::pending::<()>().await,
            }
        }
    }

    /// Forgets the rings so far: a read that starts now covers them.
    fn settle(&mut self) {
        while !matches!(
            self.rings.try_recv(),
            Err(TryRecvError::Empty | TryRecvError::Closed)
        ) {}
    }
}

/// The logs and the record of what was spent.
#[derive(Default)]
pub(crate) struct Spend {
    roots: Roots,
    /// The record's file; in memory when `None`.
    path: Option<PathBuf>,
    /// The JSON ledger a new record takes in.
    old_ledger: Option<PathBuf>,
    /// Opened at first use. Held for one query or transaction at a time, so
    /// streams read while a pass reads the logs.
    store: Mutex<Option<Store>>,
    /// Held by a pass and by `mark_counted`, which both save what they read
    /// of a source. Both run on the blocking pool.
    saving: Mutex<()>,
    /// The record's latest revision, for every stream that follows.
    revision: watch::Sender<u64>,
    /// The task that reads the logs, while some stream holds it; the last
    /// follower to drop it ends the task. Held only to join or start one.
    scan: Mutex<Weak<AbortOnDropHandle<()>>>,
}

impl Spend {
    /// The logs on this machine, the record in the node's folder.
    pub(crate) fn locate(node_dir: Option<&Path>) -> Self {
        Self {
            roots: Roots::locate(),
            path: node_dir.map(|dir| dir.join("spend.sqlite")),
            old_ledger: node_dir
                .and(dirs::cache_dir())
                .map(|dir| dir.join("beep-node").join("agent-spend.json")),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn at(roots: Roots, path: PathBuf, old_ledger: PathBuf) -> Self {
        Self {
            roots,
            path: Some(path),
            old_ledger: Some(old_ledger),
            ..Self::default()
        }
    }

    /// Follows what sessions spent. One task reads the logs when `logs` says
    /// they changed, at most every `SPEND_GAP` once all were read, for all followers while any
    /// holds the returned task; the revision rises as sessions change.
    pub(crate) fn follow(
        self: &Arc<Self>,
        logs: LogChanges,
    ) -> (Arc<AbortOnDropHandle<()>>, watch::Receiver<u64>) {
        let mut running = lock(&self.scan);
        let scan = running.upgrade().unwrap_or_else(|| {
            let scan = Arc::new(AbortOnDropHandle::new(tokio::spawn(
                self.clone().scan_on(logs),
            )));
            *running = Arc::downgrade(&scan);
            scan
        });

        (scan, self.revision.subscribe())
    }

    /// Reads the logs once, then whenever they change or some are still
    /// unread. A pass runs on the blocking pool: dropped with the task, it
    /// still finishes and saves what it read.
    async fn scan_on(self: Arc<Self>, mut logs: LogChanges) {
        let mut next = Instant::now();
        let mut warned = false;

        loop {
            sleep_until(next).await;
            logs.settle();
            next = Instant::now() + SPEND_GAP;
            let spend = self.clone();
            let mut more = false;

            match spawn_blocking(move || spend.pass()).await {
                Ok(Ok(pass)) => {
                    more = pass.more;

                    if pass.truncated && !warned {
                        log::warn!("too many agent logs; some are not counted");
                        warned = true;
                    }
                }
                Ok(Err(e)) => log::warn!("agent usage not saved; error={e:#}"),
                Err(e) => log::warn!("reading the agents' logs failed: {e}"),
            }

            if more {
                next = Instant::now() + MORE_GAP;
            } else {
                logs.changed().await;
            }
        }
    }

    /// Reads what changed in the logs into the record. Blocking: run it with
    /// `spawn_blocking`.
    pub(crate) fn pass(&self) -> Result<scan::Pass> {
        let _saving = lock(&self.saving);
        let sources = self.with_store(|store| store.sources())?;
        let (writes, pass) = scan::pass(sources, &self.roots);
        self.save(&writes)?;
        Ok(pass)
    }

    /// The next sessions changed after `after`, each whole with its place in
    /// the record, the oldest change first. All of them when `after` is of
    /// another record. With `recent`, only those that spent lately. Blocking.
    pub(crate) fn reports(
        &self,
        after: Option<&SpendCursor>,
        recent: bool,
    ) -> Result<Vec<(SpendCursor, SessionSpend)>> {
        let since = recent.then(|| unix_now().saturating_sub(RECENT_SECS));
        self.with_store(|store| {
            let epoch = store.epoch().to_owned();
            // One past the end is of this record before its file was put back
            // from a copy.
            let newest = store.revision()?;
            let after = after
                .filter(|cursor| cursor.epoch == epoch && cursor.revision <= newest)
                .map_or(0, |cursor| cursor.revision);
            let reports = store.reports(after, since, BATCH)?;
            Ok(reports
                .into_iter()
                .map(|(revision, report)| {
                    let epoch = epoch.clone();
                    (SpendCursor { epoch, revision }, report)
                })
                .collect())
        })
    }

    fn with_store<T>(&self, work: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let mut guard = lock(&self.store);
        let store = match &mut *guard {
            Some(store) => store,
            none => {
                let store = Store::open(self.path.as_deref(), self.old_ledger.as_deref())?;
                self.publish(store.revision()?);
                none.insert(store)
            }
        };
        work(store)
    }

    fn save(&self, writes: &[Write]) -> Result<()> {
        if writes.is_empty() {
            return Ok(());
        }

        let revision = self.with_store(|store| store.apply(writes))?;
        self.publish(revision);
        Ok(())
    }

    /// Wakes the streams when the record's revision rose.
    fn publish(&self, revision: u64) {
        self.revision.send_if_modified(|known| {
            let rose = revision > *known;
            *known = (*known).max(revision);
            rose
        });
    }

    /// Notes that what the log at `path` holds now was spent elsewhere: a
    /// session moved here with its transcript, and the machine it ran on
    /// already counted it. Only what is appended from here on counts.
    pub(crate) fn mark_counted(
        &self,
        agent: Agent,
        session: &SessionId,
        path: &Path,
    ) -> Result<()> {
        let stamp = Stamp::of(path)?;
        let _saving = lock(&self.saving);
        let state = self.with_store(|store| store.state(path))?;

        if agent == Agent::Flsh {
            // flsh keeps totals, not a log: what they say now is held back.
            let counted = databases::flsh_counted(path)?;
            let mut database: Database = parsed(state)?;
            database.agent = Some(agent);
            database.stamp = stamp;
            database.counted = counted;
            // What it spent here before is kept beside what it spends now.
            database.earlier = self.with_store(|store| store.parts(path))?;
            return self.save(&[Write::Database {
                path: path.to_owned(),
                agent,
                database,
                parts: BTreeMap::new(),
            }]);
        }
        if agent == Agent::Grok {
            // A move brings no `usage.json`: what Grok records here from now
            // on is added to what it spent here before.
            let usage = path.with_file_name(crate::logs::found::grok::USAGE);
            let mut database: Database = parsed(self.with_store(|store| store.state(&usage))?)?;
            database.agent = Some(agent);
            database.stamp = Stamp::default();
            database.earlier = self.with_store(|store| store.parts(&usage))?;
            return self.save(&[Write::Database {
                path: usage,
                agent,
                database,
                parts: BTreeMap::new(),
            }]);
        }
        if agent == Agent::Agy {
            // A database is read whole: what it holds now is left out of
            // every read, and the next pass reads it.
            let skipped = crate::logs::spend::agy::requests(path)?;
            let mut database: Database = parsed(state)?;
            database.agent = Some(agent);
            database.stamp = Stamp::default();
            // What it spent here before is kept; its requests from here on
            // are read again after the ones counted.
            database.earlier = self.with_store(|store| store.parts(path))?;
            database.skipped = skipped;
            return self.save(&[Write::Database {
                path: path.to_owned(),
                agent,
                database,
                parts: BTreeMap::new(),
            }]);
        }
        // What the header says (the folder, the provider, the model) is
        // read from the log, so later requests are billed and filed as the
        // log's own would be.
        let header = scan::header_of(agent, path, &self.roots.accounts)?;
        // A session that came back here keeps what it spent here before: its
        // log is read on from its new end, not started over.
        let mut log: LogFile = parsed(state)?;
        log.agent = Some(agent);
        log.stamp = stamp;
        log.read = stamp.len;
        log.session = Some(session.to_owned());
        log.cwd = header.cwd.or(log.cwd.take());
        log.model = header.model.or(log.model.take());
        log.provider = header.provider.or(log.provider.take());
        log.total = header.total;
        log.recent = header.recent;
        log.arrived = true;

        self.save(&[Write::Log {
            path: path.to_owned(),
            agent,
            log,
            rewritten: false,
        }])
    }
}

/// A source's saved state, empty for one not read before.
fn parsed<T: serde::de::DeserializeOwned + Default>(state: Option<String>) -> Result<T> {
    Ok(state
        .map(|state| serde_json::from_str(&state))
        .transpose()?
        .unwrap_or_default())
}

#[cfg(test)]
#[path = "../../tests/agents_spend.rs"]
mod tests;
