//! Moving a session between machines: what a harness stores for a session
//! once its folder changed (pure functions over a transcript's bytes), and
//! reading a transcript from the machine that ran it (`beep-sessions/1`).

mod alpn;
mod dial;
mod files;
mod follow;
mod json;
mod progress;
mod read;
mod resume;
mod saved;
mod source;
mod store;
mod target;
mod worktree;

#[cfg(test)]
use store::{self as harness, Harness};
use store::{self as folder, claude};

#[cfg(all(test, unix))]
#[path = "../../tests/agents_moving_move_tests.rs"]
mod move_tests;
#[cfg(test)]
#[path = "../../tests/agents_moving_read_tests.rs"]
mod read_tests;
#[cfg(test)]
#[path = "../../tests/agents_moving.rs"]
mod tests;

pub(crate) use crate::agents::projects::project_folder;
pub use alpn::SessionsAlpn;
pub(crate) use follow::follow;
pub(crate) use progress::Moves;
pub use read::ALPN as SESSIONS_ALPN;

use crate::agents::{catalog::Catalog, family::Family, running::Starter, usage::Usage};
use anyhow::{Context, Result};
use beep_proto::SessionId;
use iroh::Endpoint;
use saved::Folder;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use store::StoreRoots;

/// What the moves of this node share.
struct Env {
    moves: Arc<Moves>,
    starter: Arc<Starter>,
    family: Arc<Family>,
    usage: Arc<Usage>,
    catalog: Arc<Catalog>,
    mesh: beep_mesh::Mesh,
    endpoint: Endpoint,
    state: Folder,
    roots: StoreRoots,
    /// This machine's home folder, which holds its chats.
    home: PathBuf,
}

/// Copies Claude session `id`'s transcript, kept for the folder `old`, to
/// where Claude Code looks for it in `new`, with the folders in it
/// rewritten: Claude Code finds a session by the folder it runs in. Nothing
/// when there is none, or one is there already. Blocks on the file system.
pub(crate) fn rehome_claude(id: &SessionId, old: &Path, new: &Path) -> Result<()> {
    let projects = crate::logs::claude_dir::config_dir()
        .context("this machine has no home folder")?
        .join("projects");
    let kept_for = |folder: &Path| {
        projects
            .join(crate::logs::claude_dir::slug(folder))
            .join(format!("{id}.jsonl"))
    };
    let from = kept_for(old);

    if !from.is_file() || kept_for(new).exists() {
        return Ok(());
    }

    let folders = folder::Folders {
        old: old.to_owned(),
        new: new.to_owned(),
    };
    let stored = claude::rewrite(&std::fs::read(&from)?, id, &folders);
    store::write(&projects.join(&stored.path), &stored)
}
