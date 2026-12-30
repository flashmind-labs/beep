use super::*;
use crate::files::syncthing::Syncthing;
use beep_mesh::transport_config;
use iroh::{SecretKey, endpoint::presets};
use iroh_blobs::HashAndFormat;
use tempfile::TempDir;

async fn bind() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("an endpoint binds")
}

#[tokio::test]
async fn a_shared_file_is_fetched_by_the_device_that_asked_and_no_other() {
    let files = TempDir::new().expect("a temp folder");
    let state = TempDir::new().expect("a temp folder");
    let path = files.path().join("clip.mp4");
    let data = b"frames".repeat(50_000);
    fs::write(&path, &data).expect("the file is written");
    let here = bind().await;
    let asking = bind().await;
    let other = bind().await;
    let syncthing = Syncthing::at(vec![state.path().join("syncthing")], None);
    let (transfers, _served) = Transfers::build(
        &here,
        state.path(),
        Setup {
            folders: Folders::new(&[]),
            syncthing,
            membership: Membership::default(),
            occupancy: crate::occupancy::Occupancy::default(),
            pace: Pace::REAL,
        },
        true,
    )
    .await
    .expect("the transfers start");

    let shared = transfers
        .share(&path, asking.id())
        .await
        .expect("the file is shared");
    assert_eq!(shared.size, data.len() as u64);
    let content = HashAndFormat::raw(Hash::from_bytes(shared.hash));

    let store = iroh_blobs::store::mem::MemStore::new();
    let connection = asking
        .connect(here.addr(), iroh_blobs::ALPN)
        .await
        .expect("the asking device connects");
    store
        .remote()
        .fetch(connection, content)
        .await
        .expect("the asking device fetches it");
    let fetched = store.blobs().get_bytes(content.hash).await.expect("stored");
    assert_eq!(fetched.as_ref(), data.as_slice());

    // Sharing again renews the lease and gives the same blob.
    let again = transfers
        .share(&path, asking.id())
        .await
        .expect("shared again");
    assert_eq!(again, shared);

    let refused = iroh_blobs::store::mem::MemStore::new();
    let fetched = match other.connect(here.addr(), iroh_blobs::ALPN).await {
        Ok(connection) => refused.remote().fetch(connection, content).await.is_ok(),
        Err(_) => false,
    };
    assert!(!fetched, "a device that did not ask fetches nothing");
    transfers.shutdown().await.expect("the transfers stop");
}

/// A device serving `data` on `UPLOAD_ALPN`, and this node's transfers.
async fn upload_pair(data: &[u8], state: &Path) -> (Transfers, Endpoint, Router, Hash) {
    let here = bind().await;
    let device = bind().await;
    let store = iroh_blobs::store::mem::MemStore::new();
    let tag = store.blobs().add_bytes(data.to_vec()).await.expect("added");
    let router = Router::builder(device.clone())
        .accept(UPLOAD_ALPN, BlobsProtocol::new(&store, None))
        .spawn();
    let syncthing = Syncthing::at(vec![state.join("syncthing")], None);
    let (transfers, _served) = Transfers::build(
        &here,
        state,
        Setup {
            folders: Folders::new(&[]),
            syncthing,
            membership: Membership::default(),
            occupancy: crate::occupancy::Occupancy::default(),
            pace: Pace::REAL,
        },
        false,
    )
    .await
    .expect("the transfers start");
    (transfers, device, router, tag.hash)
}

#[tokio::test]
async fn an_upload_of_another_size_or_hash_fails() {
    let state = TempDir::new().expect("a temp folder");
    let data = b"picture".repeat(40_000);
    let (transfers, device, _router, hash) = upload_pair(&data, state.path()).await;
    let cancel = CancellationToken::new();
    let size = data.len() as u64;

    for wrong in [size - 1, size + 1] {
        let pulled = transfers
            .pull_upload(device.id(), device.addr(), hash, wrong, &cancel)
            .await;
        assert!(pulled.is_err(), "size {wrong}");
    }

    let missing = Hash::new(b"not served");
    let pulled = transfers
        .pull_upload(device.id(), device.addr(), missing, 10, &cancel)
        .await;
    assert!(pulled.is_err());
    transfers.shutdown().await.expect("the transfers stop");
}
