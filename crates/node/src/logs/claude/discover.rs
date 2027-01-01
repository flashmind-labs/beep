//! Finding Claude Code sessions on the machine (`Store`, `list`,
//! `sightings`): transcripts under `<config>/projects/`, and which of them a
//! running `claude` has open.

use super::{
    procs::{Process, is_session_id},
    transcript,
};
use crate::logs::{
    claude_dir,
    found::{
        Agent, Memo, Seen as Sighting, folder_place::of_folder, is_jsonl, quiet_presence, unix_secs,
    },
};
use beep_proto::SessionId;
use beep_proto::node::agent::{ExternalSession, Presence};
use serde::Deserialize;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The longest a pid file may be.
const MAX_PID_FILE: u64 = 64 * 1024;
/// The project folder count used to size bounded metadata caches.
const MAX_FOLDERS: usize = 1_000;
/// The most transcript heads read in one folder for where it is.
const HEADS_PER_FOLDER: usize = 3;
/// The most transcript summaries kept.
const MAX_SUMMARIES: usize = 1_000;

/// Where Claude Code keeps its state, `~/.claude` unless
/// `CLAUDE_CONFIG_DIR` says otherwise.
#[derive(Debug, Clone)]
pub(crate) struct Store {
    root: PathBuf,
    memos: Arc<Memos>,
}

/// What transcripts said, kept while they are unchanged.
#[derive(Debug)]
struct Memos {
    /// The folder each transcript was started in, as its head says.
    cwds: Memo<Option<String>>,
    summaries: Memo<Summary>,
    /// The newest transcript of each project folder, by its id and time,
    /// kept while the folder itself is unchanged: no file came or went.
    newest: Memo<Option<(SessionId, SystemTime)>>,
    /// Where each session's transcript was last found.
    found: Mutex<HashMap<SessionId, PathBuf>>,
}

impl Default for Memos {
    fn default() -> Self {
        Self {
            cwds: Memo::new(MAX_FOLDERS * HEADS_PER_FOLDER * 2),
            summaries: Memo::new(MAX_SUMMARIES),
            newest: Memo::new(MAX_FOLDERS),
            found: Mutex::default(),
        }
    }
}

/// What a transcript says, as a listing shows it.
#[derive(Debug, Clone)]
struct Summary {
    /// Its tail; its `last_at` is the Unix seconds of its last timestamped
    /// line. Claude Code also appends lines without one, such as its
    /// artifact ledger, between turns.
    gist: transcript::Gist,
    /// Unix seconds.
    started_at: u64,
}

/// One transcript file.
#[derive(Debug, Clone)]
pub(crate) struct Transcript {
    pub(crate) id: SessionId,
    pub(crate) path: PathBuf,
    pub(crate) modified: SystemTime,
    created: Option<SystemTime>,
}

/// What Claude Code says about one of its processes, in
/// `<config>/sessions/<pid>.json`: the sure way to tie a process to a
/// session. Without one (older versions), a `claude` in a folder is taken
/// to run that folder's newest session.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct PidFile {
    pub(crate) pid: u32,
    #[serde(rename = "sessionId")]
    pub(crate) session_id: SessionId,
    /// Such as `busy` or `idle`.
    #[serde(default)]
    pub(crate) status: Option<String>,
}

/// The machine as a listing sees it.
#[derive(Debug, Default, Clone)]
pub(crate) struct Snapshot {
    pub(crate) processes: Vec<Process>,
    pub(crate) pid_files: Vec<PidFile>,
    /// Sessions this node runs: the agent's id to the node's.
    pub(crate) owned: HashMap<SessionId, SessionId>,
}

impl Snapshot {
    /// The machine now: its `processes`, the process files in `store`, and
    /// the sessions this node runs.
    pub(crate) fn of(
        store: &Store,
        processes: Vec<Process>,
        owned: HashMap<SessionId, SessionId>,
    ) -> Self {
        Self {
            processes,
            pid_files: store.pid_files(),
            owned,
        }
    }
}

impl Store {
    /// The store in Claude Code's folder `root`, once it or an extra account has `projects`.
    pub(crate) fn in_root(root: &Path) -> Option<Self> {
        let store = Self {
            root: root.to_owned(),
            memos: Arc::default(),
        };
        (!store.project_dirs().is_empty()).then_some(store)
    }

    /// Claude Code's folder, then each extra account's.
    fn roots(&self) -> impl Iterator<Item = PathBuf> {
        std::iter::once(self.root.clone()).chain(claude_dir::account_dirs())
    }

    /// The folders of transcripts there are.
    pub(crate) fn project_dirs(&self) -> Vec<PathBuf> {
        self.roots()
            .map(|root| root.join("projects"))
            .filter(|projects| projects.is_dir())
            .collect()
    }

    #[cfg(all(test, unix))]
    pub(crate) fn at(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            memos: Arc::default(),
        }
    }

    /// Every top-level transcript, newest first.
    pub(crate) fn transcripts(&self) -> io::Result<Vec<Transcript>> {
        let mut found = Vec::new();

        for projects in self.project_dirs() {
            for project in fs::read_dir(projects)? {
                let project = project?.path();
                let Ok(files) = fs::read_dir(&project) else {
                    continue;
                };

                for file in files.flatten() {
                    if let Some(transcript) = transcript_with(&file.path(), || file.metadata()) {
                        found.push(transcript);
                    }
                }
            }
        }

        found.sort_by_key(|transcript| Reverse(transcript.modified));
        Ok(found)
    }

    /// The transcript of session `id`.
    pub(crate) fn find(&self, id: &SessionId) -> Option<PathBuf> {
        if let Ok(crate::logs::subagent::Conversation::Claude { parent, agent }) =
            crate::logs::subagent::Conversation::try_from(id.as_ref())
        {
            let path = self
                .find(&Into::<SessionId>::into(parent))?
                .with_extension("")
                .join("subagents")
                .join(format!("agent-{agent}.jsonl"));
            return path.is_file().then_some(path);
        }

        if !is_session_id(id.as_ref()) {
            return None;
        }

        // Looked for where it was last: a listing asks for every session
        // the node runs, and each would check every project folder.
        let known = crate::lock(&self.memos.found).get(id).cloned();

        if let Some(path) = known
            && path.is_file()
        {
            return Some(path);
        }

        let name = format!("{id}.jsonl");
        let path = self.project_dirs().into_iter().find_map(|projects| {
            fs::read_dir(projects)
                .ok()?
                .flatten()
                .map(|project| project.path().join(&name))
                .find(|path| path.is_file())
        })?;

        let mut found = crate::lock(&self.memos.found);
        if found.len() >= MAX_SUMMARIES * 4 {
            found.clear();
        }
        found.insert(id.clone(), path.clone());

        Some(path)
    }

    /// The processes Claude Code says it runs, live or not.
    pub(crate) fn pid_files(&self) -> Vec<PidFile> {
        self.roots()
            .filter_map(|root| fs::read_dir(root.join("sessions")).ok())
            .flat_map(|files| files.flatten())
            .filter(|file| file.path().extension().is_some_and(|ext| ext == "json"))
            .filter(|file| file.metadata().is_ok_and(|meta| meta.len() <= MAX_PID_FILE))
            .filter_map(|file| {
                let text = fs::read_to_string(file.path()).ok()?;
                // Claude Code rewrites the file in place, so a shorter
                // version can leave the end of a longer one after it.
                serde_json::Deserializer::from_str(&text)
                    .into_iter::<PidFile>()
                    .next()?
                    .ok()
            })
            .collect()
    }
}

/// The newest `limit` sessions, or only `only`, newest first.
pub(crate) fn list(
    store: &Store,
    snapshot: &Snapshot,
    limit: usize,
    only: Option<&SessionId>,
) -> io::Result<Vec<ExternalSession>> {
    // One session is looked up by its file, not by listing them all.
    if let Some(id) = only {
        return match store.find(id) {
            Some(path) => Ok(describe_file(store, &path, snapshot)?.into_iter().collect()),
            None => Ok(Vec::new()),
        };
    }

    let all = store.transcripts()?;
    describe_picked(store, snapshot, &all, all.iter().take(limit))
}

/// The sessions of `picked` among `all`, each told whether it is its
/// folder's newest.
fn describe_picked<'a>(
    store: &Store,
    snapshot: &Snapshot,
    all: &[Transcript],
    picked: impl Iterator<Item = &'a Transcript>,
) -> io::Result<Vec<ExternalSession>> {
    let newest_in_folder = newest_by_folder(all);
    let mut sessions = Vec::new();

    for transcript in picked {
        let newest = newest_in_folder
            .get(folder_of(transcript))
            .is_some_and(|id| **id == transcript.id);

        match describe(store, transcript, newest, snapshot) {
            Ok(session) => sessions.push(session),
            // Removed since, or not ours to read: the others still show.
            Err(e) => log::debug!("transcript {} not read: {e}", transcript.id),
        }
    }

    Ok(sessions)
}

/// The session whose transcript is `path`, `None` once the file is gone.
/// Only its folder is read, for whether it is the newest there, and only again
/// once a file came to it or left it: a follow describes its file on every
/// update. The same folder of each other account is read every time.
pub(crate) fn describe_file(
    store: &Store,
    path: &Path,
    snapshot: &Snapshot,
) -> io::Result<Option<ExternalSession>> {
    let Some(transcript) = transcript_at(path) else {
        return Ok(None);
    };
    // Newest of its folder across the accounts, as a listing takes it: else an account's old chat,
    // opened alone, would claim the `claude` of another's.
    let newest = path
        .parent()
        .and_then(Path::file_name)
        .is_none_or(|folder| {
            store
                .project_dirs()
                .into_iter()
                .map(|projects| projects.join(folder))
                .filter_map(|folder| {
                    if Some(folder.as_path()) == path.parent() {
                        store.memos.newest.read(&folder, || newest_in(&folder)).ok()
                    } else {
                        // Read each time: a write to a chat leaves its folder unchanged, so a
                        // kept time of another account's chat goes stale.
                        newest_in(&folder).ok()
                    }
                    .flatten()
                })
                .all(|(id, modified)| id == transcript.id || modified <= transcript.modified)
        });
    describe(store, &transcript, newest, snapshot).map(Some)
}

/// The id and time of the newest transcript in `folder`.
fn newest_in(folder: &Path) -> io::Result<Option<(SessionId, SystemTime)>> {
    Ok(fs::read_dir(folder)?
        .flatten()
        .filter_map(|file| transcript_at(&file.path()))
        .max_by_key(|other| other.modified)
        .map(|newest| (newest.id, newest.modified)))
}

/// The top-level transcript at `path`, when it is one.
fn transcript_at(path: &Path) -> Option<Transcript> {
    transcript_with(path, || fs::metadata(path))
}

/// `transcript_at`, with the file's metadata read by `metadata`.
fn transcript_with(
    path: &Path,
    metadata: impl FnOnce() -> io::Result<fs::Metadata>,
) -> Option<Transcript> {
    if !is_jsonl(path) {
        return None;
    }

    let id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| is_session_id(stem))
        .map(Into::<SessionId>::into)?;
    let meta = metadata().ok()?;
    Some(Transcript {
        id,
        path: path.to_owned(),
        modified: meta.modified().unwrap_or(UNIX_EPOCH),
        created: meta.created().ok(),
    })
}

/// The sessions named in `ids`, newest first.
pub(crate) fn list_ids(
    store: &Store,
    snapshot: &Snapshot,
    ids: &HashSet<SessionId>,
) -> io::Result<Vec<ExternalSession>> {
    let all = store.transcripts()?;
    describe_picked(
        store,
        snapshot,
        &all,
        all.iter().filter(|t| ids.contains(&t.id)),
    )
}

/// The native checkout of each requested session. A missing or unreadable
/// transcript does not prevent the other sessions from being listed.
pub(crate) fn folders(store: &Store, ids: &HashSet<SessionId>) -> HashMap<SessionId, PathBuf> {
    ids.iter()
        .filter_map(|id| {
            let path = store.find(id)?;
            let transcript = transcript_at(&path)?;
            let summary = store
                .memos
                .summaries
                .read_since(&path, |before| summary(&transcript, before))
                .ok()?;
            let cwd = summary.gist.said.cwd?;
            Some((id.clone(), PathBuf::from(cwd)))
        })
        .collect()
}

/// Every session, with the folder it ran in. Sessions are filed by that
/// folder, so only the head of each folder's newest transcript is read
/// (the next ones when it names no folder).
pub(crate) fn sightings(store: &Store) -> io::Result<Vec<Sighting>> {
    let all = store.transcripts()?;
    let mut by_folder: HashMap<&str, Vec<&Transcript>> = HashMap::new();

    for transcript in &all {
        by_folder
            .entry(folder_of(transcript))
            .or_default()
            .push(transcript);
    }

    let mut folders: Vec<Vec<&Transcript>> = by_folder.into_values().collect();
    // Newest first within each folder already; the busiest-lately first.
    folders.sort_by_key(|transcripts| Reverse(transcripts.first().map(|t| t.modified)));
    let mut out = Vec::new();

    for transcripts in folders {
        let Some(cwd) = transcripts
            .iter()
            .take(HEADS_PER_FOLDER)
            .find_map(|t| launched(store, &t.path).ok()?)
        else {
            continue;
        };

        for transcript in transcripts {
            let modified = unix_secs(transcript.modified);
            out.push(Sighting {
                agent: Agent::Claude,
                id: transcript.id.clone(),
                cwd: PathBuf::from(&cwd),
                started_at: transcript.created.map_or(modified, unix_secs),
                last_activity: modified,
                title: None,
                file: Some(transcript.path.clone()),
            });
        }
    }

    Ok(out)
}

fn folder_of(transcript: &Transcript) -> &str {
    transcript
        .path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or("")
}

/// The newest session id in each project folder; `all` is newest first.
fn newest_by_folder(all: &[Transcript]) -> HashMap<&str, &SessionId> {
    let mut newest = HashMap::new();

    for transcript in all {
        newest
            .entry(folder_of(transcript))
            .or_insert(&transcript.id);
    }

    newest
}

/// What `transcript` says, read from its tail (and its head for when it
/// started, when the file system does not say). After a plain append only
/// the new lines of a summary `before` are read.
fn summary(transcript: &Transcript, before: Option<Summary>) -> io::Result<Summary> {
    if let Some(before) = before
        && let Some(gist) = before.gist.appended(&transcript.path)?
    {
        return Ok(Summary { gist, ..before });
    }

    let gist = transcript::Gist::read(&transcript.path)?;
    let started_at = transcript
        .created
        .map(unix_secs)
        .filter(|at| *at > 0)
        .or(transcript::head(&transcript.path)?.first_at)
        .unwrap_or(0);
    Ok(Summary { gist, started_at })
}

/// The folder the transcript at `path` was started in.
fn launched(store: &Store, path: &Path) -> io::Result<Option<String>> {
    let read = || transcript::launch_folder(path);
    store.memos.cwds.read(path, read)
}

fn describe(
    store: &Store,
    transcript: &Transcript,
    newest_in_folder: bool,
    snapshot: &Snapshot,
) -> io::Result<ExternalSession> {
    let Summary { gist, started_at } = store
        .memos
        .summaries
        .read_since(&transcript.path, |before| summary(transcript, before))?;
    // Its last entry, not the file's time: lines written between turns
    // touch the file too.
    let active = gist.said.last_at.map_or(transcript.modified, |at| {
        UNIX_EPOCH + Duration::from_secs(at)
    });
    let found = presence(
        &Seen {
            id: &transcript.id,
            folder: folder_of(transcript),
            modified: active,
            newest_in_folder,
        },
        snapshot,
        SystemTime::now(),
    );
    Ok(ExternalSession {
        id: transcript.id.clone(),
        agent: "claude".to_owned(),
        place: gist
            .said
            .cwd
            .as_deref()
            .and_then(|cwd| of_folder(Path::new(cwd))),
        title: gist.said.title(),
        started_at,
        last_activity: unix_secs(active),
        presence: found.presence,
        pid: found.pid,
        last_prompt: gist.said.prompt().unwrap_or("").to_owned(),
        last_message: gist.said.last_message.unwrap_or_default(),
        cwd: launched(store, &transcript.path)?
            .or(gist.said.cwd)
            .unwrap_or_default(),
        taken_over: snapshot.owned.get(&transcript.id).cloned(),
        assistant: false,
        persona: None,
        continues: None,
    })
}

/// A transcript, as `presence` needs it.
pub(crate) struct Seen<'a> {
    pub(crate) id: &'a SessionId,
    /// Its project folder's name, the slug of the folder it ran in.
    pub(crate) folder: &'a str,
    pub(crate) modified: SystemTime,
    pub(crate) newest_in_folder: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) presence: Presence,
    pub(crate) pid: Option<u32>,
}

/// Whether a process runs the session `seen`, and what it is doing.
pub(crate) fn presence(seen: &Seen<'_>, snapshot: &Snapshot, now: SystemTime) -> Found {
    let running = |pid: u32| snapshot.processes.iter().any(|p| p.pid == pid);
    // Claude Code's own word, when its process still runs.
    if let Some(file) = snapshot
        .pid_files
        .iter()
        .find(|file| file.session_id == *seen.id && running(file.pid))
    {
        let presence = match file.status.as_deref() {
            Some("busy") => Presence::Working,
            Some("idle") => Presence::Waiting,
            _ => Presence::Running,
        };
        return Found {
            presence,
            pid: Some(file.pid),
        };
    }

    let claimed = |pid: u32| {
        snapshot
            .pid_files
            .iter()
            .any(|file| file.pid == pid && running(file.pid))
    };
    // For the folder's newest session (after `/clear` arguments still name
    // the one before): a background process naming the session, else an
    // unclaimed `claude` in the session's folder.
    if seen.newest_in_folder {
        let free = |process: &&Process| !claimed(process.pid);
        let named = snapshot
            .processes
            .iter()
            .filter(free)
            .find(|process| process.session.as_ref() == Some(seen.id));
        let in_folder = || {
            snapshot.processes.iter().filter(free).find(|process| {
                process
                    .cwd
                    .as_deref()
                    .is_some_and(|cwd| claude_dir::slug(cwd) == seen.folder)
            })
        };
        if let Some(process) = named.or_else(in_folder) {
            return Found {
                presence: Presence::Running,
                pid: Some(process.pid),
            };
        }
    }

    Found {
        presence: quiet_presence(seen.modified, now),
        pid: None,
    }
}

#[cfg(test)]
#[path = "../../tests/logs_claude_discover.rs"]
mod tests;
