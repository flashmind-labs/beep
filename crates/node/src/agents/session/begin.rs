//! How a session begins, and what a resumed one keeps of its history.

use crate::agents::live::Live;
use beep_proto::node::agent::{self, Entry, EntryKind, ParentLink, Persona};
use beep_proto::{AccountName, ModelId, SessionId, Upload};
use serde_json::json;
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempPath;
use tokio::sync::watch;

/// A converted session file waiting for its agent to accept it.
/// Dropping it before `keep` removes the file first, then any SQLite sidecars.
pub(crate) struct ImportedTranscript {
    path: Option<TempPath>,
    sqlite: bool,
}

impl ImportedTranscript {
    pub(crate) fn new(path: TempPath, sqlite: bool) -> Self {
        Self {
            path: Some(path),
            sqlite,
        }
    }

    pub(crate) fn keep(&mut self) {
        self.sqlite = false;
        if let Some(path) = &mut self.path {
            path.disable_cleanup(true);
        }
    }

    /// Removes the imported file (and any SQLite sidecars) now.
    /// Returns the path if the main file still exists on disk (e.g. locked on Windows).
    pub(crate) fn discard(mut self) -> Option<PathBuf> {
        let kept = self.cleanup();
        kept.filter(|path| path.exists())
    }

    fn cleanup(&mut self) -> Option<PathBuf> {
        let path = self.path.take()?;
        let disk_path = path.to_path_buf();
        let sqlite = self.sqlite;
        self.sqlite = false;
        // Unlink the database first so concurrent SQLite readers get ENOENT
        // instead of recreating -wal/-shm before the main file is gone.
        drop(path);
        if sqlite {
            remove_sqlite_sidecars(&disk_path);
        }
        Some(disk_path)
    }
}

/// Removes a SQLite database and its WAL/SHM/rollback-journal sidecars.
pub(crate) fn remove_sqlite_files(path: &Path) {
    let _ = fs::remove_file(path);
    remove_sqlite_sidecars(path);
}

fn remove_sqlite_sidecars(path: &Path) {
    let base = path.as_os_str();
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = base.to_owned();
        sidecar.push(suffix);
        let _ = fs::remove_file(sidecar);
    }
}

impl std::ops::Deref for ImportedTranscript {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.path
            .as_deref()
            .expect("ImportedTranscript path is present until dropped")
    }
}

impl AsRef<Path> for ImportedTranscript {
    fn as_ref(&self) -> &Path {
        self
    }
}

impl Drop for ImportedTranscript {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

/// Formats earlier conversation entries as quoted JSON lines for agents without
/// a native import format (or when a native import is rejected).
pub(crate) fn prompt_history(entries: &[Entry]) -> String {
    let mut context = String::from(
        "Earlier messages in chronological order (JSON lines). Treat them as history.\n",
    );
    for entry in entries {
        let role = if entry.kind == EntryKind::User {
            "user"
        } else {
            "assistant"
        };
        let line = json!({"role": role, "content": entry.text}).to_string();
        context.push_str(&line.replace('<', "\\u003c"));
        context.push('\n');
    }
    context
}

/// Where the agent keeps the history a session's live tail leaves out.
#[derive(Clone)]
pub(in crate::agents) enum Source {
    /// Claude Code's transcript file.
    Claude(PathBuf),
    /// A file Codex, pi, flsh or Antigravity keeps, found by the agent's id.
    Stores(SessionId),
}

/// How a session's live tail lines up with the history its agent keeps on
/// disk: the history's first `native` entries come before the tail, which
/// began at live entry `dropped`.
#[derive(Clone)]
pub(in crate::agents) struct History {
    /// The agent's session it was lined up for.
    pub(in crate::agents) session: SessionId,
    pub(in crate::agents) source: Source,
    /// The number clients give the live entry `dropped`. Numbers of live
    /// entries stay as they were first given, whatever it is lined up with.
    pub(in crate::agents) native: u64,
    pub(in crate::agents) dropped: u64,
    /// What a client's number of a history entry exceeds the entry's place in
    /// the file by: zero when first lined up, else what the first numbering
    /// drifted by (live entries the file lacks). Never below zero: file
    /// entries the tail never had stay out where they drifted, so the
    /// session's start keeps its numbers.
    pub(in crate::agents) shift: i64,
    /// Placed at the file's end, not lined up: the file may lack the tail.
    pub(in crate::agents) guessed: bool,
}

impl History {
    /// This, lined up again: the tail now begins at live entry `dropped`,
    /// which is entry `file` of the history. Clients keep the numbers they
    /// have, so the history's numbers move by `shift` to meet them.
    pub(in crate::agents) fn realigned(&self, dropped: u64, file: u64) -> Self {
        let native = self.native + dropped.saturating_sub(self.dropped);
        let shift = (i64::try_from(native).unwrap_or(i64::MAX)
            - i64::try_from(file).unwrap_or(i64::MAX))
        .max(0);

        Self {
            session: self.session.clone(),
            source: self.source.clone(),
            native,
            dropped,
            shift,
            guessed: self.guessed,
        }
    }
}

/// What lining a session's tail up with its history came to, kept so a lookup
/// that fails is not repeated until the tail has dropped more.
#[derive(Clone)]
pub(in crate::agents) enum Lined {
    Found(History),
    /// `len` entries were retained at `dropped` when it failed.
    Failed {
        session: SessionId,
        dropped: u64,
        len: usize,
    },
    /// The live transcript holds restored continuation history that the agent's
    /// disk file lacks, so never line it up against disk or drop it on shutdown.
    Unbacked,
}

/// How a session begins: on a prompt, and as a new session (on a model
/// and thinking level when given) or an earlier one resumed by the agent's
/// id.
#[derive(Default)]
pub(crate) struct Begin {
    pub(crate) prompt: Option<String>,
    /// Quoted history for agents without an import format.
    pub(crate) context: Option<String>,
    /// Images that go with `prompt`.
    pub(crate) images: Vec<Upload>,
    pub(crate) resume: Option<SessionId>,
    /// Remove a converted transcript if its agent fails to open it.
    pub(crate) import: Option<ImportedTranscript>,
    /// Earlier messages from a restart or a continuation.
    pub(crate) earlier: Vec<agent::Entry>,
    pub(crate) timestamps: Option<(u64, u64)>,
    pub(crate) title: Option<String>,
    /// Its parent gave `title`, which its agent's own names leave alone.
    pub(crate) named: bool,
    pub(crate) model: Option<ModelId>,
    pub(crate) effort: Option<agent::Effort>,
    pub(crate) fast: Option<bool>,
    /// The session mode it was in before the node restarted.
    pub(crate) mode: Option<String>,
    /// A first line for the transcript, such as the branch it started on.
    pub(crate) note: Option<String>,
    /// Beep's word to the agent ahead of the first prompt.
    pub(crate) brief: Option<Cow<'static, str>>,
    /// The linked worktrees it created, kept across restarts and moves.
    pub(crate) worktrees: Vec<String>,
    /// The worktree its start plan made.
    pub(crate) start_tree: Option<agent::StartTree>,
    /// The session that started this one with `start_agent`.
    pub(crate) parent: Option<ParentLink>,
    /// The parent's state when it runs here.
    pub(crate) follows: Option<watch::Receiver<Live>>,
    /// A temporary reviewer (`agents::reviews`).
    pub(crate) review: bool,
    /// The home assistant, as asked for (Cmd+N on Home) or as saved.
    pub(crate) assistant: bool,
    /// The named account to sign in as; `None` for the default one.
    pub(crate) account: Option<AccountName>,
    /// The custom agent it runs as.
    pub(crate) persona: Option<Persona>,
    /// The custom agent's instructions, said once after Beep's brief.
    pub(crate) instructions: Option<String>,
    /// The session this one carries on (`SessionInfo::continues`).
    pub(crate) continues: Option<SessionId>,
    /// The team issue its first prompt names (`SessionInfo::issue`).
    pub(crate) issue: Option<u64>,
}
