//! Sessions and folders found in the agents' own logs and on disk.

use super::{
    AgentKind, Begin, SavedSession, Session, claude,
    family::Since,
    limits::{DEFAULT_FOLDERS, DEFAULT_IN_FOLDERS, MAX_FOLDERS, MAX_IN_FOLDERS},
    listings::{Listed, Listings},
    live::TAIL_ENTRIES,
    running::Starter,
    session::{Command, History, Lined, Source, ended_for_good},
    sessions::{self, find_session},
};
use crate::logs::found::{self, Agent};
use crate::logs::picture::Picture;
use crate::logs::subagent::Run as SubagentRun;
use crate::logs::window::clamp_limit;
use crate::logs::{claude::Store, found::Stores};
use crate::occupancy::Holding;
use anyhow::{Context, Result};
use beep_proto::node::{
    agent::{
        Entry, ExternalAsk, ExternalSession, HistoryCursor, MAX_EXTERNAL_NAMED, ParentLink,
        Presence, SessionFolder, SessionInfo, SessionPage, Status,
    },
    events::Topic,
};
use beep_proto::watched;
use beep_proto::{ModelId, SessionId};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{task::spawn_blocking, time::Instant};

/// One page of a session's transcript and whether it reaches entry 0 of the
/// conversation, even when a positive shift leaves `earlier` non-zero.
pub(crate) struct TranscriptPage {
    pub(crate) entries: Vec<Entry>,
    pub(crate) earlier: u64,
    pub(crate) at_start: bool,
}

/// How long `close_external` waits for the process to end.
const CLOSE_WAIT: Duration = Duration::from_secs(8);

/// The absolute folders asked, each also by its real path.
async fn asked_folders(folders: Vec<String>) -> Result<Vec<PathBuf>> {
    let folders: Vec<PathBuf> = folders
        .into_iter()
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .collect();

    Ok(spawn_blocking(move || found::with_real(folders)).await?)
}

impl Listings {
    /// Reads the checkouts saved in the node's folder `dir` and the agents'
    /// logs ahead of the first requests, then walks `root` so checkouts made
    /// or removed since count. The saved list answers during the walk; with
    /// none saved, `disk_checkouts` refuses until it ends. No rescan runs
    /// meanwhile, so the walk is the only writer of the list.
    pub async fn warm(&self, root: Option<PathBuf>, dir: PathBuf) {
        let _walking = self.rescanning.lock().await;
        let Some(root) = root else {
            self.publish_checkouts(Some(Arc::default()));
            self.read_logs_ahead().await;
            return;
        };
        let reading = dir.clone();
        let saved = spawn_blocking(move || found::saved_checkouts(&reading))
            .await
            .unwrap_or_else(|e| {
                log::warn!("the saved checkouts were not read: {e}");
                None
            });
        let first_walk = saved.is_none();
        self.publish_checkouts(saved.map(Arc::new));
        self.read_logs_ahead().await;
        let walk = match spawn_blocking(move || found::walk(&root, &dir)).await {
            Ok(walk) => walk,
            Err(e) => {
                log::warn!("the checkouts on disk were not walked: {e}");
                return;
            }
        };

        if first_walk || walk.whole {
            self.publish_checkouts(Some(Arc::new(walk.found)));
        } else {
            log::info!("the walk for checkouts was cut short; kept the saved list");
        }
    }

    /// Walks `root` again, quickly and not deep, so a checkout made since the last walk
    /// counts, and saves the list in `dir`. Nothing while a walk runs or another
    /// rescan does: what that one finds serves this one too.
    pub async fn rescan(&self, root: PathBuf, dir: PathBuf) -> Result<()> {
        let Ok(_walking) = self.rescanning.try_lock() else {
            return Ok(());
        };

        let known = self.disk_checkouts()?;
        let all = spawn_blocking(move || found::rescan(&root, &dir, &known))
            .await
            .context("walking for checkouts again")?;
        self.publish_checkouts(Some(Arc::new(all)));

        Ok(())
    }

    fn publish_checkouts(&self, checkouts: Option<Arc<Vec<found::Checkout>>>) {
        *crate::lock(&self.on_disk) = checkouts;
    }

    async fn read_logs_ahead(&self) {
        if let Err(e) = super::reach::sighted_folders(&self.occupancy).await {
            log::debug!("the agents' logs were not read ahead: {e:#}");
        }
    }

    /// The checkouts under the search folder `warm` read. An error until it
    /// read some, which the first walk can make minutes: requests do not wait,
    /// and an answer without them would say a checkout is not there.
    fn disk_checkouts(&self) -> Result<Arc<Vec<found::Checkout>>> {
        crate::lock(&self.on_disk)
            .clone()
            .context("still looking for checkouts on this machine")
    }

    /// Where Claude Code keeps the sessions started outside Beep.
    pub(crate) fn external(&self) -> &Store {
        self.occupancy.claude()
    }

    /// Where Codex, pi, flsh and OpenCode keep theirs.
    pub(crate) fn stores(&self) -> &Stores {
        self.occupancy.stores()
    }

    /// The Claude Code sessions started outside Beep, newest first.
    pub async fn external_sessions(&self, limit: u32) -> Result<Vec<ExternalSession>> {
        self.external_of(Agent::Claude.as_ref(), limit, None).await
    }

    /// Every session the agents' stores hold, with the folder it ran in:
    /// what the watcher last read while they are watched, else a read of them.
    pub(super) async fn sightings(&self) -> Result<Vec<found::Seen>> {
        let sighted = self.occupancy.sighted().await?;

        Ok(self.occupancy.with_present(sighted.seen.as_ref().clone()))
    }

    /// The checkouts coding agents worked in, then the other checkouts
    /// found on disk, newest session or commit first. One listing runs at a
    /// time for a `limit`: an ask for it that came while one ran takes what
    /// it found. An ask for another limit does not wait.
    pub async fn found_folders(&self, limit: u32) -> Result<Vec<SessionFolder>> {
        let limit = clamp_limit(limit, DEFAULT_FOLDERS, MAX_FOLDERS);
        let asked = Instant::now();
        let slot = crate::lock(&self.listed).entry(limit).or_default().clone();
        let mut listed = slot.lock().await;

        if let Some(done) = listed.as_ref()
            && done.at >= asked
        {
            return Ok(done.folders.as_ref().clone());
        }

        let on_disk = self.disk_checkouts()?;
        let seen = self.sightings().await?;
        let home = dirs::home_dir();
        let folders = spawn_blocking(move || {
            let mut out = found::folders(&seen, home.as_deref(), limit, found::checkout);
            found::add_checkouts(&mut out, &on_disk, home.as_deref(), limit);
            found::with_commits(&mut out, found::last_commit);
            out
        })
        .await
        .context("looking up the folders' checkouts")?;
        *listed = Some(Listed {
            at: Instant::now(),
            folders: Arc::new(folders.clone()),
        });
        Ok(folders)
    }

    /// The sessions that ran in `folders` or below, newest first.
    pub async fn sessions_in(
        &self,
        folders: Vec<String>,
        limit: u32,
    ) -> Result<Vec<ExternalSession>> {
        let limit = clamp_limit(limit, DEFAULT_IN_FOLDERS, MAX_IN_FOLDERS);
        let folders = asked_folders(folders).await?;
        let mut seen = self.sightings().await?;
        self.drop_subagents(&mut seen);
        let picked = {
            let folders = folders.clone();
            spawn_blocking(move || found::in_folders(seen, &folders, limit)).await?
        };
        let mut sessions = self.describe_history(picked, Some(folders)).await?;
        sessions.truncate(limit);

        Ok(sessions)
    }

    /// Pages metadata without a total history cap. The cursor follows the
    /// discovery order, even when a file disappears while describing it.
    pub async fn sessions_page(
        &self,
        folders: Option<Vec<String>>,
        limit: u32,
        before: Option<HistoryCursor>,
    ) -> Result<SessionPage> {
        let limit = clamp_limit(limit, DEFAULT_IN_FOLDERS, MAX_IN_FOLDERS);
        let folders = match folders {
            Some(folders) => Some(asked_folders(folders).await?),
            None => None,
        };
        let mut seen = self.sightings().await?;
        self.drop_subagents(&mut seen);
        if folders.is_none() {
            seen.retain(|s| matches!(s.agent, Agent::Agy | Agent::Claude | Agent::Codex));
        }
        let (picked, next) = {
            let folders = folders.clone();
            spawn_blocking(move || {
                found::history_page(seen, folders.as_deref(), limit, before.as_ref())
            })
            .await?
        };
        let selected: HashSet<_> = picked
            .iter()
            .map(|seen| (seen.agent.to_string(), seen.id.clone()))
            .collect();
        let mut sessions = self.describe_history(picked, folders).await?;
        sessions.retain(|session| selected.contains(&(session.agent.clone(), session.id.clone())));
        for session in &mut sessions {
            session.last_prompt.clear();
            session.last_message.clear();
        }
        Ok(SessionPage { sessions, next })
    }

    /// Leaves out the sessions an agent started: they show under their
    /// parent, not as history of their own. The assistant's threads stay,
    /// as its chats list them, and so do a session whose parent here was
    /// deleted and an independent one whose parent is closed or on another
    /// machine. This runs before a page is cut to its limit.
    pub(crate) fn drop_subagents(&self, seen: &mut Vec<found::Seen>) {
        let saved = self.reopen.saved_sessions();
        let assistants: HashSet<&SessionId> = saved
            .iter()
            .filter(|saved| saved.info.assistant)
            .map(|saved| &saved.info.id)
            .collect();
        let kept: HashSet<&SessionId> = saved.iter().map(|saved| &saved.info.id).collect();
        let me = self.reopen.links.me();
        let live = self.sessions.read();
        let under_parent = |link: &ParentLink| {
            let ids = [&link.session, &link.key];
            let here = link.machine == me;

            if link.independent {
                return here
                    && ids.into_iter().any(|id| {
                        find_session(&live, id)
                            .is_some_and(|parent| !watched::read(&parent.live, ended_for_good))
                    });
            }

            // A parent elsewhere cannot be seen from here.
            !here
                || ids
                    .into_iter()
                    .any(|id| kept.contains(id) || find_session(&live, id).is_some())
        };
        let subagents: HashSet<&SessionId> =
            saved
                .iter()
                .filter(|saved| {
                    saved.info.parent.as_ref().is_some_and(|link| {
                        !assistants.contains(&link.session) && under_parent(link)
                    })
                })
                .map(|saved| &saved.info.id)
                .collect();
        seen.retain(|session| !subagents.contains(&session.id));
    }

    async fn describe_history(
        &self,
        picked: Vec<found::Seen>,
        folders: Option<Vec<PathBuf>>,
    ) -> Result<Vec<ExternalSession>> {
        let (claude, others): (Vec<found::Seen>, Vec<found::Seen>) = picked
            .into_iter()
            .partition(|seen| seen.agent == Agent::Claude);
        let ids: HashSet<SessionId> = claude.into_iter().map(|seen| seen.id).collect();
        let owned = self.sessions.owned();
        let starting = self.sessions.starting_pids();
        let stores = self.stores().clone();
        let described = spawn_blocking(move || {
            let now = SystemTime::now();
            others
                .into_iter()
                .map(|seen| stores.describe(seen, now))
                .collect::<Vec<_>>()
        });
        let (claude, others) = tokio::join!(self.external().named(ids, owned.clone()), described);
        let mut sessions = claude?;
        sessions.extend(others.context("reading the sessions' titles")?);
        self.occupancy.presence().merge(&mut sessions);
        if let Some(folders) = folders {
            sessions = spawn_blocking(move || {
                let mut under = found::Under::new(&folders);
                sessions.retain(|session| under.has(Path::new(&session.cwd)));
                sessions
            })
            .await?;
        }

        for session in &mut sessions {
            if session.taken_over.is_none() {
                session.taken_over = owned.get(&session.id).cloned();
            }
        }

        // A running reviewer is never listed (`Session::reviewer`), nor is a
        // session whose process this node is still starting before ACP names it.
        sessions.retain(|session| {
            !session
                .taken_over
                .as_ref()
                .is_some_and(|id| self.reviews.is_reviewer(id))
                && !(session.taken_over.is_none()
                    && session.pid.is_some_and(|pid| starting.contains(&pid)))
        });

        self.mark_kept(&mut sessions);
        sessions.sort_by_key(|session| Reverse(session.last_activity));
        Ok(sessions)
    }

    /// Sessions of `agent` started outside Beep, newest first: at most
    /// `limit`, or only `session` when given.
    pub(crate) async fn external_of(
        &self,
        agent: &str,
        limit: u32,
        session: Option<SessionId>,
    ) -> Result<Vec<ExternalSession>> {
        let mut sessions = self.raw_external_of(agent, limit, session).await?;
        self.mark_kept(&mut sessions);
        Ok(sessions)
    }

    pub(crate) async fn raw_external_of(
        &self,
        agent: &str,
        limit: u32,
        session: Option<SessionId>,
    ) -> Result<Vec<ExternalSession>> {
        let mut sessions = if agent == Agent::Claude.as_ref() {
            self.external()
                .list(limit, session, self.sessions.owned())
                .await?
        } else {
            self.stores_external(agent, limit, session).await?
        };
        self.sessions.mark_taken_over(&mut sessions);

        Ok(sessions)
    }

    /// The session outside Beep `session`, as a follow of it describes it.
    pub(super) async fn outside(&self, session: &SessionId) -> Option<ExternalSession> {
        let one = |found: Result<Vec<ExternalSession>>| {
            found
                .inspect_err(|e| log::debug!("a session was not described: {e:#}"))
                .ok()?
                .into_iter()
                .find(|found| found.id == *session)
        };
        let claude = self.raw_external_of(Agent::Claude.as_ref(), 1, Some(session.clone()));
        let mut found = match one(claude.await) {
            Some(found) => found,
            None => {
                let seen = self.sightings().await.ok()?;
                let agent = seen.iter().find(|seen| seen.id == *session)?.agent;
                one(self
                    .raw_external_of(agent.as_ref(), 1, Some(session.clone()))
                    .await)?
            }
        };
        self.occupancy
            .settle_closed(std::slice::from_mut(&mut found));

        Some(found)
    }

    pub(super) fn follow_roots(&self, agent: Agent) -> Vec<PathBuf> {
        match agent {
            Agent::Claude => self.external().follow_paths(),
            other => self.stores().follow_paths(Some(other)),
        }
    }

    /// Gives those of `sessions` that ran here what this node kept of them:
    /// that one was the home assistant, so it stays with its chats once it
    /// ended, and the name its parent gave it and the custom agent it ran
    /// as, which its agent's files lack.
    pub(super) fn mark_kept(&self, sessions: &mut [ExternalSession]) {
        let kept: HashMap<SessionId, SavedSession> = self
            .reopen
            .saved_sessions()
            .into_iter()
            .map(|saved| (saved.info.id.clone(), saved))
            .collect();

        for session in sessions {
            let kept = kept.get(&session.id);
            session.assistant = kept.is_some_and(|kept| kept.info.assistant && !kept.info.reviewer);
            session.persona = kept.and_then(|kept| kept.info.persona.clone());
            session.continues = kept.and_then(|kept| kept.info.continues.clone());

            if let Some(kept) = kept
                && kept.named
            {
                session.title.clone_from(&kept.info.title);
            }
        }
    }

    /// The session `id` of `agent` started outside Beep, when this node
    /// finds it; `owned` names the sessions this node runs.
    pub(super) async fn find_external(
        &self,
        agent: Agent,
        id: &SessionId,
        owned: HashMap<SessionId, SessionId>,
    ) -> Result<Option<ExternalSession>> {
        Ok(match agent {
            Agent::Claude => self
                .external()
                .list(1, Some(id.clone()), owned)
                .await?
                .into_iter()
                .next(),
            other => {
                let stores = self.stores().clone();
                let id = id.clone();
                spawn_blocking(move || stores.find(other, &id)).await?
            }
        })
    }

    /// Sessions of `agent`, one other than Claude Code, started outside
    /// Beep, newest first: at most `limit`, or only `session` when given.
    pub(super) async fn stores_external(
        &self,
        agent: &str,
        limit: u32,
        session: Option<SessionId>,
    ) -> Result<Vec<ExternalSession>> {
        let agent = agent
            .parse::<Agent>()
            .ok()
            .filter(|agent| *agent != Agent::Claude)
            .with_context(|| format!("this node lists no {agent} sessions started outside Beep"))?;
        let limit = clamp_limit(limit, 1, MAX_IN_FOLDERS);
        let stores = self.stores().clone();
        let only = session.clone();
        let (mut sessions, files) = spawn_blocking(move || {
            let now = SystemTime::now();
            let seen: Vec<_> = match session.as_ref() {
                Some(id) => stores.seen(Some(agent), id).into_iter().collect(),
                None => {
                    let mut seen = stores.sessions(Some(agent));
                    seen.sort_by_key(|seen| Reverse(seen.last_activity));
                    seen.truncate(limit);
                    seen
                }
            };
            // Keep the paths from this listing. Resolving each id again walks the
            // entire store once per row.
            let mut files = HashMap::new();
            let sessions = seen
                .into_iter()
                .map(|seen| {
                    let file = seen.file.clone();
                    let session = stores.describe(seen, now);
                    if session.pid.is_none()
                        && !session.id.as_ref().starts_with("subagent:")
                        && let Some(file) = file
                    {
                        let file = if agent == Agent::Agy {
                            found::agy::presence_file(file)
                        } else {
                            file
                        };
                        files.insert(file, session.id.clone());
                    }
                    session
                })
                .collect::<Vec<_>>();

            (sessions, files)
        })
        .await?;
        let rollouts: HashMap<_, _> = if agent == Agent::Codex {
            files
                .iter()
                .map(|(path, id)| (id.clone(), path.clone()))
                .collect()
        } else {
            HashMap::new()
        };
        let held = self.occupancy.held_files(files).await;

        for found in &mut sessions {
            // A native thread shares its parent's process. Its own turn events,
            // rather than the process holding its file, say whether it works.
            if found.id.as_ref().starts_with("subagent:") {
                continue;
            }

            let held = held.get(&found.id).copied().unwrap_or(Holding::Unknown);
            found.presence = crate::occupancy::settle(found.presence, found.pid, held);

            if found.pid.is_none() {
                found.pid = held.pid();
            }
        }

        self.occupancy.presence().merge(&mut sessions);
        sessions.retain(|found| {
            found.agent == agent.as_ref() && only.as_ref().is_none_or(|id| found.id == *id)
        });
        if agent == Agent::Agy && sessions.iter().any(|row| row.presence.is_live()) {
            let states = spawn_blocking(found::agy::live_states).await?;
            for row in &mut sessions {
                if row.presence.is_live()
                    && let Some(working) = states.get(&row.id)
                {
                    row.presence = if *working {
                        Presence::Working
                    } else {
                        Presence::Waiting
                    };
                }
            }
        }
        if !rollouts.is_empty() {
            sessions = spawn_blocking(move || {
                for row in &mut sessions {
                    if matches!(row.presence, Presence::Running | Presence::Recent)
                        && let Some(path) = rollouts.get(&row.id)
                        && let Some(working) = found::codex::working(path)
                    {
                        row.presence = if working {
                            Presence::Working
                        } else {
                            Presence::Waiting
                        };
                    }
                }
                sessions
            })
            .await?;
        }
        sessions.sort_by_key(|session| Reverse(session.last_activity));

        if only.is_none() {
            sessions.truncate(limit);
        }

        self.sessions.mark_taken_over(&mut sessions);

        Ok(sessions)
    }

    /// The sessions `asks` started outside Beep, each looked up by its file
    /// or record rather than by listing every session; one that is not found
    /// or cannot be read is left out.
    pub(super) async fn external_named(&self, asks: Vec<ExternalAsk>) -> Vec<ExternalSession> {
        let mut found = Vec::new();

        for ask in asks.into_iter().take(MAX_EXTERNAL_NAMED) {
            let one = self
                .external_of(&ask.agent, 1, Some(ask.session.clone()))
                .await;

            match one {
                Ok(sessions) => found.extend(sessions),
                Err(e) => log::debug!(
                    "outside session not read; agent={} session={}: {e:#}",
                    ask.agent,
                    ask.session
                ),
            }
        }

        found
    }

    /// Ends the process running `agent`'s session `id`, started outside Beep,
    /// so it can go on here. The process is the one this node finds running
    /// that session now, never one a caller names.
    pub(super) async fn close_external(&self, agent: &str, id: &SessionId) -> Result<()> {
        anyhow::ensure!(
            sessions::find_session(&self.sessions.read(), id).is_none(),
            "the session already runs in Beep"
        );
        let found = self.external_of(agent, 1, Some(id.clone())).await?;
        let session = found
            .into_iter()
            .find(|found| found.agent == agent && found.id == *id)
            .with_context(|| format!("there is no {agent} session {id} on this machine"))?;

        anyhow::ensure!(
            session.taken_over.is_none(),
            "the session already runs in Beep"
        );
        anyhow::ensure!(
            session.presence != Presence::Working,
            "the session is running a turn"
        );

        // Noted first: a follow reads the session again as soon as its
        // process exits, and must find it closed then.
        self.occupancy.note_closed(id);

        if let Some(pid) = session.pid {
            super::processes::close_outside(pid, CLOSE_WAIT)
                .await
                .context("the session's process did not end")?;
        }

        self.events.changed(Topic::keyed("agent", id));
        self.events.changed(Topic::new("agents"));
        Ok(())
    }

    /// The picture `key` of `session`'s transcript: kept, or else found
    /// again in the agent's own file of the session and kept. `session` is
    /// one of this node's sessions or one started outside Beep.
    pub(crate) async fn image(
        &self,
        session: &SessionId,
        key: &str,
    ) -> Result<Option<Arc<Picture>>> {
        if let Some(picture) = self.images.get(session, key) {
            return Ok(Some(picture));
        }

        let Some(file) = self.session_file(session).await? else {
            return Ok(None);
        };
        let (images, wanted) = (self.images.clone(), key.to_owned());
        let found = spawn_blocking(move || images.find_in_file(&file, &wanted))
            .await?
            .context("reading the session's file")?;
        let Some(picture) = found else {
            return Ok(None);
        };
        self.images.keep(session, picture.clone());
        Ok(Some(Arc::new(picture)))
    }

    /// The file the agent keeps `session` in: for one of this node's, the
    /// agent's own session it runs.
    pub(super) async fn session_file(&self, session: &SessionId) -> Result<Option<PathBuf>> {
        let (agent, id) = match sessions::find_session(&self.sessions.read(), session) {
            Some(running) => {
                let Some(id) = watched::read(&running.live, |live| live.agent_session.clone())
                else {
                    return Ok(None);
                };
                (running.agent.parse::<Agent>().ok(), id)
            }
            None => (None, session.to_owned()),
        };
        self.store_file(agent, &id).await
    }

    pub(in crate::agents) async fn store_file(
        &self,
        agent: Option<Agent>,
        id: &SessionId,
    ) -> Result<Option<PathBuf>> {
        if agent.is_none_or(|agent| agent == Agent::Claude)
            && let Some(file) = self.external().file(id).await?
        {
            return Ok(Some(file));
        }

        if agent == Some(Agent::Claude) {
            return Ok(None);
        }

        let (stores, id) = (self.stores().clone(), id.to_owned());
        Ok(spawn_blocking(move || stores.file(agent, &id)).await?)
    }

    /// Listings also read Claude Code's current folder from its native
    /// transcript. Shell tools may change it without naming a structured cwd.
    pub(super) async fn listed_with_places(&self, reviewers: bool) -> Vec<SessionInfo> {
        let mut sessions = if reviewers {
            self.sessions.listed(true)
        } else {
            self.sessions.list()
        };
        let owned: HashMap<SessionId, SessionId> = sessions
            .iter()
            .filter(|info| info.agent == "claude")
            .filter_map(|info| {
                let session = sessions::find_session(&self.sessions.read(), &info.id)?;
                let id = watched::read(&session.live, |live| live.agent_session.clone())?;
                Some((id, info.id.clone()))
            })
            .collect();

        let agy_idle: Vec<(SessionId, SessionId, Vec<String>)> = sessions
            .iter()
            .filter(|info| info.agent == "agy" && info.state.status == Status::Idle)
            .filter_map(|info| {
                let session = sessions::find_session(&self.sessions.read(), &info.id)?;
                let (parent, calls) = watched::read(&session.live, |live| {
                    let calls: Vec<String> = live
                        .agy_calls(0, usize::MAX)
                        .into_iter()
                        .map(|(_, id)| id)
                        .collect();
                    (live.agent_session.clone(), calls)
                });
                (!calls.is_empty()).then_some((info.id.clone(), parent?, calls))
            })
            .collect();

        if !agy_idle.is_empty() {
            let stores = self.stores().clone();
            if let Ok(counts) = spawn_blocking(move || {
                agy_idle
                    .into_iter()
                    .map(|(session_id, parent, calls)| {
                        (session_id, stores.agy_running_subagents(&parent, &calls))
                    })
                    .collect::<Vec<_>>()
            })
            .await
            {
                for (session_id, running) in counts {
                    if running > 0
                        && let Some(info) = sessions.iter_mut().find(|info| info.id == session_id)
                    {
                        info.state.subagents = info.state.subagents.saturating_add(running);
                    }
                }
            }
        }

        if owned.is_empty() {
            return sessions;
        }

        match self
            .external()
            .places(owned.keys().cloned().collect())
            .await
        {
            Ok(found) => {
                for (id, place) in found {
                    if let Some(info) = sessions
                        .iter_mut()
                        .find(|info| owned.get(&id) == Some(&info.id))
                    {
                        info.place = Some(place);
                    }
                }
            }
            Err(e) => log::debug!("native session folders not read: {e:#}"),
        }

        sessions
    }

    /// How the live tail of `session` lines up with the history its agent
    /// keeps on disk, lined up once and kept. It is lined up again when entries
    /// have dropped since and the requested page reaches into history, so
    /// polling the live tail never moves it.
    pub(super) async fn history(
        &self,
        session: &Session,
        last: usize,
        before: Option<u64>,
    ) -> Option<History> {
        let mut cached = session.history.as_ref()?.lock().await;
        let (id, (dropped, kept)) = watched::read(&session.live, |live| {
            (
                live.agent_session
                    .clone()
                    .filter(|_| live.status() != Status::Starting),
                live.retained_range(),
            )
        });
        let id = id?;
        // Fresh sessions have a private handle until the agent assigns an id.
        // Their entire conversation is already live until the first eviction.
        if session.id != id && dropped == 0 {
            return None;
        }
        if matches!(cached.as_ref(), Some(Lined::Unbacked)) {
            return None;
        }
        if let Some(Lined::Failed {
            session: failed,
            dropped: at,
            len,
        }) = cached.as_ref()
            && *failed == id
            && before.is_none()
            // A replay with too few entries to line up grows as the chat does.
            && if dropped == 0 {
                kept == *len
            } else {
                dropped < at + TAIL_ENTRIES as u64
            }
        {
            return None;
        }
        if let Some(Lined::Found(history)) = cached.as_ref()
            && history.session == id
        {
            let gone = dropped.saturating_sub(history.dropped);
            // The edge: where the tail began when it was lined up, moved on by
            // the entries it has dropped since. Live entries the file lacks
            // (a note, a picture line) make it drift, so any read that reaches
            // across it into history lines up again.
            let edge = history.native + gone;
            let reaches = gone > 0
                && match before {
                    None => kept < last,
                    Some(at) => at > history.native && at.saturating_sub(last as u64) < edge,
                };
            // A session that ended gave its tail up: the file is all there is.
            let emptied = kept == 0 && gone > 0;

            if !reaches && !emptied {
                return Some(history.clone());
            }
        }

        let before_lined = match cached.as_ref() {
            Some(Lined::Found(history)) if history.session == id => Some(history.clone()),
            _ => None,
        };
        let result: Result<History> = async {
            let (replay, dropped) = watched::read(&session.live, |live| {
                live.transcript_before(usize::MAX, None)
            });
            let (source, start) = if session.agent == "claude" {
                let path = self
                    .external()
                    .file(&id)
                    .await?
                    .context("native transcript not found")?;
                let start = self.external().replay_start(path.clone(), replay).await?;
                (Source::Claude(path), start)
            } else {
                let (stores, found) = (self.stores().clone(), id.clone());
                let start = spawn_blocking(move || {
                    let all = stores
                        .whole_transcript(&found)?
                        .context("native transcript not found")?;
                    Ok::<_, anyhow::Error>(crate::logs::claude::transcript::replay_start(
                        &all, &replay,
                    ))
                })
                .await??;
                (Source::Stores(id.clone()), start)
            };
            let native = start.at as u64;
            let lined = History {
                session: id.clone(),
                source,
                native,
                dropped,
                shift: 0,
                guessed: start.guessed,
            };

            Ok(match before_lined {
                Some(old) => History {
                    source: lined.source,
                    guessed: lined.guessed,
                    ..old.realigned(dropped, native)
                },
                None => lined,
            })
        }
        .await;
        match result {
            Ok(history) => {
                *cached = Some(Lined::Found(history.clone()));
                drop(cached);

                // A guess may miss entries the file lacks: the tail keeps them.
                if history.guessed && dropped > 0 {
                    session.tell(Command::KeepLonger);
                }

                Some(history)
            }
            Err(error) => {
                log::debug!("native history not recovered: {error:#}");
                *cached = Some(Lined::Failed {
                    session: id,
                    dropped,
                    len: kept,
                });
                drop(cached);

                // Before anything has dropped the tail is all of the chat.
                if dropped > 0 {
                    session.tell(Command::KeepLonger);
                }

                None
            }
        }
    }

    /// The entries of `history` before entry `end`, at most `last`.
    pub(super) async fn history_page(
        &self,
        history: History,
        last: usize,
        end: u64,
    ) -> Result<TranscriptPage> {
        let shift = history.shift;
        let end = u64::try_from(i64::try_from(end).unwrap_or(i64::MAX) - shift).unwrap_or(0);
        let page = match history.source {
            Source::Claude(path) => self.external().page(path, last, Some(end)).await?,
            Source::Stores(id) => {
                let stores = self.stores().clone();
                spawn_blocking(move || stores.transcript(&id, last, Some(end)))
                    .await??
                    .context("native transcript not found")?
            }
        };
        let at_start = page.earlier == 0;
        let earlier =
            u64::try_from(i64::try_from(page.earlier).unwrap_or(i64::MAX) + shift).unwrap_or(0);

        Ok(TranscriptPage {
            entries: page.entries,
            earlier,
            at_start,
        })
    }

    pub(super) async fn codex_transcript(
        &self,
        session: &Session,
        last: usize,
        before: Option<u64>,
    ) -> (Vec<Entry>, u64, u64) {
        if session.agent == "codex" {
            let parent = watched::read(&session.live, |live| live.agent_session.clone());
            if let Some(parent) = parent {
                let stores = self.stores().clone();
                match spawn_blocking(move || stores.codex_children(&parent)).await {
                    Ok(runs) if !runs.is_empty() => {
                        let _ = session.order(Command::RecoverCodexChildren(runs)).await;
                    }
                    Err(error) => log::debug!("Codex child discovery failed: {error}"),
                    _ => {}
                }
            }
        }

        // The tail's first entry is read with the entries, so both are one tail.
        let (mut entries, earlier, first) = watched::read(&session.live, |live| {
            let (entries, earlier) = live.transcript_before(last, before);
            (entries, earlier, live.retained_range().0)
        });
        let (children, calls, parent) = watched::read(&session.live, |live| {
            let calls = if matches!(session.agent.as_str(), "pi" | "flsh") {
                live.linkable_calls(earlier)
            } else {
                Vec::new()
            };
            (
                live.codex_children(earlier),
                calls,
                live.agent_session.clone(),
            )
        });

        if children.is_empty() && calls.is_empty() {
            return (entries, earlier, first);
        }

        let (stores, agent) = (self.stores().clone(), session.agent.clone());
        let read = spawn_blocking(move || {
            let mut runs: Vec<_> = children
                .into_iter()
                .filter_map(|child| Some((child.call, stores.codex_run(&child.threads)?)))
                .collect();
            // pi's subagents are found in its files, flsh's are named by the
            // call and saved only by newer flsh.
            let parent = parent.filter(|_| agent == "pi");
            let pi = match &parent {
                Some(parent) if !calls.is_empty() => stores.pi_children(parent),
                _ => HashMap::new(),
            };
            runs.extend(calls.into_iter().filter_map(|linkable| {
                let call = linkable.call;
                let session = match linkable.saved {
                    Some(link) if stores.flsh_saved(&link) => link.into(),
                    _ => pi.get(call.0.as_ref()).cloned().or_else(|| {
                        stores.pi_live_child(parent.as_ref()?, linkable.pi_file.as_deref()?)
                    })?,
                };
                let run = SubagentRun {
                    session: Some(session),
                    ..SubagentRun::default()
                };
                Some((call, run))
            }));

            runs
        })
        .await;
        let runs = match read {
            Ok(runs) => runs,
            Err(e) => {
                log::warn!("subagent rollouts not read: {e}");
                return (entries, earlier, first);
            }
        };

        watched::read(&session.live, |live| {
            for (call, run) in runs {
                let Some((at, text)) = live.with_run(&call, &run) else {
                    continue;
                };
                let index = at
                    .checked_sub(earlier)
                    .and_then(|i| usize::try_from(i).ok());
                if let Some(entry) = index.and_then(|i| entries.get_mut(i)) {
                    entry.text = text;
                }
            }
        });
        (entries, earlier, first)
    }

    /// The last `last` entries of a session this node does not run, read
    /// from the file an agent started outside Beep left, or from the
    /// stream `followed` reads.
    pub(super) async fn found_transcript(
        &self,
        session: &SessionId,
        last: usize,
        before: Option<u64>,
        followed: Option<(&crate::logs::claude::Followed, Option<u64>)>,
    ) -> Result<Option<TranscriptPage>> {
        let read = match followed {
            Some((f, from)) => Some(self.external().followed_transcript(f, last, from).await?),
            None => match self.external().transcript(session, last, before).await? {
                Some(read) => Some(read),
                None => {
                    let (stores, id) = (self.stores().clone(), session.to_owned());
                    spawn_blocking(move || stores.transcript(&id, last, before)).await??
                }
            },
        };
        Ok(read.map(|read| TranscriptPage {
            at_start: read.earlier == 0,
            entries: read.entries,
            earlier: read.earlier,
        }))
    }
}

impl Starter {
    /// Takes over the Claude Code session `id` started outside Beep, once
    /// nothing runs it; one this node already runs is returned as it is.
    /// `id` may also be one of this node's sessions that ended: it goes on
    /// from the agent's own session.
    pub(super) async fn resume(
        &self,
        kind: &AgentKind,
        id: &SessionId,
        prompt: Option<String>,
        model: Option<ModelId>,
    ) -> Result<Arc<Session>> {
        let store = self.sessions.store_of(id);
        let _store = store.lock().await;
        anyhow::ensure!(
            !id.as_ref().starts_with("subagent:"),
            "This subagent is managed by its parent. Open the parent to continue it."
        );
        let ours = self.sessions.get(id);

        if let Some(session) = &ours
            && session.agent != kind.name
        {
            anyhow::bail!("session {id} runs {}", session.agent);
        }
        // It goes on as it was: under its parent, and in the mode it was in,
        // so a resume is no way round the limits. One that
        // ended before the node restarted goes on as saved.
        let before = self.reopen.saved(id);
        let (ended, held) = match &ours {
            Some(session) => watched::read(&session.live, |live| {
                (Some(live.agent_session.clone()), live.held.clone())
            }),
            None => (None, Vec::new()),
        };
        let id = match ended {
            Some(Some(agent_session)) => agent_session,
            Some(None) => anyhow::bail!("session {id} ended before the agent gave it an id"),
            None => id.clone(),
        };
        let id = &id;
        let owned = self.sessions.owned();

        if let Some(session) = owned.get(id).and_then(|node_id| self.sessions.get(node_id))
            && session.agent == kind.name
            && watched::read(&session.live, |live| live.status() != Status::Ended)
        {
            return self.said_on_resume(session, prompt).await;
        }
        // ACP can reload a session this node ran without a reader for the
        // harness's private store. Outside sessions still need that reader.
        let cwd = if let Ok(agent) = kind.name.parse::<Agent>() {
            let mut found = self
                .listings
                .find_external(agent, id, owned)
                .await?
                .with_context(|| {
                    format!("there is no {} session {id} on this machine", kind.name)
                })?;
            found.presence = self.occupancy.presence_of(agent, &found).await;
            self.occupancy
                .settle_closed(std::slice::from_mut(&mut found));

            if let Some(reason) = claude::refuse_takeover(&found) {
                anyhow::bail!("{reason}");
            }

            found.cwd
        } else {
            // A record from before saved sessions may know no folder.
            let previous = before
                .as_ref()
                .filter(|saved| !saved.info.cwd.is_empty())
                .with_context(|| {
                    format!(
                        "{} sessions started outside Beep cannot be taken over",
                        kind.name
                    )
                })?;

            previous.info.cwd.clone()
        };

        self.catalog.prepare(kind).await?;
        let cwd = super::restart::ready_to_resume(kind, id, Path::new(&cwd)).await;
        let cwd = cwd.to_string_lossy();
        // Never seen here, as one found outside Beep: never the assistant.
        let mut begin = self.resumed_begin(id, before.unwrap_or_default());
        begin.model = model.or(begin.model);

        // A chat of an extra account resumes only there, and one whose record this node
        // dropped says so by where its transcript is.
        if begin.account.is_none()
            && kind.name == "claude"
            && let Some(transcript) = self.listings.external().file(id).await?
        {
            begin.account = super::profiles::claude_account_of(&transcript);
        }

        let session = self.start(kind, Some(&cwd), begin).await?;
        self.family.watch_parent(&session, Since::Start);

        let bare_resume = prompt.as_deref().is_none_or(|text| text.trim().is_empty());
        if bare_resume && !held.is_empty() {
            session.set_user_turn(true).await;
            for waiting in held {
                self.family
                    .order_by_user(&session, Command::Prompt(waiting))
                    .await
                    .map_err(anyhow::Error::msg)?;
            }
            return Ok(session);
        }

        // Its first turn here is the user's, whose words begin it.
        if prompt.is_some() {
            session.set_user_turn(true).await;
        }

        self.said_on_resume(session, prompt).await
    }

    /// Gives `session`, resumed, the words the user resumed it with: they
    /// are the user's like any other message, so a thread hears what its
    /// relatives came to and its turn wakes no idle parent.
    async fn said_on_resume(
        &self,
        session: Arc<Session>,
        prompt: Option<String>,
    ) -> Result<Arc<Session>> {
        if let Some(text) = prompt {
            self.family
                .order_by_user(&session, Command::Prompt(text.into()))
                .await
                .map_err(anyhow::Error::msg)?;
        }

        Ok(session)
    }

    /// How a session of this node that ended begins again, as `before` it
    /// was: with the link to its parent and the mode it was in, and
    /// following the parent when that runs here.
    pub(super) fn resumed_begin(&self, id: &SessionId, before: SavedSession) -> Begin {
        let mut begin = before.begin(id.clone());
        begin.follows = begin
            .parent
            .as_ref()
            .and_then(|rosters| self.family.parent_live_of(rosters));
        begin
    }
}
