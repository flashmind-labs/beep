//! Deleting the files of a session in an agent's store (`Stores::delete`),
//! always checked to lie inside the store first.

use super::Stores;
use super::common::Agent;
use crate::fs::paths;
use anyhow::{Context, Result, bail, ensure};
use beep_proto::SessionId;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

impl Stores {
    /// Deletes the file of `agent`'s session `id`: Codex's rollout or pi's
    /// session file. `false` when there is no such session. Codex's
    /// `state_5.sqlite` and its title index are left as they are. Blocks:
    /// run it with `spawn_blocking`.
    pub(crate) fn delete(&self, agent: Agent, id: &SessionId) -> Result<bool> {
        let root = match agent {
            Agent::Codex => self.codex.clone(),
            Agent::Pi => self.pi.clone(),
            Agent::Omp => self.omp.clone(),
            Agent::Grok => self.grok.clone(),
            Agent::Claude | Agent::Flsh | Agent::OpenCode | Agent::Agy => {
                bail!("{} sessions cannot be deleted here", agent.as_ref())
            }
        };
        let Some(root) = root else {
            return Ok(false);
        };
        let Some(file) = self.file(Some(agent), id) else {
            return Ok(false);
        };
        let root = if agent == Agent::Codex {
            let archive = root.join("archived_sessions");
            if file.starts_with(&archive) {
                archive
            } else {
                root.join("sessions")
            }
        } else {
            root
        };
        if agent == Agent::Grok {
            remove_grok(&root, &file)?;
            return Ok(true);
        }
        remove_file_in(&root, &file)?;
        if agent == Agent::Omp {
            remove_dir_in(&root, &file.with_extension(""))?;
        }
        Ok(true)
    }
}

/// Removes the folder of the Grok session whose transcript is `updates`, and
/// the folders of the subagents it started beside it.
fn remove_grok(root: &Path, updates: &Path) -> Result<()> {
    let session = updates.parent().context("the session has no folder")?;
    let group = session.parent().context("the session has no folder")?;

    if let Ok(children) = fs::read_dir(session.join("subagents")) {
        for child in children.flatten() {
            remove_dir_in(root, &group.join(child.file_name()))?;
        }
    }

    remove_dir_in(root, session)
}

/// The real path of `path` when it lies strictly inside `root`.
fn inside(root: &Path, path: &Path) -> Result<PathBuf> {
    let root = paths::canonicalize(root).context("the store is not readable")?;
    let real = paths::canonicalize(path).context("the session is not readable")?;
    ensure!(
        real != root && real.starts_with(&root),
        "{} is outside the agent's store",
        path.display()
    );
    Ok(real)
}

/// Removes the regular file `file` (not a link) of a session, once it is
/// known to lie inside `root`.
pub(crate) fn remove_file_in(root: &Path, file: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(file).context("the session file is not readable")?;
    ensure!(
        meta.file_type().is_file(),
        "the session is not a plain file"
    );
    let real = inside(root, file)?;
    fs::remove_file(&real).with_context(|| format!("removing {}", real.display()))
}

/// Removes the folder `dir` of a session with what is in it, when it is
/// there, is not a link and lies inside `root`.
pub(crate) fn remove_dir_in(root: &Path, dir: &Path) -> Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_dir() => {
            let real = inside(root, dir)?;
            fs::remove_dir_all(&real).with_context(|| format!("removing {}", real.display()))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("the session folder is not readable"),
    }
}
