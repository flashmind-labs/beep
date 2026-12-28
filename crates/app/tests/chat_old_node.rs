//! A node from before folds answers with whole entries: the app sends it
//! nothing it does not know, and has nothing to ask it for.

#![cfg(all(unix, not(any(target_os = "android", target_os = "ios"))))]

mod chat_app;
#[path = "../src/tests/scratch_home.rs"]
mod scratch_home;

use beep_mesh::{DeviceKind, JOIN_ALPN, Mesh, PEER_ALPN, transport_config};
use beep_proto::node::{
    Opened,
    agent::{
        Entry, EntryKind, ExternalSession, FollowControl, FollowSession, SESSION_FOLLOW_PROTOCOL,
        SessionCursor, SessionSnapshot, SessionSource, SessionUpdate,
    },
    commands, link,
};
use chat_app::{Followed, LIMIT, call, environment, started};
use iroh::{
    Endpoint, SecretKey,
    endpoint::{Connection, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};
use uuid::Uuid;

/// The session follow of a node that knows no detail but `Full`; what the
/// app then sends goes to the channel.
#[derive(Clone, Debug)]
struct OldNode(mpsc::UnboundedSender<FollowControl>);

impl ProtocolHandler for OldNode {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        while let Ok((send, recv)) = connection.accept_bi().await {
            let (mut tx, mut rx) = link(send, recv);
            let sent = self.0.clone();
            tokio::spawn(async move {
                let Ok(Some(commands::Open::Session { protocol, .. })) = rx.recv().await else {
                    return;
                };

                if protocol != SESSION_FOLLOW_PROTOCOL
                    || tx.send(&Opened::Ready {}).await.is_err()
                    || !matches!(rx.recv::<FollowSession>().await, Ok(Some(_)))
                {
                    return;
                }

                let page = SessionUpdate::Snapshot(Box::new(snapshot()));

                if tx.send(&page).await.is_err() {
                    return;
                }

                while let Ok(Some(control)) = rx.recv::<FollowControl>().await {
                    let _ = sent.send(control);
                }
            });
        }

        Ok(())
    }
}

fn snapshot() -> SessionSnapshot {
    let entries = vec![
        Entry::new(EntryKind::User, "go".into()),
        Entry::new(EntryKind::Tool, "make [in_progress]\nall of it".into()),
    ];

    SessionSnapshot {
        source: SessionSource::External(Box::new(ExternalSession {
            id: "s".into(),
            agent: "claude".into(),
            cwd: "/srv/project".into(),
            ..ExternalSession::default()
        })),
        cursor: SessionCursor {
            start: 0,
            next: entries.len() as u64,
            fingerprint: String::new(),
            prefix_next: 0,
            prefix_fingerprint: String::new(),
        },
        entries,
        earlier: 0,
        resumed: false,
        controls: true,
        detail: Default::default(),
    }
}

#[test]
fn a_node_that_serves_whole_entries_is_asked_nothing() {
    let root = tempfile::tempdir().expect("a folder");
    environment("/usr/bin:/bin");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime");

    runtime.block_on(async {
        let (app, fleet, view, running) = started(root.path()).await;
        let (sent, mut controls) = mpsc::unbounded_channel();
        let ticket = fleet
            .mesh()
            .expect("a mesh")
            .invite(DeviceKind::Node, Duration::from_secs(60))
            .await
            .expect("a ticket");
        let endpoint = Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::generate())
            .transport_config(transport_config())
            .bind()
            .await
            .expect("the endpoint binds");
        let folder = root.path().join("old");
        let mesh = Mesh::join(&folder, endpoint.clone(), &ticket, "old-box")
            .await
            .expect("it joins");
        let (peer, join) = mesh.protocols();
        let _router = Router::builder(endpoint.clone())
            .accept(PEER_ALPN, peer)
            .accept(JOIN_ALPN, join)
            .accept(commands::ALPN, OldNode(sent))
            .spawn();

        let quiet = mpsc::unbounded_channel().0;
        let id = Uuid::new_v4();
        let (page, updates) = mpsc::unbounded_channel();
        let args = json!({
            "id": id, "machineId": endpoint.id().to_string(), "agent": "claude",
            "session": "s", "last": 50, "onEvent": "__CHANNEL__:1",
        });
        let task = tokio::spawn({
            let (app, view) = (app.clone(), view.clone());
            async move { call(&app, &view, &page, "agent_follow", args).await }
        });
        let mut followed = Followed {
            updates,
            earlier: 0,
            entries: Vec::new(),
            cursor: Value::Null,
        };
        followed.until("the chat", |rows, _| rows.len() == 2).await;
        // Whole, so the window has no row to open.
        assert!(
            followed.entries[1]["text"]
                .as_str()
                .is_some_and(|text| text.contains("all of it"))
        );
        assert!(followed.entries[1].get("tool").is_none_or(Value::is_null));

        // A running call shown open asks for nothing: what follows it is all
        // the node gets.
        let open = json!({ "id": id, "at": [1] });
        call(&app, &view, &quiet, "agent_open_running", open).await;

        for shown in [Some(id), None] {
            let show = json!({ "id": shown });
            call(&app, &view, &quiet, "agent_follow_show", show).await;
            let control = timeout(LIMIT, controls.recv()).await.expect("in time");
            assert_eq!(control, Some(FollowControl::Shown(shown.is_some())));
        }

        call(&app, &view, &quiet, "agent_unfollow", json!({ "id": id })).await;
        task.await.expect("the follow ends");
        running.stop(Duration::from_secs(5)).await;
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
}
