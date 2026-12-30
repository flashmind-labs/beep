//! Whether the machine's Syncthing keeps a folder in step
//! (`Syncthing::check`). Beep's own sync leaves such a folder alone, since
//! two tools syncing one folder fight over every change. A folder paused in
//! Syncthing is not kept in step, so Beep syncs it until Syncthing resumes it.

use crate::machine::env::syncthing::{
    self, CHANGE_WAIT, Gui, TIMEOUT, get, query_value, real, request,
};
use anyhow::{Context, Result};
use beep_proto::node::SyncthingFolder;
use beep_proto::node::sync::HELD_BY_SYNCTHING;
use futures::{StreamExt, stream::FuturesUnordered};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use stignore::STIGNORE;
use tokio::{
    task::spawn_blocking,
    time::{sleep, timeout},
};

pub(crate) use crate::machine::env::syncthing::expand;

mod project;
pub(in crate::files) mod stignore;

/// What Syncthing leaves in the root of each folder it syncs.
const MARKER: &str = ".stfolder";

/// The Syncthing folder that keeps a folder in step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Managed {
    /// Its folder ID, when the API named it.
    pub id: Option<String>,
    /// What to call it: its label or ID, or the marked folder's name.
    pub label: String,
    /// The Syncthing folder itself, the one given or one above it.
    pub root: PathBuf,
}

impl Managed {
    /// Why Beep does not sync the folder.
    pub fn reason(&self) -> String {
        format!("{HELD_BY_SYNCTHING} ({})", self.label)
    }
}

/// The machine's Syncthing, as far as it can be found.
#[derive(Clone)]
pub struct Syncthing {
    /// Folders that may hold `config.xml`; the first that does is read.
    homes: Vec<PathBuf>,
    /// The user's home: what `~` means, and where the marker search stops.
    home: Option<PathBuf>,
}

impl Syncthing {
    /// The GUI to ask, from `config.xml`.
    async fn gui(&self) -> Result<Gui> {
        syncthing::gui(&self.homes).await
    }

    /// The Syncthing of the user running the node, in its usual places.
    pub fn local() -> Self {
        Self::at(syncthing::default_homes(), dirs::home_dir())
    }

    /// A Syncthing whose `config.xml` is in the first of `homes` that has
    /// one, for a user whose home is `home`.
    pub fn at(homes: Vec<PathBuf>, home: Option<PathBuf>) -> Self {
        Self { homes, home }
    }

    /// The Syncthing folder that keeps `folder` in step, if any. Asks
    /// Syncthing's REST API, with the address and key from its `config.xml`; when it does not
    /// answer, a `.stfolder` marker in the folder or above it, up to home,
    /// counts. Never fails: what cannot be read counts as not managed.
    pub async fn check(&self, folder: &Path) -> Option<Managed> {
        let listed = syncthing::folders(&self.homes, self.home.as_deref()).await;
        self.decide(folder, listed).await
    }

    /// `check` for many folders at once: Syncthing is asked once and every
    /// folder is decided at the same time. The answers are in `folders`' order.
    pub async fn check_all(&self, folders: &[PathBuf]) -> Vec<Option<Managed>> {
        let listed = syncthing::folders(&self.homes, self.home.as_deref()).await;
        let mut deciding: FuturesUnordered<_> = folders
            .iter()
            .enumerate()
            .map(|(at, folder)| {
                let listed = listed.clone();
                async move { (at, self.decide(folder, listed).await) }
            })
            .collect();
        let mut decided = vec![None; folders.len()];

        while let Some((at, managed)) = deciding.next().await {
            decided[at] = managed;
        }

        decided
    }

    /// Waits until Syncthing pauses, resumes or reconfigures a folder, or
    /// `CHANGE_WAIT` has passed. `since` is the last event seen, 0 at first.
    /// When its events cannot be read, waits out `CHANGE_WAIT`.
    pub(crate) async fn changed(&self, since: &mut u64) {
        match syncthing::next_event(&self.homes, *since).await {
            Ok(last) => *since = last.unwrap_or(*since),
            Err(e) => {
                log::debug!("Syncthing's events did not read: {e:#}");
                // Its event numbers start over when it restarts.
                *since = 0;
                sleep(CHANGE_WAIT).await;
            }
        }
    }

    /// Every folder Syncthing keeps in step, as its API lists them less the
    /// paused ones; empty when it does not answer.
    pub async fn folders(&self) -> Vec<SyncthingFolder> {
        syncthing::folders(&self.homes, self.home.as_deref())
            .await
            .unwrap_or_default()
    }

    async fn find_managed(
        &self,
        folder: &Path,
        listed: Option<Vec<SyncthingFolder>>,
    ) -> Result<(PathBuf, Option<Managed>)> {
        let folder = folder.to_owned();
        let home = self.home.clone();
        Ok(spawn_blocking(move || {
            let folder = real(&folder);
            let home = home.as_deref().map(real);
            let managed = match listed {
                Some(listed) => holding(&listed, &folder),
                None => marked(&folder, home.as_deref()),
            };
            (folder, managed)
        })
        .await?)
    }

    async fn decide(&self, folder: &Path, listed: Option<Vec<SyncthingFolder>>) -> Option<Managed> {
        let Ok((folder, managed)) = self.find_managed(folder, listed).await else {
            return None;
        };
        spawn_blocking(move || {
            if let Some(managed) = &managed
                && let Err(e) = protect_checkout(&managed.root)
            {
                log::warn!("Syncthing ignore rules could not be updated: {e:#}");
            }
            // An unreadable ignore file leaves ownership with Syncthing.
            managed.filter(|managed| {
                !stignore::project_ignored(&folder, &managed.root).unwrap_or(false)
            })
        })
        .await
        .ok()
        .flatten()
    }
}

/// These rules go first because Syncthing uses the first matching rule.
const LOCAL_GIT: &str =
    "// Beep: Git metadata and worktrees stay on this machine.\n.git\n.worktrees\n";

fn protect_checkout(root: &Path) -> Result<()> {
    let text = read_ignores(root)?;

    if text.starts_with(LOCAL_GIT) {
        return Ok(());
    }

    write_ignores(root, &format!("{LOCAL_GIT}{text}"))
}

/// The share's ignore rules; empty when it has none.
fn read_ignores(root: &Path) -> Result<String> {
    match fs::read_to_string(root.join(STIGNORE)) {
        Ok(text) => Ok(text.trim_start_matches('\u{feff}').to_owned()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).context("reading Syncthing ignore rules"),
    }
}

/// Replaces the share's ignore rules in one step, keeping the file's permissions.
fn write_ignores(root: &Path, text: &str) -> Result<()> {
    let path = root.join(STIGNORE);
    let mut temp = tempfile::NamedTempFile::new_in(root)?;

    if let Ok(meta) = fs::metadata(&path) {
        temp.as_file().set_permissions(meta.permissions())?;
    }

    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(&path)
        .context("saving Syncthing ignore rules")?;
    Ok(())
}

/// The innermost of `listed` that is `folder` or holds it.
fn holding(listed: &[SyncthingFolder], folder: &Path) -> Option<Managed> {
    listed
        .iter()
        .filter(|synced| folder.starts_with(Path::new(&synced.path)))
        .max_by_key(|synced| Path::new(&synced.path).components().count())
        .map(|synced| Managed {
            id: Some(synced.id.clone()),
            label: synced.name().to_owned(),
            root: PathBuf::from(&synced.path),
        })
}

/// The nearest folder at or above `folder`, up to `home`, that holds a marker.
fn marked(folder: &Path, home: Option<&Path>) -> Option<Managed> {
    let dir = *marked_roots(folder, home).first()?;
    let label = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.to_string_lossy().into_owned());

    Some(Managed {
        id: None,
        label,
        root: dir.to_owned(),
    })
}

/// Every folder at or above `folder`, up to `home`, that holds a marker, nearest first.
fn marked_roots<'a>(folder: &'a Path, home: Option<&Path>) -> Vec<&'a Path> {
    let below_home = home
        .and_then(|home| folder.ancestors().position(|dir| dir == home))
        .map_or(usize::MAX, |at| at + 1);

    folder
        .ancestors()
        .take(below_home)
        .filter(|dir| dir.join(MARKER).exists())
        .collect()
}

#[cfg(test)]
#[path = "../../tests/files_syncthing.rs"]
mod tests;
