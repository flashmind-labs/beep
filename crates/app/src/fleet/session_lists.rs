//! The session lists of project pages and Home, owned by one actor. It keeps
//! each machine's last answer, asks the machines again in the background and
//! sends a list to the windows only once every machine in it has answered and
//! the list changed, so a slow or failing machine never empties a list.

use super::{
    Fleet, SessionParent,
    files::{Place, in_any_folder},
    session_mirror::{Rows, SessionMirror},
};
use crate::{App, beep::epoch_ms, markdown, store::on_screen::emit_to_holders};
use beep_mesh::machine::listing::{self, HistoryPage, PROJECT_HISTORY_PAGE};
use beep_proto::{
    AccountName, AgentQuestion, MachineSession, ModelId, SessionId,
    node::{
        agent::{
            ExternalSession, HistoryCursor, LineChanges, Persona, SessionsReply, SessionsRequest,
            WorkPlace,
        },
        events::{Read, Value},
    },
    watched,
};
use futures::future::join_all;
use iroh::EndpointId;
use serde::Serialize;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::timeout,
};
use tokio_util::task::AbortOnDropHandle;

/// The event that carries a list to the windows.
pub const SESSION_LIST: &str = "session-list";
/// How long another machine's answer stays fresh when its node does not push the list; this
/// Mac is asked on every read.
const FRESH: Duration = Duration::from_secs(15);
/// The least time between two redraws for the mirror's changes.
const REDRAW_GAP: Duration = Duration::from_secs(1);
/// How long one machine gets to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(6);

/// A list the windows show: one project's sessions, or every project's for Home.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ListId {
    Project(String),
    Home,
}

/// A machine and the project folders asked of it.
pub type MachineFolders = (EndpointId, Vec<String>);

/// One project's loaded sessions and whether any machine has older pages left.
#[derive(Clone, Debug, Serialize)]
pub struct SessionsPage {
    pub sessions: Vec<SessionRow>,
    pub more: bool,
}

/// What the windows hear when a list changes.
#[derive(Clone, Serialize)]
struct Update {
    list: ListId,
    sessions: Vec<SessionRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unanswered: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    more: bool,
}

/// The handle the commands and session changes use.
pub struct SessionLists {
    asks: mpsc::UnboundedSender<Ask>,
}

enum Ask {
    Want {
        list: ListId,
        /// The label of the window that shows the list.
        holder: String,
        places: Vec<Place>,
        reply: oneshot::Sender<Option<SessionsPage>>,
    },
    /// Load the next page of older history for `list` from every machine that still has more.
    More {
        list: ListId,
        reply: oneshot::Sender<Option<SessionsPage>>,
    },
    /// Read the current merged page for `list` once its in-flight page fetches settle.
    Snapshot {
        list: ListId,
        reply: oneshot::Sender<Option<SessionsPage>>,
    },
    Answered {
        asked: Asked,
        page: Option<HistoryPage>,
    },
    MoreAnswered {
        asked: AskedMore,
        page: Option<HistoryPage>,
    },
    Forget {
        machine: EndpointId,
        session: SessionId,
    },
    Stale {
        machine: EndpointId,
    },
    /// The page of `list` in `holder`'s window went away.
    Drop {
        list: ListId,
        holder: String,
    },
    /// A window closed: it shows no list.
    Closed(String),
    /// A move of `session` to `folder` went through.
    Relocated {
        machine: EndpointId,
        session: SessionId,
        folder: String,
    },
    /// The mirror's rows changed: the lists send again what differs.
    Mirrored,
    /// A machine pushed its newest page of history in a list's folders.
    Fed {
        key: MachineFolders,
        rows: Vec<MachineSession>,
        next: Option<HistoryCursor>,
    },
    /// The push of a machine's history in a list's folders ended or cannot serve the list: it
    /// is read again when asked for.
    Unfed(MachineFolders),
    /// The machines of the mesh online now: any listed one waiting on a failed or stale read is
    /// asked again.
    Online(HashSet<EndpointId>),
}

impl SessionLists {
    pub fn start(app: App, fleet: Arc<Fleet>) -> Self {
        let (asks, queue) = mpsc::unbounded_channel();
        let online_fleet = fleet.clone();
        let online_asks = asks.clone();
        tokio::spawn(async move {
            let mut changes = online_fleet.changes();
            while changes.changed().await {
                let online: HashSet<EndpointId> = online_fleet.online().into_iter().collect();
                if online_asks.send(Ask::Online(online)).is_err() {
                    return;
                }
            }
        });
        tokio::spawn(serve(app, fleet, asks.clone(), queue));
        Self { asks }
    }

    /// `list` as it stands, with `places` its checkouts now, and asks the machines whose answer
    /// is old. `None` until every machine in it answered once: its update follows.
    pub async fn want(
        &self,
        list: ListId,
        holder: &str,
        places: Vec<Place>,
    ) -> Option<SessionsPage> {
        let (reply, answer) = oneshot::channel();
        self.asks
            .send(Ask::Want {
                list,
                holder: holder.to_owned(),
                places,
                reply,
            })
            .ok()?;
        answer.await.ok().flatten()
    }

    /// Reads the next page of older history for `list` from every machine that still has more,
    /// returning the updated list once those reads settle.
    pub async fn more(&self, list: ListId) -> Option<SessionsPage> {
        let (reply, answer) = oneshot::channel();
        self.asks.send(Ask::More { list, reply }).ok()?;
        answer.await.ok().flatten()
    }

    /// `session` on `machine` is gone.
    pub fn forget(&self, machine: EndpointId, session: SessionId) {
        let _ = self.asks.send(Ask::Forget { machine, session });
    }

    /// Sends again the lists whose rows differ now that the mirror's rows changed, until the
    /// mirror goes. A busy agent changes the rows many times a second, so the lists wait
    /// `REDRAW_GAP` between draws.
    pub fn follow(&self, mut rows: watch::Receiver<Arc<Rows>>) {
        let asks = self.asks.clone();
        tokio::spawn(async move {
            while rows.changed().await.is_ok() {
                if asks.send(Ask::Mirrored).is_err() {
                    return;
                }

                tokio::time::sleep(REDRAW_GAP).await;
            }
        });
    }

    /// `machine`'s sessions changed: ask it again, keeping what it said until it answers.
    pub fn stale(&self, machine: EndpointId) {
        let _ = self.asks.send(Ask::Stale { machine });
    }

    /// `holder`'s window no longer shows `list`: once no window does, it is not rebuilt or sent
    /// again until asked for.
    pub fn drop_list(&self, list: ListId, holder: &str) {
        let _ = self.asks.send(Ask::Drop {
            list,
            holder: holder.to_owned(),
        });
    }

    /// The window `holder` closed.
    pub fn closed(&self, holder: &str) {
        let _ = self.asks.send(Ask::Closed(holder.to_owned()));
    }

    /// `session` on `machine` moved to `folder`: ask again only the answers that hold it or
    /// cover its new folder.
    pub fn relocated(&self, machine: EndpointId, session: SessionId, folder: String) {
        let _ = self.asks.send(Ask::Relocated {
            machine,
            session,
            folder,
        });
    }
}

async fn serve(
    app: App,
    fleet: Arc<Fleet>,
    asks: mpsc::UnboundedSender<Ask>,
    mut queue: mpsc::UnboundedReceiver<Ask>,
) {
    let mut lists = Lists::new(fleet.id());
    // The rows the lists were last drawn from, to tell which machines changed.
    let mut seen = Arc::new(Rows::default());
    // One held read of each listed key's history, ended with the key's last list.
    let mut feeds: HashMap<MachineFolders, AbortOnDropHandle<()>> = HashMap::new();

    while let Some(ask) = queue.recv().await {
        let now = Instant::now();
        let mirrored = app
            .try_state::<Arc<SessionMirror>>()
            .map(|mirror| mirror.current())
            .unwrap_or_default();
        let shown = |keys: &[MachineFolders], rows: Vec<MachineSession>| {
            finish(&fleet, &mirrored, keys, rows)
        };
        let mut started = false;
        let moved = match ask {
            Ask::Want {
                list,
                holder,
                places,
                reply,
            } => {
                let (sent, moved) = lists.want(list, &holder, keys(&places), now, shown);
                let _ = reply.send(sent.map(sessions_page));
                started = true;
                moved
            }
            Ask::More { list, reply } => {
                let fetch_more = lists.more(&list);
                if fetch_more.is_empty() {
                    let _ = reply.send(lists.snapshot(&list, shown).map(sessions_page));
                } else {
                    let fleet = fleet.clone();
                    let asks = asks.clone();
                    tokio::spawn(async move {
                        futures::future::join_all(
                            fetch_more
                                .into_iter()
                                .map(|asked| ask_machine_more(fleet.clone(), asks.clone(), asked)),
                        )
                        .await;
                        let _ = asks.send(Ask::Snapshot { list, reply });
                    });
                }
                Moved::default()
            }
            Ask::Snapshot { list, reply } => {
                let _ = reply.send(lists.snapshot(&list, shown).map(sessions_page));
                Moved::default()
            }
            Ask::Fed { key, rows, next } => lists.fed(key, rows, next, shown),
            Ask::Unfed(key) => lists.unfed(&key),
            Ask::Answered { asked, page } => lists.answered(asked, page, now, shown),
            Ask::MoreAnswered { asked, page } => lists.more_answered(asked, page, shown),
            Ask::Forget { machine, session } => lists.forget(machine, &session, shown),
            Ask::Stale { machine } => lists.stale(machine),
            Ask::Drop { list, holder } => {
                lists.drop_list(&list, &holder);
                Moved::default()
            }
            Ask::Closed(holder) => {
                lists.closed(&holder);
                Moved::default()
            }
            Ask::Relocated {
                machine,
                session,
                folder,
            } => lists.relocated(machine, &session, &folder),
            Ask::Mirrored => {
                let changed = mirrored.changed_since(&seen);
                seen = mirrored.clone();
                lists.redraw(&changed, shown)
            }
            Ask::Online(online) => lists.online(&online),
        };

        let listed = lists.keys();
        feeds.retain(|key, _| listed.contains(key));

        for key in listed {
            if started && feeds.get(&key).is_none_or(|feed| feed.is_finished()) {
                let held = tokio::spawn(feed(fleet.clone(), asks.clone(), key.clone()));
                feeds.insert(key, AbortOnDropHandle::new(held));
            }
        }

        for asked in moved.fetch {
            tokio::spawn(ask_machine(fleet.clone(), asks.clone(), asked));
        }

        for (list, sent) in moved.sent {
            let holders: Vec<&str> = lists
                .holders(&list)
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect();
            if holders.is_empty() {
                continue;
            }
            let key = match &list {
                ListId::Home => "home".to_owned(),
                ListId::Project(name) => format!("project:{name}"),
            };
            let sessions = session_rows(sent.rows);
            if let Err(e) = emit_to_holders(
                &app,
                holders,
                SESSION_LIST,
                key,
                Update {
                    list,
                    sessions,
                    unanswered: sent.unanswered,
                    more: sent.more,
                },
            ) {
                log::warn!("could not send a session list: {e}");
            }
        }
    }
}

/// Holds `key`'s newest history page, which the machine's node pushes as it changes, and sends
/// each value to the lists. Requests one extra row to detect whether older pages remain while
/// keeping live pushes active for the top page.
async fn feed(fleet: Arc<Fleet>, asks: mpsc::UnboundedSender<Ask>, key: MachineFolders) {
    let (machine, folders) = key.clone();
    let limit = u32::try_from(PROJECT_HISTORY_PAGE + 1).unwrap_or(u32::MAX);
    let read = Read::Sessions(Box::new(SessionsRequest::InFolders { folders, limit }));
    let _hold = fleet.reach().snapshots().hold(machine, &read);
    let host = fleet.host_of(machine);

    'follow: while let Some(mut current) = fleet
        .reach()
        .snapshots()
        .subscribe(machine, read.clone())
        .await
    {
        loop {
            match watched::read(&current, Clone::clone) {
                Some(Ok(Value::Sessions(reply))) => match *reply {
                    SessionsReply::External { mut sessions } => {
                        let (rows, next) = top_page(&host, &mut sessions);

                        if asks
                            .send(Ask::Fed {
                                key: key.clone(),
                                rows,
                                next,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    _ => break 'follow,
                },
                Some(Ok(_)) => break 'follow,
                Some(Err(_)) => match asks.send(Ask::Unfed(key.clone())) {
                    Ok(()) => {}
                    Err(_) => return,
                },
                None => {}
            }

            if current.changed().await.is_err() {
                // The stream ended: read in the meantime, and follow it after it reconnects.
                if asks.send(Ask::Unfed(key.clone())).is_err() {
                    return;
                }

                continue 'follow;
            }
        }
    }

    let _ = asks.send(Ask::Unfed(key));
}

/// Orders `sessions` to match `InFoldersPage`, truncates to `PROJECT_HISTORY_PAGE`, and derives
/// the cursor for older pages when an extra row proved more history exists.
fn top_page(
    host: &listing::Host,
    sessions: &mut Vec<ExternalSession>,
) -> (Vec<MachineSession>, Option<HistoryCursor>) {
    sessions.sort_by(|a, b| {
        (Reverse(a.last_activity), a.agent.as_str(), a.id.as_ref()).cmp(&(
            Reverse(b.last_activity),
            b.agent.as_str(),
            b.id.as_ref(),
        ))
    });
    let has_more = sessions.len() > PROJECT_HISTORY_PAGE;
    sessions.truncate(PROJECT_HISTORY_PAGE);
    let next = has_more
        .then(|| {
            sessions.last().map(|last| HistoryCursor {
                last_activity: last.last_activity,
                agent: last.agent.clone(),
                id: last.id.clone(),
            })
        })
        .flatten();
    let rows = sessions
        .drain(..)
        .map(|session| listing::past_session(host, session))
        .collect();
    (rows, next)
}

/// One machine's newest page of sessions in its folders; `None` when it is offline, failed or did
/// not answer in time.
async fn ask_machine(fleet: Arc<Fleet>, asks: mpsc::UnboundedSender<Ask>, asked: Asked) {
    let (machine, folders) = asked.key.clone();
    let page = newest_page(&fleet, machine, folders).await;
    let _ = asks.send(Ask::Answered { asked, page });
}

/// The newest page of past sessions in `folders` on `machine`; `None` when it is offline, failed
/// or did not answer in time.
async fn newest_page(
    fleet: &Fleet,
    machine: EndpointId,
    folders: Vec<String>,
) -> Option<HistoryPage> {
    if machine != fleet.id() && !fleet.online().contains(&machine) {
        return None;
    }

    let limit = u32::try_from(PROJECT_HISTORY_PAGE).unwrap_or(u32::MAX);
    let read = async {
        let client = fleet.client(machine).await.ok()?;
        listing::project_history_page(&client, &fleet.host_of(machine), folders, limit, None).await
    };

    timeout(ANSWER_LIMIT, read).await.ok().flatten()
}

/// The newest past sessions in `folders`, each machine asked once, for a caller with no window:
/// no list is kept and nothing is followed. With them, the names of the machines that did not
/// answer.
pub async fn past_sessions(
    fleet: &Fleet,
    folders: Vec<(EndpointId, String)>,
) -> (Vec<SessionRow>, Vec<String>) {
    let places: Vec<Place> = folders
        .into_iter()
        .map(|(machine, folder)| Place { machine, folder })
        .collect();
    let answers = join_all(
        keys(&places)
            .into_iter()
            .map(|(machine, folders)| async move {
                (machine, newest_page(fleet, machine, folders).await)
            }),
    )
    .await;
    let mesh = fleet.mesh();
    let mut sessions = Vec::new();
    let mut unanswered = Vec::new();

    for (machine, page) in answers {
        match page {
            Some(page) => sessions.extend(page.rows),
            None => unanswered.push(fleet.name_of(machine)),
        }
    }

    sessions.sort_by_key(|session| Reverse(session.last_activity));
    if let Some(mesh) = mesh {
        for session in &mut sessions {
            beep_fleet::session_titles::apply(&mesh, session);
        }
    }

    (session_rows(sessions), unanswered)
}

/// One machine's next older page of sessions after `asked.before`.
async fn ask_machine_more(fleet: Arc<Fleet>, asks: mpsc::UnboundedSender<Ask>, asked: AskedMore) {
    let (machine, folders) = asked.key.clone();
    let before = asked.before.clone();
    let limit = u32::try_from(PROJECT_HISTORY_PAGE).unwrap_or(u32::MAX);
    let page = if machine == fleet.id() || fleet.online().contains(&machine) {
        let read = async {
            let client = fleet.client(machine).await.ok()?;
            listing::project_history_page(
                &client,
                &fleet.host_of(machine),
                folders,
                limit,
                Some(before),
            )
            .await
        };
        timeout(ANSWER_LIMIT, read).await.ok().flatten()
    } else {
        None
    };
    let _ = asks.send(Ask::MoreAnswered { asked, page });
}

/// The rows as the windows read them.
/// One session as the views list it.
#[derive(Clone, Debug, Serialize)]
pub struct SessionRow {
    pub machine_id: String,
    pub machine_name: String,
    pub id: SessionId,
    pub agent: String,
    pub title: Option<String>,
    pub cwd: String,
    pub status: &'static str,
    pub doing: Option<String>,
    /// The first line of its last reply, shown while it is idle, as inline HTML.
    pub reply_html: Option<String>,
    /// The lines changed in its checkout when its last turn ended.
    pub changes: Option<LineChanges>,
    /// In milliseconds since the Unix epoch.
    pub started_at: u64,
    pub last_activity: u64,
    pub external: bool,
    pub question: Option<AgentQuestion>,
    /// The session whose agent started this one.
    pub parent: Option<SessionParent>,
    /// A temporary reviewer of its parent's changes.
    pub reviewer: bool,
    /// Started in the background by its parent, so no thread of its chat.
    pub background: bool,
    /// Its subagents that still run.
    pub subagents: u32,
    /// The model it runs on, when its node says.
    pub model: Option<ModelId>,
    /// The home assistant.
    pub assistant: bool,
    /// The named account it runs as; `None` for the agent's default one.
    pub account: Option<AccountName>,
    /// The custom agent it runs as.
    pub persona: Option<Persona>,
    /// Where its node says it works: the checkout and branch.
    pub place: Option<WorkPlace>,
    /// The session on the same machine this chat carries on.
    pub continues: Option<SessionId>,
}

impl SessionRow {
    pub fn id(&self) -> &SessionId {
        &self.id
    }
}

impl From<MachineSession> for SessionRow {
    fn from(session: MachineSession) -> Self {
        Self {
            status: session.status.into(),
            started_at: epoch_ms(session.started_at),
            last_activity: epoch_ms(session.last_activity),
            machine_id: session.machine_id,
            machine_name: session.machine_name,
            id: session.id,
            agent: session.agent,
            title: session.title,
            cwd: session.cwd,
            doing: session.doing,
            reply_html: session.reply.as_deref().map(markdown::inline_html),
            changes: session.changes,
            external: session.external,
            question: session.question,
            parent: None,
            reviewer: false,
            background: false,
            subagents: session.subagents,
            model: session.model,
            assistant: session.assistant,
            account: session.account,
            persona: session.persona,
            place: session.place,
            continues: session.continues,
        }
    }
}

/// Puts what this app knows on `session`: its new folder when moved and the
/// user's title. False when it is being deleted and shows no more.
pub fn overlay(fleet: &Fleet, session: &mut MachineSession) -> bool {
    let ops = fleet.node_ops();

    if ops.is_deleting_session(&session.machine_id, &session.id) {
        return false;
    }

    if let Some(folder) = ops.relocated_folder(&session.machine_id, &session.id) {
        session.cwd = folder;
    }

    if let Some(mesh) = fleet.mesh() {
        beep_fleet::session_titles::apply(&mesh, session);
    }

    true
}

fn session_rows(rows: Vec<MachineSession>) -> Vec<SessionRow> {
    rows.into_iter().map(SessionRow::from).collect()
}

fn sessions_page(sent: SentList) -> SessionsPage {
    SessionsPage {
        sessions: session_rows(sent.rows),
        more: sent.more,
    }
}

/// Each machine's folders among `places`, sorted, once.
fn keys(places: &[Place]) -> Vec<MachineFolders> {
    let mut keys: Vec<MachineFolders> = Vec::new();

    for place in places {
        match keys
            .iter_mut()
            .find(|(machine, _)| *machine == place.machine)
        {
            Some((_, folders)) => folders.push(place.folder.clone()),
            None => keys.push((place.machine, vec![place.folder.clone()])),
        }
    }

    for (_, folders) in &mut keys {
        folders.sort();
        folders.dedup();
    }

    keys
}

/// The machines' rows as the windows list them: Beep's own sessions as the mirror holds them,
/// those in the lists' folders it has and the answers lack, without sessions being deleted,
/// in their new folder when moved, with their saved titles, newest first.
fn finish(
    fleet: &Fleet,
    mirrored: &Rows,
    keys: &[MachineFolders],
    rows: Vec<MachineSession>,
) -> Vec<MachineSession> {
    let rows = with_mirrored(rows, mirrored, keys)
        .into_iter()
        .filter_map(|mut session| overlay(fleet, &mut session).then_some(session));

    listing::project_history(rows)
}

/// `rows`, the machines' history, with Beep's own sessions as the mirror holds them: its row
/// for each the history lists, and the ones in the lists' folders the history lacks.
fn with_mirrored(
    rows: Vec<MachineSession>,
    mirrored: &Rows,
    keys: &[MachineFolders],
) -> Vec<MachineSession> {
    let mut rows = listing::merge_owned(rows, mirrored.linked());

    for (machine, folders) in keys {
        let machine_id = machine.to_string();
        let missing: Vec<MachineSession> = mirrored
            .beep()
            .filter(|row| row.machine_id == machine_id && in_any_folder(&row.cwd, folders))
            .filter(|row| {
                !rows.iter().any(|held| {
                    held.machine_id == machine_id && held.agent == row.agent && held.id == row.id
                })
            })
            .cloned()
            .collect();
        rows.extend(missing);
    }

    rows
}

/// The actor's state: each machine's last answer and each list's machines and last sent rows.
pub struct Lists {
    me: EndpointId,
    answers: HashMap<MachineFolders, Answer>,
    lists: HashMap<ListId, Listed>,
}

#[derive(Default)]
struct Answer {
    /// The newest page (`None` until the machine answered or failed once).
    rows: Option<Vec<MachineSession>>,
    /// Older pages loaded on demand for this key.
    older: Vec<MachineSession>,
    /// Cursor for the next older page, if the machine has more history.
    next: Option<HistoryCursor>,
    /// Whether `rows` holds an answer from the machine rather than a failed first read.
    answered: bool,
    at: Option<Instant>,
    asking: bool,
    /// Whether a load-more page request is currently in flight for this key.
    loading_more: bool,
    /// Its node pushes the newest page, so it is not read again when a window asks.
    fed: bool,
    /// Raised when its sessions change here, so an answer asked before is dropped.
    generation: u64,
}

impl Answer {
    /// Puts a newer top page in place. Sessions that came since push the last rows of the page
    /// before out of it: they join the older pages, which begin below them. A row that is gone
    /// from within the new page is gone from the machine.
    fn take_top(&mut self, rows: Vec<MachineSession>, next: Option<HistoryCursor>) {
        if self.older.is_empty() {
            self.next = next;
        } else if let Some(end) = next {
            let known: HashSet<(&str, &SessionId)> = rows
                .iter()
                .chain(&self.older)
                .map(|row| (row.agent.as_str(), &row.id))
                .collect();
            let pushed_out: Vec<MachineSession> = self
                .rows
                .iter()
                .flatten()
                .filter(|row| below(row, &end))
                .filter(|row| !known.contains(&(row.agent.as_str(), &row.id)))
                .cloned()
                .collect();
            self.older.splice(0..0, pushed_out);
        }

        self.rows = Some(rows);
    }

    /// The newest page plus any older pages loaded on demand, deduplicated by `(agent, id)`.
    fn all_rows(&self) -> Option<Vec<MachineSession>> {
        let top = self.rows.as_ref()?;
        if self.older.is_empty() {
            return Some(top.clone());
        }

        let mut rows = top.clone();
        let seen: HashSet<(&str, &SessionId)> = top
            .iter()
            .map(|row| (row.agent.as_str(), &row.id))
            .collect();
        for row in &self.older {
            if !seen.contains(&(row.agent.as_str(), &row.id)) {
                rows.push(row.clone());
            }
        }
        Some(rows)
    }
}

/// Whether `row` comes after the page that ends at `end`, in the order of `top_page`.
fn below(row: &MachineSession, end: &HistoryCursor) -> bool {
    let active = row
        .last_activity
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());

    (Reverse(active), row.agent.as_str(), row.id.as_ref())
        > (
            Reverse(end.last_activity),
            end.agent.as_str(),
            end.id.as_ref(),
        )
}

/// A list's rows, unanswered machines, and whether any machine has older pages left.
#[derive(Clone, Debug, PartialEq)]
pub struct SentList {
    pub rows: Vec<MachineSession>,
    pub unanswered: Vec<String>,
    pub more: bool,
}

struct Listed {
    keys: Vec<MachineFolders>,
    /// What was last sent, so the same list and unanswered set are not sent twice.
    sent: Option<SentList>,
    /// The windows showing it, by label.
    holders: HashSet<String>,
}

/// A machine asked for its newest page of sessions, and the generation of its answer then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub key: MachineFolders,
    generation: u64,
}

/// A machine asked for its next older page of sessions after `before`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskedMore {
    pub key: MachineFolders,
    pub before: HistoryCursor,
}

/// What a change leads to: the lists to send and the machines to ask.
#[derive(Default)]
pub struct Moved {
    pub sent: Vec<(ListId, SentList)>,
    pub fetch: Vec<Asked>,
}

/// Puts what the app knows on the rows a list merged, given the machines and folders it holds.
type Finish<'a> = &'a dyn Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>;

impl Lists {
    pub fn new(me: EndpointId) -> Self {
        Self {
            me,
            answers: HashMap::new(),
            lists: HashMap::new(),
        }
    }

    /// `list` shown by `holder`, with `keys` its machines now: its rows once every machine
    /// answered, and the machines whose answer is old to ask. This Mac's is always old.
    pub fn want(
        &mut self,
        list: ListId,
        holder: &str,
        keys: Vec<MachineFolders>,
        now: Instant,
        finish: impl Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>,
    ) -> (Option<SentList>, Moved) {
        let mut moved = Moved::default();

        for key in &keys {
            let mine = key.0 == self.me;
            let answer = self.answers.entry(key.clone()).or_default();
            if !answer.fed && answer.at.is_none_or(|at| mine || now - at >= FRESH) {
                moved.fetch.extend(ask(key, answer));
            }
        }

        let unanswered = self.unanswered(&keys);
        let more = self.has_more(&keys);
        let sent = unanswered
            .is_empty()
            .then(|| self.merged(&keys).map(|rows| finish(&keys, rows)))
            .flatten()
            .map(|rows| SentList {
                rows,
                unanswered: Vec::new(),
                more,
            });
        let mut holders = self
            .lists
            .remove(&list)
            .map(|listed| listed.holders)
            .unwrap_or_default();
        holders.insert(holder.to_owned());
        self.lists.insert(
            list,
            Listed {
                sent: sent.clone(),
                keys,
                holders,
            },
        );

        (sent, moved)
    }

    /// The machines of `list` that still have older pages and are not already loading one.
    pub fn more(&mut self, list: &ListId) -> Vec<AskedMore> {
        let Some(keys) = self.lists.get(list).map(|listed| listed.keys.clone()) else {
            return Vec::new();
        };
        let mut fetch = Vec::new();

        for key in keys {
            let Some(answer) = self.answers.get_mut(&key) else {
                continue;
            };
            if answer.loading_more {
                continue;
            }
            if let Some(before) = answer.next.clone() {
                answer.loading_more = true;
                fetch.push(AskedMore { key, before });
            }
        }

        fetch
    }

    /// The current merged rows and pagination state for `list`, when every machine has answered.
    pub fn snapshot(
        &self,
        list: &ListId,
        finish: impl Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>,
    ) -> Option<SentList> {
        let listed = self.lists.get(list)?;
        let rows = finish(&listed.keys, self.merged(&listed.keys)?);
        Some(SentList {
            rows,
            unanswered: self.unanswered(&listed.keys),
            more: self.has_more(&listed.keys),
        })
    }

    /// A machine answered its newest page, or failed with `None`, which keeps what it said before
    /// and is asked again on the next want. An answer asked before its sessions changed here is
    /// dropped and the machine asked again.
    pub fn answered(
        &mut self,
        asked: Asked,
        page: Option<HistoryPage>,
        now: Instant,
        finish: impl Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>,
    ) -> Moved {
        if !self.listed(&asked.key) {
            // Its lists went away while it was asked.
            self.answers.remove(&asked.key);
            return Moved::default();
        }

        let answer = self.answers.entry(asked.key.clone()).or_default();
        answer.asking = false;

        // A pushed history is newer than the read that was out.
        if answer.fed && asked.generation != answer.generation {
            return Moved::default();
        }

        if asked.generation != answer.generation {
            return Moved {
                sent: Vec::new(),
                fetch: ask(&asked.key, answer).into_iter().collect(),
            };
        }

        match page {
            Some(page) => {
                answer.answered = true;
                answer.at = Some(now);
                answer.take_top(page.rows, page.next);
            }
            None => {
                answer.rows.get_or_insert_with(Vec::new);
            }
        }

        Moved {
            sent: self.changed(|keys| keys.contains(&asked.key), &finish),
            fetch: Vec::new(),
        }
    }

    /// A machine answered an older history page. Failed reads leave `next` in place so the user
    /// can retry.
    pub fn more_answered(
        &mut self,
        asked: AskedMore,
        page: Option<HistoryPage>,
        finish: impl Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>,
    ) -> Moved {
        if !self.listed(&asked.key) {
            self.answers.remove(&asked.key);
            return Moved::default();
        }

        let answer = self.answers.entry(asked.key.clone()).or_default();
        answer.loading_more = false;

        let Some(page) = page else {
            return Moved::default();
        };

        if answer.next.as_ref() != Some(&asked.before) {
            return Moved::default();
        }

        let mut seen: HashSet<(String, SessionId)> = answer
            .older
            .iter()
            .map(|row| (row.agent.clone(), row.id.clone()))
            .collect();
        for row in page.rows {
            if seen.insert((row.agent.clone(), row.id.clone())) {
                answer.older.push(row);
            }
        }
        answer.next = page.next;

        Moved {
            sent: self.changed(|keys| keys.contains(&asked.key), &finish),
            fetch: Vec::new(),
        }
    }

    /// The keys some list holds.
    pub fn keys(&self) -> HashSet<MachineFolders> {
        self.lists
            .values()
            .flat_map(|listed| listed.keys.iter().cloned())
            .collect()
    }

    /// The machine pushed its newest history page for `key`: it replaces the top page, keeps any
    /// older pages already loaded, and drops any initial read that was out.
    pub fn fed(
        &mut self,
        key: MachineFolders,
        rows: Vec<MachineSession>,
        next: Option<HistoryCursor>,
        finish: impl Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>,
    ) -> Moved {
        if !self.listed(&key) {
            return Moved::default();
        }

        let answer = self.answers.entry(key.clone()).or_default();
        answer.fed = true;
        answer.answered = true;
        answer.generation += 1;
        answer.at = Some(Instant::now());
        answer.take_top(rows, next);

        Moved {
            sent: self.changed(|keys| keys.contains(&key), &finish),
            fetch: Vec::new(),
        }
    }

    /// The push for `key` ended: the next ask reads it, and it is read now.
    pub fn unfed(&mut self, key: &MachineFolders) -> Moved {
        let listed = self.listed(key);
        let Some(answer) = self.answers.get_mut(key) else {
            return Moved::default();
        };

        if !answer.fed {
            return Moved::default();
        }

        answer.fed = false;
        answer.at = None;

        Moved {
            sent: Vec::new(),
            fetch: ask(key, answer).filter(|_| listed).into_iter().collect(),
        }
    }

    /// `session` on `machine` is gone from every list.
    pub fn forget(
        &mut self,
        machine: EndpointId,
        session: &SessionId,
        finish: impl Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>,
    ) -> Moved {
        for (_, answer) in self.answers.iter_mut().filter(|(key, _)| key.0 == machine) {
            answer.generation += 1;
            if let Some(rows) = &mut answer.rows {
                rows.retain(|row| row.id != *session);
            }
            answer.older.retain(|row| row.id != *session);
        }

        Moved {
            sent: self.changed(|keys| keys.iter().any(|key| key.0 == machine), &finish),
            fetch: Vec::new(),
        }
    }

    /// The lists of `machines` whose rows differ from what was sent, now sent.
    pub fn redraw(
        &mut self,
        machines: &HashSet<EndpointId>,
        finish: impl Fn(&[MachineFolders], Vec<MachineSession>) -> Vec<MachineSession>,
    ) -> Moved {
        Moved {
            sent: self.changed(
                |keys| keys.iter().any(|key| machines.contains(&key.0)),
                &finish,
            ),
            fetch: Vec::new(),
        }
    }

    /// Asks `machine` again for its lists; what it said stays until it answers.
    pub fn stale(&mut self, machine: EndpointId) -> Moved {
        self.stale_where(machine, |_| true)
    }

    /// Asks the machines in `online` whose listed answers failed or went stale while offline.
    pub fn online(&mut self, online: &HashSet<EndpointId>) -> Moved {
        let listed: Vec<MachineFolders> = self
            .keys()
            .into_iter()
            .filter(|(machine, _)| machine != &self.me && online.contains(machine))
            .collect();
        let mut moved = Moved::default();

        for key in listed {
            let answer = self.answers.entry(key.clone()).or_default();
            if !answer.fed && answer.at.is_none() {
                moved.fetch.extend(ask(&key, answer));
            }
        }

        moved
    }

    /// Asks `machine` again for the lists whose answer holds `session`, which has the old
    /// folder, or covers `folder`, which holds it now. The others cannot have changed.
    pub fn relocated(&mut self, machine: EndpointId, session: &SessionId, folder: &str) -> Moved {
        self.stale_where(machine, |(key, answer)| {
            in_any_folder(folder, &key.1)
                || answer
                    .rows
                    .as_ref()
                    .is_some_and(|rows| rows.iter().any(|row| row.id == *session))
        })
    }

    fn stale_where(
        &mut self,
        machine: EndpointId,
        stale: impl Fn((&MachineFolders, &Answer)) -> bool,
    ) -> Moved {
        let listed: Vec<MachineFolders> = self
            .lists
            .values()
            .flat_map(|listed| &listed.keys)
            .filter(|key| key.0 == machine)
            .cloned()
            .collect();
        let mut moved = Moved::default();

        for (key, answer) in self.answers.iter_mut().filter(|(key, _)| key.0 == machine) {
            if !stale((key, answer)) {
                continue;
            }

            answer.generation += 1;
            answer.at = None;
            if listed.contains(key) {
                moved.fetch.extend(ask(key, answer));
            }
        }

        moved
    }

    /// `holder` no longer shows `list`: with no window left on it, the list goes.
    pub fn drop_list(&mut self, list: &ListId, holder: &str) {
        if let Some(listed) = self.lists.get_mut(list) {
            listed.holders.remove(holder);
        }

        self.drop_unheld();
    }

    /// The window `holder` closed shows no list.
    pub fn closed(&mut self, holder: &str) {
        for listed in self.lists.values_mut() {
            listed.holders.remove(holder);
        }

        self.drop_unheld();
    }

    /// Drops the project lists no window shows, and the answers no list holds. Home stays.
    fn drop_unheld(&mut self) {
        self.lists
            .retain(|id, listed| *id == ListId::Home || !listed.holders.is_empty());
        self.keep_answers();
    }

    pub fn holders(&self, list: &ListId) -> Option<&HashSet<String>> {
        self.lists.get(list).map(|listed| &listed.holders)
    }

    /// Drops the answers no list holds.
    fn keep_answers(&mut self) {
        self.answers
            .retain(|key, _| self.lists.values().any(|listed| listed.keys.contains(key)));
    }

    fn listed(&self, key: &MachineFolders) -> bool {
        self.lists.values().any(|listed| listed.keys.contains(key))
    }

    /// The lists `touched` names whose rows or unanswered machines differ from what was sent,
    /// now sent.
    fn changed(
        &mut self,
        touched: impl Fn(&[MachineFolders]) -> bool,
        finish: Finish<'_>,
    ) -> Vec<(ListId, SentList)> {
        let ids: Vec<ListId> = self
            .lists
            .iter()
            .filter(|(_, listed)| touched(&listed.keys))
            .map(|(id, _)| id.clone())
            .collect();
        let mut sent = Vec::new();

        for id in ids {
            let Some(listed) = self.lists.get(&id) else {
                continue;
            };
            let Some(rows) = self
                .merged(&listed.keys)
                .map(|rows| finish(&listed.keys, rows))
            else {
                continue;
            };
            let unanswered = self.unanswered(&listed.keys);
            let more = self.has_more(&listed.keys);
            let next = SentList {
                rows,
                unanswered,
                more,
            };
            let Some(listed) = self.lists.get_mut(&id) else {
                continue;
            };
            if listed.sent.as_ref() != Some(&next) {
                listed.sent = Some(next.clone());
                sent.push((id, next));
            }
        }

        sent
    }

    /// Whether any machine among `keys` still has older history pages to load.
    fn has_more(&self, keys: &[MachineFolders]) -> bool {
        keys.iter()
            .any(|key| self.answers.get(key).is_some_and(|a| a.next.is_some()))
    }

    /// The machines among `keys` whose history has not answered yet.
    fn unanswered(&self, keys: &[MachineFolders]) -> Vec<String> {
        keys.iter()
            .filter(|key| !self.answers.get(*key).is_some_and(|answer| answer.answered))
            .map(|(machine, _)| machine.to_string())
            .collect()
    }

    /// Every machine's rows among `keys`, once each has answered.
    fn merged(&self, keys: &[MachineFolders]) -> Option<Vec<MachineSession>> {
        let mut rows = Vec::new();

        for key in keys {
            rows.extend(self.answers.get(key)?.all_rows()?);
        }

        Some(rows)
    }
}

/// `key` to ask, unless it is being asked.
fn ask(key: &MachineFolders, answer: &mut Answer) -> Option<Asked> {
    if answer.asking {
        return None;
    }

    answer.asking = true;
    Some(Asked {
        key: key.clone(),
        generation: answer.generation,
    })
}
