//! The companion the assistants' tools run through: a device of the mesh of its own, so a
//! node holds it to a companion's limits. One task owns it, and the others ask it. It ends
//! every grant when the mesh it was given in is gone, or the companion was taken out of it.

use super::store::Grants;
use anyhow::{Context, Result};
use beep_app::{App, fleet::Fleet};
use beep_mesh::Mesh;
use beep_sdk::{Companion, Tools};
use iroh::EndpointId;
use iroh_tickets::Ticket;
use std::{
    fs, future,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::timeout,
};
use tokio_util::{
    sync::CancellationToken,
    task::{TaskTracker, task_tracker::TaskTrackerToken},
};

/// The name the companion has in the mesh.
const NAME: &str = "Assistants";
/// The file in its folder that keeps its mesh and its id, a line each.
const KEPT: &str = "kept";
/// The file beside its folder that keeps the id of every companion that may be in a mesh, a
/// line each. `reset-login` and `restored` remove the folder, and cannot reach the mesh.
const MADE: &str = "assistants-companions";
const TICKET_LIFE: Duration = Duration::from_secs(60);
const JOIN_WITHIN: Duration = Duration::from_secs(30);
/// How long a new connection waits to see a machine online.
const ONLINE_WITHIN: Duration = Duration::from_secs(5);
/// How long the running calls have to let go of the tools before it closes.
const CLOSE_WITHIN: Duration = Duration::from_secs(5);
/// A wait of a transport is 50 s: an answer comes before it.
const ASK_WITHIN: Duration = Duration::from_secs(45);

/// The tools for one call. The companion closes once every one is dropped.
pub(super) struct Lease {
    /// Before `_held`, so it is dropped first.
    pub tools: Tools,
    /// Cancelled when the companion is about to close: the call ends then.
    pub closing: CancellationToken,
    _held: TaskTrackerToken,
}

enum Ask {
    /// Why there are no tools says what to do next.
    Lend(oneshot::Sender<Result<Lease, String>>),
    Pair,
    /// A join of another mesh: `ready` once the companion is out of the way, and nothing
    /// else happens until `joined`.
    Join {
        ready: oneshot::Sender<()>,
        joined: oneshot::Receiver<oneshot::Sender<()>>,
    },
    Forget(oneshot::Sender<Result<()>>),
}

/// How the others ask the companion's owner, cheap to clone.
#[derive(Clone)]
pub(crate) struct CompanionHandle(mpsc::UnboundedSender<Ask>);

/// A join that runs. Dropped or `done`, the owner goes on.
pub(crate) struct Joining(oneshot::Sender<oneshot::Sender<()>>);

impl Joining {
    /// Waits until the grants of the mesh the server left are ended.
    pub(crate) async fn done(self) {
        let (ack, checked) = oneshot::channel();
        if self.0.send(ack).is_ok() {
            // An owner that is gone ends nothing.
            let _ = checked.await;
        }
    }
}

impl CompanionHandle {
    /// Starts the owner of the companion kept in `dir`.
    pub(crate) fn start(app: App, dir: PathBuf, grants: Grants) -> Self {
        let (sender, asks) = mpsc::unbounded_channel();
        let owner = Owner {
            app,
            dir,
            grants,
            paired: None,
            opened: false,
        };
        tokio::spawn(owner.run(asks));

        Self(sender)
    }

    /// The tools, pairing the companion first when there is none.
    pub(super) async fn lend(&self) -> Result<Lease, String> {
        let (reply, lent) = oneshot::channel();
        // A send that fails drops `reply`, which the wait reports.
        let _ = self.0.send(Ask::Lend(reply));

        match timeout(ASK_WITHIN, lent).await {
            Ok(Ok(lent)) => lent,
            Ok(Err(_)) => Err("Beep web is stopping. Call again in a moment.".into()),
            Err(_) => {
                Err("Beep web is still connecting to its mesh. Call again in a moment.".into())
            }
        }
    }

    /// Pairs the companion, at an approval, so the first call finds it.
    pub(super) fn pair(&self) {
        // With no owner the first call says so.
        let _ = self.0.send(Ask::Pair);
    }

    /// Takes the companion out of the way of a join.
    pub(crate) async fn before_join(&self) -> Joining {
        let (ready, is_ready) = oneshot::channel();
        let (done, joined) = oneshot::channel();
        let _ = self.0.send(Ask::Join { ready, joined });
        // An owner that is gone holds nothing in the way.
        let _ = is_ready.await;

        Joining(done)
    }

    /// Takes the companion out of the mesh and removes its folder, for `reset-login`.
    pub(crate) async fn forget(&self) -> Result<()> {
        let (reply, forgotten) = oneshot::channel();
        let _ = self.0.send(Ask::Forget(reply));

        forgotten
            .await
            .context("the owner of the companion is gone")?
    }
}

struct Paired {
    companion: Companion,
    tools: Tools,
    closing: CancellationToken,
    lent: TaskTracker,
}

impl Paired {
    fn new(companion: Companion) -> Self {
        Self {
            tools: Tools::new(companion.clone()),
            companion,
            closing: CancellationToken::new(),
            lent: TaskTracker::new(),
        }
    }

    fn lend(&self) -> Lease {
        Lease {
            tools: self.tools.clone(),
            closing: self.closing.clone(),
            _held: self.lent.token(),
        }
    }

    /// Ends the running calls, then closes.
    async fn close(self) {
        self.closing.cancel();
        self.lent.close();
        if timeout(CLOSE_WITHIN, self.lent.wait()).await.is_err() {
            log::warn!("a call still holds the tools of the assistants");
        }
        drop(self.tools);
        if let Err(e) = self.companion.close().await {
            log::warn!("closing the companion of the assistants: {e}");
        }
    }
}

/// Resolves at the next change; never, once there is nothing more to hear.
async fn changed<T>(heard: &mut Option<watch::Receiver<T>>) {
    if let Some(receiver) = heard
        && receiver.changed().await.is_ok()
    {
        return;
    }
    future::pending::<()>().await;
}

/// `removed`, where what is not there is removed too.
fn gone(removed: std::io::Result<()>, dir: &Path) -> Result<()> {
    match removed {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing the companion in {}", dir.display()))
        }
        _ => Ok(()),
    }
}

/// The mesh and the id of the companion in `dir`.
fn kept(dir: &Path) -> Option<(String, EndpointId)> {
    let kept = fs::read_to_string(dir.join(KEPT)).ok()?;
    let (mesh, id) = kept.split_once('\n')?;

    Some((mesh.to_owned(), id.trim().parse().ok()?))
}

/// The ids of the companions kept beside `dir`.
fn made(dir: &Path) -> Vec<EndpointId> {
    fs::read_to_string(dir.with_file_name(MADE))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.parse().ok())
        .collect()
}

/// Keeps `ids` as the companions beside `dir`, whole or not at all.
fn keep_made(dir: &Path, ids: &[EndpointId]) -> Result<()> {
    let file = dir.with_file_name(MADE);
    let next = file.with_extension("next");
    let lines: String = ids.iter().map(|id| format!("{id}\n")).collect();
    fs::write(&next, lines)
        .and_then(|()| fs::rename(&next, &file))
        .context("keeping the ids of the companions")
}

struct Owner {
    app: App,
    dir: PathBuf,
    grants: Grants,
    paired: Option<Paired>,
    /// The kept companion was opened at a start, or that failed once.
    opened: bool,
}

impl Owner {
    async fn run(mut self, mut asks: mpsc::UnboundedReceiver<Ask>) {
        let mut moves = self
            .app
            .try_state::<Arc<Fleet>>()
            .map(|fleet| fleet.mesh_moves());

        loop {
            // Watched before the check, so no change falls between them. The mesh itself is
            // not kept: a join closes it.
            let mut updates = self.mesh().map(|mesh| mesh.updates());
            self.check().await;
            let ask = tokio::select! {
                ask = asks.recv() => match ask {
                    Some(ask) => ask,
                    None => return,
                },
                () = changed(&mut updates) => continue,
                () = changed(&mut moves) => continue,
            };
            self.answer(ask).await;
        }
    }

    fn mesh(&self) -> Option<Mesh> {
        self.app.try_state::<Arc<Fleet>>()?.mesh()
    }

    /// Ends every grant when what it was given for is gone, and opens the companion of a
    /// server that just started.
    async fn check(&mut self) {
        let Some(mesh) = self.mesh() else {
            return;
        };
        let grants = match self.grants.meshes().await {
            Ok(grants) => grants,
            Err(e) => {
                log::error!("reading the assistants: {e:#}");
                return;
            }
        };
        let kept = kept(&self.dir);
        let current = mesh.id().to_string();
        let gone = if mesh.is_removed(mesh.me()) {
            Some("this server was removed from its mesh")
        } else if grants.iter().any(|of| *of != current)
            || kept.as_ref().is_some_and(|(of, _)| *of != current)
        {
            Some("this server is in another mesh")
        } else if kept.as_ref().is_some_and(|(_, id)| mesh.is_removed(*id)) {
            Some("the Assistants device was removed from the mesh")
        } else {
            None
        };
        drop(mesh);

        if let Some(why) = gone {
            if grants.is_empty() && !self.dir.exists() {
                return;
            }
            if let Err(e) = self.grants.revoke_all().await {
                log::error!("revoking the assistants: {e:#}");
            }
            if let Err(e) = self.unpair().await {
                log::error!("removing the companion of the assistants: {e:#}");
            }
            log::info!("{why}: every assistant is revoked");
            return;
        }
        self.sweep().await;
        if !self.opened && kept.is_some() && !grants.is_empty() {
            self.opened = true;
            if let Err(e) = self.pair().await {
                log::warn!("opening the companion of the assistants: {e}");
            }
        }
    }

    async fn answer(&mut self, ask: Ask) {
        match ask {
            Ask::Lend(reply) => {
                // A call that waited here may have lost its grant since.
                let lent = match self.grants.meshes().await {
                    Ok(grants) if grants.is_empty() => Err("This assistant is revoked. Connect \
                        this server again and have its owner allow it."
                        .into()),
                    Ok(_) => self.pair().await.map(Paired::lend),
                    Err(e) => {
                        log::error!("reading the assistants: {e:#}");
                        Err(
                            "Beep web cannot read its assistants. Call again; if it fails \
                            again, ask the owner to read the log of beep-web."
                                .into(),
                        )
                    }
                };
                // A call that gave up hears nothing.
                let _ = reply.send(lent);
            }
            Ask::Pair => {
                if let Err(e) = self.pair().await {
                    log::warn!("pairing the companion of the assistants: {e}");
                }
            }
            Ask::Join { ready, joined } => {
                if self.in_the_way()
                    && let Err(e) = self.unpair().await
                {
                    log::warn!("removing the companion of the assistants: {e:#}");
                }
                let _ = ready.send(());
                if let Ok(ack) = joined.await {
                    self.check().await;
                    let _ = ack.send(());
                }
            }
            Ask::Forget(reply) => {
                let _ = reply.send(self.unpair().await);
            }
        }
    }

    /// Whether the companion is all that keeps this server from joining another mesh.
    fn in_the_way(&self) -> bool {
        let Some((_, id)) = kept(&self.dir) else {
            return false;
        };

        self.mesh().is_some_and(|mesh| {
            let me = mesh.me();
            mesh.devices()
                .iter()
                .all(|status| status.device.id == me || status.device.id == id)
        })
    }

    /// The paired companion, opened or joined when there is none.
    async fn pair(&mut self) -> Result<&Paired, String> {
        let companion = match self.paired.take() {
            Some(paired) => return Ok(self.paired.insert(paired)),
            None if kept(&self.dir).is_some() => Companion::open(&self.dir).await.map_err(|e| {
                log::warn!("opening the companion of the assistants: {e}");
                "Beep web cannot open its connection to the mesh. Call again; if it fails \
                     again, ask the owner to read the log of beep-web."
                    .to_owned()
            })?,
            None => self.join().await.map_err(|e| {
                log::warn!("pairing the companion of the assistants: {e:#}");
                "Beep web could not connect to its mesh. Call again in a few seconds; if it \
                 fails again, ask the owner to read the log of beep-web."
                    .to_owned()
            })?,
        };
        if !companion.wait_online(ONLINE_WITHIN).await {
            log::debug!("no machine is online for the assistants yet");
        }

        Ok(self.paired.insert(Paired::new(companion)))
    }

    /// Joins the mesh as a companion, with a ticket of this server's own.
    async fn join(&mut self) -> Result<Companion> {
        // What a join that failed left behind.
        self.unpair().await?;
        let mesh = self
            .mesh()
            .filter(|mesh| mesh.is_member(mesh.me()))
            .context("this server is in no mesh")?;
        // Its id is on disk before a ticket can make it a device of the mesh.
        let id = Companion::identity(&self.dir)?;
        let mut ids = made(&self.dir);
        ids.push(id);
        keep_made(&self.dir, &ids)?;
        let current = mesh.id().to_string();
        let ticket = mesh.invite_companion(TICKET_LIFE).await?.encode_string();
        drop(mesh);
        let companion = timeout(JOIN_WITHIN, Companion::join(&self.dir, &ticket, NAME))
            .await
            .context("the mesh did not answer in time")??;
        fs::write(
            self.dir.join(KEPT),
            format!("{current}\n{}", companion.me()),
        )
        .context("keeping the companion's id")?;

        Ok(companion)
    }

    /// Closes the companion, removes its folder and takes it out of the mesh.
    async fn unpair(&mut self) -> Result<()> {
        if let Some(paired) = self.paired.take() {
            paired.close().await;
        }

        // First, so a folder that cannot be deleted does not make the companion look in use.
        let forgotten = gone(fs::remove_file(self.dir.join(KEPT)), &self.dir);
        let removed = gone(fs::remove_dir_all(&self.dir), &self.dir);
        self.sweep().await;

        forgotten.and(removed)
    }

    /// Takes every companion but the one in use out of the mesh. An id is forgotten only once
    /// its device is out; one of another mesh, or of a join still to come, stays.
    async fn sweep(&self) {
        let mut ids = made(&self.dir);
        if ids.is_empty() {
            return;
        }
        let Some(mesh) = self.mesh().filter(|mesh| mesh.is_member(mesh.me())) else {
            return;
        };
        let used = kept(&self.dir).map(|(_, id)| id);
        let before = ids.len();
        for id in ids.clone() {
            if Some(id) == used {
                continue;
            }
            if !mesh.is_removed(id) {
                if !mesh.is_member(id) {
                    continue;
                }
                if let Err(e) = mesh.remove(id).await {
                    log::warn!("taking an Assistants device out of the mesh: {e}");
                    continue;
                }
            }
            ids.retain(|other| *other != id);
        }

        if ids.len() < before
            && let Err(e) = keep_made(&self.dir, &ids)
        {
            log::warn!("{e:#}");
        }
    }
}
