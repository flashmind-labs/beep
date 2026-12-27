use super::*;
use crate::Machines;
use beep_mesh::{Mesh, transport_config};
use beep_proto::node::mesh_state::StateValue;
use beep_proto::{
    ModelId,
    node::harness::{AutoCompact, HarnessDriver},
};
use iroh::{Endpoint, endpoint::presets};
use tempfile::TempDir;

/// The checkout records `acme/widget`'s sync record needs to name a machine.
async fn checkouts(mesh: &Mesh, machines: impl Iterator<Item = &EndpointId>) {
    for machine in machines {
        let place = beep_proto::node::mesh_state::Place {
            folder: "/srv/widget".to_owned(),
            imported_ms: 1,
            fork: None,
        };
        mesh.set(
            Key::Project(format!("acme/widget/{machine}")),
            Some(place.to_bytes().unwrap()),
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn master_pause_preserves_preferences_and_resumes_new_projects() {
    let dir = TempDir::new().unwrap();
    let endpoint = Endpoint::builder(presets::Minimal)
        .transport_config(transport_config())
        .bind()
        .await
        .unwrap();
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .unwrap();
    let desk = Desk::open(Machines::for_tests(mesh.clone())).await.unwrap();
    for (name, paused) in [
        ("acme/one", false),
        ("acme/two", false),
        ("acme/paused", true),
    ] {
        mesh.set(
            Key::Sync(name.into()),
            Some(
                SyncSpec {
                    paused,
                    ..SyncSpec::default()
                }
                .to_bytes()
                .unwrap(),
            ),
        )
        .await
        .unwrap();
    }
    assert!(desk.project_sync_enabled());
    desk.set_project_sync_enabled(false).await.unwrap();
    assert!(!desk.project_sync_enabled());
    assert!(
        scan::<SyncSpec>(&mesh, "sync/")
            .iter()
            .all(|(_, spec)| spec.paused)
    );
    // Retrying disable must not treat the master pause as each project's preference.
    desk.set_project_sync_enabled(false).await.unwrap();
    mesh.set(
        Key::Sync("acme/new".into()),
        Some(
            SyncSpec {
                paused: true,
                ..SyncSpec::default()
            }
            .to_bytes()
            .unwrap(),
        ),
    )
    .await
    .unwrap();
    desk.pause_sync("acme/one", true).await.unwrap();
    desk.set_project_sync_enabled(true).await.unwrap();
    assert!(desk.project_sync_enabled());
    assert!(
        read::<SyncSpec>(&mesh, &Key::Sync("acme/one".into()))
            .unwrap()
            .paused
    );
    assert!(
        read::<SyncSpec>(&mesh, &Key::Sync("acme/paused".into()))
            .unwrap()
            .paused
    );
    assert!(
        !read::<SyncSpec>(&mesh, &Key::Sync("acme/two".into()))
            .unwrap()
            .paused
    );
    assert!(
        !read::<SyncSpec>(&mesh, &Key::Sync("acme/new".into()))
            .unwrap()
            .paused
    );
    endpoint.close().await;
}

#[tokio::test]
async fn a_one_machine_record_with_rules_survives_a_start() {
    let dir = TempDir::new().unwrap();
    let endpoint = Endpoint::builder(presets::Minimal)
        .transport_config(transport_config())
        .bind()
        .await
        .unwrap();
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .unwrap();
    checkouts(&mesh, [mesh.me()].iter()).await;
    mesh.set(
        Key::Project("acme/widget".into()),
        Some(crate::records::ProjectRecord::default().to_bytes().unwrap()),
    )
    .await
    .unwrap();
    let desk = Desk::open(Machines::for_tests(mesh.clone())).await.unwrap();
    desk.project_sync_rules("acme/widget", Some("*.bin".to_owned()))
        .await
        .unwrap();

    desk.sync_all_checkouts().await.unwrap();

    let held = read::<SyncSpec>(&mesh, &Key::Sync("acme/widget".into()));
    assert_eq!(held.map(|spec| spec.rules).as_deref(), Some("*.bin"));
    endpoint.close().await;
}

#[tokio::test]
async fn two_harness_saves_at_once_keep_both_fields() {
    let dir = TempDir::new().unwrap();
    let endpoint = Endpoint::builder(presets::Minimal)
        .transport_config(transport_config())
        .bind()
        .await
        .unwrap();
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .unwrap();
    let desk = Desk::open(Machines::for_tests(mesh)).await.unwrap();

    let model = ModelId::from("some-model");
    let compact = AutoCompact {
        enabled: true,
        percent: Some(50),
        tokens: None,
    };
    let (a, b) = tokio::join!(
        desk.save_harness_default_model("codex", Some(model.clone())),
        desk.save_harness_compact("codex", Some(compact)),
    );
    a.unwrap();
    b.unwrap();

    assert_eq!(desk.harness_default_model("codex").unwrap(), Some(model));
    assert_eq!(desk.harness_compact("codex").unwrap(), Some(compact));

    // Only Claude Code and Codex run directly; the choice keeps the other
    // settings.
    assert!(
        desk.save_harness_driver("agy", HarnessDriver::Direct)
            .await
            .is_err()
    );
    desk.save_harness_driver("codex", HarnessDriver::Direct)
        .await
        .unwrap();
    assert_eq!(desk.harness_driver("codex").unwrap(), HarnessDriver::Direct);
    assert_eq!(desk.harness_driver("claude").unwrap(), HarnessDriver::Acp);
    assert_eq!(desk.harness_compact("codex").unwrap(), Some(compact));
}
