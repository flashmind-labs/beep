//! OpenCode's sessions (`locate`, `sessions`): SQLite databases in its data
//! folder, opened read-only; one that is locked or of another shape is
//! skipped.

use super::common::{Agent, Memos, Seen, prompt_title, read_databases, xdg_data_dir};
use beep_proto::SessionId;
use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

/// The title OpenCode gives a session before it names it; the first prompt
/// is shown instead.
const UNNAMED: &str = "New session - ";

/// Top-level, unarchived sessions with the text of their first user
/// message; times are Unix milliseconds.
const QUERY: &str = "SELECT s.id, s.title, s.directory, s.time_created, s.time_updated,
        (SELECT substr(group_concat(json_extract(p.data, '$.text'), char(10)), 1, 1000)
           FROM part p
          WHERE p.message_id = (SELECT m.id FROM message m
                                 WHERE m.session_id = s.id
                                   AND json_extract(m.data, '$.role') = 'user'
                                 ORDER BY m.time_created ASC, m.id ASC LIMIT 1)
            AND json_extract(p.data, '$.type') = 'text'
            AND coalesce(json_extract(p.data, '$.synthetic'), 0) = 0)
     FROM session s
     WHERE s.parent_id IS NULL AND s.time_archived IS NULL AND s.directory != ''
     ORDER BY s.time_updated DESC";

/// Where OpenCode keeps its sessions here: its databases, the one
/// `OPENCODE_DB` names or every `opencode*.db` in its data folder.
pub(crate) fn locate() -> Option<PathBuf> {
    configured().filter(|path| {
        if configured_file() {
            path.is_file()
        } else {
            path.is_dir()
        }
    })
}

pub(crate) fn configured_file() -> bool {
    env::var_os("OPENCODE_DB").is_some_and(|named| !named.is_empty())
}

pub(crate) fn configured() -> Option<PathBuf> {
    let data = data_dir()?;
    Some(match env::var_os("OPENCODE_DB") {
        Some(named) if !named.is_empty() => data.join(named),
        _ => data,
    })
}

/// The `auth.json` in the data folder of the databases at `root`.
pub(crate) fn auth_file_in(root: &Path) -> PathBuf {
    let data = if root.is_file() {
        root.parent().unwrap_or(root)
    } else {
        root
    };

    data.join("auth.json")
}

/// OpenCode's data folder, which follows XDG on every platform.
fn data_dir() -> Option<PathBuf> {
    Some(xdg_data_dir(dirs::home_dir())?.join("opencode"))
}

/// The databases at `root`: the database itself, or those in the folder.
pub(crate) fn databases_at(root: &Path) -> Vec<PathBuf> {
    if root.is_file() {
        vec![root.to_owned()]
    } else {
        databases(root)
    }
}

/// The sessions in `root`: a database, or a data folder of them.
pub(crate) fn sessions(root: &Path, memos: &Memos) -> Vec<Seen> {
    read_databases(memos, databases_at(root), read, "OpenCode")
}

/// The `opencode*.db` files in the data folder `dir`.
fn databases(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let wanted = |name: &OsStr| {
        let name = name.to_string_lossy();
        name.starts_with("opencode") && name.ends_with(".db")
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| wanted(&entry.file_name()))
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    found.sort();
    found
}

fn read(database: &Path) -> rusqlite::Result<Vec<Seen>> {
    let conn = super::common::open_database(database)?;
    let mut statement = conn.prepare(QUERY)?;
    let rows = statement.query_map([], |row| {
        let title: Option<String> = row.get(1)?;
        let created: Option<i64> = row.get(3)?;
        let updated: Option<i64> = row.get(4)?;
        let first: Option<String> = row.get(5)?;
        Ok(Seen {
            agent: Agent::OpenCode,
            id: Into::<SessionId>::into(row.get::<_, String>(0)?),
            cwd: PathBuf::from(row.get::<_, String>(2)?),
            started_at: seconds(created),
            last_activity: seconds(updated.or(created)),
            title: title
                .as_deref()
                .filter(|title| !title.starts_with(UNNAMED))
                .and_then(prompt_title)
                .or_else(|| first.as_deref().and_then(prompt_title)),
            file: None,
        })
    })?;
    rows.collect()
}

/// Unix milliseconds as seconds.
fn seconds(at: Option<i64>) -> u64 {
    at.and_then(|at| u64::try_from(at / 1000).ok()).unwrap_or(0)
}
