//! Persistent companion identity, iroh endpoint, and router setup.

use crate::error::{CompanionError, Result};
use crate::types::CompanionPaths;
use anyhow::Context;
use beep_mesh::{Invitation, Mesh, PEER_ALPN, router, transport_config};
use iroh::{Endpoint, SecretKey, endpoint::presets, protocol::Router};
use iroh_blobs::{ALPN as BLOBS_ALPN, BlobsProtocol, store::mem::MemStore};
use std::{fs, path::Path};

/// Loaded companion runtime pieces.
pub(crate) struct Runtime {
    pub(crate) mesh: Mesh,
    pub(crate) endpoint: Endpoint,
    pub(crate) router: Router,
    pub(crate) blobs: MemStore,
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
        fs::create_dir_all(parent)?;
    }

    let key = SecretKey::generate();
    write_private(path, &key.to_bytes())?;
    Ok(key)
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

fn spawn_router(endpoint: &Endpoint, mesh: &Mesh, blobs: &MemStore) -> Router {
    let (peer, _join) = mesh.protocols();
    router(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(BLOBS_ALPN, BlobsProtocol::new(blobs, None))
        .spawn()
}

/// Joins a Beep mesh using `ticket` and persists the membership under `paths`.
pub(crate) async fn join(paths: &CompanionPaths, ticket: &str, name: &str) -> Result<Runtime> {
    let invite: Invitation = ticket.trim().parse()?;
    let key = load_or_create_key(&paths.key_file())?;
    let endpoint = bind_endpoint(key).await?;
    let mesh = Mesh::join(&paths.mesh_dir(), endpoint.clone(), invite, name).await?;
    let blobs = MemStore::new();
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
    let blobs = MemStore::new();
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
    Ok(())
}
