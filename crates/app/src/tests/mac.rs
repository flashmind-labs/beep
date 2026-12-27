//! What the tests of this crate and of its hosts stand in with: a started Mac with its own
//! mesh, for those that need a `Fleet`, and a host that can tell nothing.

use crate::{HostFacts, fleet::Fleet};
use std::sync::Arc;

/// A Mac that has started on loopback, with no relay and no discovery.
pub async fn start(name: &str) -> (Arc<Fleet>, tempfile::TempDir) {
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

/// A host with no Downloads folder and no login item, where the user looks at nothing.
pub fn facts() -> HostFacts {
    HostFacts {
        version: "0.0.0".into(),
        name: std::sync::Arc::new(|| "build-box".into()),
        autostart: Box::new(|| false),
        permissions: Default::default,
        downloads: Box::new(|| None),
        looking_at: Box::new(Vec::new),
    }
}
