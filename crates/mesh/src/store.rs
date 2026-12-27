//! Everything that blocks on fsync lives here, on one owner thread: the
//! device list file, the replicated state log and the minted tickets. Async
//! code sends it closures and awaits the answer, so a slow disk delays the
//! caller but never an async worker. Readers use the published `View`.

use crate::state::{MESH_DIR, OLD_MESH_DIR, private_dir, private_options, sync_dir};
use crate::{
    Applied, Device, DeviceKind, DeviceOp, Devices, Entry, Heads, JoinSecret, JoinTicket, Key,
    Merged, MeshError, State, WriteLimit,
};
use beep_proto::lenient;
use beep_proto::now_ms;
use iroh::{EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::warn;

/// A key as it was read, for `Mesh::swap`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// What it holds; `None` when it never did, or was deleted.
    pub value: Option<Vec<u8>>,
    /// When it was last written or deleted and by which device; `None` when never.
    pub stamp: Option<(u64, EndpointId)>,
}

/// An address and the owner's counter for it. Higher replaces lower.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AddrNote {
    #[serde(with = "crate::wire::addr")]
    pub addr: EndpointAddr,
    pub generation: u64,
}

/// The largest value a device may write under one key.
pub(crate) const MAX_VALUE: usize = 1024 * 1024;
const QUEUE: usize = 256;
/// Where a mesh's files wait while another takes their place.
const ASIDE: &str = "mesh2.old";
/// A forgotten mesh's files while they are deleted, numbered while an earlier one could not
/// be. Nothing reads them.
const GONE: &str = "mesh2.gone";

fn read_list<T: serde::de::DeserializeOwned>(dir: &Path, name: &str) -> Result<Vec<T>, MeshError> {
    match fs::read(dir.join(MESH_DIR).join(name)) {
        Ok(bytes) => Ok(lenient::from_slice(&bytes)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn remove_if_present(dir: &Path) -> Result<(), MeshError> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// A name for a forgotten mesh's files that nothing has yet.
fn free_gone(dir: &Path) -> PathBuf {
    let mut gone = dir.join(GONE);
    for number in 1.. {
        if !gone.exists() {
            break;
        }
        gone = dir.join(format!("{GONE}.{number}"));
    }

    gone
}

/// Takes the mesh a swap left aside out of the way: deleted, or, when a file in it cannot be,
/// moved among the forgotten ones. Left where it is, it would stop the next swap, or be put
/// back in place of a mesh forgotten since.
fn drop_aside(dir: &Path) -> Result<(), MeshError> {
    let aside = dir.join(ASIDE);
    if let Err(e) = remove_if_present(&aside) {
        warn!("could not delete {}: {e}", aside.display());
        fs::rename(&aside, free_gone(dir))?;
    }

    Ok(())
}

/// Deletes what forgotten meshes left. What cannot be deleted now, such as a file a scanner
/// holds on Windows, stops nothing and stays for the next open.
fn sweep_gone(dir: &Path) {
    // With no folder to read there is nothing to delete.
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(GONE)
            && let Err(e) = remove_if_present(&entry.path())
        {
            warn!("could not delete {}: {e}", entry.path().display());
        }
    }
}

/// What readers see: a snapshot rebuilt after every change.
pub(crate) struct View {
    pub devices: Devices,
    pub values: BTreeMap<Key, Vec<u8>>,
    /// The stamp of each live value (`State::stamp`).
    pub stamps: BTreeMap<Key, (u64, EndpointId)>,
}

pub(crate) type SharedView = Arc<RwLock<Arc<View>>>;

#[derive(Serialize, Deserialize)]
struct Redemption {
    secret: JoinSecret,
    joiner: EndpointId,
    expires_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TicketPurpose {
    Member,
    Temporary,
    Observer,
}

pub(crate) struct Core {
    key: SecretKey,
    dir: PathBuf,
    devices: Devices,
    state: State,
    tickets: Vec<JoinTicket>,
    redemptions: Vec<Redemption>,
    view: SharedView,
    rev: Arc<watch::Sender<u64>>,
}

impl Core {
    /// Opens the files of a mesh `devices` describes and saves the list.
    pub(crate) fn start(dir: &Path, key: SecretKey, devices: Devices) -> Result<Core, MeshError> {
        let state = State::open(dir, &key, devices.mesh())?;
        let tickets = read_list(dir, "tickets.bin")?;
        let redemptions = read_list(dir, "redemptions.bin")?;
        let view = Arc::new(View {
            devices: devices.clone(),
            values: BTreeMap::new(),
            stamps: BTreeMap::new(),
        });
        let core = Core {
            key,
            dir: dir.to_owned(),
            devices,
            state,
            tickets,
            redemptions,
            view: Arc::new(RwLock::new(view)),
            rev: Arc::new(watch::channel(0).0),
        };
        core.save_devices()?;
        core.publish();
        Ok(core)
    }

    /// Finishes or undoes a swap a crash cut short (see `swap_in`): once
    /// the new mesh's device list is on disk the old one goes, before that
    /// the old one is put back.
    pub(crate) fn recover(dir: &Path) -> Result<(), MeshError> {
        let (live, aside) = (dir.join(MESH_DIR), dir.join(ASIDE));
        // What a `forget` cut short left.
        sweep_gone(dir);

        if !aside.exists() {
            return Ok(());
        }

        if !live.join("devices.bin").exists() {
            remove_if_present(&live)?;
            fs::rename(&aside, &live)?;
        } else if let Err(e) = drop_aside(dir) {
            warn!("an old mesh stays aside: {e}");
        }

        sync_dir(dir)?;
        Ok(())
    }

    /// An error while an old mesh is still aside, which `recover` could not take away.
    pub(crate) fn nothing_aside(dir: &Path) -> Result<(), MeshError> {
        let aside = dir.join(ASIDE);
        if !aside.try_exists()? {
            return Ok(());
        }

        Err(std::io::Error::other(format!(
            "an old mesh cannot be moved from {}: close the program that holds its files, then join again",
            aside.display()
        ))
        .into())
    }

    /// Starts a mesh in `dir` in place of the one there, which is kept
    /// aside until the new one is on disk. A crash leaves one of the two.
    pub(crate) fn swap_in(
        dir: &Path,
        key: SecretKey,
        devices: Devices,
        addrs: &[AddrNote],
    ) -> Result<Core, MeshError> {
        Self::recover(dir)?;
        let (live, aside) = (dir.join(MESH_DIR), dir.join(ASIDE));
        let had_old = live.exists();

        if had_old {
            fs::rename(&live, &aside)?;
            sync_dir(dir)?;
        }

        let started = Self::start(dir, key, devices).and_then(|core| {
            core.save_addrs(addrs)?;
            sync_dir(dir)?;
            Ok(core)
        });

        match started {
            Ok(core) => {
                // The new mesh is on disk: nothing here undoes the join.
                if let Err(e) = drop_aside(dir) {
                    warn!("an old mesh stays aside: {e}");
                }
                sync_dir(dir)?;
                Ok(core)
            }
            Err(e) => {
                if had_old {
                    remove_if_present(&live)?;
                    fs::rename(&aside, &live)?;
                }

                Err(e)
            }
        }
    }

    /// Removes the mesh in `dir`, one a swap left aside, and the folder of a
    /// mesh from an older version, which holds credentials in plain text.
    pub(crate) fn forget(dir: &Path) -> Result<(), MeshError> {
        // First, so a crash from here on cannot put one of them back.
        remove_if_present(&dir.join(OLD_MESH_DIR))?;
        drop_aside(dir)?;
        Self::retire(dir)?;
        sweep_gone(dir);
        sync_dir(dir)?;
        Ok(())
    }

    /// Takes the mesh out of use in one step: a folder half deleted would give its log to
    /// the next mesh made here.
    pub(crate) fn retire(dir: &Path) -> Result<(), MeshError> {
        sweep_gone(dir);

        match fs::rename(dir.join(MESH_DIR), free_gone(dir)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            _ => sync_dir(dir)?,
        }

        Ok(())
    }

    pub(crate) fn exists(dir: &Path) -> bool {
        dir.join(MESH_DIR).join("devices.bin").exists()
    }

    pub(crate) fn load(dir: &Path) -> Result<Option<Devices>, MeshError> {
        let bytes = match fs::read(dir.join(MESH_DIR).join("devices.bin")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if dir.join(OLD_MESH_DIR).join("devices.bin").exists() {
                    warn!(
                        "found a mesh from an older version in {}; it is not read and stays as it is. \
                         Join the mesh again with a new ticket.",
                        dir.join(OLD_MESH_DIR).display()
                    );
                }

                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let ops: Vec<DeviceOp> = lenient::from_slice(&bytes)?;
        Ok(Some(Devices::from_ops(&ops)?.0))
    }

    pub(crate) fn load_addrs(dir: &Path) -> Vec<AddrNote> {
        fs::read(dir.join(MESH_DIR).join("peers.bin"))
            .ok()
            .and_then(|bytes| lenient::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn view(&self) -> SharedView {
        self.view.clone()
    }

    pub(crate) fn rev(&self) -> Arc<watch::Sender<u64>> {
        self.rev.clone()
    }

    fn write(&self, name: &str, bytes: &[u8], durable: bool) -> Result<(), MeshError> {
        let mesh_dir = self.dir.join(MESH_DIR);
        private_dir(&mesh_dir)?;
        let path = mesh_dir.join(name);
        let tmp = mesh_dir.join(format!("{name}.tmp"));
        let mut file = private_options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(bytes)?;

        if durable {
            file.sync_all()?;
        }

        fs::rename(&tmp, &path)?;

        if durable {
            sync_dir(&mesh_dir)?;
        }

        Ok(())
    }

    fn save_devices(&self) -> Result<(), MeshError> {
        self.write(
            "devices.bin",
            &rmp_serde::to_vec(&self.devices.ops())?,
            true,
        )
    }

    fn save_tickets(&self) -> Result<(), MeshError> {
        self.write("tickets.bin", &rmp_serde::to_vec(&self.tickets)?, true)
    }

    fn save_redemptions(&self) -> Result<(), MeshError> {
        self.write(
            "redemptions.bin",
            &rmp_serde::to_vec(&self.redemptions)?,
            true,
        )
    }

    /// Rebuilds the snapshot and wakes everyone watching.
    fn publish(&self) {
        let values = self
            .state
            .scan("")
            .into_iter()
            .map(|(key, value)| (key, value.to_vec()))
            .collect();
        let stamps = self
            .state
            .scan("")
            .into_iter()
            .filter_map(|(key, _)| Some((key.clone(), self.state.stamp(&key)?)))
            .collect();
        let view = View {
            devices: self.devices.clone(),
            values,
            stamps,
        };
        *self.view.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(view);
        self.rev.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn me(&self) -> EndpointId {
        self.key.public()
    }

    fn desktop(&self) -> Result<(), MeshError> {
        let me = self.me();
        if self.devices.is_desktop(me) {
            Ok(())
        } else if self.devices.write_limit(&me) == WriteLimit::Refused {
            Err(MeshError::NotDesktop(me))
        } else {
            Err(MeshError::Removed(me))
        }
    }

    pub(crate) fn invite(
        &mut self,
        addr: EndpointAddr,
        kind: DeviceKind,
        ttl: Duration,
        purpose: TicketPurpose,
    ) -> Result<JoinTicket, MeshError> {
        self.save_ticket(JoinTicket {
            mesh: self.devices.mesh(),
            addr,
            kind,
            secret: JoinSecret::generate(),
            expires_ms: now_ms().saturating_add(u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX)),
            temporary: purpose == TicketPurpose::Temporary,
            observer: purpose == TicketPurpose::Observer,
        })
    }

    fn save_ticket(&mut self, ticket: JoinTicket) -> Result<JoinTicket, MeshError> {
        self.desktop()?;
        let now = now_ms();
        self.tickets.retain(|t| !t.expired(now));
        self.tickets.push(ticket.clone());
        self.save_tickets()?;
        Ok(ticket)
    }

    /// Spends the ticket `secret` for `joiner`. The spent ticket is on disk
    /// before the `Add` exists, so a crash cannot let it work twice.
    pub(crate) fn redeem(
        &mut self,
        secret: &JoinSecret,
        joiner: EndpointId,
        name: &str,
    ) -> Result<Vec<DeviceOp>, MeshError> {
        self.desktop()?;
        let refuse = |why: &str| MeshError::Refused(why.to_owned());
        let now = now_ms();
        let Some(at) = self.tickets.iter().position(|t| t.secret.verify(secret)) else {
            return Err(refuse("ticket not valid"));
        };
        let ticket = self.tickets.remove(at);
        self.tickets.retain(|t| !t.expired(now));
        self.save_tickets()?;

        if ticket.expired(now) {
            return Err(refuse("ticket expired"));
        }

        let device = Device {
            id: joiner,
            name: name.to_owned(),
            kind: ticket.kind,
            added_at_ms: now,
        };

        // Write observer/temporary flags before adding the device so a partial
        // failure never publishes a companion as a full compute node.
        self.set_join_flags(joiner, ticket.observer, ticket.temporary)?;

        self.devices.add(&self.key, device)?;
        self.save_devices()?;
        self.redemptions.retain(|claimed| claimed.expires_ms > now);
        self.redemptions.push(Redemption {
            secret: ticket.secret,
            joiner,
            expires_ms: ticket.expires_ms,
        });
        let saved = self.save_redemptions();

        // The device is already added and saved, so publish even when a save fails.
        self.publish();
        saved?;

        Ok(self.devices.ops().to_vec())
    }

    /// Sets the flags the ticket gives `joiner`, and clears ones a machine
    /// added again kept from before.
    fn set_join_flags(
        &mut self,
        joiner: EndpointId,
        observer: bool,
        temporary: bool,
    ) -> Result<(), MeshError> {
        for (key, on) in [
            (Key::Observer(joiner.to_string()), observer),
            (Key::Temporary(joiner.to_string()), temporary),
        ] {
            let wanted = on.then(Vec::new);
            if self.state.get(&key) != wanted.as_deref() {
                self.state.set(key, wanted)?;
            }
        }

        Ok(())
    }

    pub(crate) fn joined_with(&self, secret: &JoinSecret) -> Option<EndpointId> {
        let now = now_ms();
        self.redemptions
            .iter()
            .find(|claimed| claimed.expires_ms > now && claimed.secret.verify(secret))
            .map(|claimed| claimed.joiner)
            .filter(|id| self.devices.is_member(*id))
    }

    /// Removes the temporary device `id` and its `temporary/` key. A device already removed is
    /// done: `Ok(false)`, so two desktops may both try. One that is not temporary is refused.
    pub(crate) fn remove_temporary(&mut self, id: EndpointId) -> Result<bool, MeshError> {
        self.desktop()?;
        let key = Key::Temporary(id.to_string());
        let temporary = self.state.get(&key).is_some();

        if self.devices.is_removed(id) {
            if temporary {
                self.state.set(key, None)?;
                self.forget_name(id)?;
                self.publish();
            }

            return Ok(false);
        }

        if !temporary || !self.devices.is_member(id) {
            return Err(MeshError::Refused("not a temporary device".to_owned()));
        }

        self.devices.remove(&self.key, id)?;
        self.save_devices()?;
        self.state.set(key, None)?;
        self.forget_name(id)?;
        self.publish();
        Ok(true)
    }

    pub(crate) fn remove(&mut self, id: EndpointId) -> Result<(), MeshError> {
        self.desktop()?;
        self.devices.remove(&self.key, id)?;
        self.save_devices()?;
        self.forget_name(id)?;
        for key in [
            Key::Observer(id.to_string()),
            Key::Temporary(id.to_string()),
        ] {
            if self.state.get(&key).is_some() {
                self.state.set(key, None)?;
            }
        }
        self.publish();
        Ok(())
    }

    /// Drops the name the user gave removed device `id`, if any.
    fn forget_name(&mut self, id: EndpointId) -> Result<(), MeshError> {
        let name = Key::MachineName(id.to_string());

        if self.state.get(&name).is_some() {
            self.state.set(name, None)?;
        }

        Ok(())
    }

    pub(crate) fn set(&mut self, key: Key, value: Option<Vec<u8>>) -> Result<(), MeshError> {
        self.desktop()?;

        if value.as_ref().is_some_and(|v| v.len() > MAX_VALUE) {
            return Err(MeshError::TooLarge);
        }

        self.state.set(key, value)?;
        self.publish();
        Ok(())
    }

    /// Writes only a key this side never held, checked next to the write.
    pub(crate) fn set_if_new(&mut self, key: Key, value: Vec<u8>) -> Result<bool, MeshError> {
        if self.state.holds(&key) {
            return Ok(false);
        }

        self.set(key, Some(value))?;
        Ok(true)
    }

    /// Writes only while the live write of `key` has the stamp `expected`, or, for `None`, while
    /// this side never held it, checked next to the write.
    pub(crate) fn set_if_stamp(
        &mut self,
        key: Key,
        expected: Option<(u64, EndpointId)>,
        value: Vec<u8>,
    ) -> Result<bool, MeshError> {
        let current = match expected {
            None if self.state.holds(&key) => return Ok(false),
            None => None,
            Some(_) => self.state.get(&key).and_then(|_| self.state.stamp(&key)),
        };

        if current != expected {
            return Ok(false);
        }

        self.set(key, Some(value))?;
        Ok(true)
    }

    pub(crate) fn held(&self, key: &Key) -> Held {
        Held {
            value: self.state.get(key).map(<[u8]>::to_vec),
            stamp: self.state.stamp(key),
        }
    }

    /// Writes or deletes only while the last write of `key`, a delete included, has the stamp
    /// `expected`, checked next to the write.
    pub(crate) fn swap(
        &mut self,
        key: Key,
        expected: Option<(u64, EndpointId)>,
        value: Option<Vec<u8>>,
    ) -> Result<bool, MeshError> {
        if self.state.stamp(&key) != expected {
            return Ok(false);
        }

        self.set(key, value)?;
        Ok(true)
    }

    pub(crate) fn merge(&mut self, ops: &[DeviceOp]) -> Result<Merged, MeshError> {
        let before = self.devices.ops().len();
        let merged = self.devices.merge(ops);

        if self.devices.ops().len() != before {
            self.save_devices()?;
            self.publish();
        }

        Ok(merged)
    }

    pub(crate) fn apply(&mut self, entries: Vec<Entry>) -> Result<Applied, MeshError> {
        let heads = self.state.heads();
        let applied = self.state.apply(entries, &self.devices)?;

        // An entry that writes the value a key had still moves its stamp, and
        // the other links have to pass it on.
        if !applied.changed.is_empty() || self.state.heads() != heads {
            self.publish();
        }

        Ok(applied)
    }

    pub(crate) fn heads(&self) -> Heads {
        self.state.heads()
    }

    pub(crate) fn since(&self, theirs: &Heads) -> Vec<Entry> {
        self.state.since(theirs)
    }

    pub(crate) fn ops(&self) -> Vec<DeviceOp> {
        self.devices.ops().to_vec()
    }

    /// Best effort: a lost address file only costs a rediscovery.
    pub(crate) fn save_addrs(&self, addrs: &[AddrNote]) -> Result<(), MeshError> {
        self.write("peers.bin", &rmp_serde::to_vec(addrs)?, false)
    }
}

type Job = Box<dyn FnOnce(&mut Core) + Send>;

enum Msg {
    Job(Job),
    /// Ends the thread, which answers once its `Core` is dropped.
    Stop(oneshot::Sender<()>),
}

/// The owner thread of a `Core`. It ends when the store drops.
pub(crate) struct Store {
    jobs: mpsc::Sender<Msg>,
}

impl Store {
    pub(crate) fn spawn(mut core: Core) -> Result<Store, MeshError> {
        let (jobs, mut queue) = mpsc::channel::<Msg>(QUEUE);
        thread::Builder::new()
            .name("mesh-store".to_owned())
            .spawn(move || {
                while let Some(msg) = queue.blocking_recv() {
                    match msg {
                        Msg::Job(job) => job(&mut core),
                        Msg::Stop(done) => {
                            drop(core);
                            done.send(()).ok();
                            return;
                        }
                    }
                }
            })?;
        // The thread ends when the last sender drops. It is not joined: a
        // drop on an async worker must not wait for a disk. `close` waits.
        Ok(Store { jobs })
    }

    /// Runs `f` on the owner thread and returns its answer.
    pub(crate) async fn run<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Core) -> Result<R, MeshError> + Send + 'static,
    ) -> Result<R, MeshError> {
        let (tx, rx) = oneshot::channel();
        let job: Job = Box::new(move |core| {
            // The caller may have gone away; the work is already done.
            tx.send(f(core)).ok();
        });
        self.jobs
            .send(Msg::Job(job))
            .await
            .map_err(|_| MeshError::Closed)?;
        rx.await.map_err(|_| MeshError::Closed)?
    }

    /// Finishes the jobs queued before it, then stops the thread. Returns
    /// once the thread is done with the files.
    pub(crate) async fn close(&self) {
        let (done, stopped) = oneshot::channel();

        if self.jobs.send(Msg::Stop(done)).await.is_ok() {
            stopped.await.ok();
        }
    }
}
