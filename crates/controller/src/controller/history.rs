//! A project's past sessions, a page per machine, and the search of its sessions across
//! machines. The state here is plain data: a view owns it and applies each reply.

use super::inner::{
    AppController, Inner, LiveCore, MACHINE_READ_LIMIT, online_code_hosts, parse_target_machine,
};
use crate::{state::SessionRow, transcript};
use beep_fleet::session_titles::SavedTitle;
use beep_mesh::{
    PeerClient,
    machine::{
        Host, external_session,
        listing::{self, PROJECT_HISTORY_PAGE, listed_sessions},
        sessions::{self, Reading, Sessions},
    },
};
use beep_proto::{
    AgentStatus, MachineSession, SessionId,
    node::agent::{
        ExternalAsk, HistoryCursor, SearchHit, SessionsReply, SessionsRequest, folded_at,
    },
};
use iroh::EndpointId;
use regex::Regex;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    sync::{Arc, LazyLock},
    time::{Duration, UNIX_EPOCH},
};
use tokio::{sync::oneshot, task::JoinSet, time::timeout};

/// How long a machine may take to search.
const SEARCH_LIMIT: Duration = Duration::from_secs(3);
/// A shorter query only filters the loaded sessions.
const MIN_REMOTE_QUERY: usize = 2;
/// The most sessions one search shows.
const MOST_HITS: usize = 64;
/// The most saved title matches looked up on their machines per query.
const MOST_TITLE_HITS: usize = 32;
/// How many sessions are looked up at once.
const LOOKUPS_AT_ONCE: usize = 4;
/// The agents whose sessions can be looked up by id.
const AGENTS: [&str; 3] = ["claude", "codex", "flsh"];

/// Machine, agent and session id.
type SessionKey = (String, String, String);

fn key_of(row: &SessionRow) -> SessionKey {
    (row.machine_id.clone(), row.agent.clone(), row.id.clone())
}

fn newest_first(a: &SessionRow, b: &SessionRow) -> std::cmp::Ordering {
    b.updated_ms
        .cmp(&a.updated_ms)
        .then_with(|| a.id.cmp(&b.id))
}

/// Why a machine gave nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineFailure {
    Offline,
    NoAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineProblem {
    pub machine_name: String,
    pub failure: MachineFailure,
}

/// One quiet line that names every machine missing from a list.
pub fn problem_line(problems: &[MachineProblem]) -> Option<String> {
    let parts: Vec<String> = problems
        .iter()
        .map(|problem| {
            let what = match problem.failure {
                MachineFailure::Offline => "is offline",
                MachineFailure::NoAnswer => "did not answer",
            };
            format!("{} {what}", problem.machine_name)
        })
        .collect();

    (!parts.is_empty()).then(|| format!("{}.", parts.join(", ")))
}

/// The page to read from a machine: the newest one, or the one older than `before`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRequest {
    pub machine_id: String,
    pub before: Option<HistoryCursor>,
}

/// A page of a machine's past sessions, with the cursor of the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachinePage {
    pub machine_id: String,
    pub machine_name: String,
    pub answer: Result<(Vec<SessionRow>, Option<HistoryCursor>), MachineFailure>,
}

impl MachinePage {
    /// A folder can hold the checkout of another project, whose sessions are not this one's.
    fn of_project(mut self, project_id: &str) -> Self {
        if let Ok((rows, _)) = &mut self.answer {
            rows.retain(|row| row.project_id.as_deref() == Some(project_id));
        }

        self
    }
}

#[derive(Debug, Clone)]
struct MachineHistory {
    name: String,
    next: Option<HistoryCursor>,
    failure: Option<MachineFailure>,
}

/// The past sessions of a project read so far, and how many of them show.
#[derive(Debug, Clone)]
pub struct ProjectHistory {
    machines: BTreeMap<String, MachineHistory>,
    rows: HashMap<SessionKey, SessionRow>,
    window: usize,
    loading: bool,
}

impl Default for ProjectHistory {
    fn default() -> Self {
        Self {
            machines: BTreeMap::new(),
            rows: HashMap::new(),
            window: PROJECT_HISTORY_PAGE,
            loading: true,
        }
    }
}

impl ProjectHistory {
    pub fn apply(&mut self, pages: Vec<MachinePage>) {
        self.loading = false;

        for page in pages {
            let machine = self
                .machines
                .entry(page.machine_id)
                .or_insert(MachineHistory {
                    name: String::new(),
                    next: None,
                    failure: None,
                });
            machine.name = page.machine_name;

            match page.answer {
                Ok((rows, next)) => {
                    machine.next = next;
                    machine.failure = None;
                    self.rows
                        .extend(rows.into_iter().map(|row| (key_of(&row), row)));
                }
                // The cursor stays, so the same page is asked again.
                Err(failure) => machine.failure = Some(failure),
            }
        }
    }

    /// Shows a page more, and gives the pages to read for it. `None` when there is nothing to
    /// read or a read is under way.
    pub fn load_more(&mut self) -> Option<Vec<HistoryRequest>> {
        if self.loading {
            return None;
        }

        self.window += PROJECT_HISTORY_PAGE;
        let requests: Vec<HistoryRequest> = self
            .machines
            .iter()
            .filter(|(_, machine)| machine.next.is_some() || machine.failure.is_some())
            .map(|(id, machine)| HistoryRequest {
                machine_id: id.clone(),
                before: machine.next.clone(),
            })
            .collect();
        self.loading = !requests.is_empty();

        self.loading.then_some(requests)
    }

    /// The `live` sessions and the ones read from history, each once, newest first. A live
    /// row knows the session's state, so it wins.
    pub fn merged(&self, live: &[&SessionRow]) -> Vec<SessionRow> {
        let listed: HashSet<SessionKey> = live.iter().map(|row| key_of(row)).collect();
        let mut rows: Vec<SessionRow> = live
            .iter()
            .map(|row| (*row).clone())
            .chain(
                self.rows
                    .iter()
                    .filter(|(key, _)| !listed.contains(*key))
                    .map(|(_, row)| row.clone()),
            )
            .collect();
        rows.sort_by(newest_first);

        rows
    }

    pub fn window(&self) -> usize {
        self.window
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    /// Whether a machine has older sessions, or gave no page.
    pub fn has_more(&self) -> bool {
        self.machines.values().any(|machine| {
            machine.next.is_some() || machine.failure == Some(MachineFailure::NoAnswer)
        })
    }

    pub fn problems(&self) -> Vec<MachineProblem> {
        self.machines
            .values()
            .filter_map(|machine| {
                Some(MachineProblem {
                    machine_name: machine.name.clone(),
                    failure: machine.failure?,
                })
            })
            .collect()
    }
}

/// A session a search found, with the text that matched when a machine gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHit {
    pub row: SessionRow,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchReply {
    pub hits: Vec<SessionHit>,
    pub problems: Vec<MachineProblem>,
}

/// The query of a project's session search and what the machines answered to it.
#[derive(Debug, Clone, Default)]
pub struct SessionSearch {
    query: String,
    version: u64,
    remote: SearchReply,
    searching: bool,
}

impl SessionSearch {
    /// Takes the text of the search field. Gives the version to ask the machines with, when
    /// the text changed to one worth asking.
    pub fn edit(&mut self, text: &str) -> Option<u64> {
        let text = text.trim();
        if text == self.query {
            return None;
        }

        text.clone_into(&mut self.query);
        self.version += 1;
        self.remote = SearchReply::default();
        self.searching = text.chars().count() >= MIN_REMOTE_QUERY;

        self.searching.then_some(self.version)
    }

    /// Keeps the answer to `version`, unless the query changed since.
    pub fn answer(&mut self, version: u64, reply: SearchReply) -> bool {
        if version != self.version {
            return false;
        }

        self.remote = reply;
        self.searching = false;

        true
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn is_current(&self, version: u64) -> bool {
        version == self.version
    }

    pub fn active(&self) -> bool {
        !self.query.is_empty()
    }

    pub fn searching(&self) -> bool {
        self.searching
    }

    pub fn problems(&self) -> &[MachineProblem] {
        &self.remote.problems
    }

    /// The `loaded` sessions that match and what the machines found, each once, newest
    /// first.
    pub fn results(&self, loaded: &[SessionRow]) -> Vec<SessionHit> {
        let words = words(&self.query);
        let local = loaded
            .iter()
            .filter(|row| {
                let cwd = row.cwd.as_ref().map(|cwd| cwd.to_string_lossy());
                let text = format!(
                    "{} {} {} {}",
                    row.title,
                    row.machine_name,
                    row.agent,
                    cwd.unwrap_or_default()
                );
                holds_all(&text, &words)
            })
            .map(|row| SessionHit {
                row: row.clone(),
                snippet: None,
            });

        each_once(local.chain(self.remote.hits.iter().cloned()))
    }
}

/// One hit per session, newest first: the first row given, with the first snippet of any.
fn each_once(hits: impl IntoIterator<Item = SessionHit>) -> Vec<SessionHit> {
    let mut found: HashMap<SessionKey, SessionHit> = HashMap::new();

    for hit in hits {
        match found.entry(key_of(&hit.row)) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let kept = &mut entry.get_mut().snippet;
                if kept.is_none() {
                    *kept = hit.snippet;
                }
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(hit);
            }
        }
    }

    let mut hits: Vec<SessionHit> = found.into_values().collect();
    hits.sort_by(|a, b| newest_first(&a.row, &b.row));

    hits
}

fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether `text` holds every word of `words`, whatever the case.
fn holds_all(text: &str, words: &[String]) -> bool {
    let text = text.to_lowercase();
    words.iter().all(|word| text.contains(word.as_str()))
}

/// The saved titles that match `query`, of sessions on the project's machines.
fn title_matches<'a>(
    saved: &'a [SavedTitle],
    query: &str,
    machines: &'a BTreeMap<EndpointId, Vec<String>>,
) -> impl Iterator<Item = (EndpointId, &'a SavedTitle)> {
    let words = words(query);

    saved
        .iter()
        .filter(move |saved| holds_all(&saved.title, &words))
        .filter_map(|saved| {
            let machine = saved.machine_id.parse().ok()?;
            machines.contains_key(&machine).then_some((machine, saved))
        })
}

/// A file mention as `@path` or `@"path with spaces"` writes it.
static MENTION: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"@"[^"]*"|@\S*[/\\]\S*"#).ok());

/// One line from the first text that holds a query word, without the files it mentions.
fn snippet(texts: &[String], query: &str) -> Option<String> {
    let words = words(query);

    texts.iter().find_map(|text| match MENTION.as_ref() {
        Some(mention) => excerpt(&mention.replace_all(text, " "), &words),
        None => excerpt(text, &words),
    })
}

/// A short excerpt from just before the earliest query word, measured in characters.
fn excerpt(text: &str, words: &[String]) -> Option<String> {
    let (at, word) = words
        .iter()
        .filter_map(|word| folded_at(text, word).map(|at| (at, word)))
        .min()?;
    let chars: Vec<char> = text.chars().collect();
    let start = at.saturating_sub(24);
    let end = (at + word.chars().count() + 120).min(chars.len());
    let excerpt: String = chars[start.min(end)..end].iter().collect();

    Some(format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        excerpt.split_whitespace().collect::<Vec<_>>().join(" "),
        if end < chars.len() { "…" } else { "" }
    ))
}

/// The session a search hit names, as an ended one. `None` for a node that does not say
/// enough to open it.
fn hit_session(host: &Host, hit: &SearchHit) -> Option<MachineSession> {
    let metadata = hit.metadata.as_ref()?;

    Some(MachineSession {
        machine_id: host.id.clone(),
        machine_name: host.name.clone(),
        id: metadata
            .managed
            .clone()
            .unwrap_or_else(|| hit.session.clone()),
        agent: metadata.agent.clone(),
        title: metadata.title.clone(),
        cwd: metadata.cwd.clone(),
        status: AgentStatus::Ended {},
        doing: None,
        started_at: UNIX_EPOCH.checked_add(Duration::from_secs(metadata.started_at))?,
        last_activity: UNIX_EPOCH.checked_add(Duration::from_millis(hit.activity))?,
        external: metadata.managed.is_none(),
        question: None,
        subagents: 0,
        model: None,
        assistant: false,
        reply: None,
        changes: None,
        account: None,
        persona: None,
        place: None,
        continues: None,
    })
}

/// The project's folders on each machine that has one.
fn project_folders(inner: &Inner, project_id: &str) -> BTreeMap<EndpointId, Vec<String>> {
    let mut machines: BTreeMap<EndpointId, Vec<String>> = BTreeMap::new();

    for (project, machine, folder) in &inner.read_snapshot().project_places {
        if project == project_id
            && let Ok(machine) = machine.parse()
        {
            machines.entry(machine).or_default().push(folder.clone());
        }
    }

    machines
}

fn row(inner: &Inner, core: &LiveCore, mut session: MachineSession) -> SessionRow {
    beep_fleet::session_titles::apply(&core.mesh, &mut session);
    let snap = inner.read_snapshot();

    transcript::session_row(
        &session,
        None,
        &snap.projects,
        &snap.project_places,
        false,
        transcript::now_epoch_ms(),
    )
}

/// A loaded session of `machine`, by id.
fn loaded(inner: &Inner, machine_id: &str, id: &str) -> Option<SessionRow> {
    inner.read_snapshot().session_row(machine_id, id).cloned()
}

async fn client(core: &LiveCore, machine: EndpointId) -> Option<PeerClient> {
    core.machines.client(machine).await.ok()
}

/// Runs `jobs` side by side and gives their results as they finish.
async fn together<T: Send + 'static>(
    jobs: impl IntoIterator<Item = impl Future<Output = T> + Send + 'static>,
) -> Vec<T> {
    let mut running: JoinSet<T> = jobs.into_iter().collect();
    let mut done = Vec::new();

    while let Some(result) = running.join_next().await {
        match result {
            Ok(result) => done.push(result),
            Err(error) => tracing::warn!("a session read stopped: {error}"),
        }
    }

    done
}

/// One page of `machine`'s past sessions in `folders`.
async fn history_page(
    inner: Arc<Inner>,
    core: Arc<LiveCore>,
    machine: EndpointId,
    folders: Vec<String>,
    before: Option<HistoryCursor>,
    online: bool,
) -> MachinePage {
    let host = core.host_of(machine);
    let limit = u32::try_from(PROJECT_HISTORY_PAGE).unwrap_or(u32::MAX);
    let read = async {
        let client = client(&core, machine).await?;
        let (page, owned) = tokio::join!(
            listing::project_history_page(&client, &host, folders, limit, before),
            listed_sessions(&client, &host, true),
        );
        let page = page?;
        let rows = listing::merge_owned(page.rows, owned.unwrap_or_default())
            .into_iter()
            .map(|session| row(&inner, &core, session))
            .collect();

        Some((rows, page.next))
    };
    let answer = if online {
        timeout(MACHINE_READ_LIMIT, read)
            .await
            .ok()
            .flatten()
            .ok_or(MachineFailure::NoAnswer)
    } else {
        Err(MachineFailure::Offline)
    };

    MachinePage {
        machine_id: host.id.clone(),
        machine_name: host.name.clone(),
        answer,
    }
}

/// What one machine's index holds of `query` in `folders`.
async fn search_machine(
    core: Arc<LiveCore>,
    machine: EndpointId,
    query: String,
    folders: Vec<String>,
    online: bool,
) -> (Host, Result<Vec<SearchHit>, MachineFailure>) {
    let host = core.host_of(machine);
    if !online {
        return (host, Err(MachineFailure::Offline));
    }

    let request = SessionsRequest::Search {
        query,
        sessions: Vec::new(),
        folders,
    };
    let asked = async {
        let client = client(&core, machine).await?;
        match client.sessions(request, Reading::Once, SEARCH_LIMIT).await {
            Ok(SessionsReply::SearchHits { hits }) => Some(hits),
            other => {
                tracing::debug!("{machine} did not search: {other:?}");
                None
            }
        }
    };
    let hits = timeout(SEARCH_LIMIT, asked)
        .await
        .ok()
        .flatten()
        .ok_or(MachineFailure::NoAnswer);

    (host, hits)
}

/// The session `id` of `machine`, whether Beep runs it or not.
async fn find_session(
    core: Arc<LiveCore>,
    machine: EndpointId,
    id: SessionId,
) -> Option<MachineSession> {
    let host = core.host_of(machine);
    let lookup = async {
        let client = client(&core, machine).await?;
        let asks = AGENTS
            .iter()
            .map(|agent| ExternalAsk {
                agent: (*agent).to_owned(),
                session: id.clone(),
            })
            .collect();
        let (listed, external) = tokio::join!(
            sessions::list_all(&client),
            sessions::external_named(&client, asks)
        );

        if let Ok(list) = listed
            && let Some(info) = list.into_iter().find(|info| info.id == id)
        {
            return Some(beep_mesh::machine::beep_view(&host, info).session);
        }

        external
            .ok()
            .flatten()?
            .into_iter()
            .find(|session| session.id == id)
            .map(|session| external_session(&host, session))
    };

    timeout(MACHINE_READ_LIMIT, lookup).await.ok().flatten()
}

/// The rows of the sessions `wanted` names on machines that are online.
async fn look_up(
    inner: &Inner,
    core: &Arc<LiveCore>,
    wanted: &[(EndpointId, SessionId)],
) -> Vec<SessionRow> {
    let mut found = Vec::new();

    for batch in wanted.chunks(LOOKUPS_AT_ONCE) {
        let sessions = together(
            batch
                .iter()
                .map(|(machine, id)| find_session(core.clone(), *machine, id.clone())),
        )
        .await;
        found.extend(
            sessions
                .into_iter()
                .flatten()
                .map(|session| row(inner, core, session)),
        );
    }

    found
}

async fn search(inner: Arc<Inner>, project_id: String, query: String) -> SearchReply {
    let Some(core) = inner.live_core() else {
        return SearchReply::default();
    };
    let machines = project_folders(&inner, &project_id);
    let online: HashSet<EndpointId> = online_code_hosts(&core).into_iter().collect();
    let answers = together(machines.iter().map(|(machine, folders)| {
        search_machine(
            core.clone(),
            *machine,
            query.clone(),
            folders.clone(),
            online.contains(machine),
        )
    }))
    .await;

    let mut reply = SearchReply::default();
    let mut hits = Vec::new();
    for (host, answer) in answers {
        match answer {
            Ok(found) => hits.extend(found.iter().filter_map(|hit| {
                let id = hit
                    .metadata
                    .as_ref()
                    .and_then(|meta| meta.managed.as_ref())
                    .unwrap_or(&hit.session);
                let row = loaded(&inner, &host.id, id.as_ref())
                    .or_else(|| Some(row(&inner, &core, hit_session(&host, hit)?)))?;

                Some(SessionHit {
                    row,
                    snippet: snippet(&hit.texts, &query),
                })
            })),
            Err(failure) => reply.problems.push(MachineProblem {
                machine_name: host.name,
                failure,
            }),
        }
    }
    reply
        .problems
        .sort_by(|a, b| a.machine_name.cmp(&b.machine_name));

    // Saved titles find renamed and task sessions that no index matched.
    let found: HashSet<(String, String)> = hits
        .iter()
        .map(|hit| (hit.row.machine_id.clone(), hit.row.id.clone()))
        .collect();
    let saved = beep_fleet::session_titles::list(&core.mesh);
    let mut wanted = Vec::new();
    for (machine, saved) in title_matches(&saved, &query, &machines).take(MOST_TITLE_HITS) {
        if found.contains(&(saved.machine_id.clone(), saved.session.to_string())) {
            continue;
        }

        match loaded(&inner, &saved.machine_id, saved.session.as_ref()) {
            Some(row) => hits.push(SessionHit { row, snippet: None }),
            None if online.contains(&machine) => wanted.push((machine, saved.session.clone())),
            None => {}
        }
    }
    hits.extend(
        look_up(&inner, &core, &wanted)
            .await
            .into_iter()
            .map(|row| SessionHit { row, snippet: None }),
    );

    hits.retain(|hit| hit.row.project_id.as_deref() == Some(project_id.as_str()));
    reply.hits = each_once(hits);
    reply.hits.truncate(MOST_HITS);

    reply
}

/// The newest session of the project that was saved under `title`, on any machine.
async fn task_session(inner: &Inner, project_id: &str, title: &str) -> Option<SessionRow> {
    let core = inner.live_core()?;
    let machines = project_folders(inner, project_id);
    let online: HashSet<EndpointId> = online_code_hosts(&core).into_iter().collect();
    let mut found = Vec::new();
    let mut wanted = Vec::new();

    for saved in beep_fleet::session_titles::list(&core.mesh) {
        if saved.title != title {
            continue;
        }
        let Ok(machine) = parse_target_machine(&saved.machine_id, core.me) else {
            continue;
        };
        if !machines.contains_key(&machine) {
            continue;
        }

        match loaded(inner, &saved.machine_id, saved.session.as_ref()) {
            Some(row) => found.push(row),
            None if online.contains(&machine) => wanted.push((machine, saved.session)),
            None => {}
        }
    }
    found.extend(look_up(inner, &core, &wanted).await);

    found
        .into_iter()
        .filter(|row| row.project_id.as_deref() == Some(project_id))
        .min_by_key(|row| Reverse(row.updated_ms))
}

impl AppController {
    /// Reads a page of the project's past sessions from each machine, or the pages
    /// `requests` names.
    pub fn project_history(
        &self,
        project_id: String,
        requests: Option<Vec<HistoryRequest>>,
    ) -> oneshot::Receiver<Vec<MachinePage>> {
        self.reply(move |inner| async move {
            let Some(core) = inner.live_core() else {
                return Vec::new();
            };
            let machines = project_folders(&inner, &project_id);
            let online: HashSet<EndpointId> = online_code_hosts(&core).into_iter().collect();
            let asked: Vec<(EndpointId, Option<HistoryCursor>)> = match requests {
                Some(requests) => requests
                    .into_iter()
                    .filter_map(|request| Some((request.machine_id.parse().ok()?, request.before)))
                    .collect(),
                None => machines.keys().map(|machine| (*machine, None)).collect(),
            };

            // A machine whose folder left the project since the last page is not asked.
            let pages = together(asked.into_iter().filter_map(|(machine, before)| {
                Some(history_page(
                    inner.clone(),
                    core.clone(),
                    machine,
                    machines.get(&machine)?.clone(),
                    before,
                    online.contains(&machine),
                ))
            }))
            .await;

            pages
                .into_iter()
                .map(|page| page.of_project(&project_id))
                .collect()
        })
    }

    /// Searches the project's sessions on every machine that has a folder of it.
    pub fn search_sessions(
        &self,
        project_id: String,
        query: String,
    ) -> oneshot::Receiver<SearchReply> {
        self.reply(move |inner| search(inner, project_id, query))
    }

    /// Looks for the project's session saved under `title`, such as `Review #7`, on every
    /// machine. `None` while such a lookup already runs.
    pub fn find_task_session(
        &self,
        project_id: String,
        title: String,
    ) -> Option<oneshot::Receiver<Option<SessionRow>>> {
        let key = (project_id, title);
        if !self.inner.lock_task_lookups().insert(key.clone()) {
            return None;
        }

        Some(self.reply(move |inner| async move {
            let found = task_session(&inner, &key.0, &key.1).await;
            inner.lock_task_lookups().remove(&key);
            if let Some(row) = &found {
                inner.adopt(row.clone());
            }

            found
        }))
    }

    /// Lists a session found by history or search, so it opens like any other.
    pub fn adopt_session(&self, row: SessionRow) {
        self.inner.adopt(row);
    }

    fn reply<T, F>(&self, work: impl FnOnce(Arc<Inner>) -> F) -> oneshot::Receiver<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        let work = work(self.inner.clone());
        let task = self.inner.runtime.spawn(async move {
            let _ = tx.send(work.await);
        });
        self.inner.track_task(task.abort_handle());

        rx
    }
}

impl Inner {
    /// Keeps the row, since a machine's next list may not have it.
    fn adopt(&self, row: SessionRow) {
        let key = (row.machine_id.clone(), row.id.clone());
        self.lock_adopted().insert(key, row.clone());
        self.list_if_missing(row);
    }

    /// Lists an adopted session again when a list push dropped it.
    pub(super) fn relist_adopted(&self, machine_id: &str, session_id: &str) {
        let key = (machine_id.to_owned(), session_id.to_owned());
        let row = self.lock_adopted().get(&key).cloned();
        if let Some(row) = row {
            self.list_if_missing(row);
        }
    }

    fn list_if_missing(&self, row: SessionRow) {
        if self
            .read_snapshot()
            .session_row(&row.machine_id, &row.id)
            .is_some()
        {
            return;
        }

        self.write_snapshot().mutate_sessions(|sessions| {
            sessions.push(row);
            true
        });
    }
}

#[cfg(test)]
#[path = "../tests/history.rs"]
mod tests;
