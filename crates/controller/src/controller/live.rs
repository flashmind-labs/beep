//! Keeps sessions current without polling. Each online machine pushes its session list on one
//! stream, and the conversation on screen follows a stream of its own.

use super::inner::{
    Following, HISTORY_PAGE, Inner, LiveCore, MACHINE_READ_LIMIT, MAX_TRANSCRIPT_ENTRIES,
    PENDING_ID, RawMachineSession, apply_machine_session_rows, build_machine_session_rows,
    fetch_machine_sessions, folders_on, merge_sessions, session_info_is_running,
    set_open_load_failed,
};
use crate::{
    approvals::PendingQuestion,
    events::AppEvent,
    state::{ChatEntry, ChatEntryKind, SessionRow, TodoItem, TranscriptLoad},
    status::RowStatus,
    transcript, worktree,
};
use anyhow::{Context, Result, anyhow, bail};
use beep_mesh::{
    PeerClient, RETRY,
    machine::{
        Host, beep_view, entries_for, external_session,
        listing::{HistoryPage, outside_requests, outside_rows, project_history_page},
        sessions::{self, TranscriptPage},
    },
};
use beep_proto::{
    AgentSlug, MachineSession, SessionId,
    node::{
        agent::{
            Entry, EntryKind, EntryPatch, ExternalSession, FOLLOW_READERS_FULL, FollowSession,
            HistoryCursor, SESSION_FOLLOW_PROTOCOL, SessionCursor, SessionInfo, SessionPatch,
            SessionSource, SessionUpdate, SessionsReply, Status,
        },
        events::{HeldSessions, Query, Read, Topic, Value},
        subscriptions::{Reply, Request},
    },
    watched,
};
use iroh::EndpointId;
use std::{
    collections::{BTreeMap, HashSet},
    future::{Future, pending},
    pin::{Pin, pin},
    sync::{Arc, PoisonError},
    time::Duration,
};
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{Instant, sleep, sleep_until, timeout},
};

/// The node sends a heartbeat every 15 s, so a stream this quiet is dead.
const SILENT_AFTER: Duration = Duration::from_secs(35);
/// The shortest time between two redraws of the session lists.
const LIST_PACE: Duration = Duration::from_millis(250);
/// The shortest time between two redraws of a streaming conversation.
const CHAT_PACE: Duration = Duration::from_millis(80);
/// The shortest time between two reads of the diff while files keep changing.
const DIFF_PACE: Duration = Duration::from_secs(2);
/// How long after a machine took an order its push has shown what came of it.
const ORDER_SETTLED: Duration = Duration::from_millis(400);
/// How often a project history that cannot be read is asked for before the list goes on without.
const HISTORY_TRIES: u32 = 3;

type Reading<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// The answer of a read that may not be running.
async fn answer<T>(reading: &mut Option<Reading<T>>) -> T {
    match reading {
        Some(reading) => reading.await,
        None => pending().await,
    }
}

async fn at(due: Option<Instant>) {
    match due {
        Some(due) => sleep_until(due).await,
        None => pending().await,
    }
}

/// What one machine last said about its sessions.
#[derive(Default)]
struct MachineLists {
    held: HeldSessions,
    owned: Option<Vec<SessionInfo>>,
    /// Sessions started outside Beep, by the id of the query that lists them.
    outside: BTreeMap<u64, Vec<ExternalSession>>,
    /// The past sessions known so far.
    history: Vec<MachineSession>,
    /// The past sessions of the pages read since the history was last read from the start.
    history_pages: Vec<MachineSession>,
    history_read: bool,
    /// Reads of the history that failed since one did not.
    history_missed: u32,
    /// The project history has to be read again from its newest page.
    history_due: bool,
    /// The page that follows the last one read.
    history_older: Option<HistoryCursor>,
}

impl MachineLists {
    fn queries() -> Vec<Query> {
        (1..)
            .zip(outside_requests())
            .map(|(id, request)| Query {
                id,
                topic: Topic::new("agents"),
                read: Read::Sessions(Box::new(request)),
            })
            .collect()
    }

    /// Takes in one message; whether the lists changed.
    fn hear(&mut self, reply: Reply) -> Result<bool> {
        let snapshot = match reply {
            Reply::Snapshot(snapshot) => self
                .held
                .hear(*snapshot)
                .context("missed a change of the session list")?,
            Reply::SnapshotError {
                query: Some(query), ..
            } => return Ok(self.unscanned(query)),
            Reply::SnapshotError { reason, .. } | Reply::Error { reason, .. } => bail!(reason),
            Reply::Ready | Reply::ReadyCompressed | Reply::Watching { .. } | Reply::Pong { .. } => {
                return Ok(false);
            }
        };
        let Value::Sessions(reply) = snapshot.value else {
            return Ok(false);
        };

        match (snapshot.query, *reply) {
            (None, SessionsReply::Sessions { sessions }) => {
                // A closed session moves to the project's history.
                self.history_due |= self.owned.as_ref().is_some_and(|before| {
                    before
                        .iter()
                        .any(|old| !sessions.iter().any(|new| new.id == old.id))
                });
                self.owned = Some(sessions);
            }
            (Some(query), SessionsReply::External { sessions }) => {
                // The history read says how a session did then: one that stopped since is told
                // apart only by reading it again.
                self.history_due |= self.outside.get(&query).is_some_and(|before| {
                    before.iter().any(|old| {
                        !sessions
                            .iter()
                            .any(|new| new.id == old.id && new.presence == old.presence)
                    })
                });
                self.outside.insert(query, sessions);
            }
            (Some(query), SessionsReply::Error { .. }) => return Ok(self.unscanned(query)),
            (None, SessionsReply::Error { message }) => bail!(message),
            _ => return Ok(false),
        }

        Ok(true)
    }

    /// The node cannot scan one agent. Its other sessions still count.
    fn unscanned(&mut self, query: u64) -> bool {
        self.outside.entry(query).or_default();
        true
    }

    /// The page of the project history to read now: `None` when there is none, and `Some(None)`
    /// for the newest one.
    fn history_ask(&mut self) -> Option<Option<HistoryCursor>> {
        if let Some(older) = self.history_older.take() {
            return Some(Some(older));
        }

        std::mem::take(&mut self.history_due).then_some(None)
    }

    /// Takes in the page of the project history older than `before`; whether to ask for it again.
    /// Each page shows at once: a machine with a long history takes too long to read whole.
    fn hear_history(&mut self, before: Option<&HistoryCursor>, page: Option<HistoryPage>) -> bool {
        let Some(page) = page else {
            self.history_missed += 1;
            // A failed read cannot say that a past session is gone.
            self.history_read |= self.history_missed >= HISTORY_TRIES;

            return self.history_missed < HISTORY_TRIES;
        };

        self.history_missed = 0;
        if before.is_none() {
            self.history_pages.clear();
        }
        self.history_pages.extend(page.rows);
        self.history_older = page.next;

        if self.history_older.is_none() {
            self.history = std::mem::take(&mut self.history_pages);
            self.history_read = true;
        } else {
            // What the pages still to come hold is not gone.
            let read: HashSet<_> = self.history_pages.iter().map(history_key).collect();
            self.history
                .retain(|session| !read.contains(&history_key(session)));
            self.history.extend(self.history_pages.iter().cloned());
        }

        false
    }

    /// Whether every list has answered once, so a session in none of them is gone.
    fn complete(&self) -> bool {
        self.owned.is_some() && self.history_read && self.outside.len() >= Self::queries().len()
    }

    fn collected(&self, host: &Host) -> Option<Vec<RawMachineSession>> {
        let owned = self.owned.clone()?;
        let outside = outside_rows(host, self.outside.values().flatten().cloned().collect());

        Some(merge_sessions(host, owned, outside, self.history.clone()))
    }
}

fn history_key(session: &MachineSession) -> (String, SessionId) {
    (session.agent.clone(), session.id.clone())
}

/// Keeps the sessions of `machine` as the machine pushes them, for as long as it is online.
pub(super) async fn follow_sessions(inner: Arc<Inner>, core: Arc<LiveCore>, machine: EndpointId) {
    let mut listed = false;
    let mut relist = core.relist.subscribe();
    let mut ordered = core.ordered.subscribe();

    loop {
        if let Err(error) = watch_sessions(&inner, &core, machine, &mut listed).await {
            tracing::debug!(
                "session list stream of {} ended: {error:#}",
                machine.fmt_short()
            );
        }

        // A machine that cannot push its list is read once, and again after an order.
        if !listed {
            let folders = folders_on(&inner, machine);
            if let Some(collected) = fetch_machine_sessions(&core, machine, folders).await {
                publish_sessions(&inner, &core, machine, collected, true);
                listed = true;
            }
        }

        tokio::select! {
            () = sleep(RETRY) => {}
            _ = relist.changed() => listed = false,
            _ = ordered.changed() => listed = false,
        }
    }
}

/// Follows `topic` of `machine`, again after each break or refusal, until `take` says nothing
/// wants it.
pub(super) async fn follow_topic(
    core: &LiveCore,
    machine: EndpointId,
    topic: &str,
    mut take: impl FnMut(Value) -> bool,
) {
    loop {
        match watch_topic(core, machine, topic, &mut take).await {
            Ok(()) => return,
            Err(error) => {
                tracing::debug!("{topic} stream of {} ended: {error:#}", machine.fmt_short())
            }
        }
        sleep(RETRY).await;
    }
}

async fn watch_topic(
    core: &LiveCore,
    machine: EndpointId,
    topic: &str,
    take: &mut impl FnMut(Value) -> bool,
) -> Result<()> {
    let client = core.machines.client(machine).await?;
    let (mut tx, mut rx) = client.open_subscriptions().await?;
    tx.send(&Request::Watch {
        id: 1,
        topic: Topic::new(topic),
        queries: Vec::new(),
        deltas: false,
        query_deltas: false,
    })
    .await?;

    loop {
        let reply = timeout(SILENT_AFTER, rx.recv::<Reply>())
            .await
            .context("the machine stopped answering")??
            .context("the machine closed the stream")?;
        match reply {
            Reply::Snapshot(snapshot) => {
                if !take(snapshot.value) {
                    return Ok(());
                }
            }
            Reply::Error { reason, .. } => bail!(reason),
            // One read can fail; the stream stays and the next change is read again.
            Reply::SnapshotError { .. }
            | Reply::Ready
            | Reply::ReadyCompressed
            | Reply::Watching { .. }
            | Reply::Pong { .. } => {}
        }
    }
}

async fn watch_sessions(
    inner: &Arc<Inner>,
    core: &Arc<LiveCore>,
    machine: EndpointId,
    listed: &mut bool,
) -> Result<()> {
    let client = core.machines.client(machine).await?;
    let (mut tx, mut rx) = client.open_subscriptions().await?;
    tx.send(&Request::Watch {
        id: 1,
        topic: Topic::new("agents"),
        queries: MachineLists::queries(),
        deltas: true,
        query_deltas: true,
    })
    .await?;

    let host = core.host_of(machine);
    let mut relist = core.relist.subscribe();
    let mut ordered = core.ordered.subscribe();
    let mut settled: Option<Instant> = None;
    let mut history_again: Option<(Instant, Option<HistoryCursor>)> = None;
    let mut lists = MachineLists {
        history_due: true,
        ..MachineLists::default()
    };
    let mut history: Option<Reading<(Option<HistoryCursor>, Option<HistoryPage>)>> = None;
    let mut shown: Option<Instant> = None;
    let mut due: Option<Instant> = None;
    let mut silent = pin!(sleep(SILENT_AFTER));

    loop {
        if history.is_none()
            && let Some(before) = lists.history_ask()
        {
            history = Some(read_history(
                client.clone(),
                host.clone(),
                folders_on(inner, machine),
                before,
            ));
        }

        let changed = tokio::select! {
            () = silent.as_mut() => bail!("the machine stopped answering"),
            reply = rx.recv::<Reply>() => {
                silent.as_mut().reset(Instant::now() + SILENT_AFTER);
                lists.hear(reply?.context("the machine closed the stream")?)?
            }
            (before, page) = answer(&mut history) => {
                history = None;
                history_again = lists
                    .hear_history(before.as_ref(), page)
                    .then(|| (Instant::now() + RETRY, before));
                true
            }
            () = at(history_again.as_ref().map(|(when, _)| *when)) => {
                match history_again.take() {
                    Some((_, Some(before))) => lists.history_older = Some(before),
                    _ => lists.history_due = true,
                }
                false
            }
            _ = ordered.changed() => {
                settled = Some(Instant::now() + ORDER_SETTLED);
                false
            }
            () = at(settled) => {
                settled = None;
                true
            }
            _ = relist.changed() => {
                lists.history_due = true;
                true
            }
            () = at(due) => {
                due = None;
                shown = Some(Instant::now());
                if let Some(collected) = lists.collected(&host) {
                    publish_sessions(inner, core, machine, collected, lists.complete());
                    *listed = true;
                }
                false
            }
        };

        if changed && due.is_none() {
            let now = Instant::now();
            due = Some(shown.map_or(now, |shown| now.max(shown + LIST_PACE)));
        }
    }
}

/// Reads the page of past sessions older than `before`, and gives `before` back with it.
fn read_history(
    client: PeerClient,
    host: Host,
    folders: Vec<String>,
    before: Option<HistoryCursor>,
) -> Reading<(Option<HistoryCursor>, Option<HistoryPage>)> {
    Box::pin(async move {
        if folders.is_empty() {
            let none = HistoryPage {
                rows: Vec::new(),
                next: None,
            };
            return (before, Some(none));
        }

        let read = project_history_page(&client, &host, folders, HISTORY_PAGE, before.clone());
        let page = timeout(MACHINE_READ_LIMIT, read).await.ok().flatten();

        (before, page)
    })
}

fn publish_sessions(
    inner: &Arc<Inner>,
    core: &LiveCore,
    machine: EndpointId,
    collected: Vec<RawMachineSession>,
    complete: bool,
) {
    let (projects, places) = {
        let snap = inner.read_snapshot();
        (snap.projects.clone(), snap.project_places.clone())
    };
    let now_ms = transcript::now_epoch_ms();
    let mut batch = build_machine_session_rows(&core.mesh, collected, &projects, &places, now_ms);
    for row in &mut batch.rows {
        core.show_sending(row);
    }
    batch
        .questions
        .retain(|(machine_id, session_id), _| !core.is_sending(machine_id, session_id));

    // The pushed list leaves the waiting messages out, which would read as none waiting.
    batch.queued = batch.queued.filter(|queued| !queued.is_empty());

    inner.settle_listed(&batch.rows, &batch.questions);
    apply_machine_session_rows(inner, &machine.to_string(), batch, complete, now_ms);
    inner.follow_if_running();
}

/// The part of a transcript this window holds, with the place of its first entry.
#[derive(Default)]
struct Transcript {
    start: u64,
    entries: Vec<Entry>,
}

impl Transcript {
    fn end(&self) -> u64 {
        self.start + self.entries.len() as u64
    }

    fn offset(&self, index: u64) -> Option<usize> {
        usize::try_from(index.checked_sub(self.start)?).ok()
    }

    /// Replaces everything from entry `at`; whether the entries before it could stay.
    fn splice(&mut self, at: u64, entries: Vec<Entry>) -> bool {
        match self.offset(at).filter(|_| at <= self.end()) {
            Some(keep) => {
                self.entries.truncate(keep);
                self.entries.extend(entries);
                true
            }
            None => {
                self.start = at;
                self.entries = entries;
                false
            }
        }
    }

    /// Puts an older page before the entries; false when it does not end where they start.
    fn prepend(&mut self, page: TranscriptPage) -> bool {
        let start = u64::from(page.earlier);
        if page.entries.is_empty() || start + page.entries.len() as u64 != self.start {
            return false;
        }

        self.entries.splice(0..0, page.entries);
        self.start = start;
        true
    }

    /// Applies the changes; the first entry they touched.
    fn patch(&mut self, patch: SessionPatch) -> Result<u64> {
        let mut touched = self.end();

        for op in patch.ops {
            let index = match op {
                EntryPatch::AppendText { index, text } => {
                    self.offset(index)
                        .and_then(|at| self.entries.get_mut(at))
                        .context("the session changed an entry this app does not have")?
                        .text
                        .push_str(&text);
                    index
                }
                EntryPatch::Replace { index, entry } => {
                    let at = self
                        .offset(index)
                        .context("the session changed an entry this app does not have")?;
                    if at > self.entries.len() {
                        bail!("the session left out an entry");
                    }
                    match self.entries.get_mut(at) {
                        Some(held) => *held = entry,
                        None => self.entries.push(entry),
                    }
                    index
                }
                EntryPatch::Truncate { next } => {
                    let keep = self
                        .offset(next)
                        .context("the session was cut before what this app has")?;
                    self.entries.truncate(keep);
                    next
                }
            };
            touched = touched.min(index);
        }

        if self.end() != patch.cursor.next {
            bail!("the session and this app disagree on its length");
        }

        Ok(touched)
    }
}

/// What the last redraw left in the open conversation, so the next one converts only the turn
/// that changed.
#[derive(Default)]
struct Drawn {
    start: u64,
    /// The user message the last turn starts with.
    turn: u64,
    /// The rows before that message.
    before: usize,
}

/// A conversation beside the one on screen, as far as its follow has read it.
#[derive(Clone, Debug, Default)]
pub struct SideChat {
    pub entries: Vec<ChatEntry>,
    pub loading: bool,
    pub error: Option<String>,
    /// The follow ended with the session: it has to be followed again once that runs.
    pub over: bool,
}

/// How many turns the node had ended, and where the calls of the turn after them start.
#[derive(Clone, Copy, PartialEq, Eq)]
struct WorkTurn {
    ended: u32,
    from: u64,
}

/// One conversation as its node pushes it.
struct Chat {
    /// Set when it shows beside the open conversation instead of in it.
    side: Option<watch::Sender<SideChat>>,
    machine_id: String,
    row: SessionRow,
    host: Host,
    source: Option<SessionSource>,
    cursor: Option<SessionCursor>,
    transcript: Transcript,
    drawn: Option<Drawn>,
    work: Option<WorkTurn>,
    running_from: Option<u64>,
}

/// Why a follow ended without an error.
enum Refused {
    /// The node follows as many sessions as it can.
    Full,
    /// The node cannot follow this session.
    Session,
}

/// Follows `row`'s session into the open conversation until the window opens another one.
pub(super) async fn follow_open(inner: Arc<Inner>, row: SessionRow) {
    follow(inner, row, None).await;
}

/// Follows `row`'s session into `side` for as long as someone reads it.
pub(super) async fn follow_side(inner: Arc<Inner>, row: SessionRow, side: watch::Sender<SideChat>) {
    tokio::select! {
        () = side.closed() => {}
        () = follow(inner, row, Some(side.clone())) => side.send_modify(|shown| {
            shown.loading = false;
            shown.over = true;
        }),
    }
}

async fn follow(inner: Arc<Inner>, row: SessionRow, side: Option<watch::Sender<SideChat>>) {
    let (machine_id, session_id) = (row.machine_id.clone(), row.id.clone());
    let mut chat = Chat {
        side,
        host: Host {
            id: machine_id.clone(),
            name: row.machine_name.clone(),
        },
        machine_id: machine_id.clone(),
        row,
        source: None,
        cursor: None,
        transcript: Transcript::default(),
        drawn: None,
        work: None,
        running_from: None,
    };
    let mut told = false;

    loop {
        // A window can open a session by its id alone; the read below then names its agent.
        let unnamed = chat.row.agent.is_empty();
        let error = match follow_once(&inner, &mut chat).await {
            Ok(Refused::Session) => match read_once(&inner, &mut chat).await {
                Ok(()) if unnamed && !chat.row.agent.is_empty() => continue,
                Ok(()) => return,
                Err(error) => error,
            },
            Ok(Refused::Full) => {
                // A side conversation with nothing to show yet is read once.
                if chat
                    .side
                    .as_ref()
                    .is_some_and(|side| watched::read_sent(side, |shown| shown.loading))
                    && let Err(error) = read_once(&inner, &mut chat).await
                {
                    tracing::debug!("conversation not read: {error:#}");
                }
                anyhow!("The machine already follows as many sessions as it can.")
            }
            Err(error) => error,
        };
        tracing::debug!("conversation stream ended: {error:#}");
        // A node keeps an ended session and closes its stream. It is followed again once it runs.
        if chat.ended() {
            return;
        }

        // With the conversation on screen, a lost link heals without a word.
        if chat.source.is_none() && !std::mem::replace(&mut told, true) {
            let error = format!("{error:#}");
            match &chat.side {
                Some(side) => side.send_modify(|shown| {
                    shown.loading = false;
                    shown.error = Some(error);
                }),
                None => set_open_load_failed(&inner, &machine_id, &session_id, &error),
            }
        }
        sleep(RETRY).await;
    }
}

async fn client_of(inner: &Inner, chat: &mut Chat) -> Result<(Arc<LiveCore>, PeerClient)> {
    let core = inner.live_core().context("Mesh is still opening.")?;
    let machine: EndpointId = chat
        .machine_id
        .parse()
        .with_context(|| format!("Invalid machine id: {}", chat.machine_id))?;
    let client = core.machines.client(machine).await?;
    chat.host = core.host_of(machine);

    Ok((core, client))
}

async fn follow_once(inner: &Arc<Inner>, chat: &mut Chat) -> Result<Refused> {
    let (core, client) = client_of(inner, chat).await?;
    if chat.row.agent.is_empty() {
        return Ok(Refused::Session);
    }

    let session = SessionId::from(chat.row.id.as_str());
    let request = FollowSession {
        agent: Into::<AgentSlug>::into(chat.row.agent.clone()),
        session: session.clone(),
        last: MAX_TRANSCRIPT_ENTRIES,
        after: chat.cursor.clone(),
        patches: true,
        shown: true,
        detail: beep_proto::node::agent::Detail::Full,
    };
    let (_tx, mut rx) = client
        .open_sending(SESSION_FOLLOW_PROTOCOL, &request)
        .await?;
    let mut relist = core.relist.subscribe();
    let mut ordered = core.ordered.subscribe();
    let mut settled: Option<Instant> = None;
    let mut older: Option<Reading<Result<TranscriptPage>>> = None;
    let mut older_again: Option<Instant> = None;
    let mut reading_diff: Option<Reading<()>> = None;
    let mut shown: Option<Instant> = None;
    let mut due: Option<Instant> = None;
    let mut read_diff: Option<Instant> = None;
    let mut diff_due: Option<Instant> = None;
    // The first entry the next redraw has to convert again.
    let mut dirty = u64::MAX;
    let mut silent = pin!(sleep(SILENT_AFTER));

    loop {
        let changed = tokio::select! {
            () = silent.as_mut() => bail!("the machine stopped answering"),
            update = rx.recv::<SessionUpdate>() => {
                silent.as_mut().reset(Instant::now() + SILENT_AFTER);
                let was_running = chat.running();

                match update?.context("the machine closed the stream")? {
                    SessionUpdate::KeepAlive => continue,
                    SessionUpdate::Error { reason } if reason == FOLLOW_READERS_FULL => {
                        return Ok(Refused::Full);
                    }
                    SessionUpdate::Error { reason } => {
                        tracing::debug!("the machine cannot follow the session: {reason}");
                        return Ok(Refused::Session);
                    }
                    SessionUpdate::Snapshot(snapshot) => {
                        let snapshot = *snapshot;
                        if !snapshot.resumed {
                            chat.transcript = Transcript::default();
                            chat.drawn = None;
                        }
                        chat.transcript.splice(snapshot.earlier, snapshot.entries);
                        dirty = dirty.min(snapshot.earlier);
                        chat.source = Some(snapshot.source);
                        chat.cursor = Some(snapshot.cursor);
                        older = chat.older(&client, &session);
                        diff_due = Some(Instant::now());
                    }
                    SessionUpdate::Delta(snapshot) => {
                        let snapshot = *snapshot;
                        dirty = dirty.min(snapshot.earlier);
                        if !chat.transcript.splice(snapshot.earlier, snapshot.entries) {
                            older = chat.older(&client, &session);
                        }
                        chat.source = Some(snapshot.source);
                        chat.cursor = Some(snapshot.cursor);
                    }
                    SessionUpdate::Patch(mut patch) => {
                        if let Some(source) = patch.source.take() {
                            chat.source = Some(source);
                        }
                        chat.cursor = Some(patch.cursor.clone());
                        dirty = dirty.min(chat.transcript.patch(*patch)?);
                    }
                }

                let wrote = chat.tool_since(dirty) || was_running && !chat.running();
                if wrote && diff_due.is_none() {
                    let now = Instant::now();
                    diff_due = Some(read_diff.map_or(now, |read| now.max(read + DIFF_PACE)));
                }
                true
            }
            page = answer(&mut older) => {
                older = None;
                match page {
                    Ok(page) => {
                        let at_start = page.at_start;
                        if chat.transcript.prepend(page) && !at_start {
                            older = chat.older(&client, &session);
                        }
                    }
                    Err(error) => {
                        tracing::debug!("older messages not read: {error:#}");
                        older_again = Some(Instant::now() + RETRY);
                    }
                }
                // The whole history shows at once, not page by page.
                if older.is_some() {
                    continue;
                }
                dirty = 0;
                true
            }
            () = at(older_again) => {
                older_again = None;
                older = chat.older(&client, &session);
                false
            }
            _ = relist.changed() => true,
            _ = ordered.changed() => {
                settled = Some(Instant::now() + ORDER_SETTLED);
                false
            }
            () = at(settled) => {
                settled = None;
                true
            }
            () = at(due) => {
                due = None;
                shown = Some(Instant::now());
                chat.publish(inner, &core, std::mem::replace(&mut dirty, u64::MAX));
                false
            }
            // One read at a time: a newer one would throw away what this one finds.
            () = at(diff_due), if reading_diff.is_none() => {
                diff_due = None;
                read_diff = Some(Instant::now());
                reading_diff = refresh_diff(inner, chat).map(|reading| -> Reading<()> {
                    Box::pin(async move {
                        // A read that was replaced by another view's is done too.
                        let _ = reading.await;
                    })
                });
                false
            }
            () = answer(&mut reading_diff) => {
                reading_diff = None;
                false
            }
        };

        if changed && due.is_none() {
            let now = Instant::now();
            due = Some(shown.map_or(now, |shown| now.max(shown + CHAT_PACE)));
        }
    }
}

/// Reads a session its node cannot follow, such as one that only its history has.
async fn read_once(inner: &Arc<Inner>, chat: &mut Chat) -> Result<()> {
    let (core, client) = client_of(inner, chat).await?;
    let session = SessionId::from(chat.row.id.as_str());
    let (listed, entries) = tokio::join!(
        timeout(MACHINE_READ_LIMIT, sessions::list_all(&client)),
        full_transcript(&client, &session),
    );
    let info = listed
        .ok()
        .and_then(Result::ok)
        .and_then(|list| list.into_iter().find(|info| info.id == session));

    chat.source = info.map(|info| SessionSource::Owned(Box::new(info)));
    chat.transcript = Transcript {
        start: 0,
        entries: entries?,
    };
    chat.drawn = None;
    chat.publish(inner, &core, 0);
    refresh_diff(inner, chat);

    Ok(())
}

async fn full_transcript(client: &PeerClient, id: &SessionId) -> Result<Vec<Entry>> {
    let mut pages = Vec::new();
    let mut before = None;

    loop {
        // The mesh applies its read deadline to each page. The full history can take many round
        // trips.
        let page = sessions::transcript_before(
            client,
            id,
            MAX_TRANSCRIPT_ENTRIES,
            true,
            before,
            beep_proto::node::agent::Detail::Full,
            0,
        )
        .await
        .context("Could not read a session transcript page")?;
        let next = u64::from(page.earlier);
        // Older nodes can ignore the cursor and repeat the newest page.
        if before.is_some_and(|cursor| next >= cursor) || page.entries.is_empty() {
            break;
        }

        pages.push(page.entries);
        if page.at_start || next == 0 {
            break;
        }
        before = Some(next);
    }

    Ok(pages.into_iter().rev().flatten().collect())
}

fn refresh_diff(inner: &Arc<Inner>, chat: &Chat) -> Option<JoinHandle<()>> {
    if chat.side.is_some() {
        return None;
    }
    let cwd = chat.row.cwd.clone()?;
    let scope = {
        let snap = inner.read_snapshot();
        let open = snap
            .open_session
            .as_ref()
            .is_some_and(|open| chat.is(&open.row));
        if !open {
            return None;
        }
        snap.diff_scope
    };

    inner.refresh_diff_for(cwd, chat.machine_id.clone(), chat.row.id.clone(), scope)
}

/// What the header, the plan and the queue show, from the node's own record of the session.
struct Details {
    row: SessionRow,
    todos: Vec<TodoItem>,
    question: Option<PendingQuestion>,
    queued: Vec<String>,
    context: Option<(u64, u64)>,
    tokens: u64,
    spent_micros: Option<u64>,
}

impl Chat {
    fn is(&self, row: &SessionRow) -> bool {
        row.machine_id == self.machine_id && row.id == self.row.id
    }

    fn running(&self) -> bool {
        match &self.source {
            Some(SessionSource::Owned(info)) => session_info_is_running(info),
            Some(SessionSource::External(_)) | None => false,
        }
    }

    fn ended(&self) -> bool {
        matches!(&self.source, Some(SessionSource::Owned(info)) if info.state.status == Status::Ended)
    }

    /// Whether an agent's tool ran at or after entry `from`.
    fn tool_since(&self, from: u64) -> bool {
        self.transcript
            .offset(from)
            .and_then(|at| self.transcript.entries.get(at..))
            .is_some_and(|new| new.iter().any(|entry| entry.kind == EntryKind::Tool))
    }

    fn older(
        &self,
        client: &PeerClient,
        session: &SessionId,
    ) -> Option<Reading<Result<TranscriptPage>>> {
        let before = self.transcript.start;
        if before == 0 {
            return None;
        }
        let (client, session) = (client.clone(), session.clone());

        Some(Box::pin(async move {
            Ok(sessions::transcript_before(
                &client,
                &session,
                MAX_TRANSCRIPT_ENTRIES,
                true,
                Some(before),
                beep_proto::node::agent::Detail::Full,
                0,
            )
            .await?)
        }))
    }

    fn details(&self, inner: &Inner, core: &LiveCore) -> Details {
        let (projects, places) = {
            let snap = inner.read_snapshot();
            (snap.projects.clone(), snap.project_places.clone())
        };
        let now_ms = transcript::now_epoch_ms();
        let row_of = |session: &mut MachineSession, parent, failed| {
            beep_fleet::session_titles::apply(&core.mesh, session);
            let mut row =
                transcript::session_row(session, parent, &projects, &places, failed, now_ms);
            core.show_sending(&mut row);
            row
        };
        let plain = |row| Details {
            row,
            todos: Vec::new(),
            question: None,
            queued: Vec::new(),
            context: None,
            tokens: 0,
            spent_micros: None,
        };

        match &self.source {
            None => plain(self.row.clone()),
            Some(SessionSource::External(session)) => {
                let mut session = external_session(&self.host, (**session).clone());
                plain(row_of(&mut session, None, false))
            }
            Some(SessionSource::Owned(info)) => {
                let mut view = beep_view(&self.host, (**info).clone());
                let failed = view.error.is_some();
                let mut row = row_of(&mut view.session, info.parent.as_ref(), failed);
                row.model = view.model.or(row.model);

                Details {
                    row,
                    todos: transcript::todo_items(view.plan),
                    question: info
                        .question
                        .as_ref()
                        .filter(|_| !core.is_sending(&self.machine_id, &self.row.id))
                        .map(PendingQuestion::from),
                    queued: view.queued_messages,
                    context: info
                        .context
                        .as_ref()
                        .filter(|usage| usage.size > 0)
                        .map(|usage| (usage.used, usage.size)),
                    tokens: info.tokens,
                    spent_micros: info.cost_usd.map(micros),
                }
            }
        }
    }

    /// Where the calls that can still run start. A message sent while the agent works joins the
    /// node's turn. Once that turn ends (`turns` grows), what it left unfinished was stopped.
    fn note_work(&mut self) -> Option<u64> {
        let end = self.transcript.start + self.transcript.entries.len() as u64;
        let (external, status, ended) = match &self.source {
            Some(SessionSource::Owned(info)) => (false, info.state.status, info.turns),
            Some(SessionSource::External(_)) | None => (true, Status::Idle, 0),
        };
        let active = matches!(status, Status::Working | Status::Asking);
        let newest = if external || self.work.is_none() {
            working_turn_start(&self.transcript.entries, self.transcript.start)
        } else {
            last_turn_start(&self.transcript.entries, self.transcript.start)
        };

        if external || status == Status::Starting || self.work.is_none_or(|w| w.ended != ended) {
            self.work = Some(WorkTurn {
                ended,
                from: if active { newest.unwrap_or(end) } else { end },
            });
        }

        active.then_some(self.work.map_or(end, |w| w.from))
    }

    /// The rows from the first turn that entry `dirty` changed, with how many stay before them.
    fn redraw(&mut self, dirty: u64) -> (usize, Vec<ChatEntry>) {
        let running_from = self.note_work();
        let mut dirty = dirty;
        if running_from != self.running_from {
            let earliest = match (self.running_from, running_from) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => dirty,
            };
            dirty = dirty.min(earliest);
            self.running_from = running_from;
        }
        // Tool steps fold into the reply before them, but never across a user message.
        let kept = self
            .drawn
            .as_ref()
            .filter(|drawn| drawn.start == self.transcript.start && dirty >= drawn.turn)
            .map(|drawn| (drawn.turn, drawn.before));
        let (from, before) = kept.unwrap_or((self.transcript.start, 0));
        let at = self.transcript.offset(from).unwrap_or_default();
        let fresh = transcript::chat_entries(
            entries_for(self.transcript.entries[at..].to_vec(), true),
            &self.row.agent,
            self.row.model.as_deref(),
            from,
            running_from,
        );
        let last_turn = fresh
            .iter()
            .rposition(|entry| entry.kind == ChatEntryKind::User)
            .and_then(|at| Some((at, transcript::entry_index(&fresh[at].id)?)));
        self.drawn = Some(match last_turn {
            Some((at, turn)) => Drawn {
                start: self.transcript.start,
                turn,
                before: before + at,
            },
            None => Drawn {
                start: self.transcript.start,
                turn: from,
                before,
            },
        });

        (before, fresh)
    }

    fn publish_side(&mut self, side: &watch::Sender<SideChat>, dirty: u64) {
        let (mut before, mut fresh) = self.redraw(dirty);
        if watched::read_sent(side, |shown| shown.entries.len()) < before {
            self.drawn = None;
            (before, fresh) = self.redraw(0);
        }

        side.send_modify(|shown| {
            shown.entries.truncate(before);
            shown.entries.extend(fresh);
            shown.loading = false;
            shown.error = None;
        });
    }

    /// Draws the conversation in the window, converting only the turns from entry `dirty` on.
    fn publish(&mut self, inner: &Arc<Inner>, core: &LiveCore, dirty: u64) {
        if let Some(side) = self.side.clone() {
            return self.publish_side(&side, dirty);
        }

        let details = self.details(inner, core);
        self.row = details.row.clone();
        let (before, fresh) = self.redraw(dirty);
        let session_key = (self.machine_id.clone(), self.row.id.clone());
        let queued = inner.steers().shown(&session_key, details.queued);
        let mut whole = true;
        let shown = {
            let mut snap = inner.write_snapshot();
            if snap.queued_messages.get(&session_key) != Some(&queued) {
                snap.queued_messages_mut()
                    .insert(session_key.clone(), queued.clone());
            }
            let manual_pick = snap.manual_worktrees.get(&session_key).cloned();
            snap.update_open_session_if(
                |open| self.is(&open.row),
                |open| {
                    let sent = unrecorded(&open.entries, &fresh);
                    // Another writer can have replaced what the last redraw left.
                    whole = open.entries.len() >= before;
                    if whole {
                        open.entries.truncate(before);
                        open.entries.extend(fresh);
                        open.entries.extend(sent);
                    }

                    let mut row = details.row;
                    row.changed_files = open.row.changed_files;
                    transcript::enrich_row_from_entries(&mut row, &open.entries);
                    let settled = open.row.is_running && !row.is_running;
                    if (open.load != TranscriptLoad::Loaded || settled)
                        && let Some(cwd) = row.cwd.as_deref()
                    {
                        open.active_worktree = Some(worktree::resolve_active_worktree(
                            cwd,
                            row.branch.as_deref(),
                            &open.worktrees,
                            &open.entries,
                            manual_pick.as_deref(),
                        ));
                        open.manual_worktree |= manual_pick.is_some();
                    }
                    open.row = row;
                    open.todos = details.todos;
                    open.pending_question = details.question;
                    open.queued_messages = queued;
                    open.context_usage = details.context;
                    open.tokens = details.tokens;
                    open.spent_micros = details.spent_micros;
                    open.load = TranscriptLoad::Loaded;
                },
            )
        };

        if !whole {
            self.drawn = None;
            return self.publish(inner, core, 0);
        }
        if shown {
            inner.sink.emit(AppEvent::TranscriptUpdated {
                machine_id: session_key.0,
                session_id: session_key.1,
            });
        }
    }
}

/// US dollars as whole millionths, so what was spent compares exactly.
fn micros(dollars: f64) -> u64 {
    // A float cast saturates, and spend is never negative.
    (dollars * 1e6).round() as u64
}

/// The messages this window sent that `fresh` does not have yet.
fn unrecorded(open: &[ChatEntry], fresh: &[ChatEntry]) -> Vec<ChatEntry> {
    let mut after = None;
    let mut sent = Vec::new();
    for entry in open {
        if entry.id.starts_with("local-") {
            sent.push((after, entry));
        } else if let Some(index) = transcript::entry_index(&entry.id) {
            after = Some(index);
        }
    }

    // Each recorded message stands for one that was sent after the same place. One sent before
    // anything of the session was read has no place: only the newest message can be it.
    let users = || {
        fresh
            .iter()
            .filter(|entry| entry.kind == ChatEntryKind::User)
    };
    if let [(None, only)] = sent[..] {
        let newest = users().next_back();
        return match newest.is_some_and(|newest| newest.markdown == only.markdown) {
            true => Vec::new(),
            false => vec![only.clone()],
        };
    }
    let mut recorded = users()
        .filter_map(|entry| transcript::entry_index(&entry.id))
        .peekable();
    sent.into_iter()
        .filter(|(after, _)| {
            while recorded.next_if(|index| Some(*index) <= *after).is_some() {}
            recorded.next().is_none()
        })
        .map(|(_, entry)| entry.clone())
        .collect()
}

impl Inner {
    /// Follows `row`'s session into the open conversation, in place of the one before.
    pub(super) fn follow_open(self: &Arc<Self>, row: SessionRow) {
        let mut following = self
            .following
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(before) = following.take() {
            before.task.abort();
        }

        // One that is still starting has nothing to follow yet.
        if row.id.starts_with(PENDING_ID) {
            return;
        }
        let (machine_id, session_id) = (row.machine_id.clone(), row.id.clone());
        let task = self.runtime.spawn(follow_open(Arc::clone(self), row));
        self.track_task(task.abort_handle());
        *following = Some(Following {
            machine_id,
            session_id,
            task: task.abort_handle(),
        });
    }

    /// Follows the open conversation unless something already does: one that ended is followed no
    /// more until it goes on.
    fn keep_following(self: &Arc<Self>, wanted: impl FnOnce(&SessionRow) -> bool) {
        let row = self
            .read_snapshot()
            .open_session
            .as_ref()
            .filter(|open| wanted(&open.row))
            .map(|open| open.row.clone());
        let Some(row) = row else {
            return;
        };
        let followed = self
            .following
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|now| {
                now.machine_id == row.machine_id
                    && now.session_id == row.id
                    && !now.task.is_finished()
            });

        if !followed {
            self.follow_open(row);
        }
    }

    pub(super) fn follow_if_ended(self: &Arc<Self>, machine_id: &str, session_id: &str) {
        self.keep_following(|row| row.machine_id == machine_id && row.id == session_id);
    }

    /// Follows an open conversation that ended and that another device started again.
    pub(super) fn follow_if_running(self: &Arc<Self>) {
        self.keep_following(|row| row.is_running || row.status == RowStatus::NeedsYou);
    }
}

/// The start index of the newest turn the agent worked in. A user message it has not taken up yet
/// opens a turn without work, so we skip past it.
fn working_turn_start(entries: &[Entry], start: u64) -> Option<u64> {
    let mut turn_start = start;
    let mut turn_has_work = false;
    let mut newest = None;

    for (offset, entry) in entries.iter().enumerate() {
        let at = start + offset as u64;
        if entry.kind == EntryKind::User {
            if turn_has_work {
                newest = Some(turn_start);
            }
            turn_start = at;
            turn_has_work = false;
        } else if matches!(
            entry.kind,
            EntryKind::Agent | EntryKind::Tool | EntryKind::Thought
        ) {
            turn_has_work = true;
        }
    }

    if turn_has_work {
        newest = Some(turn_start);
    }
    newest
}

/// The start index of the newest turn (the last user message, or `start` if none).
fn last_turn_start(entries: &[Entry], start: u64) -> Option<u64> {
    if entries.is_empty() {
        return None;
    }
    let last_user = entries
        .iter()
        .rposition(|entry| entry.kind == EntryKind::User)
        .unwrap_or(0);
    Some(start + last_user as u64)
}

#[cfg(test)]
#[path = "../tests/controller_live.rs"]
mod tests;
