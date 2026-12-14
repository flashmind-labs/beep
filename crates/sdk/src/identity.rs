//! Persistent companion identity, iroh endpoint, and router setup.

use crate::error::{CompanionError, Result};
use crate::types::CompanionPaths;
use anyhow::Context;
use beep_mesh::{Invitation, Mesh, PEER_ALPN, router, transport_config};
use iroh::{
    Endpoint, SecretKey,
    endpoint::{Connection, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use iroh_blobs::{ALPN as BLOBS_ALPN, BlobsProtocol, api::Store, store::fs::FsStore};
use std::{fs, path::Path};

/// Loaded companion runtime pieces.
pub(crate) struct Runtime {
    pub(crate) mesh: Mesh,
    pub(crate) endpoint: Endpoint,
    pub(crate) router: Router,
    pub(crate) blobs: Store,
}

/// Restricts incoming `iroh-blobs` transfers to authenticated mesh members.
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
    Endpoint::builder(presets::N0)
        .secret_key(key)
        .transport_config(transport_config())
        .bind()
        .await
        .context("failed to bind iroh endpoint")
        .map_err(CompanionError::Other)
}

async fn open_blobs(path: &Path) -> Result<Store> {
    let store = FsStore::load(path)
        .await
        .with_context(|| format!("failed to open blob store at {}", path.display()))
        .map_err(CompanionError::Other)?;
    Ok(store.into())
}

fn spawn_router(endpoint: &Endpoint, mesh: &Mesh, blobs: &Store) -> Router {
    let (peer, _join) = mesh.protocols();
    let blobs = MeshOnlyBlobs {
        mesh: mesh.clone(),
        blobs: BlobsProtocol::new(blobs, None),
    };
    router(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(BLOBS_ALPN, blobs)
        .spawn()
}

/// Joins a Beep mesh using `ticket` and persists the membership under `paths`.
pub(crate) async fn join(paths: &CompanionPaths, ticket: &str, name: &str) -> Result<Runtime> {
    let invite: Invitation = ticket.trim().parse()?;
    let key = load_or_create_key(&paths.key_file())?;
    let endpoint = bind_endpoint(key).await?;
    let mesh = Mesh::join(&paths.mesh_dir(), endpoint.clone(), invite, name).await?;
    let blobs = open_blobs(&paths.blobs_dir()).await?;
    let router = spawn_router(&endpoint, &mesh, &blobs);
    Ok(Runtime {
        mesh,
        endpoint,
        router,
        blobs,
    })
}

/// Opens an existing companion membership from `paths`.
pub(crate) async fn open(paths: &CompanionPaths) -> Result<Runtime> {
    let mesh_dir = paths.mesh_dir();
    if !paths.key_file().exists() || !mesh_dir.exists() {
        return Err(CompanionError::NotPaired(paths.root.display().to_string()));
    }

    let key = load_or_create_key(&paths.key_file())?;
    let endpoint = bind_endpoint(key).await?;
    let Some(mesh) = Mesh::open(&mesh_dir, endpoint.clone()).await? else {
        endpoint.close().await;
        return Err(CompanionError::NotPaired(paths.root.display().to_string()));
    };
    let blobs = open_blobs(&paths.blobs_dir()).await?;
    let router = spawn_router(&endpoint, &mesh, &blobs);
    Ok(Runtime {
        mesh,
        endpoint,
        router,
        blobs,
    })
}

/// Deletes the saved mesh membership in `paths`.
pub(crate) async fn leave(paths: &CompanionPaths) -> Result<()> {
    Mesh::forget(&paths.mesh_dir()).await?;
    let blobs = paths.blobs_dir();
    if blobs.exists() {
        let _ = fs::remove_dir_all(&blobs);
    }
    Ok(())
}
