//! pi's sessions (`locate`, `sessions`, `title`):
//! `<agent dir>/sessions/--<folder>--/<time>_<id>.jsonl`, a `session` header on
//! the first line and a `session_info` line naming it.

use super::common::unix_seconds;
use super::common::{
    Agent, Launch, Launches, Memos, Seen, first_line, header_sessions, is_jsonl, newest_files,
    prompt_title,
};
use crate::logs::subagent::Conversation;
use crate::logs::window::{
    MAX_HEAD, MAX_LINE_BYTES, contains_bytes, content_text, head_lines, read_jsonl_line,
};
use crate::text::valid_id;
use beep_proto::SessionId;
use serde_json::Value;
use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    fs::File,
    io::BufReader,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

pub(crate) fn folder_name(folder: &Path) -> String {
    let text = folder.to_string_lossy();
    let text: String = text
        .trim_start_matches(['/', '\\'])
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') {
                '-'
            } else {
                c
            }
        })
        .collect();
    format!("--{text}--")
}

/// pi's sessions folder, when it has one here.
pub(crate) fn locate() -> Option<PathBuf> {
    configured().filter(|sessions| sessions.is_dir())
}

pub(crate) fn configured() -> Option<PathBuf> {
    let sessions = match env::var_os("PI_CODING_AGENT_SESSION_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => agent_dir()?.join("sessions"),
    };
    Some(sessions)
}

/// pi's agent dir, which holds its `auth.json`.
pub(crate) fn agent_dir() -> Option<PathBuf> {
    agent_dir_in(&|name| env::var_os(name))
}

/// pi's agent dir with the variables `env` gives.
pub(crate) fn agent_dir_in(env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    agent_dir_with(env, dirs::home_dir().as_deref())
}

/// pi's agent dir with the variables `env` gives and `home` as the home folder.
pub(crate) fn agent_dir_with(
    env: &dyn Fn(&str) -> Option<OsString>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    match env("PI_CODING_AGENT_DIR") {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => Some(home?.join(".pi/agent")),
    }
}

/// The newest sessions in the sessions folder `root`.
pub(crate) fn sessions(root: &Path, memos: &Memos) -> Vec<Seen> {
    header_sessions(root, 1, &is_jsonl, &memos.heads, header).collect()
}

/// The file of the session `id`, found by its name.
fn file(root: &Path, id: &str) -> Option<PathBuf> {
    let suffix = format!("_{id}.jsonl");
    let wanted = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(&suffix))
    };
    newest_files(root, 1, &wanted)
        .into_iter()
        .next()
        .map(|(path, _)| path)
}

/// A subagent of the session `id` by its own id: pi-subagents keeps each
/// child as a session file under the parent's folder (`<time>_<id>/`).
pub(crate) fn native(root: &Path, memos: &Memos, id: &SessionId) -> Option<Seen> {
    let Conversation::Pi { parent, child } = Conversation::try_from(id.as_ref()).ok()? else {
        return None;
    };
    let parent_file = memos.parent_file(&parent.into(), || file(root, parent))?;
    let folder = parent_file.with_extension("");
    // `forks/<time>_<id>.jsonl`, and `<run>/run-<n>/session.jsonl`.
    let mut seen = (1..=2)
        .flat_map(|depth| header_sessions(&folder, depth, &is_jsonl, &memos.heads, header))
        .find(|seen| seen.id == child)?;
    seen.id = id.to_owned();
    Some(seen)
}

/// The conversations the `subagent` calls of the session `parent` started,
/// by call id (see `Launches::children`).
pub(crate) fn children(
    root: &Path,
    memos: &Memos,
    parent: &SessionId,
) -> HashMap<String, SessionId> {
    let Some(file) = memos.parent_file(parent, || file(root, parent.as_ref())) else {
        return HashMap::new();
    };
    let launches = memos
        .pi_launches
        .get(&file, || Arc::new(Launches::read(&file)));
    launches
        .children(&file)
        .into_iter()
        .map(|(call, child)| {
            let link = Conversation::Pi {
                parent: parent.as_ref(),
                child: child.as_ref(),
            };
            (call, link.to_string().into())
        })
        .collect()
}

/// Whether `file` lies in `folder` without a `..` in its path.
fn inside(folder: &Path, file: &Path) -> bool {
    file.starts_with(folder)
        && !file
            .components()
            .any(|part| matches!(part, Component::ParentDir))
}

/// The conversation of the child whose session file `file` a running
/// `subagent` call of the session `parent` reports, when the file lies in
/// the parent's folder.
pub(crate) fn live_child(
    root: &Path,
    memos: &Memos,
    parent: &SessionId,
    file: &Path,
) -> Option<SessionId> {
    let parent_file = memos.parent_file(parent, || self::file(root, parent.as_ref()))?;
    inside(&parent_file.with_extension(""), file).then_some(())?;
    let child = header(&first_line(file).ok()??)?.id;
    let link = Conversation::Pi {
        parent: parent.as_ref(),
        child: child.as_ref(),
    };
    Some(link.to_string().into())
}

impl Launches {
    /// What the session file `path` says of its subagent calls.
    pub(crate) fn read(path: &Path) -> Self {
        let mut launches = Self::default();

        if let Ok(file) = File::open(path) {
            let mut reader = BufReader::new(file);
            let mut buf = Vec::new();
            while let Ok(Some(raw)) = read_jsonl_line(&mut reader, &mut buf, MAX_LINE_BYTES) {
                if !raw.oversized
                    && contains_bytes(&buf, b"\"subagent")
                    && let Ok(value) = serde_json::from_slice::<Value>(&buf)
                {
                    launches.note(&value);
                }
            }
        }

        launches
    }

    /// Takes in a line of the file: a `subagent` result or a notice.
    pub(crate) fn note(&mut self, value: &Value) {
        let message = &value["message"];

        if value["customType"] == "subagent-notify" {
            self.notices
                .extend(value["content"].as_str().map(str::to_owned));
        } else if message["role"] == "toolResult"
            && message["toolName"] == "subagent"
            && let Some(call) = message["toolCallId"].as_str()
        {
            let details = &message["details"];
            let file = details["results"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|result| result["sessionFile"].as_str())
                .map(PathBuf::from);
            // An async run has an `asyncId` where a sync one has none.
            let run = ["runId", "asyncId"]
                .iter()
                .find_map(|key| details[key].as_str())
                .filter(|run| valid_id(run));
            self.calls.push(Launch {
                call: call.to_owned(),
                run: run.map(str::to_owned),
                file,
            });
        }
    }

    /// The ids of the sessions the calls started, by call id, for calls in
    /// the session file `parent`. A call's child is the session file its
    /// result names, else the one its completion notice names (found by the
    /// run's id), else the first in its run's folder (pi writes it after the
    /// child's first reply, so it is looked for on each read). A call that
    /// started several is linked to its first child.
    pub(crate) fn children(&self, parent: &Path) -> HashMap<String, SessionId> {
        let folder = parent.with_extension("");
        let inside = |file: &PathBuf| inside(&folder, file);

        self.calls
            .iter()
            .filter_map(|launch| {
                let file = launch
                    .file
                    .clone()
                    .or_else(|| {
                        let run = launch.run.as_deref()?;
                        self.notices
                            .iter()
                            .filter(|notice| notice.contains(run))
                            .find_map(|notice| {
                                notice
                                    .lines()
                                    .find_map(|line| line.trim().strip_prefix("Session file:"))
                            })
                            .map(|path| PathBuf::from(path.trim()))
                    })
                    .filter(inside)
                    .or_else(|| {
                        let found =
                            newest_files(&folder.join(launch.run.as_deref()?), 1, &is_jsonl);
                        found.into_iter().map(|(path, _)| path).min()
                    })?;
                let child = first_line(&file).ok()??;
                Some((launch.call.clone(), header(&child)?.id))
            })
            .collect()
    }
}

fn header(line: &str) -> Option<Seen> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;

    if value["type"] != "session" {
        return None;
    }

    let id = value["id"].as_str().filter(|id| !id.is_empty())?;
    let cwd = value["cwd"].as_str().filter(|cwd| !cwd.is_empty())?;
    let started = value["timestamp"]
        .as_str()
        .and_then(unix_seconds)
        .unwrap_or(0);
    Some(Seen {
        agent: Agent::Pi,
        id: Into::<SessionId>::into(id),
        cwd: PathBuf::from(cwd),
        started_at: started,
        last_activity: started,
        title: None,
        file: None,
    })
}

/// The session's name, else its first prompt.
pub(crate) fn title(path: &Path) -> Option<String> {
    let mut first = None;
    let mut name = None;

    for line in head_lines(path, MAX_HEAD).ok()? {
        if !line.contains("\"session_info\"") && (first.is_some() || !line.contains("\"user\"")) {
            continue;
        }

        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };

        match value["type"].as_str() {
            Some("session_info") => {
                if let Some(given) = value["name"].as_str().and_then(prompt_title) {
                    name = Some(given);
                }
            }
            Some("message") if first.is_none() && value["message"]["role"] == "user" => {
                first = content_text(&value["message"]["content"])
                    .as_deref()
                    .and_then(prompt_title);
            }
            _ => {}
        }
    }

    name.or(first)
}

#[cfg(test)]
#[path = "../../tests/logs_found_pi.rs"]
mod tests;
