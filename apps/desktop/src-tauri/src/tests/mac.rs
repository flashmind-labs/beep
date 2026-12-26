//! A started Mac with its own mesh, for tests that need a `Fleet`.

use crate::fleet::Fleet;
use std::sync::Arc;

/// A Mac that has started on loopback, with no relay and no discovery.
pub(crate) async fn start(name: &str) -> (Arc<Fleet>, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::generate())
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let offers = beep_node::link::Offers::local(
        beep_node::agents::Parts::default(),
        beep_node::machine::provision::Provision::new(dir.path()),
    )
    .bound(&endpoint, dir.path(), name);
    let fleet = Arc::new(Fleet::new(endpoint, dir.path(), name, offers).await);
    fleet.run().await;
    (fleet, dir)
}
