//! omp's sessions, credentials and folder naming (`locate`, `sessions`,
//! `title`, `has_credentials`, `provider_billing`):
//! `<agent dir>/sessions/<encoded folder>/<time>_<id>.jsonl`, with an optional
//! fixed-width `title` slot on the first line before the `session` header.

use super::common::{
    Agent, MAX_FIRST_LINE, Memos, Seen, is_jsonl, newest_files, open_database, prompt_title,
    unix_seconds,
};
use super::pi;
use crate::logs::window::{MAX_HEAD, content_text, head_lines};
use beep_proto::{SessionId, node::usage::Billing};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env,
    fs::File,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

/// Encodes `folder` the way omp names its subfolder under `<agent dir>/sessions`:
/// `-tmp` / `-tmp-<rel>` inside the system temp folder, `-` / `-<rel>` inside
/// the user's home folder, else `--<abs>--`.
pub(crate) fn folder_name(folder: &Path) -> String {
    let temp = env::temp_dir();
    folder_name_with(folder, dirs::home_dir().as_deref(), Some(temp.as_path()))
}

pub(crate) fn folder_name_with(folder: &Path, home: Option<&Path>, temp: Option<&Path>) -> String {
    let canonical = crate::fs::paths::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let home = home.map(|p| crate::fs::paths::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    let temp = temp.map(|p| crate::fs::paths::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));

    if let Some(temp) = temp.as_deref()
        && let Ok(rel) = canonical.strip_prefix(temp)
    {
        return encode_relative("-tmp", rel);
    }

    if let Some(home) = home.as_deref()
        && let Ok(rel) = canonical.strip_prefix(home)
    {
        return encode_relative("-", rel);
    }

    pi::folder_name(&canonical)
}

fn encode_relative(prefix: &str, rel: &Path) -> String {
    let text = rel.to_string_lossy();
    let encoded: String = text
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

    if encoded.is_empty() {
        prefix.to_owned()
    } else if prefix.ends_with('-') {
        format!("{prefix}{encoded}")
    } else {
        format!("{prefix}-{encoded}")
    }
}

/// omp's sessions folder, when it exists on disk.
pub(crate) fn locate() -> Option<PathBuf> {
    configured().filter(|sessions| sessions.is_dir())
}

pub(crate) fn configured() -> Option<PathBuf> {
    let sessions = match env::var_os("PI_CODING_AGENT_SESSION_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => data_dir()?.join("sessions"),
    };
    Some(sessions)
}

pub(crate) use crate::machine::env::omp_agent_dir_with as agent_dir_with;
pub(crate) use crate::machine::env::omp_data_dir_with as data_dir_with;

/// omp's active data dir (`agent.db` and `sessions/`).
pub(crate) fn data_dir() -> Option<PathBuf> {
    data_dir_with(&|name| env::var_os(name), dirs::home_dir().as_deref())
}

/// Whether omp's `agent.db` inside `data_dir` holds at least one active
/// credential row. Never reads credential secrets.
pub(crate) fn has_credentials(data_dir: &Path) -> bool {
    crate::machine::env::omp_has_credentials(data_dir)
}

/// Billing kind per provider in omp's `agent.db`, read from `credential_type`
/// (`oauth` vs `api_key`) without touching `data`.
pub(crate) fn provider_billing(agent_dir: &Path) -> BTreeMap<String, Billing> {
    let db = agent_dir.join("agent.db");
    let mut out = BTreeMap::new();
    if !db.is_file() {
        return out;
    }
    let Ok(conn) = open_database(&db) else {
        return out;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT provider, credential_type FROM auth_credentials \
         WHERE disabled_cause IS NULL ORDER BY id ASC",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return out;
    };

    for row in rows.flatten() {
        let (provider, kind) = row;
        if provider.is_empty() {
            continue;
        }
        let billing = if kind == "oauth" {
            Billing::Subscription
        } else if !kind.is_empty() {
            Billing::Metered
        } else {
            continue;
        };
        out.entry(provider).or_insert(billing);
    }

    out
}

/// The newest sessions in omp's sessions folder `root`.
pub(crate) fn sessions(root: &Path, memos: &Memos) -> Vec<Seen> {
    newest_files(root, 1, &is_jsonl)
        .into_iter()
        .filter_map(|(path, at)| {
            let mut seen = memos
                .heads
                .read(&path, || Ok::<_, std::io::Error>(read_header(&path)))
                .ok()??;
            seen.last_activity = at;
            seen.file = Some(path);
            Some(seen)
        })
        .collect()
}

/// Reads an omp session header from `path`, skipping an optional first-line
/// `title` slot and carrying its title when present.
pub(crate) fn read_header(path: &Path) -> Option<Seen> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file.take(MAX_FIRST_LINE));
    let mut buf = Vec::new();
    reader.read_until(b'\n', &mut buf).ok()?;
    if !buf.ends_with(b"\n") && buf.len() as u64 >= MAX_FIRST_LINE {
        return None;
    }

    let first = String::from_utf8_lossy(&buf);
    let value: Value = serde_json::from_str(first.trim()).ok()?;

    if value["type"] == "title" {
        let slot_title = value["title"].as_str().and_then(prompt_title);
        buf.clear();
        reader.read_until(b'\n', &mut buf).ok()?;
        if buf.is_empty() {
            return None;
        }
        let second = String::from_utf8_lossy(&buf);
        let mut seen = parse_session_header(&second)?;
        if slot_title.is_some() {
            seen.title = slot_title;
        }
        return Some(seen);
    }

    parse_session_header(&first)
}

fn parse_session_header(line: &str) -> Option<Seen> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    if value["type"] != "session" {
        return None;
    }
    // Sessions started by the Chrome side-panel carry `origin: "chrome"`; omp's
    // own CLI and ACP listings hide them unless resumed explicitly by ID.
    if value["origin"].as_str() == Some("chrome") {
        return None;
    }
    let id = value["id"].as_str().filter(|id| !id.is_empty())?;
    let cwd = value["cwd"].as_str().filter(|cwd| !cwd.is_empty())?;
    let started = value["timestamp"]
        .as_str()
        .and_then(unix_seconds)
        .unwrap_or(0);
    let title = value["title"].as_str().and_then(prompt_title);
    Some(Seen {
        agent: Agent::Omp,
        id: Into::<SessionId>::into(id),
        cwd: PathBuf::from(cwd),
        started_at: started,
        last_activity: started,
        title,
        file: None,
    })
}

/// The session's name (from its title slot, `title_change`, `session_info`, or
/// header `title`), else its first user prompt.
pub(crate) fn title(path: &Path) -> Option<String> {
    let mut first = None;
    let mut name = None;

    for line in head_lines(path, MAX_HEAD).ok()? {
        let relevant = line.contains("\"title\"")
            || line.contains("\"title_change\"")
            || line.contains("\"session_info\"")
            || (first.is_none() && line.contains("\"user\""));
        if !relevant {
            continue;
        }

        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };

        match value["type"].as_str() {
            Some("title" | "title_change" | "session") => {
                if let Some(given) = value["title"].as_str().and_then(prompt_title) {
                    name = Some(given);
                }
            }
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
#[path = "../../tests/logs_found_omp.rs"]
mod tests;
