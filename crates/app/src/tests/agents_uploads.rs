use super::*;
use beep_mesh::transport_config;
use beep_proto::node::agent::UPLOAD_ALPN;
use iroh::{Endpoint, SecretKey, endpoint::presets, protocol::Router};
use iroh_blobs::{Hash, HashAndFormat, store::mem::MemStore};
use tempfile::TempDir;

async fn bind() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("an endpoint binds")
}

/// The app's uploads served from an endpoint, with a blob of `data` kept in
/// them by a tag.
async fn serving(dir: &TempDir, data: &[u8]) -> (Uploads, Endpoint, Router, Hash) {
    let app = bind().await;
    let uploads = Uploads::new(dir.path().to_owned());
    let router = Router::builder(app.clone())
        .accept(UPLOAD_ALPN, uploads.server())
        .spawn();
    let tag = uploads
        .cache
        .fs_store()
        .await
        .expect("the store opens")
        .blobs()
        .add_bytes(data.to_vec())
        .temp_tag()
        .await
        .expect("added");
    let hash = tag.hash();
    // The tag must outlive the test: the store is dropped with it.
    std::mem::forget(tag);
    (uploads, app, router, hash)
}

/// Whether `node` fetched `hash` from `app`.
async fn fetched(node: &Endpoint, app: &Endpoint, hash: Hash) -> bool {
    let store = MemStore::new();

    match node.connect(app.addr(), UPLOAD_ALPN).await {
        Ok(connection) => store
            .remote()
            .fetch(connection, HashAndFormat::raw(hash))
            .await
            .is_ok(),
        Err(_) => false,
    }
}

#[tokio::test]
async fn only_the_node_with_a_grant_fetches_only_the_granted_blob() {
    let dir = TempDir::new().expect("a temp folder");
    let data = b"upload".repeat(50_000);
    let (uploads, app, _router, hash) = serving(&dir, &data).await;
    let other = uploads
        .cache
        .fs_store()
        .await
        .expect("the store opens")
        .blobs()
        .add_bytes(b"not granted".to_vec())
        .await
        .expect("added")
        .hash;
    let (node, stranger) = (bind().await, bind().await);

    assert!(!fetched(&node, &app, hash).await, "no grant yet");

    let grant = uploads.grants.grant(node.id(), HashAndFormat::raw(hash));
    assert!(!fetched(&stranger, &app, hash).await, "another peer");
    assert!(!fetched(&node, &app, other).await, "another blob");
    assert!(fetched(&node, &app, hash).await);
    assert_eq!(
        beep_proto::watched::read(&grant.sent(), |sent| *sent),
        data.len() as u64
    );

    drop(grant);
    assert!(!fetched(&node, &app, hash).await, "the grant is gone");
}

#[test]
fn a_node_that_cannot_fetch_gets_the_parts_only_before_it_fetched_a_byte() {
    let refused = || Fetched::Refused("no shared folders".into());

    assert!(matches!(next(refused(), 0), Next::Parts));
    assert!(matches!(next(Fetched::Ended, 0), Next::Parts));
    assert!(matches!(next(refused(), 1), Next::Fail(_)));
    assert!(matches!(next(Fetched::Ended, 1), Next::Again));
    assert!(matches!(next(Fetched::Lost, 0), Next::Again));
    assert!(matches!(
        next(Fetched::Written("a".into()), 0),
        Next::Done(_)
    ));
}

#[tokio::test]
async fn staged_parts_must_continue_the_file() {
    let dir = TempDir::new().expect("a temp folder");
    let uploads = Uploads::new(dir.path().to_owned());
    let id = Uuid::new_v4();

    uploads.stage(id, 0, 6, b"abc").await.expect("first part");
    assert!(uploads.stage(id, 4, 6, b"ef").await.is_err(), "a gap");
    assert!(
        uploads.stage(id, 3, 4, b"def").await.is_err(),
        "past its size"
    );
    uploads.stage(id, 3, 6, b"def").await.expect("second part");
    assert_eq!(
        std::fs::read(uploads.staged(id)).expect("staged"),
        b"abcdef"
    );

    uploads.cancel(id).await;
    assert!(!uploads.staged(id).exists());
}

#[tokio::test]
async fn importing_a_blob_leaves_the_staged_file_for_the_parts_fallback() {
    let dir = TempDir::new().expect("a temp folder");
    let uploads = Uploads::new(dir.path().to_owned());
    let staged = dir.path().join("staged");
    std::fs::write(&staged, b"bytes").expect("staged");

    let _tag = uploads.import(&staged).await.expect("imported");

    // `parts` opens the staged file after a node that cannot fetch.
    assert_eq!(std::fs::read(&staged).expect("still staged"), b"bytes");
}
