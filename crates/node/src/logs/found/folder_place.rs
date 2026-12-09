//! Where a session works: the git checkout of the folder its agent records,
//! and whether that is a linked worktree. Asked of git once per folder and
//! kept while its `HEAD` and config files keep their times, so a session's
//! updates do not each start git.

use super::place;
use beep_proto::node::agent::WorkPlace;
use std::path::{Path, PathBuf};

/// The place of the folder `dir`, or of its nearest folder that exists
/// when a file or a removed folder is named; `None` outside any checkout.
/// Blocks (git): run it with `spawn_blocking`.
pub(crate) fn of_folder(dir: &Path) -> Option<WorkPlace> {
    let dir = dir.ancestors().find(|dir| dir.is_dir())?;
    place(dir)
}

/// The place of a session started in `cwd` whose last call named `folder`:
/// `folder`'s checkout when it is of the same repository as `cwd`'s, as a
/// linked worktree of it is, or when `cwd` is in none; else `cwd`'s. A file
/// edited in another repository does not move the session there.
/// Blocks (git): run it with `spawn_blocking`.
pub(crate) fn of_session(cwd: &Path, folder: &Path) -> Option<WorkPlace> {
    let Some(home) = of_folder(cwd) else {
        return of_folder(folder);
    };
    if folder == cwd {
        return Some(home);
    }

    match of_folder(folder) {
        Some(place) if place.main == home.main => Some(place),
        _ => Some(home),
    }
}

/// The folder a tool call works in: the one its input names (`workdir`,
/// `cwd`), else the folder of the file an edit changes. A relative one is
/// taken from `base`. `None` when it names none, or names a `machine`: Beep's
/// remote tools work in a folder on that machine.
pub(crate) fn call_folder(
    base: &Path,
    input: Option<&serde_json::Value>,
    edited: Option<&Path>,
) -> Option<PathBuf> {
    if input.is_some_and(|input| input["machine"].as_str().is_some_and(|m| !m.is_empty())) {
        return None;
    }

    let named = input.and_then(|input| {
        ["workdir", "cwd", "working_directory"]
            .iter()
            .find_map(|key| input[key].as_str())
            .filter(|dir| !dir.is_empty())
    });
    let dir = match (named, edited) {
        (Some(dir), _) => base.join(dir),
        (None, Some(file)) if file.is_absolute() => file.parent()?.to_owned(),
        _ => return None,
    };
    Some(dir)
}

#[cfg(test)]
#[path = "../../tests/logs_place.rs"]
mod tests;
