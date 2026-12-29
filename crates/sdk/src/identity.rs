//! Persistent companion identity, exclusive directory locking, iroh endpoint,
//! and mesh-gated `iroh-blobs` router setup.

use crate::error::{CompanionError, Result};
use crate::types::CompanionPaths;
use anyhow::Context;
use beep_mesh::{Invitation, Mesh, PEER_ALPN, router, transport_config};
use beep_proto::port::PhysicalNetwork;
use iroh::{
    Endpoint, EndpointId, SecretKey,
    endpoint::{Connection, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use iroh_blobs::{
    ALPN as BLOBS_ALPN, BlobsProtocol, Hash,
    api::Store,
    provider::events::{
        AbortReason, ConnectMode, EventMask, EventSender, ObserveMode, ProviderMessage,
        RequestMode, ThrottleMode,
    },
    store::{
        GcConfig,
        fs::{FsStore, options::Options},
    },
};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::ErrorKind,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio_util::task::AbortOnDropHandle;

/// Loaded companion runtime pieces.
pub(crate) struct Runtime {
    pub(crate) mesh: Mesh,
    pub(crate) endpoint: Endpoint,
    pub(crate) router: Router,
    pub(crate) blobs: Store,
    pub(crate) grants: Arc<BlobGrants>,
    pub(crate) _events_task: Option<AbortOnDropHandle<()>>,
    pub(crate) _lock: Option<File>,
}

/// Active per-`(peer, hash)` leases for `send_files` transfers.
#[derive(Default)]
pub(crate) struct BlobGrants {
    active: Mutex<HashMap<(EndpointId, Hash), usize>>,
}

/// RAII lease granting `peer` read access to `hash` while `send_files` is in flight.
pub(crate) struct BlobLease {
    grants: Arc<BlobGrants>,
    peer: EndpointId,
    hash: Hash,
}

impl BlobGrants {
    pub(crate) fn grant(self: &Arc<Self>, peer: EndpointId, hash: Hash) -> BlobLease {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        *active.entry((peer, hash)).or_insert(0) += 1;
        BlobLease {
            grants: self.clone(),
            peer,
            hash,
        }
    }

    fn allows(&self, peer: EndpointId, hash: Hash) -> bool {
        let active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        active.get(&(peer, hash)).copied().unwrap_or(0) > 0
    }
}

impl Drop for BlobLease {
    fn drop(&mut self) {
        let mut active = self
            .grants
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = active.get_mut(&(self.peer, self.hash)) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                active.remove(&(self.peer, self.hash));
            }
        }
    }
}

/// Restricts incoming `iroh-blobs` connections to authenticated mesh members
/// and forwards router shutdown to `BlobsProtocol`.
#[derive(Debug, Clone)]
struct MeshOnlyBlobs {
    mesh: Mesh,
    blobs: BlobsProtocol,
}

impl ProtocolHandler for MeshOnlyBlobs {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        if !self.mesh.is_member(connection.remote_id()) {
            connection.close(1u32.into(), b"not a mesh member");
            return Ok(());
        }
        self.blobs.accept(connection).await
    }

    async fn shutdown(&self) {
        self.blobs.shutdown().await;
    }
}

fn spawn_blob_gate(mesh: Mesh, grants: Arc<BlobGrants>) -> (EventSender, AbortOnDropHandle<()>) {
    let mask = EventMask {
        connected: ConnectMode::Intercept,
        get: RequestMode::Intercept,
        get_many: RequestMode::Disabled,
        push: RequestMode::Disabled,
        observe: ObserveMode::Intercept,
        throttle: ThrottleMode::None,
    };
    let (sender, mut events) = EventSender::channel(32, mask);
    let task = tokio::spawn(async move {
        let mut peers = HashMap::<u64, EndpointId>::new();
        while let Some(event) = events.recv().await {
            match event {
                ProviderMessage::ClientConnected(msg) => {
                    let allowed = msg.endpoint_id.filter(|peer| mesh.is_member(*peer));
                    if let Some(peer) = allowed {
                        peers.insert(msg.connection_id, peer);
                        msg.tx.send(Ok(())).await.ok();
                    } else {
                        msg.tx.send(Err(AbortReason::Permission)).await.ok();
                    }
                }
                ProviderMessage::ConnectionClosed(msg) => {
                    peers.remove(&msg.connection_id);
                }
                ProviderMessage::GetRequestReceived(msg) => {
                    let allowed = peers.get(&msg.connection_id).copied().is_some_and(|peer| {
                        mesh.is_member(peer)
                            && msg.request.ranges.is_blob()
                            && grants.allows(peer, msg.request.hash)
                    });
                    let reply = if allowed {
                        Ok(())
                    } else {
                        Err(AbortReason::Permission)
                    };
                    msg.tx.send(reply).await.ok();
                }
                ProviderMessage::ObserveRequestReceived(msg) => {
                    msg.tx.send(Err(AbortReason::Permission)).await.ok();
                }
                ProviderMessage::GetManyRequestReceived(msg) => {
                    msg.tx.send(Err(AbortReason::Permission)).await.ok();
                }
                ProviderMessage::PushRequestReceived(msg) => {
                    msg.tx.send(Err(AbortReason::Permission)).await.ok();
                }
                _ => {}
            }
        }
    });
    (sender, AbortOnDropHandle::new(task))
}

fn acquire_lock(paths: &CompanionPaths) -> Result<File> {
    create_private_dir(&paths.root)?;
    let lock_path = paths.lock_file();
    let file = open_private_rw(&lock_path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(CompanionError::Other(anyhow::anyhow!(
            "another beep-companion process is already using {} (stop it or pass a different --dir)",
            paths.root.display()
        ))),
        Err(fs::TryLockError::Error(err)) => Err(CompanionError::Io(err)),
    }
}

/// Loads an existing 32-byte ed25519 secret key or generates and saves a new one.
pub(crate) fn load_or_create_key(path: &Path) -> Result<SecretKey> {
    if path.exists() {
        let bytes = fs::read(path)?;
        let raw: [u8; 32] = bytes.try_into().map_err(|_| {
            CompanionError::Other(anyhow::anyhow!("corrupt key file at {}", path.display()))
        })?;
        return Ok(SecretKey::from_bytes(&raw));
    }

    if let Some(parent) = path.parent() {
        create_private_dir(parent)?;
    }

    let key = SecretKey::generate();
    write_private(path, &key.to_bytes())?;
    Ok(key)
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)
}

#[cfg(unix)]
fn open_private_rw(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn open_private_rw(path: &Path) -> std::io::Result<File> {
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    fs::write(path, bytes)
}

async fn bind_endpoint(key: SecretKey) -> Result<Endpoint> {
    // A test of a program that embeds a companion names a loopback address for its own
    // endpoint: the companion takes a port of its own there, with no relay and no discovery.
    #[cfg(feature = "test-support")]
    if std::env::var_os("BEEP_TEST_BIND").is_some() {
        return Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .transport_config(transport_config())
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .context("a loopback address")?
            .bind()
            .await
            .context("failed to bind iroh endpoint")
            .map_err(CompanionError::Other);
    }

    let network = PhysicalNetwork::watch()
        .await
        .context("failed to watch the network")?;

    Endpoint::builder(presets::N0)
        .secret_key(key)
        .dns_resolver(beep_proto::dns::resolver())
        .transport_config(transport_config())
        .network_monitor(network)
        .bind()
        .await
        .context("failed to bind iroh endpoint")
        .map_err(CompanionError::Other)
}

async fn open_blobs(paths: &CompanionPaths) -> Result<Store> {
    let dir = paths.blobs_dir();
    create_private_dir(&dir)?;
    let mut options = Options::new(&dir);
    // Reference files where they sit instead of copying bytes into redb, and
    // enable GC so dropped transfer tags reclaim metadata.
    options.inline.max_data_inlined = 0;
    options.gc = Some(GcConfig {
        interval: Duration::from_secs(30),
        add_protected: None,
    });
    let db = dir.join("blobs.db");
    let store = FsStore::load_with_opts(db.clone(), options)
        .await
        .with_context(|| format!("failed to open blob store at {}", db.display()))
        .map_err(CompanionError::Other)?;
    Ok(store.into())
}

fn spawn_router(
    endpoint: &Endpoint,
    mesh: &Mesh,
    blobs: &Store,
    grants: Arc<BlobGrants>,
) -> (Router, AbortOnDropHandle<()>) {
    let (peer, _join) = mesh.protocols();
    let (events, events_task) = spawn_blob_gate(mesh.clone(), grants);
    let blobs = MeshOnlyBlobs {
        mesh: mesh.clone(),
        blobs: BlobsProtocol::new(blobs, Some(events)),
    };
    let router = router(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(BLOBS_ALPN, blobs)
        .spawn();
    (router, events_task)
}

/// Joins a Beep mesh using `ticket` and persists the membership under `paths`.
pub(crate) async fn join(paths: &CompanionPaths, ticket: &str, name: &str) -> Result<Runtime> {
    let invite: Invitation = ticket.trim().parse()?;
    let lock = acquire_lock(paths)?;
    let key = load_or_create_key(&paths.key_file())?;
    // Open blobs before redeeming the one-use ticket so a local store failure
    // never wastes the ticket.
    let blobs = open_blobs(paths).await?;
    let endpoint = match bind_endpoint(key).await {
        Ok(endpoint) => endpoint,
        Err(err) => {
            let _ = blobs.shutdown().await;
            return Err(err);
        }
    };
    let mesh = match Mesh::join(&paths.mesh_dir(), endpoint.clone(), invite, name).await {
        Ok(mesh) => mesh,
        Err(err) => {
            let _ = blobs.shutdown().await;
            endpoint.close().await;
            return Err(err.into());
        }
    };
    let grants = Arc::new(BlobGrants::default());
    let (router, events_task) = spawn_router(&endpoint, &mesh, &blobs, grants.clone());
    Ok(Runtime {
        mesh,
        endpoint,
        router,
        blobs,
        grants,
        _events_task: Some(events_task),
        _lock: Some(lock),
    })
}

/// Opens an existing companion membership from `paths`.
pub(crate) async fn open(paths: &CompanionPaths) -> Result<Runtime> {
    let mesh_dir = paths.mesh_dir();
    if !paths.key_file().exists() || !mesh_dir.exists() {
        return Err(CompanionError::NotPaired(paths.root.display().to_string()));
    }

    let lock = acquire_lock(paths)?;
    let key = load_or_create_key(&paths.key_file())?;
    let blobs = open_blobs(paths).await?;
    let endpoint = match bind_endpoint(key).await {
        Ok(endpoint) => endpoint,
        Err(err) => {
            let _ = blobs.shutdown().await;
            return Err(err);
        }
    };
    let mesh = match Mesh::open(&mesh_dir, endpoint.clone()).await {
        Ok(Some(mesh)) => mesh,
        Ok(None) => {
            let _ = blobs.shutdown().await;
            endpoint.close().await;
            return Err(CompanionError::NotPaired(paths.root.display().to_string()));
        }
        Err(err) => {
            let _ = blobs.shutdown().await;
            endpoint.close().await;
            return Err(err.into());
        }
    };
    let grants = Arc::new(BlobGrants::default());
    let (router, events_task) = spawn_router(&endpoint, &mesh, &blobs, grants.clone());
    Ok(Runtime {
        mesh,
        endpoint,
        router,
        blobs,
        grants,
        _events_task: Some(events_task),
        _lock: Some(lock),
    })
}

/// Deletes the saved mesh membership, identity key, and blob store in `paths`.
pub(crate) async fn leave(paths: &CompanionPaths) -> Result<()> {
    let _lock = acquire_lock(paths)?;
    Mesh::forget(&paths.mesh_dir()).await?;
    if let Err(err) = fs::remove_file(paths.key_file())
        && err.kind() != ErrorKind::NotFound
    {
        return Err(CompanionError::Io(err));
    }
    let blobs = paths.blobs_dir();
    if let Err(err) = fs::remove_dir_all(&blobs)
        && err.kind() != ErrorKind::NotFound
    {
        return Err(CompanionError::Io(err));
    }
    Ok(())
}
