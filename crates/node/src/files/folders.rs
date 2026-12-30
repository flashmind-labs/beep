//! `files/1` (see `beep_proto::node::files`): resolves paths within the
//! folders shared in `node.toml`, and answers `Request::Roots` through
//! `Folders::answer`.

use crate::{
    fs::paths,
    protocol::{Protocol, Session},
};
use anyhow::{Context, Result, bail};
use beep_proto::node::{
    LinkRx, LinkTx,
    files::{PROTOCOL, Reply, Request},
};
use std::{
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// The shared folders, resolved.
#[derive(Debug, Clone, Default)]
pub struct Folders {
    roots: Arc<Vec<PathBuf>>,
}

impl Folders {
    /// Resolves `folders`; one that does not exist is left out with a warning.
    pub fn new(folders: &[PathBuf]) -> Self {
        let roots = folders
            .iter()
            .filter_map(|folder| match paths::canonicalize(folder) {
                Ok(root) if root.is_dir() => Some(root),
                Ok(_) => {
                    log::warn!("not sharing {}: not a folder", folder.display());
                    None
                }
                Err(e) => {
                    log::warn!("not sharing {}: {e}", folder.display());
                    None
                }
            })
            .collect();
        Self {
            roots: Arc::new(roots),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// The shared folder `resolved`, a path `resolve` gave, lies in.
    pub(crate) fn root_of(&self, resolved: &Path) -> Option<&Path> {
        self.roots
            .iter()
            .map(PathBuf::as_path)
            .find(|root| resolved.starts_with(root))
    }

    /// The first shared folder, which relative paths start in.
    pub fn first(&self) -> Option<&Path> {
        self.roots.first().map(PathBuf::as_path)
    }

    /// The whole disk, with relative paths starting in the first shared
    /// folder, else the home folder. Only for `send_files`: its caller, on
    /// this machine or one it lends compute to, may run any command here
    /// anyway. `files/1` keeps to the shared folders.
    pub(crate) fn everywhere(&self) -> Self {
        let start = self.first().map(Path::to_path_buf).or_else(dirs::home_dir);
        let disks: Vec<PathBuf> = if cfg!(windows) {
            ('A'..='Z')
                .map(|drive| PathBuf::from(format!("{drive}:\\")))
                .filter(|disk| disk.is_dir())
                .collect()
        } else {
            vec![PathBuf::from("/")]
        };
        let roots: Vec<PathBuf> = start.into_iter().chain(disks).collect();
        Self::new(&roots)
    }

    /// `path` with its symlinks resolved, when it lies in a shared folder.
    /// For a path that does not exist yet, its folder must. Resolving
    /// before the check keeps `..` and links from leading out of a shared
    /// folder; a write never follows a link in its last part.
    pub(crate) fn resolve(&self, path: &str) -> Result<PathBuf> {
        let Some(first) = self.roots.first() else {
            bail!("this node shares no folders");
        };
        let path = Path::new(path);
        let path = if path.is_absolute() {
            path.to_owned()
        } else {
            first.join(path)
        };
        let resolved = match paths::canonicalize(&path) {
            Ok(resolved) => resolved,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let name = match path.components().next_back() {
                    Some(Component::Normal(name)) => name,
                    _ => bail!("{} does not exist", path.display()),
                };
                let parent = path.parent().context("a path needs a folder")?;
                let parent = paths::canonicalize(parent)
                    .with_context(|| format!("{} does not exist", parent.display()))?;
                parent.join(name)
            }
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };

        if !self.roots.iter().any(|root| resolved.starts_with(root)) {
            bail!("{} is outside the shared folders", path.display());
        }

        Ok(resolved)
    }

    /// Answers one request; failures become `Reply::Error`.
    pub fn answer(&self, request: Request) -> Reply {
        match request {
            Request::Roots {} => Reply::Roots {
                roots: self.roots.iter().map(|root| shown(root)).collect(),
            },
            other => Reply::Error {
                message: format!("this node cannot do {other:?} yet"),
            },
        }
    }
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Protocol for Folders {
    fn name(&self) -> &str {
        PROTOCOL
    }

    fn serve(&self, tx: LinkTx, rx: LinkRx) -> Session {
        Box::pin(serve(tx, rx, self.clone()))
    }
}

/// Serves one `files/1` stream until the caller closes it.
async fn serve(mut tx: LinkTx, mut rx: LinkRx, folders: Folders) -> Result<()> {
    while let Some(request) = rx.recv::<Request>().await? {
        let reply = folders.answer(request);
        tx.send(&reply).await?;
    }

    Ok(())
}

#[cfg(all(test, unix))]
#[path = "../tests/files_folders.rs"]
mod tests;
