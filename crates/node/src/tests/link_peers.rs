use super::*;
use beep_mesh::PeerClient;
use iroh::Endpoint;
use iroh_tickets::Ticket;

/// `mesh leave` run while a `mesh join` is still at it.
#[tokio::test]
async fn a_leave_during_a_join_waits_for_it_and_leaves() {
    use beep_mesh::{JOIN_ALPN, PEER_ALPN};
    use iroh::{SecretKey, protocol::Router};
    let bind = || async {
        Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(SecretKey::generate())
            .bind()
            .await
            .expect("the endpoint binds")
    };
    let (desktop, node) = (bind().await, bind().await);
    let desktop_dir = tempfile::tempdir().expect("temp dir");
    let mesh = Mesh::create(desktop_dir.path(), desktop.clone(), "desktop")
        .await
        .expect("the mesh is created");
    let (peer, join) = mesh.protocols();
    let _desktop_router = Router::builder(desktop)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();
    let ticket = mesh
        .invite(DeviceKind::Node, Duration::from_secs(60))
        .await
        .expect("a ticket")
        .encode_string();
    let node_dir = tempfile::tempdir().expect("temp dir");
    let peers = Peers::new(Offers::default().bound(&node, node_dir.path(), "box")).await;

    // The join is polled first, so the leave comes while it runs.
    let (joined, left) = tokio::join!(peers.join(&ticket), peers.forget());

    joined.expect("the node joins");
    left.expect("the node leaves");
    assert!(!peers.is_member());
    let kept = Mesh::open(node_dir.path(), node.clone())
        .await
        .expect("the folder reads");
    assert!(kept.is_none(), "the folder holds a mesh still");
}

struct ChannelPair {
    desktop: Mesh,
    peers: Peers,
    endpoint: Endpoint,
    _routers: (iroh::protocol::Router, iroh::protocol::Router),
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

async fn channel_pair() -> ChannelPair {
    use beep_mesh::{JOIN_ALPN, PEER_ALPN};
    use iroh::{SecretKey, protocol::Router};
    let bind = || async {
        Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(SecretKey::generate())
            .transport_config(beep_mesh::transport_config())
            .bind()
            .await
            .unwrap()
    };
    let (desktop_endpoint, endpoint) = (bind().await, bind().await);
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let desktop = Mesh::create(dirs.0.path(), desktop_endpoint.clone(), "desktop")
        .await
        .unwrap();
    let (peer, join) = desktop.protocols();
    let desktop_router = Router::builder(desktop_endpoint)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();
    let ticket = desktop
        .invite(DeviceKind::Node, Duration::from_secs(60))
        .await
        .unwrap();
    let peers = Peers::new(Offers::default().bound(&endpoint, dirs.1.path(), "node")).await;
    let node_router = crate::link::mount(&peers, Router::builder(endpoint.clone())).spawn();
    peers.join(&ticket.encode_string()).await.unwrap();
    let mut changes = desktop.updates();
    timeout(Duration::from_secs(30), async {
        while desktop.peer(endpoint.id()).is_none() {
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    ChannelPair {
        desktop,
        peers,
        endpoint,
        _routers: (desktop_router, node_router),
        _dirs: dirs,
    }
}

#[tokio::test]
async fn dedicated_peer_protocols_reuse_connections_and_close_when_membership_ends() {
    use beep_proto::node::{
        commands,
        events::{self, CallReply, Operation, Topic, Value},
        process, subscriptions,
    };
    let pair = channel_pair().await;
    let peer = pair.endpoint.id();
    let client = PeerClient::over(pair.desktop.clone(), peer);
    let (mut command_tx, mut command_rx) = client.open_commands().await.unwrap();
    let command = pair.desktop.command_connection(peer).await.unwrap();
    assert_eq!(command.alpn(), commands::ALPN);

    let topic = Topic::keyed("plugin", "example");
    pair.peers
        .channel_offers()
        .agents
        .events
        .publish(topic.clone(), vec![1])
        .unwrap();
    let (mut tx, mut rx) = client.open_subscriptions().await.unwrap();
    tx.send(&subscriptions::Request::Watch {
        id: 1,
        topic: topic.clone(),
        queries: vec![],
        deltas: false,
        query_deltas: false,
    })
    .await
    .unwrap();
    assert_eq!(
        rx.recv::<subscriptions::Reply>().await.unwrap(),
        Some(subscriptions::Reply::Watching { id: 1 })
    );
    assert!(
        matches!(rx.recv::<subscriptions::Reply>().await.unwrap(), Some(subscriptions::Reply::Snapshot(value)) if value.topic == topic && value.value == Value::Plugin(vec![1]))
    );
    let connection = pair.desktop.subscription_connection(peer).await.unwrap();
    assert_ne!(connection.stable_id(), command.stable_id());
    assert_eq!(connection.alpn(), subscriptions::ALPN);
    let (mut extra_tx, mut extra_rx) = client.open_subscriptions().await.unwrap();
    extra_tx
        .send(&subscriptions::Request::Ping { id: 7 })
        .await
        .unwrap();
    assert_eq!(
        extra_rx.recv::<subscriptions::Reply>().await.unwrap(),
        Some(subscriptions::Reply::Pong { id: 7 })
    );
    assert_eq!(
        connection.stable_id(),
        pair.desktop
            .subscription_connection(peer)
            .await
            .unwrap()
            .stable_id()
    );

    command_tx
        .send(&commands::Request::Call {
            id: 2,
            operation: Box::new(Operation::Process(process::Request::List {})),
        })
        .await
        .unwrap();
    assert!(
        matches!(command_rx.recv::<commands::Reply>().await.unwrap(), Some(commands::Reply::Result { id: 2, reply }) if matches!(*reply, CallReply::Process(_)))
    );

    let sessions: beep_proto::node::agent::SessionsReply = client
        .call(
            beep_proto::node::agent::SESSIONS_PROTOCOL,
            &beep_proto::node::agent::SessionsRequest::ListAll {},
        )
        .await
        .unwrap();
    assert!(matches!(
        sessions,
        beep_proto::node::agent::SessionsReply::Sessions { .. }
    ));
    assert_eq!(
        command.stable_id(),
        pair.desktop
            .command_connection(peer)
            .await
            .unwrap()
            .stable_id()
    );

    // Released phones keep their existing inbound events/1 protocol.
    let released = PeerClient::new(pair.desktop.peer(peer).unwrap());
    let (_tx, mut rx) = released
        .open_sending(
            events::PROTOCOL,
            &events::Request::Watch {
                id: 1,
                topics: vec![Topic::new("agents")],
                queries: vec![],
            },
        )
        .await
        .unwrap();
    assert_eq!(
        rx.recv::<events::Reply>().await.unwrap(),
        Some(events::Reply::Ready)
    );

    let stranger = Endpoint::builder(iroh::endpoint::presets::Minimal)
        .bind()
        .await
        .unwrap();
    for alpn in [commands::ALPN, subscriptions::ALPN] {
        let connection = stranger.connect(pair.endpoint.addr(), alpn).await.unwrap();
        timeout(Duration::from_secs(5), connection.closed())
            .await
            .unwrap();
    }

    timeout(Duration::from_secs(10), pair.peers.leave())
        .await
        .unwrap();
    timeout(Duration::from_secs(5), command.closed())
        .await
        .unwrap();
    timeout(Duration::from_secs(5), connection.closed())
        .await
        .unwrap();
    // The stream the node was serving to the peer ends with the leave.
    timeout(Duration::from_secs(5), async {
        while let Ok(Some(_)) = rx.recv::<events::Reply>().await {}
    })
    .await
    .unwrap();
}

/// A node that left its mesh serves none of its teams any more.
#[tokio::test]
async fn leaving_the_mesh_forgets_the_teams() {
    use beep_proto::team::{Member, TeamRecord, TeamRepo};
    use iroh::{EndpointAddr, SecretKey, endpoint::presets};
    let dir = tempfile::tempdir().expect("temp dir");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .bind()
        .await
        .expect("the endpoint binds");
    let peers = Peers::new(Offers::default().bound(&endpoint, dir.path(), "box")).await;
    let repo: TeamRepo = "github.com/org/repo".parse().expect("a repo");
    let alice = Member {
        login: "alice".parse().expect("a login"),
        mesh: SecretKey::generate().public(),
        devices: vec![EndpointAddr::new(endpoint.id())],
        joined_at: std::time::SystemTime::now(),
        admitted_by: None,
        proof: None,
    };
    peers.inner.team.with(|rosters| {
        rosters.refresh([(repo.clone(), TeamRecord::new(repo.clone(), vec![alice]))].into());
    });
    peers.inner.team.publish(|served| {
        served.boards.set(&repo, Vec::new());
        served.gateways.insert(repo.clone(), endpoint.id());
    });

    peers.leave().await;

    peers
        .inner
        .team
        .with(|rosters| assert!(rosters.get(&repo).is_none()));
    assert!(
        !peers
            .inner
            .team
            .served(|served| served.boards.serves(&repo))
    );
    assert!(peers.inner.team.served(|served| served.gateways.is_empty()));
}
