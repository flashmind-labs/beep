//! What a window hears through `mesh_watch`, and when the command ends.

use super::super::tests::{LIMIT, bind, offers, online, start, until};
use crate::{
    App, Body, Call, Channel, Dirs, Ran, Reply, Sink,
    fleet::{
        Fleet,
        events::Events,
        outbox::WindowOutbox,
        session_mirror::{Desk, SessionMirror},
        view_signal::ViewSignal,
    },
};
use beep_mesh::{
    DeviceKind,
    machine::terminals::{self, Kept},
};
use beep_proto::node::terminal::Size;
use futures::future::BoxFuture;
use iroh::SecretKey;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::{sync::mpsc, task::yield_now, time::timeout};

type Ended = Result<Reply, Value>;

/// An app holding what `mesh_watch` reads, and its view `a`.
fn app(fleet: &Arc<Fleet>, root: PathBuf) -> App {
    let (host, _) = mpsc::unbounded_channel();
    let app = App::new(
        Dirs {
            data: root.clone(),
            cache: root.clone(),
            home: root.clone(),
        },
        crate::test_mac::facts(),
        host,
    );
    let session = beep_fleet::Session::new(fleet.reach().clone(), beep_fleet::Options::default())
        .expect("a session");
    app.manage(session);
    app.manage(Arc::new(SessionMirror::start(
        Desk {
            app: app.clone(),
            fleet: fleet.clone(),
        },
        Vec::new(),
    )));
    app.manage(ViewSignal::new().0);
    app.manage(Events::default());
    app.manage(WindowOutbox::new(fleet.id()));
    app.manage(fleet.clone());
    app.open_view(
        "a",
        Sink {
            emit: Box::new(|_, _| true),
            visible: Box::new(|| true),
        },
    );
    app
}

/// `mesh_watch` of `topics` from view `a`, sending its updates to `heard`.
fn watch(
    app: &App,
    topics: Value,
    heard: mpsc::UnboundedSender<Value>,
) -> BoxFuture<'static, Ended> {
    let call = Call {
        app: app.clone(),
        view: app.view("a").expect("the view is open"),
        args: json!({
            "id": uuid::Uuid::new_v4(),
            "topics": topics,
            "onEvent": "__CHANNEL__:1",
        })
        .as_object()
        .cloned()
        .expect("an object"),
        channels: Arc::new(move |_| {
            let heard = heard.clone();
            Some(Channel::new(move |body| {
                if let Body::Json(update) = body {
                    let _ = heard.send(serde_json::from_str(update.get()).expect("JSON"));
                }
                Ok(())
            }))
        }),
    };
    let Ran::Later(watching) = crate::run("mesh_watch", call) else {
        panic!("mesh_watch is unknown");
    };
    watching
}

/// The next update `wanted` takes.
async fn update(
    heard: &mut mpsc::UnboundedReceiver<Value>,
    wanted: impl Fn(&Value) -> bool,
) -> Value {
    timeout(LIMIT, async {
        loop {
            let update = heard.recv().await.expect("the channel is open");

            if wanted(&update) {
                return update;
            }
        }
    })
    .await
    .expect("the update comes")
}

#[tokio::test]
async fn a_closed_view_ends_its_mesh_watch() {
    let mac = start("build-box").await;
    let app = app(&mac.fleet, mac.dir.path().to_owned());
    let (heard, _updates) = mpsc::unbounded_channel();
    let watching = tokio::spawn(watch(
        &app,
        json!([{ "machine": null, "topic": "machines" }]),
        heard,
    ));
    timeout(Duration::from_secs(10), async {
        while !app.state::<WindowOutbox>().has_window("a") {
            yield_now().await;
        }
    })
    .await
    .expect("the reader registers");

    app.close_view("a");

    let reply = timeout(Duration::from_secs(1), watching)
        .await
        .expect("the command returns")
        .expect("the command does not panic");
    assert!(matches!(reply, Ok(Reply::Json(json)) if json.get() == "null"));
    assert!(!app.state::<WindowOutbox>().has_window("a"));
}

#[tokio::test]
async fn another_machines_sessions_and_terminals_reach_a_window_without_a_new_read() {
    let mac = start("build-box").await;
    // Built by hand: the host of a node also forwards its machine's own changes, as the app's
    // `Machine` does.
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = bind(&SecretKey::generate()).await;
    let offers = offers(&dir, &endpoint, "gpu-box");
    let _events = offers.agents.events.forward_system();
    let other = Fleet::new(endpoint, dir.path(), "gpu-box", offers).await;
    other.run().await;
    let ticket = mac
        .fleet
        .invite(DeviceKind::Desktop)
        .await
        .expect("a ticket is minted");
    other.join(&ticket, "gpu-box").await.expect("joins");
    let id = other.id();
    until(&mac.fleet.mesh().expect("the mesh is open"), |mesh| {
        online(mesh, id)
    })
    .await;
    let app = app(&mac.fleet, mac.dir.path().to_owned());
    let (heard, mut updates) = mpsc::unbounded_channel();
    let machine = id.to_string();
    let watching = tokio::spawn(watch(
        &app,
        json!([
            { "machine": machine, "topic": "agents" },
            { "machine": machine, "topic": "terminals" },
        ]),
        heard,
    ));
    // The two lists as they stand, in either order.
    let first = update(&mut updates, |_| true).await;
    let second = update(&mut updates, |update| update["topic"] != first["topic"]).await;
    let mut topics = [&first["topic"], &second["topic"]];
    topics.sort_by_key(|topic| topic.to_string());
    assert_eq!(topics, ["agents.*", "terminals.*"]);
    assert_eq!(first["machine_id"], machine);
    assert_eq!(second["machine_id"], machine);

    let client = mac.fleet.client(id).await.expect("connected");
    let task = terminals::open(&client, None, None, Size::clamped(80, 24))
        .await
        .expect("a terminal opens");
    let opened = format!("\"id\":{}", task.id.0);
    update(&mut updates, |update| {
        update["topic"] == "terminals.*" && update["data"].to_string().contains(&opened)
    })
    .await;

    terminals::stop(
        &client,
        &Kept {
            task: task.id.0,
            pty: true,
            command: &task.command,
        },
    )
    .await
    .expect("the terminal stops");
    app.close_view("a");
    let _ = watching.await;
}
