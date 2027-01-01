//! Grok's sessions: `<GROK_HOME>/sessions/<encoded folder>/<id>/`, each a
//! folder with `summary.json` (its folder, title and times), `updates.jsonl`
//! (the ACP updates it sent, which is its transcript) and
//! `chat_history.jsonl` (what the model is given when it is resumed). A
//! subagent is a session beside its parent, whose summary says so.

use super::common::{Agent, Memos, Seen, newest_files, prompt_title, unix_seconds};
use beep_proto::SessionId;
use serde::Deserialize;
use std::{
    env,
    ffi::OsString,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// The file a session is known by: its transcript.
pub(crate) const UPDATES: &str = "updates.jsonl";
pub(crate) const SUMMARY: &str = "summary.json";
pub(crate) const HISTORY: &str = "chat_history.jsonl";
pub(crate) const USAGE: &str = "usage.json";
/// Far above any summary Grok writes.
const MAX_SUMMARY: u64 = 1024 * 1024;
/// The longest folder name Grok encodes whole; a longer folder gets a hash.
const MAX_GROUP: usize = 255;

#[derive(Deserialize)]
pub(crate) struct Summary {
    pub(crate) info: Info,
    #[serde(default)]
    session_summary: Option<String>,
    #[serde(default)]
    generated_title: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    /// `subagent` for one a session started.
    #[serde(default)]
    session_kind: Option<String>,
    /// The session it was forked from, whose turns it starts with.
    #[serde(default)]
    parent_session_id: Option<String>,
    #[serde(default)]
    forked_at: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Info {
    pub(crate) id: SessionId,
    pub(crate) cwd: String,
}

impl Summary {
    pub(crate) fn is_subagent(&self) -> bool {
        // `subagent`, or `subagent_fork` for one given its parent's context.
        self.session_kind
            .as_deref()
            .is_some_and(|kind| kind.starts_with("subagent"))
    }

    fn started_at(&self) -> Option<u64> {
        self.created_at.as_deref().and_then(unix_seconds)
    }

    /// When it was forked from another session, in Unix seconds.
    pub(crate) fn forked_at(&self) -> Option<u64> {
        self.parent_session_id.as_ref()?;
        self.forked_at
            .as_deref()
            .and_then(unix_seconds)
            .or_else(|| self.started_at())
    }
}

/// The summary of the session whose folder holds `updates`.
pub(crate) fn summary(updates: &Path) -> Option<Summary> {
    let file = File::open(updates.with_file_name(SUMMARY)).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_SUMMARY).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Grok's home folder: `GROK_HOME`, else `~/.grok`.
pub(crate) fn home_with(
    env: &dyn Fn(&str) -> Option<OsString>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    match env("GROK_HOME") {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => Some(home?.join(".grok")),
    }
}

pub(crate) fn home() -> Option<PathBuf> {
    home_with(&|name| env::var_os(name), dirs::home_dir().as_deref())
}

/// Grok's sessions folder, which may not exist yet.
pub(crate) fn configured() -> Option<PathBuf> {
    Some(home()?.join("sessions"))
}

/// Grok's sessions folder, when it exists on disk.
pub(crate) fn locate() -> Option<PathBuf> {
    configured().filter(|sessions| sessions.is_dir())
}

/// The folder under the sessions folder Grok keeps the sessions of `folder`
/// in: the path percent-encoded, else, when that is too long for a file name,
/// its last part and a hash.
pub(crate) fn group_name(folder: &Path) -> String {
    let text = folder.to_string_lossy();
    let mut encoded = String::with_capacity(text.len());

    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }

    if encoded.len() <= MAX_GROUP {
        return encoded;
    }

    let mut slug = String::new();
    let leaf = folder
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workspace");

    for c in leaf.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }

    slug.truncate(40);
    let slug = match slug.trim_end_matches('-') {
        "" => "workspace",
        slug => slug,
    };
    let hash = blake3::hash(text.as_bytes()).to_hex();
    format!("{slug}-{}", &hash.as_str()[..16])
}

/// Whether `path` is the transcript of a session in place.
pub(crate) fn is_updates(path: &Path) -> bool {
    in_place(path, UPDATES)
}

/// Whether `path` is the usage record of a session in place.
pub(crate) fn is_usage(path: &Path) -> bool {
    in_place(path, USAGE)
}

/// Whether `path` is the file `name` of a session whose folder is named by an
/// id alone, which one set aside or still arriving is not.
fn in_place(path: &Path, name: &str) -> bool {
    let id = path.parent().and_then(Path::file_name);
    path.file_name().is_some_and(|file| file == name)
        && id.is_some_and(|id| !id.as_encoded_bytes().contains(&b'.'))
}

/// The newest sessions in Grok's sessions folder `root`, subagents left out.
pub(crate) fn sessions(root: &Path, memos: &Memos) -> Vec<Seen> {
    newest_files(root, 2, &is_updates)
        .into_iter()
        .filter_map(|(updates, at)| {
            let path = updates.with_file_name(SUMMARY);
            let mut seen = memos
                .heads
                .read(&path, || Ok::<_, std::io::Error>(seen(&updates)))
                .ok()??;
            seen.last_activity = at;
            seen.file = Some(updates);
            Some(seen)
        })
        .collect()
}

fn seen(updates: &Path) -> Option<Seen> {
    let summary = summary(updates)?;

    if summary.is_subagent() {
        return None;
    }

    let started = summary.started_at().unwrap_or(0);
    let title = summary
        .generated_title
        .as_deref()
        .or(summary.session_summary.as_deref())
        .and_then(prompt_title);
    Some(Seen {
        agent: Agent::Grok,
        id: summary.info.id,
        cwd: PathBuf::from(summary.info.cwd),
        started_at: started,
        last_activity: started,
        title,
        file: None,
    })
}
