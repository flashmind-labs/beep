//! A window's read-only session subscriptions: the session on screen and
//! those it keeps following off screen, each cancelled when the view drops it.

use super::{
    kept_transcripts::{AgentsShown, KeptTranscripts, SessionKey},
    opened::{Opened, Taken, fold_start, shorten, unfold},
    sessions::{ModesRow, SessionPage},
};
use crate::fleet::Fleet;
use crate::host::{App, Channel, State, View};
use crate::store::lock;
use crate::{
    error::{DesktopError, Result},
    fleet::session_mirror::{Rows, SessionMirror},
    store::on_screen::{OnScreen, hidden},
};
use beep_mesh::machine;
use beep_proto::watched;
use beep_proto::{
    AgentMode, AgentSessionModes, AgentSessionView, AgentSlug, AgentStatus, AgentTask, FoldKind,
    SessionId, lenient,
    node::agent::{
        Detail, Entry, EntryKind, EntryPatch, FOLLOW_READERS_FULL, FollowControl, FollowSession,
        SESSION_FOLLOW_PROTOCOL, SessionCursor, SessionPatch, SessionSnapshot, SessionSource,
        SessionUpdate, fields,
    },
};
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{broadcast, watch},
    time::{Instant as TokioInstant, Sleep, sleep, sleep_until},
};
use uuid::Uuid;

mod keep;
mod pace;
use keep::Keeper;
use pace::{Pace, Pushed, UpdateKind};

/// The most readers one window keeps; past it the oldest is cancelled, so a
/// reloaded page cannot leave readers behind without bound.
const WINDOW_READERS: usize = 16;

/// The node sends a heartbeat every 15 s, so a stream with no frame in this
/// long is dead.
const SILENT_AFTER: Duration = Duration::from_secs(35);
/// How long a released reader gets to close its stream before the shown
/// session asks the node again.
const RELEASE_WAIT: Duration = Duration::from_millis(500);

/// Whether the node turned a follow away because it has as many session
/// readers as it allows.
fn node_full(reason: &str) -> bool {
    reason == FOLLOW_READERS_FULL
}

struct Reader {
    id: Uuid,
    /// Dropping it cancels the reader.
    _stop: watch::Sender<bool>,
    /// Whether the window shows its session.
    shown: watch::Sender<bool>,
    /// The running calls the window shows open.
    running: watch::Sender<Vec<u64>>,
    /// Whether its session asks a question, from its newest update.
    asking: Arc<AtomicBool>,
    /// The session it follows, marked read while it shows.
    followed: SessionKey,
}

impl Reader {
    fn asking(&self) -> bool {
        self.asking.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
struct Readers {
    /// Each window's readers, oldest first.
    active: HashMap<String, Vec<Reader>>,
    /// The reader whose session each window shows.
    shown: HashMap<String, Uuid>,
    cancelled: VecDeque<(String, Uuid)>,
}

impl Readers {
    fn register(&mut self, window: &str, reader: Reader) -> bool {
        if let Some(index) = self
            .cancelled
            .iter()
            .position(|(label, old)| label == window && *old == reader.id)
        {
            self.cancelled.remove(index);
            return false;
        }

        reader
            .shown
            .send_replace(self.shown.get(window) == Some(&reader.id));
        let readers = self.active.entry(window.to_owned()).or_default();
        readers.push(reader);

        if readers.len() > WINDOW_READERS {
            let shown = self.shown.get(window);
            let background = |reader: &Reader| Some(&reader.id) != shown;
            let oldest = readers
                .iter()
                .position(|reader| background(reader) && !reader.asking())
                .or_else(|| readers.iter().position(background));

            if let Some(index) = oldest {
                readers.remove(index);
            }
        }

        true
    }

    /// Cancels `window`'s oldest reader on `machine_id` that is neither shown
    /// nor asking, other than `except`, to free a node reader; false if none.
    fn release_on(&mut self, window: &str, machine_id: &str, except: Uuid) -> bool {
        let shown = self.shown.get(window).copied();
        let Some(readers) = self.active.get(window) else {
            return false;
        };
        let Some(id) = readers
            .iter()
            .find(|reader| {
                reader.id != except
                    && Some(reader.id) != shown
                    && reader.followed.machine_id == machine_id
                    && !reader.asking()
            })
            .map(|reader| reader.id)
        else {
            return false;
        };

        self.remove(window, id)
    }

    fn cancel(&mut self, window: &str, id: Uuid) {
        if self.shown.get(window) == Some(&id) {
            self.shown.remove(window);
        }

        if !self.remove(window, id)
            && !self
                .cancelled
                .iter()
                .any(|(label, old)| label == window && *old == id)
        {
            if self.cancelled.len() == 256 {
                self.cancelled.pop_front();
            }

            self.cancelled.push_back((window.to_owned(), id));
        }
    }

    /// Reader `id` of `window` shows the running calls at `at` open.
    fn running(&self, window: &str, id: Uuid, at: Vec<u64>) {
        let reader = self
            .active
            .get(window)
            .and_then(|readers| readers.iter().find(|reader| reader.id == id));

        if let Some(reader) = reader {
            reader.running.send_replace(at);
        }
    }

    /// Drops reader `id` of `window`, which cancels it; false if it was not there.
    fn remove(&mut self, window: &str, id: Uuid) -> bool {
        let Some(readers) = self.active.get_mut(window) else {
            return false;
        };
        let before = readers.len();
        readers.retain(|reader| reader.id != id);
        let removed = readers.len() != before;

        if readers.is_empty() {
            self.active.remove(window);
        }

        removed
    }

    /// `window` shows reader `id`'s session, or none; the session shown, if
    /// that reader is registered.
    fn show(&mut self, window: &str, id: Option<Uuid>) -> Option<SessionKey> {
        match id {
            Some(id) => self.shown.insert(window.to_owned(), id),
            None => self.shown.remove(window),
        };
        let readers = self.active.get(window)?;

        for reader in readers {
            reader.shown.send_if_modified(|shown| {
                let was = *shown;
                *shown = Some(reader.id) == id;
                was != *shown
            });
        }

        let id = id?;
        readers
            .iter()
            .find(|reader| reader.id == id)
            .map(|reader| reader.followed.clone())
    }
}

#[derive(Default)]
pub struct Follows(Mutex<Readers>);

impl Follows {
    fn readers(&self) -> MutexGuard<'_, Readers> {
        lock(&self.0)
    }

    pub fn clear(&self, window: &str) {
        let mut readers = self.readers();
        readers.active.remove(window);
        readers.shown.remove(window);
    }

    fn remove(&self, window: &str, id: Uuid) {
        self.readers().remove(window, id);
    }
}

struct Reading<'a> {
    follows: &'a Follows,
    window: String,
    id: Uuid,
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.follows.remove(&self.window, self.id);
    }
}

#[derive(Serialize)]
pub struct Update {
    kind: UpdateKind,
    cursor: SessionCursor,
    resumed: bool,
    page: SessionPage,
    modes: Option<ModesRow>,
    tasks: Vec<AgentTask>,
}

impl From<Pushed> for Update {
    fn from(pushed: Pushed) -> Self {
        Self {
            kind: pushed.kind,
            cursor: pushed.cursor,
            resumed: pushed.resumed,
            page: pushed.view.into(),
            modes: pushed.modes,
            tasks: pushed.tasks,
        }
    }
}

pub async fn agent_unfollow(window: View, follows: State<Follows>, id: Uuid) -> Result<()> {
    follows.readers().cancel(window.label(), id);
    Ok(())
}

/// The running calls shown open in reader `id`'s session; their bodies then
/// come with its updates. Synchronous, so calls apply in order.
pub fn agent_open_running(window: View, follows: State<Follows>, id: Uuid, at: Vec<u64>) {
    follows.readers().running(window.label(), id, at);
}

/// The window shows reader `id`'s session, or none: only that one is marked
/// read and keeps its notices quiet. Synchronous, so calls apply in order.
pub fn agent_follow_show(app: App, window: View, follows: State<Follows>, id: Option<Uuid>) {
    let Some(followed) = follows.readers().show(window.label(), id) else {
        return;
    };
    let SessionKey {
        machine_id,
        agent,
        session,
    } = &followed;
    app.state::<AgentsShown>()
        .read(window.label(), machine_id, agent, session, Instant::now());
    crate::notes::agent_viewed(&app, machine_id, agent, session);
}

#[allow(clippy::too_many_arguments)]
#[tracing::instrument(skip_all, fields(reader = %id, peer = %machine_id, %session))]
pub async fn agent_follow(
    app: App,
    window: View,
    fleet: State<Arc<Fleet>>,
    follows: State<Follows>,
    id: Uuid,
    machine_id: String,
    agent: String,
    session: SessionId,
    last: u32,
    after: Option<SessionCursor>,
    on_event: Channel<Update>,
    full: Option<bool>,
) -> Result<()> {
    crate::agents::starts::not_followed(&session)?;
    let (cancel, mut cancelled) = watch::channel(false);
    let (shown, mut on_screen) = watch::channel(false);
    let (running, mut wanted) = watch::channel(Vec::new());
    let detail = if full.unwrap_or(false) {
        Detail::Full
    } else {
        Detail::Turns
    };
    let asking = Arc::new(AtomicBool::new(false));

    if app.view(window.label()).is_none() {
        return Ok(());
    }

    let reader = Reader {
        id,
        _stop: cancel,
        shown,
        running,
        asking: asking.clone(),
        followed: SessionKey {
            machine_id: machine_id.clone(),
            agent: agent.clone(),
            session: session.clone(),
        },
    };
    let registered = follows.readers().register(window.label(), reader);
    if !registered {
        return Ok(());
    }

    let _reading = Reading {
        follows: &follows,
        window: window.label().to_owned(),
        id,
    };

    if app.view(window.label()).is_none() {
        return Ok(());
    }

    let started = Instant::now();
    let follow = async {
        let machine = fleet
            .member(&machine_id)
            .ok_or_else(|| DesktopError::BadRequest("machine is not in the mesh".into()))?;
        let client = fleet.client(machine).await?;
        // A hidden window hears nothing until it shows again.
        let mut window_shown = app.state::<OnScreen>().watch(window.label());
        let initial_shown = watched::read(&on_screen, |shown| *shown) && !hidden(&window_shown);
        let followed = SessionKey {
            machine_id: machine_id.clone(),
            agent: agent.clone(),
            session: session.clone(),
        };
        let kept = app.state::<Arc<KeptTranscripts>>().inner().clone();
        // A reader of whole entries cannot go on from a page that is not: it
        // reads anew.
        let after = match after {
            Some(after) if detail == Detail::Full => match kept.read(followed.clone()).await {
                Ok(page) => page.is_none_or(|page| page.whole).then_some(after),
                Err(error) => {
                    log::warn!("reading the kept transcript: {error}");
                    None
                }
            },
            after => after,
        };
        let request = FollowSession {
            agent: Into::<AgentSlug>::into(agent),
            session: Into::<SessionId>::into(session.clone()),
            last,
            after,
            patches: true,
            shown: initial_shown,
            detail,
        };
        let opened = app.state::<Arc<Opened>>().inner().clone();
        let mut told = opened.told();
        // The running calls the node was asked for on this stream.
        let mut asked: Vec<u64> = Vec::new();
        let (mut tx, mut rx) = client
            .open_sending(SESSION_FOLLOW_PROTOCOL, &request)
            .await?;
        let mut pace = Pace::default();
        let mut follow_state = FollowState::default();
        let mut node_controls = false;
        let mut sent_shown = initial_shown;
        let mut keeper = Keeper::new(kept, followed.clone());
        let mut retried = false;
        let mut waiting_for_page = Some(started);
        let mut watching = true;
        let mut mirror_rows = app.state::<Arc<SessionMirror>>().watch();
        let mut mirror_open = true;
        let mut last_child_subagents: Option<u32> = None;
        let mut last_end: Option<u64> = None;
        pace.window(hidden(&window_shown), Instant::now());

        let mut silence = Silence::new();

        loop {
            // A node serving `Full` ends the stream on `Open`.
            if node_controls && follow_state.detail != Detail::Full {
                let open = watched::read(&wanted, Clone::clone);

                if open != asked {
                    let _ = tx.send(&FollowControl::Open(open.clone())).await;
                    asked = open;
                }
            }

            let due = pace.due();
            let keep_due = keeper.due();
            let (kind, mut snapshot, shown, from_node) = match wake(
                rx.recv_with(read_update),
                &mut silence,
                due,
                keep_due,
                &mut on_screen,
                &mut window_shown,
                watching,
                &mut mirror_rows,
                mirror_open,
                &mut told,
                &mut wanted,
            )
            .await?
            {
                Woke::Frame((update, source)) => {
                    if app.view(window.label()).is_none() {
                        return Ok(());
                    }

                    // Only the session on screen counts as read; those followed off
                    // screen still notify.
                    let shown = watched::read(&on_screen, |shown| *shown);

                    if shown {
                        app.state::<AgentsShown>().read(
                            window.label(),
                            &machine_id,
                            request.agent.as_ref(),
                            &session,
                            Instant::now(),
                        );
                    }

                    let (kind, snapshot) = match update {
                        SessionUpdate::Snapshot(snapshot) => {
                            let mut snapshot = *snapshot;
                            snapshot.entries = unfold(snapshot.entries);
                            follow_state.record_snapshot(&snapshot, true, source);
                            if snapshot.controls {
                                node_controls = true;
                            }
                            (UpdateKind::Snapshot, snapshot)
                        }
                        SessionUpdate::Delta(snapshot) => {
                            let mut snapshot = *snapshot;
                            snapshot.entries = unfold(snapshot.entries);
                            follow_state.record_snapshot(&snapshot, false, source);
                            if snapshot.controls {
                                node_controls = true;
                            }
                            (UpdateKind::Delta, snapshot)
                        }
                        SessionUpdate::Patch(patch) => {
                            node_controls = true;
                            let snapshot = follow_state.apply_patch(*patch, source)?;
                            (UpdateKind::Delta, snapshot)
                        }
                        SessionUpdate::KeepAlive => continue,
                        // A full node: the shown session takes the place of one of
                        // this window's background readers there, once. A background
                        // reader turned away just ends; it reads again when opened.
                        SessionUpdate::Error { reason }
                            if shown
                                && !retried
                                && node_full(&reason)
                                && follows.readers().release_on(
                                    window.label(),
                                    &machine_id,
                                    id,
                                ) =>
                        {
                            retried = true;
                            waiting_for_page = Some(Instant::now());
                            sleep(RELEASE_WAIT).await;
                            let visible =
                                watched::read(&on_screen, |shown| *shown) && !hidden(&window_shown);
                            let mut retry_request = request.clone();
                            retry_request.shown = visible;
                            (tx, rx) = client
                                .open_sending(SESSION_FOLLOW_PROTOCOL, &retry_request)
                                .await?;
                            follow_state = FollowState::default();
                            last_child_subagents = None;
                            last_end = None;
                            node_controls = false;
                            sent_shown = visible;
                            asked.clear();
                            silence.heard();
                            continue;
                        }
                        SessionUpdate::Error { reason } => {
                            return Err(DesktopError::BadRequest(reason));
                        }
                    };

                    let visible = shown && !hidden(&window_shown);
                    if node_controls && visible != sent_shown {
                        sent_shown = visible;
                        let _ = tx.send(&FollowControl::Shown(visible)).await;
                    }
                    if let Some(started) = waiting_for_page.take() {
                        tracing::info!(
                            elapsed_ms = started.elapsed().as_millis(),
                            resumed = snapshot.resumed,
                            "session follow received its first page"
                        );
                    }

                    // A call opened while it ran stays open once it ended.
                    for &at in &asked {
                        if let Some(entry) = follow_state.ended_body(at) {
                            opened.take_call(&followed, at, entry);
                        }
                    }

                    (kind, snapshot, shown, true)
                }
                Woke::Mirror { closed } => {
                    if closed {
                        mirror_open = false;
                        continue;
                    }

                    let now_rows = watched::read_and_update(&mut mirror_rows, Arc::clone);
                    let Some(snapshot) = follow_state.session_only() else {
                        continue;
                    };
                    let SessionSource::Owned(ref info) = snapshot.source else {
                        continue;
                    };
                    let probe = machine::beep_session(&fleet.host_of(machine), (**info).clone());
                    let is_reviewer = now_rows
                        .link(&probe.machine_id, &probe.id)
                        .is_some_and(|link| link.reviewer);
                    let now_children = now_rows.active_child_subagents(&probe, is_reviewer);
                    if last_child_subagents == Some(now_children) {
                        continue;
                    }
                    if app.view(window.label()).is_none() {
                        return Ok(());
                    }

                    let shown = watched::read(&on_screen, |shown| *shown);
                    (UpdateKind::Delta, snapshot, shown, false)
                }
                Woke::Pace => {
                    if let Some(pushed) = pace.flush(Instant::now()) {
                        on_event.send(pushed.into())?;
                    }

                    continue;
                }
                Woke::Keep => {
                    keeper.write(Instant::now());
                    continue;
                }
                Woke::Told(taken) => {
                    // A reader of whole entries holds more than was opened.
                    if detail == Detail::Full {
                        continue;
                    }

                    let from = match taken {
                        Some(taken) if taken.key != followed => continue,
                        // This window has the answer: only the disk copy is due.
                        Some(taken) if taken.window == window.label() => {
                            keeper.open(taken.at, &taken.entries, Instant::now()).await;
                            continue;
                        }
                        // Every other window shows it open too.
                        Some(taken) => taken.at,
                        // Some were missed: all it holds goes again.
                        None => follow_state.earlier,
                    };
                    let Some(snapshot) = follow_state.holding(from) else {
                        continue;
                    };

                    if app.view(window.label()).is_none() {
                        return Ok(());
                    }

                    let shown = watched::read(&on_screen, |shown| *shown);
                    (UpdateKind::Delta, snapshot, shown, false)
                }
                Woke::Wanted { closed } => {
                    // The reader is gone, which cancels this follow.
                    if closed {
                        return Ok(());
                    }

                    continue;
                }
                Woke::Screen { closed } => {
                    if closed {
                        return Ok(());
                    }

                    let shown_now = watched::read_and_update(&mut on_screen, |shown| *shown);
                    let visible = shown_now && !hidden(&window_shown);

                    if node_controls && visible != sent_shown {
                        sent_shown = visible;
                        let _ = tx.send(&FollowControl::Shown(visible)).await;
                    }

                    // Shown again: what was held goes at once.
                    if shown_now && let Some(pushed) = pace.flush(Instant::now()) {
                        on_event.send(pushed.into())?;
                    }

                    continue;
                }
                Woke::Window { closed } => {
                    // The window is gone: the next update ends the follow.
                    let hidden = !closed && hidden(&window_shown);
                    watching = !closed;
                    let visible = !hidden && watched::read(&on_screen, |shown| *shown);

                    if node_controls && visible != sent_shown {
                        sent_shown = visible;
                        let _ = tx.send(&FollowControl::Shown(visible)).await;
                    }

                    if hidden {
                        keeper.write(Instant::now());
                    }

                    if let Some(pushed) = pace.window(hidden, Instant::now()) {
                        on_event.send(pushed.into())?;
                    }

                    continue;
                }
            };

            if detail != Detail::Full && !snapshot.entries.is_empty() {
                opened.apply(&followed, snapshot.earlier, &mut snapshot.entries);
            }

            let (mut view, modes, tasks) = match snapshot.source {
                SessionSource::Owned(info) => {
                    let modes = AgentSessionModes {
                        current: info.mode.clone(),
                        modes: info
                            .modes
                            .iter()
                            .map(|mode| AgentMode {
                                id: mode.id.clone(),
                                name: mode.name.clone(),
                            })
                            .collect(),
                        plan: info.plan_ready.clone(),
                    };
                    let tasks = machine::session_tasks(info.state.tasks.clone()).tasks;
                    let mut view = machine::beep_view(&fleet.host_of(machine), *info);
                    let extra = watched::read_and_update(&mut mirror_rows, |rows| {
                        rows.apply_children(&mut view.session)
                    });
                    last_child_subagents = Some(extra);
                    (view, Some(modes.into()), tasks)
                }
                SessionSource::External(info) => {
                    let last_message = info.last_message.clone();
                    (
                        AgentSessionView {
                            model: None,
                            session: machine::external_session(&fleet.host_of(machine), *info),
                            plan: Vec::new(),
                            files: Vec::new(),
                            last_message,
                            error: None,
                            queued: 0,
                            queued_messages: Vec::new(),
                            turns: 0,
                            entries: Vec::new(),
                            earlier: 0,
                            last_stop: None,
                            usage: None,
                        },
                        None,
                        Vec::new(),
                    )
                }
            };
            asking.store(
                view.session.question.is_some()
                    || matches!(view.session.status, AgentStatus::Asking {}),
                Ordering::Relaxed,
            );
            view.entries = machine::entries_for(snapshot.entries, true);
            view.earlier = u32::try_from(snapshot.earlier).unwrap_or(u32::MAX);

            // What the outbox showed as sent goes once this push lists it. A patch's
            // `view.entries` holds only the changed tail, so check the full retained
            // window when a sent row or in-flight send is waiting on an entry from an
            // earlier frame.
            if from_node && !view.session.external {
                let next_end = snapshot.cursor.next;
                let shrank = last_end.is_some_and(|prev| next_end < prev);
                last_end = Some(next_end);

                if super::outbox::has_pending_settle(&app, &followed)
                    && follow_state.earlier < snapshot.earlier
                {
                    let retained = machine::entries_for(follow_state.entries.clone(), true);
                    super::outbox::settled(
                        &app,
                        &followed,
                        &view.queued_messages,
                        follow_state.earlier,
                        follow_state.earlier,
                        &retained,
                        shrank,
                    );
                } else {
                    super::outbox::settled(
                        &app,
                        &followed,
                        &view.queued_messages,
                        follow_state.earlier,
                        snapshot.earlier,
                        &view.entries,
                        shrank,
                    );
                }
            }

            if let Some(mesh) = fleet.mesh() {
                beep_fleet::session_titles::apply(&mesh, &mut view.session);
            }

            let pushed = Pushed {
                kind,
                cursor: snapshot.cursor,
                resumed: snapshot.resumed,
                view,
                modes,
                tasks,
            };

            let whole = follow_state.detail == Detail::Full;
            keeper.take(&pushed, whole, Instant::now()).await;

            for pushed in pace.push(pushed, shown, Instant::now()) {
                on_event.send(pushed.into())?;
            }

            if from_node && shown {
                crate::notes::agent_viewed(&app, &machine_id, request.agent.as_ref(), &session);
            }
        }
    };
    let result = tokio::select! {
        result = follow => result,
        _ = cancelled.changed() => {
            tracing::info!(elapsed_ms = started.elapsed().as_millis(), "session follow cancelled by desktop");
            return Ok(());
        },
    };
    if let Err(error) = &result {
        tracing::info!(elapsed_ms = started.elapsed().as_millis(), %error, "session follow failed");
    }

    result
}

/// What ended one wait of the follow loop.
enum Woke<T> {
    Frame(T),
    Pace,
    Keep,
    Screen {
        closed: bool,
    },
    Window {
        closed: bool,
    },
    Mirror {
        closed: bool,
    },
    /// The user opened something; `None` when one was missed.
    Told(Option<Arc<Taken>>),
    Wanted {
        closed: bool,
    },
}

/// A frame of the stream, and the encoded source it holds, if any.
type Frame = (SessionUpdate, Option<Vec<u8>>);

fn read_update(bytes: &[u8]) -> std::result::Result<Frame, rmp_serde::decode::Error> {
    let update = lenient::from_slice(bytes)?;
    // What the update decoded from holds the source it names.
    let source = fields::source_in(bytes).ok().flatten().map(<[u8]>::to_vec);
    Ok((update, source))
}

/// Waits for the node's next frame or for something else the loop does:
/// held pages due, a transcript write due, a change of what is on screen or
/// of the window. Only a frame postpones `silence`; the node's heartbeats
/// make a quiet but healthy stream send one at least every 15 s.
#[allow(clippy::too_many_arguments)]
async fn wake<T, E: Into<DesktopError>>(
    recv: impl Future<Output = std::result::Result<Option<T>, E>>,
    silence: &mut Silence,
    due: Option<Instant>,
    keep_due: Option<Instant>,
    on_screen: &mut watch::Receiver<bool>,
    window_shown: &mut watch::Receiver<Option<bool>>,
    watching: bool,
    mirror_rows: &mut watch::Receiver<Arc<Rows>>,
    mirror_open: bool,
    told: &mut broadcast::Receiver<Arc<Taken>>,
    wanted: &mut watch::Receiver<Vec<u64>>,
) -> Result<Woke<T>> {
    tokio::select! {
        frame = recv => {
            silence.heard();
            frame
                .map_err(Into::into)?
                .map(Woke::Frame)
                .ok_or_else(|| DesktopError::BadRequest("session stream disconnected".into()))
        }
        () = silence.expired() => {
            Err(DesktopError::BadRequest("session stream stopped responding".into()))
        }
        () = sleep_until(due.map_or_else(TokioInstant::now, TokioInstant::from_std)), if due.is_some() => {
            Ok(Woke::Pace)
        }
        () = sleep_until(keep_due.map_or_else(TokioInstant::now, TokioInstant::from_std)), if keep_due.is_some() => {
            Ok(Woke::Keep)
        }
        changed = on_screen.changed() => Ok(Woke::Screen { closed: changed.is_err() }),
        changed = window_shown.changed(), if watching => Ok(Woke::Window { closed: changed.is_err() }),
        changed = mirror_rows.changed(), if mirror_open => Ok(Woke::Mirror { closed: changed.is_err() }),
        // The sender lives in app state, so it only ever lags.
        taken = told.recv() => Ok(Woke::Told(taken.ok())),
        changed = wanted.changed() => Ok(Woke::Wanted { closed: changed.is_err() }),
    }
}

/// A deadline for the next frame from the node. Only a frame resets it,
/// never the pace, keeper or window arms of the follow loop.
struct Silence(Pin<Box<Sleep>>);

impl Silence {
    fn new() -> Self {
        Self(Box::pin(sleep(SILENT_AFTER)))
    }

    fn heard(&mut self) {
        self.0.as_mut().reset(TokioInstant::now() + SILENT_AFTER);
    }

    async fn expired(&mut self) {
        self.0.as_mut().await;
    }
}

/// Reconstructs contiguous snapshots from incremental `SessionUpdate::Patch` frames
/// so downstream pacing, disk caching, and webview state stay unchanged. Its
/// entries are one a position, folds unfolded, as the node sent them.
#[derive(Default)]
struct FollowState {
    source: Option<SessionSource>,
    /// The source as the node sent it, which field patches change.
    encoded: Vec<u8>,
    cursor: Option<SessionCursor>,
    earlier: u64,
    entries: Vec<Entry>,
    /// What the node serves.
    detail: Detail,
}

impl FollowState {
    fn record_snapshot(
        &mut self,
        snapshot: &SessionSnapshot,
        is_snapshot: bool,
        encoded: Option<Vec<u8>>,
    ) {
        self.source = Some(snapshot.source.clone());
        self.encoded = encoded.unwrap_or_default();
        self.cursor = Some(snapshot.cursor.clone());
        self.detail = snapshot.detail;

        if (is_snapshot && !snapshot.resumed)
            || self.entries.is_empty()
            || snapshot.earlier <= self.earlier
        {
            self.earlier = snapshot.earlier;
            self.entries = snapshot.entries.clone();
        } else {
            let end = self.earlier.saturating_add(self.entries.len() as u64);

            if snapshot.earlier <= end
                && let Ok(keep) = usize::try_from(snapshot.earlier - self.earlier)
            {
                self.entries.truncate(keep);
                shorten(&mut self.entries, keep);
                self.entries.extend(snapshot.entries.iter().cloned());
            } else {
                self.earlier = snapshot.earlier;
                self.entries = snapshot.entries.clone();
            }
        }

        self.trim_to(snapshot.cursor.start);
    }

    fn apply_patch(
        &mut self,
        patch: SessionPatch,
        encoded: Option<Vec<u8>>,
    ) -> Result<SessionSnapshot> {
        if let Some(source) = patch.source {
            self.source = Some(source);
            self.encoded = encoded.unwrap_or_default();
        }

        // A field that does not fit ends the stream, which then starts anew.
        if !patch.fields.is_empty() {
            let bad = |e: &dyn std::fmt::Display| {
                DesktopError::BadRequest(format!("session field patch: {e}"))
            };
            self.encoded = fields::apply(&self.encoded, &patch.fields).map_err(|e| bad(&e))?;
            self.source = Some(lenient::from_slice(&self.encoded).map_err(|e| bad(&e))?);
        }

        let source = self.source.clone().ok_or_else(|| {
            DesktopError::BadRequest("session patch arrived before snapshot".into())
        })?;
        let mut min_touched: Option<u64> = None;

        for op in patch.ops {
            match op {
                EntryPatch::AppendText { index, text } => {
                    let offset = index
                        .checked_sub(self.earlier)
                        .and_then(|d| usize::try_from(d).ok())
                        .ok_or_else(|| {
                            DesktopError::BadRequest("session patch append out of range".into())
                        })?;
                    let entry = self.entries.get_mut(offset).ok_or_else(|| {
                        DesktopError::BadRequest("session patch append target missing".into())
                    })?;

                    if entry.kind != EntryKind::Folded {
                        entry.text.push_str(&text);
                    }
                    min_touched = Some(min_touched.map_or(index, |m| m.min(index)));
                }
                EntryPatch::Replace { index, entry } => {
                    let offset = index
                        .checked_sub(self.earlier)
                        .and_then(|d| usize::try_from(d).ok())
                        .ok_or_else(|| {
                            DesktopError::BadRequest("session patch replace out of range".into())
                        })?;

                    // The fold that covers this place, if one does.
                    let over = self
                        .entries
                        .get(fold_start(&self.entries, offset))
                        .and_then(|head| head.fold.as_ref())
                        .map(|fold| fold.kind);
                    // A run holds no message: one that lands in it ends it
                    // there, as a message must never be lost.
                    let message = entry.kind == EntryKind::Agent && over == Some(FoldKind::Run);

                    if message {
                        shorten(&mut self.entries, offset);
                    }

                    if let Some(held) = self.entries.get_mut(offset) {
                        // A step that changed under a fold stays folded, and
                        // shows once the fold is opened.
                        let folded = over.is_some()
                            && !message
                            && matches!(
                                entry.kind,
                                EntryKind::Agent | EntryKind::Tool | EntryKind::Thought
                            );

                        if !folded {
                            *held = entry;
                        }
                    } else if offset == self.entries.len() {
                        self.entries.push(entry);
                    } else {
                        return Err(DesktopError::BadRequest(
                            "session patch replace left a gap".into(),
                        ));
                    }

                    min_touched = Some(min_touched.map_or(index, |m| m.min(index)));
                }
                EntryPatch::Truncate { next } => {
                    let keep = next
                        .checked_sub(self.earlier)
                        .and_then(|d| usize::try_from(d).ok())
                        .ok_or_else(|| {
                            DesktopError::BadRequest("session patch truncate out of range".into())
                        })?;
                    self.entries.truncate(keep);
                    shorten(&mut self.entries, keep);
                    min_touched = Some(min_touched.map_or(next, |m| m.min(next)));
                }
            }
        }

        if patch.cursor.start > patch.cursor.next
            || self.earlier.checked_add(self.entries.len() as u64) != Some(patch.cursor.next)
        {
            return Err(DesktopError::BadRequest(
                "session patch length mismatch".into(),
            ));
        }

        let earlier = min_touched
            .unwrap_or(patch.cursor.next)
            .max(self.earlier)
            .min(patch.cursor.next);
        let snapshot = self.page_from(source, patch.cursor.clone(), earlier);

        self.trim_to(patch.cursor.start);
        self.cursor = Some(patch.cursor);

        Ok(snapshot)
    }

    /// The entries from position `at` on, or from the start of the fold that
    /// covers it: a page that starts inside one cuts it short.
    fn page_from(&self, source: SessionSource, cursor: SessionCursor, at: u64) -> SessionSnapshot {
        let start = usize::try_from(at.saturating_sub(self.earlier))
            .unwrap_or(self.entries.len())
            .min(self.entries.len());
        let start = fold_start(&self.entries, start);

        SessionSnapshot {
            source,
            entries: self.entries[start..].to_vec(),
            earlier: self.earlier + start as u64,
            cursor,
            resumed: false,
            controls: true,
            detail: self.detail,
        }
    }

    /// As `page_from`, for a position it holds.
    fn holding(&self, at: u64) -> Option<SessionSnapshot> {
        let cursor = self.cursor.clone()?;

        if at < self.earlier || at >= cursor.next {
            return None;
        }

        Some(self.page_from(self.source.clone()?, cursor, at))
    }

    /// The whole call at `at`, when the node sent one.
    fn ended_body(&self, at: u64) -> Option<&Entry> {
        let index = usize::try_from(at.checked_sub(self.earlier)?).ok()?;
        let entry = self.entries.get(index)?;
        let call = entry.tool.as_ref()?;

        (entry.kind == EntryKind::Tool && !call.omitted && call.call != 0).then_some(entry)
    }

    fn session_only(&self) -> Option<SessionSnapshot> {
        let source = self.source.clone()?;
        let cursor = self.cursor.clone()?;
        Some(SessionSnapshot {
            source,
            entries: Vec::new(),
            earlier: cursor.next,
            cursor,
            resumed: false,
            controls: true,
            detail: self.detail,
        })
    }

    fn trim_to(&mut self, start: u64) {
        if start > self.earlier {
            let cut = (start - self.earlier).min(self.entries.len() as u64);

            if let Ok(cut) = usize::try_from(cut) {
                let cut = fold_start(&self.entries, cut);
                self.entries.drain(..cut);
                self.earlier += cut as u64;
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/agents_follow.rs"]
mod tests;
