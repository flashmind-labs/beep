//! Which folders the caller may reach on this node through the file
//! requests (`Reach`, `Access`). Every path is checked with its links and
//! `..` resolved.

use super::{limits::SIGHTING_WAIT, media_file::resolve, projects, sessions::Sessions};
use crate::fs::{
    git_read::{checkout_of_gone, common_dir, listed_in},
    paths::{self, real},
};
use crate::logs::claude_dir;
use crate::logs::found::LogRoots;
use crate::membership::Membership;
use crate::occupancy::Occupancy;
use crate::run::device::{self, Served};
use anyhow::{Context, Result};
use beep_proto::node::{LinkRx, LinkTx};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::{task::spawn_blocking, time::timeout};

/// How long git may take to list the worktrees of the sessions' repositories.
const WORKTREE_WAIT: Duration = Duration::from_secs(5);

/// What a request does with what it names. Read and written: the node's
/// workspace and shared folders, and the folders sessions work in. Only
/// read: the harnesses' session logs and Claude Code's temp folder, where
/// it keeps the files it makes, and for desktops and companions the folders
/// the mesh records for its projects on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Read,
    /// As `Read` without the projects: for `device/1`, which other nodes and
    /// companions open too.
    Device,
    Write,
    /// Read, but only in a work folder: a project folder asked for.
    Work,
    /// Read as `Work`, for a checkout's diff.
    Diff,
}

/// The folders a request may reach, as they were named.
#[derive(Debug, Default, Clone)]
pub(super) struct Reached {
    /// Read and written.
    pub(super) work: Vec<PathBuf>,
    /// Only read.
    pub(super) read: Vec<PathBuf>,
    /// Never written, even inside a work folder.
    pub(super) no_write: Vec<PathBuf>,
    /// The folders of the sessions, in `work` too.
    pub(super) sessions: Vec<PathBuf>,
    /// The projects' folders on this machine: read by `Read` and `Diff`.
    pub(super) projects: Vec<PathBuf>,
    /// The home folder and the node's own: a project that holds one of them
    /// opens nothing.
    pub(super) private: Vec<PathBuf>,
}

impl Reached {
    /// This reach with the checkout of each session folder that is a removed
    /// worktree added to `work`, so the apps can move the session there.
    /// Blocks on git.
    pub(super) fn with_checkouts(mut self) -> Self {
        let checkouts: Vec<PathBuf> = self
            .sessions
            .iter()
            .filter_map(|folder| checkout_of_gone(folder))
            .collect();
        self.work.extend(checkouts);
        self
    }

    /// Whether `real`, already resolved by [`real`], lies in a folder
    /// `access` may reach. Blocks on the file system.
    pub(super) fn holds(&self, real: &Path, access: Access) -> bool {
        let inside = |folders: &[PathBuf]| {
            folders
                .iter()
                .filter_map(|folder| paths::canonicalize(folder).ok())
                // A session in `/` would open the whole disk.
                .filter(|folder| folder.parent().is_some())
                .any(|folder| real.starts_with(folder))
        };

        match access {
            Access::Read => inside(&self.work) || inside(&self.read) || self.in_project(real),
            Access::Device => inside(&self.work) || inside(&self.read),
            Access::Write => inside(&self.work) && !inside(&self.no_write),
            Access::Work => inside(&self.work),
            Access::Diff => inside(&self.work) || self.in_project(real),
        }
    }

    fn in_project(&self, real: &Path) -> bool {
        let private: Vec<PathBuf> = self
            .private
            .iter()
            .filter_map(|folder| paths::canonicalize(folder).ok())
            .collect();

        self.projects
            .iter()
            .filter_map(|folder| paths::canonicalize(folder).ok())
            .filter(|folder| folder.parent().is_some())
            .filter(|folder| !private.iter().any(|own| own.starts_with(folder)))
            .any(|folder| real.starts_with(folder))
    }
}

const FOLDERS: &str = "its workspace, shared folders and the folders of agent sessions";
const PROJECTS_TOO: &str = "its workspace, shared folders, the folders of agent sessions and \
    the folders of the mesh's projects";

/// The refusal for `asked`, outside what `access` may reach.
pub(super) fn refused(asked: &str, access: Access) -> anyhow::Error {
    let (what, folders) = match access {
        Access::Read => ("read", PROJECTS_TOO),
        Access::Device => ("read", FOLDERS),
        Access::Write => ("write", FOLDERS),
        Access::Work => ("list custom agents or worktrees in", FOLDERS),
        Access::Diff => ("read changes in", PROJECTS_TOO),
    };
    anyhow::anyhow!("{asked} is outside the folders Beep may {what} on this node: {folders}")
}

/// What file requests may reach on this node: the folders it shares, the
/// folders of the sessions it runs and of the mesh's projects.
#[derive(Default)]
pub(crate) struct Reach {
    /// The workspace and the folders shared in `node.toml`.
    pub(super) folders: Vec<PathBuf>,
    pub(super) sessions: Arc<Sessions>,
    pub(super) occupancy: Occupancy,
    /// Whose records name the projects, read at each request.
    pub(super) mesh: Membership,
    /// The node's own folder, which holds its key.
    pub(super) node_dir: Option<PathBuf>,
}

impl Reach {
    /// The folders of the sessions started outside Beep that run now.
    pub(super) fn live_presence_folders(&self) -> Vec<PathBuf> {
        self.occupancy
            .presence()
            .snapshot()
            .into_iter()
            .filter(|session| session.presence.is_live())
            .map(|session| PathBuf::from(session.cwd))
            .collect()
    }

    /// What file requests may reach, the sessions' folders among them;
    /// those of sessions started outside Beep only with `sighted`.
    fn reached(&self, sighted: Vec<PathBuf>) -> Reached {
        let mut work: Vec<PathBuf> = self.folders.clone();
        let mut sessions = self.sessions.folders().into_iter().collect::<Vec<_>>();
        sessions.extend(sighted);
        sessions.extend(self.live_presence_folders());
        work.extend(sessions.iter().cloned());
        let logs = LogRoots::locate();
        let (temp, uploads) = (claude_temp(), super::uploads::folder());
        let read = [
            claude_dir::projects_dir(),
            logs.codex.as_ref().map(|codex| codex.join("sessions")),
            logs.codex.map(|codex| codex.join("archived_sessions")),
            logs.pi,
            logs.omp,
            logs.grok,
            logs.flsh,
            // OpenCode's database, or its folder of them.
            logs.opencode,
            logs.agy_brain.clone(),
            temp.clone(),
            uploads.clone(),
        ]
        .into_iter()
        .flatten()
        .collect();
        let projects = self
            .mesh
            .get()
            .map(|mesh| projects::folders_on(&mesh, mesh.me()))
            .unwrap_or_default();
        let private = dirs::home_dir()
            .into_iter()
            .chain(self.node_dir.clone())
            .collect();
        Reached {
            work,
            read,
            projects,
            private,
            no_write: temp
                .into_iter()
                .chain(uploads)
                .chain(logs.agy_brain)
                .collect(),
            sessions,
        }
    }

    /// `device/1` for the node and its agents: the stream's requests that
    /// name a folder or file are checked against what the agents may reach
    /// before the device code answers them.
    pub(crate) async fn serve_device(&self, tx: LinkTx, rx: LinkRx) -> Result<()> {
        let mut stream = Served::new(tx, rx);

        while let Some(request) = stream.next().await? {
            let path = match device::named(&request) {
                Some(named) => Some(self.reachable(named, Access::Device).await),
                None => None,
            };

            match stream.answer(request, path).await? {
                Some(more) => stream = more,
                None => break,
            }
        }

        Ok(())
    }

    /// `asked`, absolute or starting `~/`, with its links and `..`
    /// resolved, once it is inside the folders `access` may reach; refused
    /// otherwise.
    pub(crate) async fn reachable(&self, asked: &str, access: Access) -> Result<PathBuf> {
        let home = dirs::home_dir();
        let reach = self.reached(Vec::new());
        let owned = asked.to_owned();
        let (real, held) = spawn_blocking(move || -> Result<(PathBuf, bool)> {
            let real = real(&resolve(&owned, home.as_deref())?)?;
            let reach = reach.with_checkouts();
            let held = reach.holds(&real, access);
            Ok((real, held))
        })
        .await
        .context("the path check stopped")??;

        if held {
            return Ok(real);
        }
        // A worktree of a session's repository outside its folder is read
        // like the folder, never written. Git is asked now, so a path the
        // desktop merely names does not count.
        if access != Access::Write {
            let folders = self.sessions.folders().into_iter().collect::<Vec<_>>();
            let asked_real = real.clone();
            let listed = spawn_blocking(move || listed_in(&folders, &asked_real));

            if timeout(WORKTREE_WAIT, listed)
                .await
                .is_ok_and(|done| done.unwrap_or(false))
            {
                return Ok(real);
            }
        }
        // The folders of sessions started outside Beep cost a look in the
        // harnesses' logs, so only when the others did not hold it. The
        // look is kept a while and bounded, so a request answers in time.
        let sighted = timeout(SIGHTING_WAIT, sighted_folders(&self.occupancy))
            .await
            .map_err(|_| refused(asked, access))
            .context("the agents' logs took too long to read")??;
        let reach = self.reached(sighted);
        let check = spawn_blocking(move || {
            let reach = reach.with_checkouts();
            (reach.holds(&real, access) || linked_checkout(&reach.sessions, &real, access))
                .then_some(real)
        });
        let held = timeout(WORKTREE_WAIT, check)
            .await
            .map_err(|_| refused(asked, access))?
            .context("the path check stopped")?;
        held.ok_or_else(|| refused(asked, access))
    }
}

/// Files and Changes may read a discovered checkout’s linked worktrees.
/// Require the same Git directory and registration by the session repository.
fn linked_checkout(sessions: &[PathBuf], real: &Path, access: Access) -> bool {
    if !matches!(access, Access::Read | Access::Diff) {
        return false;
    }
    let Some(common) = common_dir(real).and_then(|dir| paths::canonicalize(dir).ok()) else {
        return false;
    };
    sessions.iter().any(|session| {
        common_dir(session)
            .and_then(|dir| paths::canonicalize(dir).ok())
            .as_ref()
            == Some(&common)
            && listed_in(std::slice::from_ref(session), real)
    })
}

/// The folders sessions started outside Beep worked in, with those of
/// sessions known only from a live connection.
pub(super) async fn sighted_folders(occupancy: &Occupancy) -> Result<Vec<PathBuf>> {
    let folders = occupancy.sighted().await?.folders;
    let mut folders = folders.as_ref().clone();
    let before = folders.len();
    folders.extend(
        occupancy
            .presence()
            .snapshot()
            .into_iter()
            .map(|native| PathBuf::from(native.cwd)),
    );

    if folders.len() > before {
        folders.sort();
        folders.dedup();
    }

    Ok(folders)
}

/// Claude Code's temp folder for this user. See [`claude_temp_in`].
pub(super) fn claude_temp() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        let uid = rustix::process::getuid().as_raw();
        Some(claude_temp_in(
            std::env::var_os(CLAUDE_TEMP_VAR).as_deref(),
            uid,
        ))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// What moves Claude Code's temp folder.
#[cfg(unix)]
const CLAUDE_TEMP_VAR: &str = "CLAUDE_CODE_TMPDIR";

/// Claude Code's temp folder for `uid`: `claude-<uid>` in `set`, the
/// value of `CLAUDE_CODE_TMPDIR`, or else in `/tmp`. Claude Code uses
/// `/tmp` on macOS too, never `TMPDIR` or the per-user
/// `/var/folders/.../T/`, so the folder does not depend on the
/// environment launchd gives the node's service. A `CLAUDE_CODE_TMPDIR`
/// set only in the user's shell is not seen by the service.
#[cfg(unix)]
fn claude_temp_in(set: Option<&std::ffi::OsStr>, uid: u32) -> PathBuf {
    let base = set
        .filter(|base| !base.is_empty())
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    base.join(format!("claude-{uid}"))
}

#[cfg(test)]
#[path = "../tests/agents_reach.rs"]
mod tests;
