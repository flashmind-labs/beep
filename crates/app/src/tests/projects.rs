use super::*;

#[test]
fn an_old_machine_finds_nothing() {
    assert!(unknown_op(&DesktopError::Api(ApiError::bad_request(
        "unknown op 169"
    ))));
    assert!(!unknown_op(&DesktopError::Api(ApiError::bad_request(
        "offline"
    ))));
}

#[tokio::test]
async fn a_project_listed_by_another_device_is_listed_here() {
    use crate::{App, Dirs};
    use beep_mesh::{DeviceKind, JOIN_ALPN, Key, Mesh, PEER_ALPN, transport_config};
    use beep_proto::node::mesh_state::{Place, ProjectRecord, StateValue};
    use iroh::{Endpoint, SecretKey, endpoint::presets, protocol::Router};
    use std::time::Duration;

    let (fleet, _dir) = crate::test_mac::start("Studio").await;
    let host = fleet.mesh().expect("a mesh");
    let ticket = host
        .invite(DeviceKind::Node, Duration::from_secs(60))
        .await
        .expect("a ticket");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let joined = tempfile::tempdir().expect("a folder");
    let other = Mesh::join(joined.path(), endpoint.clone(), &ticket, "build-box")
        .await
        .expect("the device joins");
    let (peer, join) = other.protocols();
    let _serving = Router::builder(endpoint.clone())
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();

    // The other device has the only checkout.
    let record = ProjectRecord {
        url: "https://example.com/example/repo".into(),
        ..ProjectRecord::default()
    };
    let place = Place {
        folder: "/srv/project".into(),
        imported_ms: 42,
        fork: None,
    };
    for (key, value) in [
        ("example/repo".to_owned(), record.to_bytes()),
        (format!("example/repo/{}", endpoint.id()), place.to_bytes()),
    ] {
        host.set(Key::Project(key), Some(value.expect("bytes")))
            .await
            .expect("recorded");
    }

    let session = beep_fleet::Session::new(fleet.reach().clone(), beep_fleet::Options::default())
        .expect("a session");
    let dirs = Dirs {
        data: Default::default(),
        cache: Default::default(),
        home: Default::default(),
    };
    let app = App::new(
        dirs,
        crate::test_mac::facts(),
        tokio::sync::mpsc::unbounded_channel().0,
    );
    app.manage(session);

    let machines = page::project_machines(app.state(), "example/repo".to_owned())
        .await
        .expect("the project is known")
        .expect("its machines");
    let there = machines
        .iter()
        .find(|machine| machine.machine_id == endpoint.id().to_string())
        .expect("the other device");

    assert_eq!(there.folder.as_deref(), Some("/srv/project"));
    let unknown = page::project_machines(app.state(), "example/gone".to_owned()).await;
    assert!(matches!(
        unknown,
        Err(DesktopError::Api(ApiError::NotFound {}))
    ));
}
