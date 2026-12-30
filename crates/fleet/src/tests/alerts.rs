use super::*;
use beep_mesh::{DeviceKind, JOIN_ALPN, PEER_ALPN, transport_config};
use beep_proto::node::{
    Opened,
    agent::{Alert, AlertKind, OptionKind, Question},
    commands, link,
};
use beep_proto::watched;
use iroh::{
    Endpoint, SecretKey,
    endpoint::{Connection, RecvStream, SendStream, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(60);

struct Dev {
    mesh: Mesh,
    id: EndpointId,
    _router: Router,
    _dir: TempDir,
}

/// The first desktop of a mesh, or a node that joins `from`'s.
async fn dev(from: Option<&Dev>, name: &str, serves: Serves) -> Dev {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(key.clone())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let mesh = match from {
        None => Mesh::create(dir.path(), endpoint.clone(), name)
            .await
            .expect("the mesh is created"),
        Some(from) => {
            let ticket = from
                .mesh
                .invite(DeviceKind::Node, Duration::from_secs(3600))
                .await
                .expect("a ticket");
            Mesh::join(dir.path(), endpoint.clone(), &ticket, name)
                .await
                .expect("the device joins")
        }
    };
    let (peer, join) = mesh.protocols();
    Dev {
        id: key.public(),
        _router: Router::builder(endpoint)
            .accept(PEER_ALPN, peer)
            .accept(JOIN_ALPN, join)
            .accept(commands::ALPN, serves)
            .spawn(),
        mesh,
        _dir: dir,
    }
}

fn asking() -> Alert {
    Alert {
        session: "s1".into(),
        agent: "claude".into(),
        title: None,
        cwd: "/srv/project".into(),
        kind: AlertKind::Asks {
            question: Question {
                id: 3,
                text: "Run cargo test".into(),
                detail: None,
                options: vec![
                    AnswerOption {
                        id: "allow".into(),
                        name: "Allow".into(),
                        kind: OptionKind::AllowOnce,
                    },
                    AnswerOption {
                        id: "deny".into(),
                        name: "Deny".into(),
                        kind: OptionKind::RejectOnce,
                    },
                ],
            },
        },
    }
}

/// What a device does with the session streams a peer opens on the commands ALPN.
#[derive(Clone, Debug)]
enum Serves {
    /// A node: tells the alert to whoever follows its alerts and holds every follow open.
    Alert(Alert),
    Nothing,
}

impl ProtocolHandler for Serves {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        while let Ok((send, recv)) = connection.accept_bi().await {
            tokio::spawn(self.clone().serve(send, recv));
        }

        Ok(())
    }
}

impl Serves {
    async fn serve(self, send: SendStream, recv: RecvStream) {
        let Serves::Alert(alert) = self else {
            return;
        };
        let (mut tx, mut rx) = link(send, recv);
        let Ok(Some(commands::Open::Session { protocol, .. })) = rx.recv().await else {
            return;
        };

        if protocol != SESSIONS_PROTOCOL || tx.send(&Opened::Ready {}).await.is_err() {
            return;
        }

        let alerts = match rx.recv::<SessionsRequest>().await {
            Ok(Some(SessionsRequest::FollowAlerts {})) => true,
            Ok(Some(SessionsRequest::FollowRuns {})) => false,
            _ => return,
        };

        if alerts && tx.send(&SessionsReply::Alert { alert }).await.is_err() {
            return;
        }
        // Held open until the follower goes.
        while let Ok(Some(_)) = rx.recv::<commands::Open>().await {}
    }
}

/// A desktop and a node that asks `asking()`.
async fn two() -> (Dev, Dev) {
    let desktop = dev(None, "Studio", Serves::Nothing).await;
    let node = dev(Some(&desktop), "build-box", Serves::Alert(asking())).await;
    let mut updates = desktop.mesh.updates();
    timeout(LIMIT, async {
        loop {
            watched::read_and_update(&mut updates, |_| ());

            if desktop
                .mesh
                .devices()
                .iter()
                .any(|d| d.device.id == node.id && d.online)
            {
                return;
            }

            updates.changed().await.expect("the mesh is alive");
        }
    })
    .await
    .expect("the node comes online");
    (desktop, node)
}

#[tokio::test]
async fn a_machines_question_arrives_with_its_options() {
    let (desktop, node) = two().await;
    let (following, mut heard) = follow(
        Machines::for_tests(desktop.mesh.clone()),
        desktop.mesh.clone(),
    );
    let following = tokio::spawn(following);
    let (key, notice, options) = timeout(LIMIT, async {
        loop {
            if let Heard::Notice {
                key,
                notice,
                options,
            } = heard.recv().await.expect("the feed follows")
            {
                return (key, notice, options);
            }
        }
    })
    .await
    .expect("a notice came in time");
    assert_eq!(key.question, Some(3));
    assert_eq!(key.machine_id, node.id.to_string());
    assert_eq!(key.machine_name, "build-box");
    assert_eq!(notice.title, "project");
    assert_eq!(options.len(), 2);
    drop(heard);
    timeout(LIMIT, following)
        .await
        .expect("following ends once nobody listens")
        .expect("the task ends cleanly");
}
