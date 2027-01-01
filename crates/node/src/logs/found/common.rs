//! What every store reader shares: the agents, a session as a store lists
//! it, what the readers keep while files are unchanged, and the small
//! readers of files and times.

use super::memo::Memo;
use crate::logs::subagent::Status;
use beep_proto::{AgentSlug, SessionId, node::agent::Presence};
use rusqlite::{Connection, OpenFlags};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) use crate::tags::title as prompt_title;

/// Session count used to size bounded metadata caches.
pub(super) const MAX_FILES: usize = 2_000;
/// The longest first line read from a session file.
pub(super) const MAX_FIRST_LINE: u64 = 512 * 1024;
/// A session written this recently may still run.
pub(super) const RECENT: Duration = Duration::from_secs(3 * 60);

/// A coding agent whose sessions are read here.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    strum::AsRefStr,
    strum::Display,
    strum::EnumString,
    strum::IntoStaticStr,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub(crate) enum Agent {
    Claude,
    Codex,
    Pi,
    Omp,
    Grok,
    Flsh,
    OpenCode,
    Agy,
}

impl Agent {
    pub(crate) const ALL: [Self; 8] = [
        Self::Claude,
        Self::Codex,
        Self::Pi,
        Self::Omp,
        Self::Grok,
        Self::Flsh,
        Self::OpenCode,
        Self::Agy,
    ];
    pub(crate) const STORED: [Self; 7] = [
        Self::Codex,
        Self::Pi,
        Self::Omp,
        Self::Grok,
        Self::Flsh,
        Self::OpenCode,
        Self::Agy,
    ];
}

impl From<Agent> for AgentSlug {
    fn from(agent: Agent) -> Self {
        Self::from(agent.as_ref())
    }
}

/// One session as its store lists it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Seen {
    pub(crate) agent: Agent,
    /// The agent's own id for it.
    pub(crate) id: SessionId,
    /// The folder it ran in.
    pub(crate) cwd: PathBuf,
    /// Unix seconds.
    pub(crate) started_at: u64,
    pub(crate) last_activity: u64,
    /// Its title or first prompt, when the store gave it cheaply.
    pub(crate) title: Option<String>,
    /// Its file, read for the title when `title` is not known yet.
    pub(crate) file: Option<PathBuf>,
}

/// Where a Codex rollout works now, as `codex::latest_folder` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Latest {
    /// The `cwd` of its last `turn_context`: Codex's own folder, which a
    /// resume elsewhere changes.
    pub(crate) turn: Option<PathBuf>,
    /// The folder it last worked in.
    pub(crate) folder: PathBuf,
}

/// What the stores' files said, kept while they are unchanged.
#[derive(Debug)]
pub(crate) struct Memos {
    /// Each Codex or pi session file's header.
    pub(super) heads: Memo<Option<Seen>>,
    pub(super) codex_children: Memo<Option<Child>>,
    pub(super) codex_runs: Memo<crate::logs::subagent::Run>,
    /// Each Codex or pi session file's name or first prompt.
    pub(super) titles: Memo<Option<String>>,
    /// Each Codex session file's latest working folder.
    pub(super) folders: Memo<Option<Latest>>,
    /// Codex's index of the names the user gave.
    pub(super) names: Memo<Arc<HashMap<SessionId, String>>>,
    /// Each flsh or OpenCode database's sessions.
    pub(super) databases: Memo<Arc<Vec<Seen>>>,
    /// Antigravity's titles and subagents.
    pub(super) agy: Memo<Arc<Summaries>>,
    pub(super) agy_logs: Memo<Arc<AgyTranscript>>,
    pub(super) agy_child_heads: Memo<Option<Seen>>,
    /// What each pi session file says of its subagent calls.
    pub(super) pi_launches: Memo<Arc<Launches>>,
    /// The file of a session by its id, for those found by a walk.
    parents: Mutex<HashMap<SessionId, PathBuf>>,
    /// Incremental parse state for Codex session rollouts.
    pub(super) codex_transcripts: Memo<CodexTranscript>,
    /// The entries of the few pi or flsh session files read last.
    pub(super) transcripts: Memo<Arc<Vec<beep_proto::node::agent::Entry>>>,
}

/// Incremental parse checkpoint for a growing Codex JSONL rollout.
#[derive(Debug, Clone, Default)]
pub(super) struct CodexTranscript {
    pub(super) offset: u64,
    pub(super) head_hash: [u8; 32],
    pub(super) line_count: u64,
    pub(super) native: bool,
    /// The rollout saves each call the chat showed as an item, the ones code
    /// mode runs inside `exec` included.
    pub(super) paginated: bool,
    /// The session's folder, which a diff's path is shown from.
    pub(super) cwd: PathBuf,
    /// When each entry started, in Unix milliseconds.
    pub(super) times: Arc<Vec<u64>>,
    /// The subagent sessions a call's card already shows, each with the
    /// hash of that call (0 for none of its own).
    pub(super) cards: Arc<HashMap<String, u32>>,
    /// The calls of a paginated rollout with no output yet, by id.
    pub(super) running: Vec<(String, beep_proto::node::agent::Entry)>,
    pub(super) skip: u64,
    pub(super) calls: Arc<HashMap<String, usize>>,
    pub(super) entries: Arc<Vec<beep_proto::node::agent::Entry>>,
}

impl CodexTranscript {
    fn text_bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.text.len()).sum()
    }
}

impl Memos {
    /// The file of session `id`, kept once `find` found it, so it is not
    /// looked for again on each read.
    pub(super) fn parent_file(
        &self,
        id: &SessionId,
        find: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        let kept = crate::lock(&self.parents)
            .get(id)
            .cloned()
            .filter(|file| file.is_file());

        if kept.is_some() {
            return kept;
        }

        let found = find()?;
        let mut parents = crate::lock(&self.parents);
        if parents.len() >= MAX_FILES * 4 {
            parents.clear();
        }
        parents.insert(id.clone(), found.clone());
        Some(found)
    }
}

/// What a pi session file says of the calls that start subagents, read
/// from the file once (`pi::Launches`).
#[derive(Debug, Default)]
pub(crate) struct Launches {
    /// Each `subagent` result: the call, its run and the file it names.
    pub(super) calls: Vec<Launch>,
    /// The texts of the notices that runs ended.
    pub(super) notices: Vec<String>,
}

#[derive(Debug)]
pub(super) struct Launch {
    pub(super) call: String,
    pub(super) run: Option<String>,
    pub(super) file: Option<PathBuf>,
}

/// How many sessions' parsed transcripts are kept at once.
const TRANSCRIPTS_KEPT: usize = 8;
/// The most entry text the Codex readings kept hold together.
const TRANSCRIPT_BYTES_KEPT: usize = 128 * 1024 * 1024;

impl Default for Memos {
    fn default() -> Self {
        Self {
            heads: Memo::new(MAX_FILES * 4),
            codex_children: Memo::new(MAX_FILES * 4),
            codex_runs: Memo::new(MAX_FILES),
            titles: Memo::new(1_000),
            folders: Memo::new(1_000),
            names: Memo::new(4),
            databases: Memo::new(1_000),
            agy: Memo::new(4),
            agy_logs: Memo::new(TRANSCRIPTS_KEPT),
            agy_child_heads: Memo::new(MAX_FILES),
            pi_launches: Memo::new(TRANSCRIPTS_KEPT),
            parents: Mutex::default(),
            codex_transcripts: Memo::weighed(
                TRANSCRIPTS_KEPT,
                TRANSCRIPT_BYTES_KEPT,
                CodexTranscript::text_bytes,
            ),
            transcripts: Memo::new(TRANSCRIPTS_KEPT),
        }
    }
}

/// Opens the agent's database `path` to read, waiting a little while it is
/// locked.
pub(crate) fn open_database(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(200))?;
    Ok(conn)
}

pub(crate) fn quiet_presence(modified: SystemTime, now: SystemTime) -> Presence {
    if now.duration_since(modified).unwrap_or_default() < RECENT {
        Presence::Recent
    } else {
        Presence::Stopped
    }
}

pub(super) fn xdg_data_dir(home: Option<PathBuf>) -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| home.map(|home| home.join(".local/share")))
}

pub(super) fn read_databases(
    memos: &Memos,
    databases: impl IntoIterator<Item = PathBuf>,
    read: fn(&Path) -> rusqlite::Result<Vec<Seen>>,
    name: &str,
) -> Vec<Seen> {
    let mut seen = Vec::new();

    for db in databases {
        match memos
            .databases
            .read_database(&db, || read(&db).map(Arc::new))
        {
            Ok(found) => seen.extend(found.iter().cloned()),
            Err(e) => log::debug!(
                "{name} sessions not read; database={} error={e}",
                db.display()
            ),
        }
    }

    seen
}

/// The first line of `path`, when it is not too long to be a header.
pub(crate) fn first_line(path: &Path) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    BufReader::new(File::open(path)?.take(MAX_FIRST_LINE)).read_until(b'\n', &mut line)?;

    if !line.ends_with(b"\n") && line.len() as u64 >= MAX_FIRST_LINE {
        return Ok(None);
    }

    Ok(Some(String::from_utf8_lossy(&line).into_owned()))
}

pub(crate) fn unix_secs(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Unix seconds of an RFC 3339 UTC time such as `2026-10-29T12:34:56.789Z`.
pub(crate) fn unix_seconds(text: &str) -> Option<u64> {
    unix_millis(text).map(|ms| ms / 1000)
}

/// Unix milliseconds of an RFC 3339 time such as `2026-10-29T12:34:56.789Z`.
pub(crate) fn unix_millis(text: &str) -> Option<u64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|at| u64::try_from(at.timestamp_millis()).ok())
}

pub(crate) fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsonl")
}

pub(super) fn header_sessions(
    dir: &Path,
    depth: usize,
    wanted: &dyn Fn(&Path) -> bool,
    heads: &Memo<Option<Seen>>,
    header: fn(&str) -> Option<Seen>,
) -> impl Iterator<Item = Seen> {
    newest_files(dir, depth, wanted)
        .into_iter()
        .filter_map(move |(path, at)| {
            let mut seen = heads
                .read(&path, || {
                    first_line(&path).map(|line| line.as_deref().and_then(header))
                })
                .ok()??;
            seen.last_activity = at;
            seen.file = Some(path);
            Some(seen)
        })
}

/// The files under `dir` for which `wanted` holds,
/// `depth` folders down, newest first.
pub(crate) fn newest_files(
    dir: &Path,
    depth: usize,
    wanted: &dyn Fn(&Path) -> bool,
) -> Vec<(PathBuf, u64)> {
    let mut found = Vec::new();
    walk_files(dir, depth, wanted, &mut |entry, path| {
        let at = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .map_or(0, unix_secs);
        found.push((path, at));
        true
    });
    found.sort_by_key(|(_, at)| Reverse(*at));
    found
}

/// Visits regular files `depth` folders down under `dir` matching `wanted`,
/// without following directory symlinks. Stops early when `visit` returns `false`.
pub(crate) fn walk_files(
    dir: &Path,
    depth: usize,
    wanted: &dyn Fn(&Path) -> bool,
    visit: &mut dyn FnMut(&std::fs::DirEntry, PathBuf) -> bool,
) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if depth > 0 && kind.is_dir() {
            if !walk_files(&path, depth - 1, wanted, visit) {
                return false;
            }
        } else if depth == 0 && kind.is_file() && wanted(&path) && !visit(&entry, path) {
            return false;
        }
    }

    true
}

#[derive(Debug, Clone)]
pub(crate) struct Child {
    pub(crate) parent: SessionId,
    pub(crate) session: SessionId,
}

/// What `conversation_summaries.db` says of the conversations.
#[derive(Debug, Default)]
pub(crate) struct Summaries {
    pub(super) titles: HashMap<SessionId, String>,
    /// Conversations a session started, as subagents.
    pub(super) children: HashSet<SessionId>,
    pub(super) child_states: HashMap<SessionId, Status>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct AgyTranscript {
    pub(super) checkpoint: Option<(i64, usize, Vec<u8>)>,
    pub(super) last_step: i64,
    pub(crate) entries: Vec<beep_proto::node::agent::Entry>,
    pub(super) spawns: HashMap<String, AgySpawn>,
}

/// One invocation's place in the parent transcript and its recorded outcome.
#[derive(Debug, Clone)]
pub(super) struct AgySpawn {
    pub(super) entry: usize,
    pub(super) child: Option<SessionId>,
    pub(super) status: Status,
    pub(super) name: Option<String>,
    pub(super) task: Option<String>,
}
