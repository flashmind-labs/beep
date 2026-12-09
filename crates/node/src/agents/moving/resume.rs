//! A session here from a transcript that came from another machine: writes
//! it into the harness's store for the folder it works in here, marks its
//! bytes as counted (the machine that ran it counted them), and starts it
//! through its agent, or keeps it ended when it came ended.

use super::{
    Env,
    store::{self, Folders, Harness, agy, rewrite},
};
use crate::agents::{AgentKind, Begin, SavedSession};
use crate::logs::found::Agent;
use anyhow::{Context, Result};
use beep_proto::SessionId;
use beep_proto::{ModelId, node::agent::ParentLink};
use iroh::EndpointId;
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};
use tokio::task::spawn_blocking;

/// A session to run here.
pub(super) struct Arrival<'a> {
    pub(super) id: &'a SessionId,
    pub(super) mode: Option<String>,
    /// The model it ran on.
    pub(super) model: Option<ModelId>,
    /// The linked worktrees it created that moved with it, as they are here.
    pub(super) worktrees: Vec<String>,
    /// The machine that ran it.
    pub(super) from: EndpointId,
    /// What the source saved of it; `None` from a source from before saved
    /// sessions.
    pub(super) saved: Option<SavedSession>,
    /// A session of a chat, which moves whole: a thread stays its chat's.
    pub(super) chat: bool,
}

/// Writes `copy` (a transcript the other machine named `file_name`) into the
/// store for the folder `folders.new`.
pub(super) async fn store(
    env: &Env,
    id: &SessionId,
    kind: &AgentKind,
    folders: &Folders,
    file_name: String,
    copy: PathBuf,
) -> Result<()> {
    // Refused before a file is written: a full node would otherwise set the
    // session's transcript aside and then fail to start it.
    let agent = kind.name.parse::<Agent>().ok();
    let harness = agent
        .and_then(|agent| Harness::try_from(agent).ok())
        .with_context(|| format!("{} sessions cannot move yet", kind.name))?;
    let path = if harness == Harness::Agy {
        let (db, folders) = (env.roots.agy.join(format!("{id}.db")), folders.clone());
        let at = db.clone();
        spawn_blocking(move || agy::arrive(&copy, &at, &folders)).await??;
        db
    } else {
        let stored = {
            let (id, folders) = (id.to_owned(), folders.clone());
            spawn_blocking(move || -> Result<_> {
                let bytes = std::fs::read(&copy)?;
                // A copy cut off mid-line (a pull that was interrupted) ends at
                // its last whole line.
                let whole = bytes
                    .iter()
                    .rposition(|b| *b == b'\n')
                    .map_or(0, |at| at + 1);
                Ok(rewrite(harness, &bytes[..whole], &id, &file_name, &folders))
            })
            .await??
        };
        let path = env.roots.path(harness, &stored);
        let at = path.clone();
        spawn_blocking(move || store::write(&at, &stored)).await??;
        path
    };

    if let Some(agent) = agent {
        let (usage, id) = (env.usage.clone(), id.to_owned());
        spawn_blocking(move || usage.spend.mark_counted(agent, &id, &path))
            .await?
            .context("marking the copied usage as counted")?;
    }

    Ok(())
}

/// Starts the session `arrival`, whose transcript is in the store, in
/// `folders.new`.
pub(super) async fn resume(
    env: &Env,
    arrival: &Arrival<'_>,
    kind: &AgentKind,
    folders: &Folders,
) -> Result<()> {
    let cwd = folders.new.to_string_lossy().into_owned();
    let from = env.mesh.name_of(arrival.from);
    let here = env.mesh.name_of(env.mesh.me());
    let note = format!("Moved here from {from}");
    let now = if arrival.chat {
        "its folder, with what it held, is now"
    } else {
        "the same checkout is now"
    };
    let brief = format!(
        "This session moved from another machine, {from}, and now runs on {here}. Paths in the conversation so far name its old folder, {}; {now} {}.",
        folders.old.display(),
        folders.new.display()
    );
    let begin = arrival.begin(note, brief, env.mesh.me());
    let follows = begin
        .parent
        .as_ref()
        .and_then(|rosters| env.family.parent_live_of(rosters));
    let session = env
        .starter
        .start(kind, Some(&cwd), Begin { follows, ..begin })
        .await?;
    env.family.join_family(&session);
    Ok(())
}

/// What a session that came ended is kept as here: as the source saved it,
/// in `folder`, with a thread's link to its chat pointing here.
pub(super) fn kept_here(
    arrival: &Arrival<'_>,
    folder: &Path,
    me: EndpointId,
) -> Option<SavedSession> {
    let mut saved = arrival.saved.clone()?;
    saved.info.cwd = folder.to_string_lossy().into_owned();
    saved.info.parent = arrival.parent(me);
    Some(saved)
}

impl Arrival<'_> {
    /// How the session begins here: as the source saved it, with its title,
    /// model, thinking level, persona and whether it is the assistant, and with the
    /// move record's model and mode from a source from before saved sessions.
    pub(super) fn begin(&self, note: String, brief: String, me: EndpointId) -> Begin {
        let mut begin = self
            .saved
            .clone()
            .unwrap_or_default()
            .begin(self.id.clone());
        begin.parent = self.parent(me);
        begin.mode = begin.mode.or_else(|| self.mode.clone());
        begin.model = begin.model.or_else(|| self.model.clone());
        begin.worktrees = self.worktrees.clone();
        // The start plan's worktree is the moved one of the same name, if
        // it moved; the branch stays either way.
        if let Some(tree) = &mut begin.start_tree {
            tree.folder = tree.folder.take().and_then(|folder| {
                let name = Path::new(&folder).file_name()?.to_owned();

                self.worktrees
                    .iter()
                    .find(|moved| Path::new(moved).file_name() == Some(&name))
                    .cloned()
            });
        }
        begin.account = None;
        begin.issue = None;
        begin.note = Some(note);
        begin.brief = Some(Cow::Owned(brief));
        begin
    }

    /// Who started it, for a thread of a chat: its parent as the source
    /// saved it, on this machine `me` when it ran on the source, since the
    /// chat moves whole. `None` for any other session, which leaves the one
    /// that started it behind.
    fn parent(&self, me: EndpointId) -> Option<ParentLink> {
        let link = self
            .saved
            .as_ref()?
            .info
            .parent
            .clone()
            .filter(|_| self.chat)?;
        let here = |machine: Option<EndpointId>| machine.filter(|at| *at != self.from).or(Some(me));
        Some(ParentLink {
            machine: here(link.machine),
            root_machine: here(link.root_machine),
            key: link.session.clone(),
            ..link
        })
    }
}
