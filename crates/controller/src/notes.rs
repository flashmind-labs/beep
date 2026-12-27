//! The bell's notes: what the machines told the user, kept in one file so the pane lists it at
//! once. Every app of the mesh keeps its own notes and shares which it read, so reading on one
//! reads it on the rest. Ids and digests are the same in every app, released ones included:
//! change neither.

use beep_fleet::{Read, digest};
#[cfg(feature = "desktop")]
use beep_proto::node::{mesh_state::SessionMove, skills::Conflict};
use beep_proto::{AgentNoticeKey, Notice, RunState, node::agent::RunNews};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const FILE: &str = "bell.json";
/// The list of the desktop app before this one, which it still reads when it runs again.
const BEFORE: &str = "notes.json";
/// The most notes kept, newest first.
const KEEP: usize = 200;
/// How long a note is kept.
const MAX_AGE_MS: u64 = 30 * 24 * 3600 * 1000;
/// The start of the id of a note about a machine.
pub(crate) const MACHINE: &str = "machine:";

/// What a note is about. The names are part of the digest the apps share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    /// A coding agent's turn ended.
    Finished,
    /// A coding agent asks the user; removed once answered.
    Asks,
    /// Sync left conflict copies on a machine; `done` once settled.
    Conflict,
    /// A session move failed.
    MoveFailed,
    /// A machine went offline; `done` once it is back.
    Offline,
    /// A skill has other files on another machine or agent; `done` once alike.
    SkillConflict,
    /// A CI run the user started ended.
    Run,
    /// A temporary machine, such as a container, was offline so long that it was removed.
    Removed,
    /// Someone asked for the user's review of a pull request; `done` once that ends.
    ReviewRequested,
    /// A pull request or issue was assigned to the user; `done` once that ends.
    Assigned,
}

/// What a click on a note opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteTarget {
    Session {
        machine_id: String,
        session_id: String,
    },
    Project(String),
    Link(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Names what it is about: a newer note with the same id replaces it.
    pub id: String,
    pub kind: NoteKind,
    pub title: String,
    pub text: String,
    /// The machine or project it comes from.
    pub source: String,
    /// Milliseconds since the Unix epoch.
    pub at_ms: u64,
    pub read: bool,
    /// Settled or back online.
    pub done: bool,
    /// Allow and Deny answer its question.
    #[serde(default)]
    pub allow_deny: bool,
    pub target: Option<NoteTarget>,
}

impl Note {
    pub(crate) fn new(kind: NoteKind, id: String, title: String, source: String) -> Self {
        Self {
            id,
            kind,
            title,
            text: String::new(),
            source,
            at_ms: now_ms(),
            read: false,
            done: false,
            allow_deny: false,
            target: None,
        }
    }

    /// The conflict copies of `project` on `machine`, one path per line.
    pub(crate) fn conflict(
        project: &str,
        machine: &str,
        machine_name: String,
        paths: &BTreeSet<String>,
    ) -> Self {
        let title = match paths.len() {
            1 => format!("Sync conflict in {project}"),
            n => format!("{n} sync conflicts in {project}"),
        };
        let id = format!("conflict:{project}:{machine}");

        Self {
            text: paths.iter().cloned().collect::<Vec<_>>().join("\n"),
            target: Some(NoteTarget::Project(project.to_owned())),
            ..Self::new(NoteKind::Conflict, id, title, machine_name)
        }
    }

    #[cfg(feature = "desktop")]
    /// The move `record` to the machine named `to` failed for `reason`. It opens the session
    /// where it stayed.
    pub(crate) fn move_failed(record: &SessionMove, to: &str, reason: String) -> Self {
        Self {
            text: reason,
            target: Some(NoteTarget::Session {
                machine_id: record.from.to_string(),
                session_id: record.id.to_string(),
            }),
            ..Self::new(
                NoteKind::MoveFailed,
                format!("move:{}:{}", record.id, record.at),
                format!("Moving a session to {to} failed"),
                record.project.clone(),
            )
        }
    }

    #[cfg(feature = "desktop")]
    /// A skill whose copies differ.
    pub(crate) fn skill_conflict(conflict: &Conflict) -> Self {
        Self {
            text: conflict.copies.join("\n"),
            ..Self::new(
                NoteKind::SkillConflict,
                format!("skill:{}", conflict.name),
                conflict.title(),
                "Skills".to_owned(),
            )
        }
    }

    /// The temporary machine `id`, named `name`, was removed.
    pub(crate) fn removed(id: &str, name: String) -> Self {
        Self::new(
            NoteKind::Removed,
            format!("removed:{id}"),
            format!("{name} was removed after a day offline"),
            name,
        )
    }

    /// A question or a turn that ended.
    pub(crate) fn from_agent(key: &AgentNoticeKey, notice: &Notice) -> Self {
        let kind = match key.question {
            Some(_) => NoteKind::Asks,
            None => NoteKind::Finished,
        };

        Self {
            text: notice.body.clone(),
            target: Some(NoteTarget::Session {
                machine_id: key.machine_id.clone(),
                session_id: key.session.to_string(),
            }),
            ..Self::new(
                kind,
                key.to_string(),
                notice.title.clone(),
                key.machine_name.clone(),
            )
        }
    }

    /// "Build failed on main" from its project. `None` for a run that was skipped, which says
    /// nothing.
    pub(crate) fn from_run(news: &RunNews) -> Option<Self> {
        let run = &news.run;
        let ended = match run.state {
            RunState::Passed {} => "passed",
            RunState::Failed {} => "failed",
            RunState::Cancelled {} => "cancelled",
            _ => return None,
        };
        let title = if run.branch.is_empty() {
            format!("Build {ended}")
        } else {
            format!("Build {ended} on {}", run.branch)
        };
        let text = match run.number {
            0 => run.workflow.clone(),
            number => format!("{} #{number}", run.workflow),
        };

        Some(Self {
            text,
            target: Some(NoteTarget::Project(news.project.clone())),
            ..Self::new(
                NoteKind::Run,
                format!("run:{}:{}:{}", news.project, news.host, run.id),
                title,
                news.project.clone(),
            )
        })
    }

    pub fn unread(&self) -> bool {
        !self.read && !self.done
    }

    /// The coding agent it is about, such as `codex`.
    pub fn agent(&self) -> Option<String> {
        self.agent_key().map(|key| key.agent)
    }

    /// The machine that went offline.
    pub fn machine_id(&self) -> Option<&str> {
        self.id.strip_prefix(MACHINE)
    }

    /// What became of it once it is done.
    pub fn done_label(&self) -> Option<&'static str> {
        self.done.then_some(match self.kind {
            NoteKind::Offline => "Back online",
            NoteKind::Conflict | NoteKind::SkillConflict => "Settled",
            NoteKind::ReviewRequested => "Reviewed",
            NoteKind::Assigned => "Unassigned",
            NoteKind::Asks
            | NoteKind::Finished
            | NoteKind::Run
            | NoteKind::MoveFailed
            | NoteKind::Removed => "Done",
        })
    }

    /// What an app marks when it reads this version of the note.
    fn mark(&self) -> Read {
        let said = digest(&[&format!("{:?}", self.kind), &self.title, &self.text]);
        (self.id.clone(), said)
    }

    fn agent_key(&self) -> Option<AgentNoticeKey> {
        matches!(self.kind, NoteKind::Asks | NoteKind::Finished)
            .then(|| self.id.parse().ok())
            .flatten()
    }
}

/// A note as the desktop app before this one keeps it.
#[derive(Deserialize)]
struct Before {
    id: String,
    kind: NoteKind,
    title: String,
    text: String,
    source: String,
    at: u64,
    read: bool,
    done: bool,
    #[serde(default)]
    target: serde_json::Value,
    #[serde(default)]
    allow_deny: bool,
}

/// The project of a sync conflict's note, from its id `conflict:<project>:<machine>`.
fn conflict_project(id: &str) -> Option<String> {
    let (project, _) = id.strip_prefix("conflict:")?.rsplit_once(':')?;

    Some(project.to_owned())
}

/// The notes in the list at `path` that this app shows too.
fn before(path: &Path) -> Vec<Note> {
    let words = |value: &serde_json::Value| value.as_str().map(str::to_owned);

    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<serde_json::Value>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|note| serde_json::from_value::<Before>(note).ok())
        .map(|old| {
            let target = match old.id.parse::<AgentNoticeKey>() {
                Ok(key) => Some(NoteTarget::Session {
                    machine_id: key.machine_id,
                    session_id: key.session.to_string(),
                }),
                Err(_) => words(&old.target["agent"]["machine_id"])
                    .zip(words(&old.target["agent"]["id"]))
                    .map(|(machine_id, session_id)| NoteTarget::Session {
                        machine_id,
                        session_id,
                    })
                    .or_else(|| words(&old.target["link"]).map(NoteTarget::Link))
                    .or_else(|| words(&old.target["projects"]["project"]).map(NoteTarget::Project))
                    .or_else(|| conflict_project(&old.id).map(NoteTarget::Project)),
            };

            Note {
                id: old.id,
                kind: old.kind,
                title: old.title,
                text: old.text,
                source: old.source,
                at_ms: old.at,
                read: old.read,
                done: old.done,
                allow_deny: old.allow_deny,
                target,
            }
        })
        .collect()
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| u64::try_from(now.as_millis()).ok())
        .unwrap_or_default()
}

/// A session as `(machine, session)`.
pub(crate) type SessionKey = (String, String);

#[derive(Default)]
struct Kept {
    list: Arc<[Note]>,
    /// The notes read on any app of the mesh, by id and digest.
    marks: HashSet<Read>,
    /// The session each window with focus shows.
    on_screen: HashMap<Uuid, SessionKey>,
}

/// The notes of every window of this app.
pub(crate) struct Notes {
    path: PathBuf,
    kept: Mutex<Kept>,
    /// One write at a time, each of the newest list.
    saving: Mutex<()>,
    asking: Mutex<Asking>,
    forge_off: AtomicBool,
}

/// What a change did: the reads it made, for the other apps of the mesh.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Changed {
    pub(crate) any: bool,
    pub(crate) read: Vec<Read>,
}

impl Notes {
    /// Reads the file in `root`, or the list of the app before when there is none. An unreadable
    /// one starts empty.
    pub(crate) fn load(root: PathBuf) -> Self {
        let path = root.join(FILE);
        let list: Vec<Note> = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => before(&root.join(BEFORE)),
        };

        Self {
            path,
            kept: Mutex::new(Kept {
                list: list.into(),
                ..Kept::default()
            }),
            saving: Mutex::new(()),
            asking: Mutex::default(),
            forge_off: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every note, newest first.
    pub(crate) fn list(&self) -> Arc<[Note]> {
        Arc::clone(&self.lock().list)
    }

    #[cfg(feature = "desktop")]
    /// The note with `id`, if it is kept.
    pub(crate) fn get(&self, id: &str) -> Option<Note> {
        self.lock().list.iter().find(|note| note.id == id).cloned()
    }

    /// Takes `note` in place of any with its id. Answers it as kept, read when an app read it.
    pub(crate) fn put(&self, mut note: Note) -> Note {
        let mut kept = self.lock();
        note.read |= kept.marks.contains(&note.mark());
        let now = now_ms();
        let mut list: Vec<Note> = kept
            .list
            .iter()
            .filter(|old| old.id != note.id && now.saturating_sub(old.at_ms) <= MAX_AGE_MS)
            .cloned()
            .collect();
        list.push(note.clone());
        list.sort_by_key(|note| Reverse(note.at_ms));
        list.truncate(KEEP);
        kept.list = list.into();

        note
    }

    /// `put`, unless a note with its id is kept: every machine that watches a project tells the
    /// same run.
    pub(crate) fn put_once(&self, note: Note) -> Option<Note> {
        let known = self.lock().list.iter().any(|old| old.id == note.id);
        (!known).then(|| self.put(note))
    }

    /// A question, or a turn that ended. What the session asked before no longer waits. A turn
    /// that ends on screen needs no note.
    pub(crate) fn agent_notice(
        &self,
        key: &AgentNoticeKey,
        notice: &Notice,
        allow_deny: bool,
    ) -> (Changed, Option<Note>) {
        let session = (key.machine_id.clone(), key.session.to_string());
        let settled = self.settle_questions(&session, key.question);
        let seen = self
            .lock()
            .on_screen
            .values()
            .any(|shown| *shown == session);
        let note = Note {
            allow_deny: allow_deny && key.question.is_some(),
            ..Note::from_agent(key, notice)
        };

        if seen && key.question.is_none() {
            let mut changed = self.viewed(&session);
            changed.any |= settled;
            changed.read.push(note.mark());
            return (changed, None);
        }

        let read = if seen { vec![note.mark()] } else { Vec::new() };
        let note = self.put(Note { read: seen, ..note });
        (Changed { any: true, read }, Some(note))
    }

    /// Removes the questions of `session` other than `asked`, which were answered or left.
    pub(crate) fn settle_questions(&self, session: &SessionKey, asked: Option<u32>) -> bool {
        self.remove(|note| {
            note.kind == NoteKind::Asks
                && note.agent_key().is_some_and(|key| {
                    key.machine_id == session.0
                        && key.session.as_ref() == session.1
                        && key.question != asked
                })
        })
        .any
    }

    /// The question of the note `id` was answered.
    pub(crate) fn answered(&self, id: &str) -> bool {
        self.remove(|note| note.id == id).any
    }

    /// Removes the questions `answered` names by session and time.
    pub(crate) fn settle(&self, answered: impl Fn(&SessionKey, u64) -> bool) -> bool {
        self.remove(|note| {
            note.kind == NoteKind::Asks
                && note.agent_key().is_some_and(|key| {
                    answered(&(key.machine_id, key.session.to_string()), note.at_ms)
                })
        })
        .any
    }

    /// Which review requests and assignments began and which ended with this read of the hosts
    /// in `answered`. None begin while their notes are off.
    pub(crate) fn asked(&self, items: &[Marked], answered: &[String]) -> Asked {
        let mut asking = self.asking.lock().unwrap_or_else(PoisonError::into_inner);
        let mut asked = asking.update(items, answered);
        if self.forge_off.load(Ordering::Relaxed) {
            asked.raised.clear();
        }
        asked
    }

    pub(crate) fn set_forge(&self, on: bool) {
        self.forge_off.store(!on, Ordering::Relaxed);
    }

    /// Marks the notes `which` names done.
    pub(crate) fn finish(&self, which: impl Fn(&Note) -> bool) -> bool {
        self.change(|note| {
            let now = !note.done && which(note);
            note.done |= now;
            now
        })
    }

    /// Marks read the notes in `ids`.
    pub(crate) fn read(&self, ids: &[String]) -> Changed {
        let mut read = Vec::new();
        let any = self.change(|note| {
            let now = !note.read && ids.contains(&note.id);
            note.read |= now;
            if now {
                read.push(note.mark());
            }
            now
        });

        Changed { any, read }
    }

    /// Removes the notes in `ids`; on every other app they are read.
    pub(crate) fn dismiss(&self, ids: &[String]) -> Changed {
        self.remove(|note| ids.contains(&note.id))
    }

    /// Takes the reads the apps of the mesh share; whether a note became read.
    pub(crate) fn shared_reads(&self, marks: HashSet<Read>) -> bool {
        self.lock().marks.clone_from(&marks);
        self.change(|note| {
            let now = !note.read && marks.contains(&note.mark());
            note.read |= now;
            now
        })
    }

    /// Whether this version of `note` is kept and unread.
    pub(crate) fn still_unread(&self, note: &Note) -> bool {
        self.lock()
            .list
            .iter()
            .any(|kept| kept.unread() && kept.mark() == note.mark())
    }

    /// The window `window` shows `session` with focus, or none. Its finished turns no longer
    /// wait.
    pub(crate) fn show(&self, window: Uuid, session: Option<SessionKey>) -> Changed {
        {
            let mut kept = self.lock();
            if kept.on_screen.get(&window) == session.as_ref() {
                return Changed::default();
            }
            match &session {
                Some(session) => kept.on_screen.insert(window, session.clone()),
                None => kept.on_screen.remove(&window),
            };
        }

        session.map_or_else(Changed::default, |session| self.viewed(&session))
    }

    fn viewed(&self, session: &SessionKey) -> Changed {
        self.remove(|note| {
            note.kind == NoteKind::Finished
                && note.agent_key().is_some_and(|key| {
                    key.machine_id == session.0 && key.session.as_ref() == session.1
                })
        })
    }

    fn remove(&self, which: impl Fn(&Note) -> bool) -> Changed {
        let mut kept = self.lock();
        let (gone, stay): (Vec<Note>, Vec<Note>) =
            kept.list.iter().cloned().partition(|note| which(note));
        if gone.is_empty() {
            return Changed::default();
        }

        kept.list = stay.into();
        Changed {
            any: true,
            read: gone
                .iter()
                .filter(|note| !note.read)
                .map(Note::mark)
                .collect(),
        }
    }

    fn change(&self, mut change: impl FnMut(&mut Note) -> bool) -> bool {
        let mut kept = self.lock();
        let mut list = kept.list.to_vec();
        let mut changed = false;
        for note in &mut list {
            changed |= change(note);
        }
        if changed {
            kept.list = list.into();
        }

        changed
    }

    /// Writes the newest list, through a partial file so a reader never sees half of it. It
    /// blocks.
    pub(crate) fn save(&self) -> std::io::Result<()> {
        let _one = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = serde_json::to_vec(&*self.list()).map_err(std::io::Error::other)?;
        let part = self.path.with_extension("json.part");
        std::fs::write(&part, bytes)?;
        std::fs::rename(part, &self.path)
    }
}

/// What asks for the user on a pull request or issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Flag {
    Review,
    Assigned,
}

impl Flag {
    /// The id of the note for the item at `url` as it was `updated`; a later request is another.
    pub(crate) fn note_id(self, url: &str, updated: &str) -> String {
        match self {
            Self::Review => format!("review:{url}:{updated}"),
            Self::Assigned => format!("assigned:{url}:{updated}"),
        }
    }
}

/// A pull request or issue of a git host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marked {
    pub(crate) host: String,
    pub(crate) repo: String,
    pub(crate) number: u64,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) updated_ms: u64,
    pub(crate) review_requested: bool,
    pub(crate) assigned: bool,
}

/// What changed between two reads of the git hosts.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) raised: Vec<(Flag, Marked)>,
    /// The flag and url of what ended, or whose item is gone.
    pub(crate) cleared: Vec<(Flag, String)>,
}

/// What the last read of the git hosts asked. The first read of a host raises nothing.
#[derive(Default)]
struct Asking {
    /// Host, url and flag.
    flags: HashSet<(String, String, Flag)>,
    /// The hosts that answered at least once.
    hosts: HashSet<String>,
}

impl Asking {
    /// A host that did not answer keeps what it had, so nothing of it begins or ends.
    fn update(&mut self, items: &[Marked], answered: &[String]) -> Asked {
        let mut raised = Vec::new();
        let mut now = HashSet::new();

        for item in items {
            let flags = [
                (Flag::Review, item.review_requested),
                (Flag::Assigned, item.assigned),
            ];
            for (flag, _) in flags.into_iter().filter(|(_, on)| *on) {
                let key = (item.host.clone(), item.url.clone(), flag);
                if !self.flags.contains(&key) && self.hosts.contains(&item.host) {
                    raised.push((flag, item.clone()));
                }
                now.insert(key);
            }
        }

        let mut cleared = Vec::new();
        for key in &self.flags {
            if !answered.contains(&key.0) {
                now.insert(key.clone());
            } else if !now.contains(key) {
                cleared.push((key.2, key.1.clone()));
            }
        }

        self.flags = now;
        self.hosts.extend(answered.iter().cloned());
        Asked { raised, cleared }
    }
}

#[cfg(test)]
#[path = "tests/notes.rs"]
mod tests;
