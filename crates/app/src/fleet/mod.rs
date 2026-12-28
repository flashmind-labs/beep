//! The mesh and its machines, with a local node on the desktop.
//! A hosted call to this Mac stays in process; other calls use the mesh.
//!
//! The mesh opens, or is made on first launch with this Mac as its first
//! device, off the main thread. Nothing the first paint needs waits on it.

pub mod agents;
pub(crate) mod alerts;
pub mod asked;
#[cfg(desktop)]
mod carry;
mod copies;
pub mod events;
pub(crate) mod files;
pub(crate) mod jobs;
#[cfg(desktop)]
mod mesh;
pub(crate) mod node_actor;
pub mod outbox;
pub(crate) mod phone;
pub(crate) mod projections;
pub mod projects;
pub mod session_lists;
pub mod session_mirror;
mod status;
pub(crate) mod terminal_rows;
pub(crate) mod tool_updates;
pub mod view_signal;
pub mod work_copy;

use crate::{
    State,
    disk::lock,
    error::{DesktopError, Result},
};
use beep_fleet::MeshState;
use beep_mesh::{
    DEFAULT_TICKET_TTL, DeviceKind, DeviceStatus, InUse, Invitation, JoinTicket, Mesh, PeerClient,
    machine::releases::ToolReleases,
};
#[cfg(desktop)]
use beep_node::files::Folders;
#[cfg(desktop)]
use beep_node::{link::Bound, link::peers::Peers};
use beep_proto::{node::agent::UPLOAD_ALPN, watched};
use copies::Copies;
pub use files::{read as read_file, shell_on, tree as list_tree, work_diff as read_diff};
use iroh::{
    Endpoint, EndpointId, SecretKey,
    protocol::{AcceptError, DynProtocolHandler, ProtocolHandler, Router, RouterBuilder},
};
#[cfg(desktop)]
use mesh::Serving;
pub use session_mirror::SessionParent;
pub use status::{ClockOff, Status};
#[cfg(mobile)]
use std::time::SystemTime;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
#[cfg(desktop)]
use tokio::task::spawn_blocking;
use tokio::{sync::watch, time::timeout};

pub type AsyncMutex<T> = tokio::sync::Mutex<T>;

/// The machines of the mesh, as a command takes them.
pub type Machines = State<Arc<Fleet>>;

/// How long a phone app may stay in the background before its links are
/// dialed again when it comes back. iOS suspends an app a few seconds after
/// it leaves the screen.
#[cfg(mobile)]
const AWAY: Duration = Duration::from_secs(10);

/// How long a join waits for the last handles to the old mesh to drop: calls
/// that were running when it began.
#[cfg(not(test))]
const CLOSE_WAIT: Duration = Duration::from_secs(5);
#[cfg(test)]
const CLOSE_WAIT: Duration = Duration::from_millis(300);

/// The longest a read of this computer's name is waited for.
#[cfg(desktop)]
const NAME_LIMIT: Duration = Duration::from_secs(2);

/// The longest name a machine can be given, in characters.
const MAX_MACHINE_NAME: usize = 64;

/// What a join answers to a ticket that makes this device a node.
#[cfg(desktop)]
const NODE_TICKET: &str = "That ticket is for a node or a companion, and it is used now. \
    On your desktop, open Add a machine, choose Desktop and use the new ticket.";

/// Whether `mesh` holds `device` as a desktop.
#[cfg(desktop)]
fn is_desktop(mesh: &Mesh, device: EndpointId) -> bool {
    mesh.devices()
        .iter()
        .any(|status| status.device.id == device && status.device.kind == DeviceKind::Desktop)
}

/// Whether `mesh` holds `device` as a node.
#[cfg(desktop)]
fn is_node(mesh: &Mesh, device: EndpointId) -> bool {
    mesh.is_member(device) && !is_desktop(mesh, device)
}

/// Closes `mesh` once the other handles are gone, waiting at most `wait`
/// for them. Handed back, still running, when one stays.
async fn close_within(mesh: Mesh, wait: Duration) -> Result<(), InUse> {
    let _ = timeout(wait, mesh.released()).await;

    mesh.close().await
}

/// The mesh's own updates, from the mesh open now.
fn members(opened: &mut watch::Receiver<MeshState>) -> Option<watch::Receiver<u64>> {
    let mesh = watched::read_and_update(opened, |opened| match opened {
        MeshState::Open(mesh) => Some(mesh.clone()),
        _ => None,
    });

    mesh.map(|mesh| mesh.updates())
}

/// Follows the mesh opening or being replaced, its devices, state and who
/// is online, and the machines' reports where they change the machine list.
pub struct Changes {
    opened: watch::Receiver<MeshState>,
    members: Option<watch::Receiver<u64>>,
    status: watch::Receiver<status::Revision>,
    machines: u64,
}

impl Changes {
    /// Waits for the next change; false once the app is closing.
    pub async fn changed(&mut self) -> bool {
        loop {
            tokio::select! {
                changed = self.opened.changed() => {
                    if changed.is_err() {
                        return false;
                    }

                    self.members = members(&mut self.opened);
                    return true;
                }
                changed = async {
                    match &mut self.members {
                        Some(members) => members.changed().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if changed.is_ok() {
                        return true;
                    }

                    // That mesh closed; the next one comes through `opened`.
                    self.members = None;
                }
                changed = self.status.changed() => {
                    if changed.is_err() {
                        return false;
                    }

                    let machines = watched::read_and_update(&mut self.status, |status| status.machines);

                    if machines != self.machines {
                        self.machines = machines;
                        return true;
                    }
                }
            }
        }
    }
}

/// The app's upload blobs, as a router takes them.
#[derive(Debug)]
struct Uploading(Arc<dyn DynProtocolHandler>);

impl ProtocolHandler for Uploading {
    async fn accept(&self, connection: iroh::endpoint::Connection) -> Result<(), AcceptError> {
        self.0.accept(connection).await
    }
}

pub struct Fleet {
    pub me: EndpointId,
    endpoint: Endpoint,
    /// The embedded node's folder, which holds the mesh.
    dir: PathBuf,
    #[cfg(desktop)]
    name: Arc<dyn Fn() -> String + Send + Sync>,
    /// The name read last, for when reading it takes too long.
    #[cfg(desktop)]
    last_name: Mutex<String>,
    /// The embedded node's links. A phone is a mesh observer and runs no node.
    #[cfg(desktop)]
    peers: Peers,
    /// What the user's home shares, for files and sync.
    #[cfg(desktop)]
    folders: Folders,
    /// The mesh and the clients of its machines, which the session reads.
    reach: Arc<beep_fleet::Machines>,
    status: Status,
    #[cfg(desktop)]
    serving: Mutex<Option<Arc<Serving>>>,
    /// A phone's answer to the mesh and join protocols, held while the mesh is in use.
    observing: Mutex<Option<Router>>,
    /// Serves the files this app uploads to the nodes that fetch them.
    uploads: Option<Arc<dyn DynProtocolHandler>>,
    /// Since when the phone app is in the background, by the wall clock, which
    /// also runs while the phone sleeps.
    #[cfg(mobile)]
    away: Mutex<Option<SystemTime>>,
    /// One `join` at a time.
    joining: AsyncMutex<()>,
    /// What is known of this Mac's copies of the machines' project folders.
    copies: Copies,
    /// The newest release of each tool a node installs.
    releases: ToolReleases,
    projections: projections::Projections,
    node_ops: Arc<jobs::NodeOps>,
}

impl Fleet {
    /// The fleet of the node in `dir` that serves `offers`, on `endpoint`.
    /// The offers come from `Offers::bound` with the same endpoint, dir and name.
    /// Does nothing slow: calls to this Mac work at once, and `run` opens
    /// the mesh.
    #[cfg(desktop)]
    pub async fn new(endpoint: Endpoint, dir: &Path, name: &str, offers: Bound) -> Self {
        let me = endpoint.id();
        let peers = Peers::new(offers).await;
        // Sessions that open these wait for the services `run` starts.
        peers.expect(&mesh::LATER);
        // Local file reads need no blob store: served from the first call.
        let folders = mesh::home_folders();

        if !folders.is_empty() {
            peers.offer(Arc::new(folders.clone()));
        }

        let session = beep_node::link::local_session(&peers);
        let reach = Arc::new(beep_fleet::Machines::new(me, Some(session.clone())));
        Self {
            me,
            status: Status::new(reach.clone(), Some(session), dir),
            reach,
            endpoint,
            dir: dir.to_owned(),
            last_name: Mutex::new(name.to_owned()),
            name: {
                let name = name.to_owned();
                Arc::new(move || name.clone())
            },
            peers,
            folders,
            serving: Mutex::default(),
            observing: Mutex::default(),
            uploads: None,
            joining: AsyncMutex::new(()),
            copies: Copies::default(),
            releases: ToolReleases::default(),
            projections: projections::Projections::default(),
            node_ops: Arc::new(jobs::NodeOps::default()),
        }
    }

    /// The fleet of a phone: a mesh observer with no node, no folders and nothing served beyond
    /// the mesh and join protocols. `run` opens the mesh if the phone is paired; `pair` joins one.
    #[cfg(mobile)]
    pub fn observer(endpoint: Endpoint, dir: &Path) -> Self {
        let me = endpoint.id();
        let reach = Arc::new(beep_fleet::Machines::new(me, None));
        Self {
            me,
            status: Status::new(reach.clone(), None, dir),
            reach,
            endpoint,
            dir: dir.to_owned(),
            observing: Mutex::default(),
            uploads: None,
            away: Mutex::default(),
            joining: AsyncMutex::new(()),
            copies: Copies::default(),
            releases: ToolReleases::default(),
            projections: projections::Projections::default(),
            node_ops: Arc::new(jobs::NodeOps::default()),
        }
    }

    /// This fleet, reading the computer's name from `name` whenever it needs it: a computer
    /// renamed while Beep runs joins under its new name.
    #[cfg(desktop)]
    pub fn named_by(mut self, name: Arc<dyn Fn() -> String + Send + Sync>) -> Self {
        self.name = name;
        self
    }

    /// This fleet, serving the blobs of the files the app uploads on its endpoint.
    pub fn with_uploads(mut self, uploads: Arc<dyn DynProtocolHandler>) -> Self {
        self.uploads = Some(uploads);
        self
    }

    /// `router` with the uploads' protocol added, when the app serves any.
    fn accepting_uploads(&self, router: RouterBuilder) -> RouterBuilder {
        match &self.uploads {
            Some(uploads) => router.accept(UPLOAD_ALPN, Uploading(uploads.clone())),
            None => router,
        }
    }

    /// `serve`, then `start_services`. Takes the time it takes and is meant
    /// to run in the background.
    #[cfg(desktop)]
    pub async fn run(&self) {
        self.serve().await;
        self.start_services().await;
    }

    /// Opens the mesh the phone is paired with, if any.
    #[cfg(mobile)]
    pub async fn run(&self) {
        self.open_observer().await;
    }

    /// Answers peers on the endpoint and opens the mesh. Quick: it waits
    /// for no service.
    #[cfg(desktop)]
    async fn serve(&self) {
        let serving = Arc::new(Serving::spawn(
            self.accepting_uploads(beep_mesh::router(&self.endpoint)),
            &self.peers,
        ));
        *lock(&self.serving) = Some(serving);
        self.open().await;
    }

    /// Starts the transfer and sync services, which take longer. Until they
    /// are up, sessions that open their protocols wait.
    #[cfg(desktop)]
    async fn start_services(&self) {
        let serving = lock(&self.serving).clone();
        match serving {
            Some(serving) => {
                serving
                    .start_services(&self.endpoint, &self.dir, &self.peers, self.folders.clone())
                    .await;
            }
            None => self.peers.settle(),
        }
    }

    /// Opens the mesh, or makes it.
    #[cfg(desktop)]
    async fn open(&self) {
        match self.kept_mesh().await {
            Ok(mesh) => {
                // A node cannot write either of these, and a mesh that holds this device
                // as one still opens, for `join` to leave. What was carried waits for a
                // mesh it can be set in.
                if is_desktop(&mesh, self.me) {
                    // Replay first, then clear any observer marker retained by
                    // older desktop builds that did not host a local node.
                    if let Err(e) = carry::replay(&self.dir, &mesh).await {
                        log::warn!("{e}");
                    }
                    if let Err(error) = mesh.set_desktop_hosting(true).await {
                        self.reach.set_opened(MeshState::Failed(error.to_string()));
                        return;
                    }
                }
                self.peers.install(mesh.clone());

                self.status.watch(mesh.clone()).await;
                self.reach.set_opened(MeshState::Open(mesh));
            }
            Err(e) => {
                log::warn!("not in a mesh: {e:#}");
                self.reach.set_opened(MeshState::Failed(e.to_string()));
            }
        }
    }

    /// The mesh on disk, or a new one. A join cut short before it left a node's mesh is
    /// undone first. A device an earlier version left working as a node stays one until the
    /// user joins it; one left with a companion's mesh, which that version could not open,
    /// does not work at all and starts over too.
    #[cfg(desktop)]
    async fn kept_mesh(&self) -> std::result::Result<Mesh, beep_mesh::MeshError> {
        let name = self.name().await;
        let open = || mesh::open_or_create(&self.dir, &self.endpoint, &name);
        let kept = open().await?;

        if !is_node(&kept, self.me) {
            carry::end(&self.dir);
            return Ok(kept);
        }
        let companion = kept.is_observer(self.me) && carry::waits(&self.dir);
        if !carry::cut_short(&self.dir) && !companion {
            return Ok(kept);
        }
        if let Err(InUse(kept)) = close_within(kept, CLOSE_WAIT).await {
            return Ok(kept);
        }
        match Mesh::forget(&self.dir).await {
            // The join is undone. Otherwise the next start tries again.
            Ok(()) => carry::end(&self.dir),
            Err(e) => log::warn!("leaving a node's mesh: {e}"),
        }

        open().await
    }

    /// Joins the mesh `ticket` names, as `name`. A Mac that made its own mesh
    /// on first launch leaves it while it is the mesh's only device, and
    /// brings its settings along: they are signed for the old mesh, so they
    /// are written again in the new one. A Mac with other devices in its
    /// mesh does not leave it, and neither does one whose mesh stays in use
    /// elsewhere in the app past `CLOSE_WAIT`.
    ///
    /// A ticket for a node is refused: this device goes back to a mesh of its own. One
    /// that an earlier version left as a node leaves that mesh only for a ticket that works.
    #[cfg(desktop)]
    pub async fn join(&self, invite: impl Into<Invitation>, name: &str) -> Result<()> {
        let _one = self.joining.lock().await;
        // A removed desktop still needs its saved mesh so the join can replace it.
        let old = self.ready().await.or_else(|error| {
            self.mesh()
                .filter(|mesh| !mesh.is_member(self.me))
                .ok_or(error)
        })?;
        // A node has nothing to carry over: what its mesh holds is another device's. What an
        // earlier version carried and never set still waits, and no mark is made: a join cut
        // short before the swap leaves the node as it was.
        let node = is_node(&old, self.me);
        if !node {
            // A mesh that removed this Mac has nothing to keep.
            if old.is_member(old.me()) && old.devices().len() > 1 {
                return Err(DesktopError::BadRequest(
                    "this computer is in a mesh with other devices".into(),
                ));
            }
            // On disk first, so a crash after the swap still brings them along.
            carry::save(&self.dir, &old.scan(""))?;
            carry::begin(&self.dir)?;
        }
        let joined = self.swap(old, node, invite.into(), name).await;
        // A node's mesh that could not be left keeps the mark: the next start tries again.
        if self.mesh().is_some_and(|mesh| !is_node(&mesh, self.me)) {
            carry::end(&self.dir);
        }
        joined
    }

    /// Trades `old`, this device's own mesh or, when `node`, one that holds it as a node, for
    /// the one `invite` names.
    #[cfg(desktop)]
    async fn swap(&self, old: Mesh, node: bool, invite: Invitation, name: &str) -> Result<()> {
        let peers = &self.peers;
        // What a node had waiting is from before this join, and outlasts its failure.
        let drop_carried = || {
            if !node {
                carry::discard(&self.dir);
            }
        };
        self.detach().await;

        if let Err(in_use) = self.close_or_keep(old).await {
            drop_carried();
            return Err(in_use);
        }

        let endpoint = self.endpoint.clone();
        let joined = if node {
            Mesh::join_replacing_node(&self.dir, endpoint, invite, name).await
        } else {
            Mesh::join_replacing_lone(&self.dir, endpoint, invite, name).await
        };
        let new = match joined {
            Ok(new) => new,
            Err(e) => {
                // Nothing changed on disk: the old mesh opens again.
                drop_carried();
                self.open().await;
                return Err(e.into());
            }
        };
        if !is_desktop(&new, self.me) {
            if let Err(e) = carry::begin(&self.dir) {
                log::warn!("a node's mesh is not marked to be left: {e}");
            }
            self.start_over(new).await?;
            return Err(DesktopError::BadRequest(NODE_TICKET.into()));
        }
        let carried = carry::replay(&self.dir, &new).await;
        if let Err(error) = new.set_desktop_hosting(true).await {
            self.reach.set_opened(MeshState::Failed(error.to_string()));
            return Err(error.into());
        }
        peers.install(new.clone());
        self.status.watch(new.clone()).await;
        self.reach.set_opened(MeshState::Open(new));
        carried
    }

    /// Lets go of the open mesh, so it can close.
    #[cfg(desktop)]
    async fn detach(&self) {
        self.peers.leave().await;
        self.reach.set_opened(MeshState::Opening);
        // The status follows and the alert follows (which let go on seeing the
        // mesh close) stop holding it; calls still running get `CLOSE_WAIT`.
        self.status.stop().await;
    }

    /// Closes `mesh`, which `detach` let go of. One still in use elsewhere goes back, so
    /// that what asked for this can be tried again.
    #[cfg(desktop)]
    async fn close_or_keep(&self, mesh: Mesh) -> Result<()> {
        let Err(in_use) = close_within(mesh, CLOSE_WAIT).await else {
            return Ok(());
        };
        let message = in_use.to_string();
        let InUse(mesh) = in_use;
        self.peers.install(mesh.clone());
        self.status.watch(mesh.clone()).await;
        self.reach.set_opened(MeshState::Open(mesh));
        Err(DesktopError::BadRequest(message))
    }

    /// Drops `mesh`, which holds this device as a node, and opens a new mesh of its own.
    #[cfg(desktop)]
    async fn start_over(&self, mesh: Mesh) -> Result<()> {
        self.close_or_keep(mesh).await?;
        let forgotten = Mesh::forget(&self.dir).await;
        // What is on disk now: a new mesh, or the old one when it could not be deleted.
        self.open().await;
        forgotten.map_err(Into::into)
    }

    /// A phone does not join with a desktop's ticket.
    #[cfg(mobile)]
    pub async fn join(&self, _invite: impl Into<Invitation>, _name: &str) -> Result<()> {
        Err(DesktopError::BadRequest(
            "a phone pairs with a phone ticket".into(),
        ))
    }

    /// Stops answering peers, then stops the sync and transfer services, which
    /// save their state.
    pub async fn stop(&self) {
        #[cfg(desktop)]
        let serving = lock(&self.serving).take();
        #[cfg(desktop)]
        let serving = async {
            if let Some(serving) = serving {
                serving.stop().await;
            }
        };
        #[cfg(mobile)]
        let serving = async {};
        tokio::join!(serving, self.stop_observing(), self.status.stop());
    }

    async fn stop_observing(&self) {
        let router = lock(&self.observing).take();
        if let Some(router) = router
            && let Err(e) = router.shutdown().await
        {
            log::warn!("stopping mesh protocols: {e}");
        }
    }

    /// What is known of this Mac's copies of the machines' project folders.
    pub fn copies(&self) -> &Copies {
        &self.copies
    }

    /// The newest release of each tool a node installs.
    pub fn releases(&self) -> &ToolReleases {
        &self.releases
    }

    pub fn projections(&self) -> &projections::Projections {
        &self.projections
    }

    pub fn node_ops(&self) -> &Arc<jobs::NodeOps> {
        &self.node_ops
    }

    pub fn id(&self) -> EndpointId {
        self.me
    }

    /// The name this computer has in the mesh, and joins one under. A Mac's comes from a
    /// program, so it is read off the runtime's workers, and past `NAME_LIMIT` the name read
    /// last stands.
    pub async fn name(&self) -> String {
        #[cfg(desktop)]
        let name = {
            let read = self.name.clone();
            match timeout(NAME_LIMIT, spawn_blocking(move || read())).await {
                Ok(Ok(name)) => {
                    lock(&self.last_name).clone_from(&name);
                    name
                }
                _ => lock(&self.last_name).clone(),
            }
        };
        // A phone's mesh name comes with its pairing.
        #[cfg(mobile)]
        let name = crate::beep::identity::computer_name();

        name
    }

    /// The endpoint this app reaches the mesh on.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Follows the mesh state from now on: its next change means the mesh a
    /// follower holds is going (a join closes it), so the follower lets it go.
    pub fn mesh_moves(&self) -> watch::Receiver<MeshState> {
        self.reach.opened()
    }

    /// The mesh, once it is open.
    pub fn mesh(&self) -> Option<Mesh> {
        self.reach.mesh_now()
    }

    /// The mesh, waiting for it to open. Fails when it could not.
    pub async fn ready(&self) -> Result<Mesh> {
        Ok(self.reach.mesh().await?)
    }

    /// The machines of the mesh, each with whether it is online. Empty until
    /// the mesh is open.
    pub fn machines(&self) -> Vec<DeviceStatus> {
        self.mesh().map(|mesh| mesh.machines()).unwrap_or_default()
    }

    /// What the machines of the mesh last reported.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// What the nodes say on the topics the windows and standing interests follow.
    pub fn heard(&self) -> tokio::sync::broadcast::Receiver<beep_mesh::Heard> {
        self.reach.snapshots().heard()
    }

    /// What each node last said on the topics `heard` carries, for a follower that lagged.
    pub fn heard_latest(&self) -> Vec<beep_mesh::Heard> {
        self.reach.snapshots().latest()
    }

    /// Wakes on each change to the mesh or to its list of machines.
    pub fn changes(&self) -> Changes {
        let mut opened = self.reach.opened();
        let members = members(&mut opened);
        let mut status = self.status.changes();
        let machines = watched::read_and_update(&mut status, |status| status.machines);
        Changes {
            opened,
            members,
            status,
            machines,
        }
    }

    /// Mints a ticket that brings a device of `kind` into the mesh. Only a
    /// desktop can, and this Mac is one.
    pub async fn invite(&self, kind: DeviceKind) -> Result<JoinTicket> {
        Ok(self.ready().await?.invite(kind, DEFAULT_TICKET_TTL).await?)
    }

    /// Mints a ticket for a temporary node, such as a container: it is removed after a day
    /// offline.
    pub async fn invite_temporary(&self) -> Result<JoinTicket> {
        Ok(self
            .ready()
            .await?
            .invite_temporary(DEFAULT_TICKET_TTL)
            .await?)
    }

    /// Removes `machine` from the mesh for good. Every other member drops it
    /// and its link.
    pub async fn remove(&self, machine: EndpointId) -> Result<()> {
        if machine == self.me {
            return Err(DesktopError::BadRequest(
                "this computer cannot remove itself".into(),
            ));
        }

        Ok(self.ready().await?.remove(machine).await?)
    }

    /// Shows `machine` as `name` on every member; an empty name brings back the one it joined
    /// with. Agents address machines by name, so two cannot share one.
    pub async fn rename(&self, machine: EndpointId, name: &str) -> Result<()> {
        let name = name.trim();

        if name.chars().count() > MAX_MACHINE_NAME {
            return Err(DesktopError::BadRequest("that name is too long".into()));
        }

        let taken = self.machines().into_iter().any(|status| {
            status.device.id != machine && status.device.name.trim().eq_ignore_ascii_case(name)
        });

        if taken {
            return Err(DesktopError::BadRequest(format!(
                "another machine is called {name}"
            )));
        }

        let name = (!name.is_empty()).then(|| name.to_owned());
        Ok(self.ready().await?.rename(machine, name).await?)
    }

    /// Opens a phone's mesh, if it has one, and serves it.
    #[cfg(mobile)]
    async fn open_observer(&self) {
        match Mesh::open(&self.dir, self.endpoint.clone()).await {
            Ok(Some(mesh)) => self.observe(mesh).await,
            Ok(None) => {
                self.reach.set_opened(MeshState::Unpaired);
            }
            Err(e) => {
                log::warn!("not in a mesh: {e:#}");
                self.reach.set_opened(MeshState::Failed(e.to_string()));
            }
        }
    }

    /// Takes `mesh` as the phone's: marks the phone an observer, answers the mesh and join
    /// protocols, and follows the machines.
    #[cfg(mobile)]
    async fn observe(&self, mesh: Mesh) {
        let router = self.accepting_uploads(beep_mesh::router(&self.endpoint));

        match beep_fleet::observe(&mesh, router).await {
            Ok(router) => {
                *lock(&self.observing) = Some(router);
                self.status.watch(mesh.clone()).await;
                self.reach.set_opened(MeshState::Open(mesh));
            }
            Err(e) => {
                log::warn!("not observing the mesh: {e:#}");
                self.reach.set_opened(MeshState::Failed(e.to_string()));
            }
        }
    }

    #[cfg(mobile)]
    /// Whether this phone belongs to a mesh, once it has looked. A phone the mesh removed is
    /// not paired, and `pair` may replace its mesh.
    pub async fn paired(&self) -> bool {
        let mut opened = self.reach.opened();
        if watched::wait_for(&mut opened, |opened| !matches!(opened, MeshState::Opening))
            .await
            .is_err()
        {
            return false;
        }

        let opened = watched::read(&opened, Clone::clone);

        matches!(&opened, MeshState::Open(mesh) if mesh.is_member(self.me))
    }

    /// Joins the mesh a desktop's phone ticket names, as an observer. A phone the mesh removed
    /// leaves what it kept; a paired one is refused.
    #[cfg(mobile)]
    pub async fn pair(&self, text: &str, name: &str) -> Result<()> {
        let ticket =
            beep_fleet::phone_ticket(text).map_err(|e| DesktopError::BadRequest(e.to_string()))?;
        let _one = self.joining.lock().await;

        if self.paired().await {
            return Err(DesktopError::BadRequest(
                "this phone is already paired".into(),
            ));
        }
        // A removed phone's mesh still runs: stop it so its files can be replaced.
        let old = self.mesh();

        if let Some(old) = old {
            self.stop().await;

            if let Err(in_use) = close_within(old, CLOSE_WAIT).await {
                return Err(DesktopError::BadRequest(in_use.to_string()));
            }
        }

        let mesh =
            Mesh::join_replacing_lone(&self.dir, self.endpoint.clone(), ticket, name).await?;
        self.observe(mesh).await;
        self.ready().await.map(|_| ())
    }

    /// A client for `machine`; see `beep_fleet::Machines::client`.
    pub async fn client(&self, machine: EndpointId) -> Result<PeerClient> {
        Ok(self.reach.client(machine).await?)
    }

    /// The mesh and the clients of its machines.
    pub fn reach(&self) -> &Arc<beep_fleet::Machines> {
        &self.reach
    }

    /// Notes the phone app going to the background.
    #[cfg(mobile)]
    pub fn went_away(&self) {
        lock(&self.away).get_or_insert_with(SystemTime::now);
    }

    /// The phone app is back. iroh binds and probes its paths again: iOS may
    /// have dropped its sockets while the app was suspended, and Android
    /// does not report network changes to native code. After `AWAY` the
    /// links may be dead while they look open, so each is dialed again.
    #[cfg(mobile)]
    pub async fn came_back(&self) {
        let away = lock(&self.away)
            .take()
            .map(|since| since.elapsed().unwrap_or_default());

        match away {
            Some(away) if away >= AWAY => self.reconnect().await,
            Some(_) => self.endpoint.network_change().await,
            None => {}
        }
    }

    /// The network changed, or the links may be dead: iroh probes the
    /// network again and every machine is dialed at once.
    pub async fn reconnect(&self) {
        match self.mesh() {
            Some(mesh) => mesh.reconnect().await,
            None => self.endpoint.network_change().await,
        }
    }

    /// `machine` as a member of the mesh, or this Mac. `None` for a machine
    /// the mesh does not hold.
    pub fn member(&self, machine: &str) -> Option<EndpointId> {
        let id: EndpointId = machine.parse().ok()?;
        (id == self.me || self.mesh()?.is_member(id)).then_some(id)
    }

    /// This app's key, which signs what it sends, such as a problem report.
    pub fn secret_key(&self) -> SecretKey {
        self.endpoint.secret_key().clone()
    }

    /// `member`, or `NotInMesh`.
    pub fn machine(&self, machine: &str) -> Result<EndpointId> {
        self.member(machine).ok_or(DesktopError::NotInMesh)
    }

    /// The members that are online now, this Mac among them.
    pub fn online(&self) -> Vec<EndpointId> {
        self.mesh()
            .map(|mesh| mesh.code_hosts())
            .unwrap_or_default()
            .into_iter()
            .filter(|status| {
                if status.device.id == self.me {
                    self.reach.hosts()
                } else {
                    status.online
                }
            })
            .map(|status| status.device.id)
            .collect()
    }

    /// What the mesh calls `machine`, or its short id.
    pub fn name_of(&self, machine: EndpointId) -> String {
        self.reach.name_of(machine)
    }
}

#[cfg(all(test, desktop))]
#[path = "../tests/fleet.rs"]
mod tests;
