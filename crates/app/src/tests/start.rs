use super::*;
use crate::{Body, Call, Channel, Dirs, Ran, Sink};
use beep_mesh::Key;
use beep_proto::node::mesh_state::{ProjectRecord, StateValue};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tokio::{sync::mpsc, task::yield_now, time::timeout};

const LIMIT: Duration = Duration::from_secs(20);

/// An app holding what `closed` clears and what the follows read, and its view `a`.
fn app(fleet: &Arc<Fleet>, root: PathBuf) -> App {
    let dirs = Dirs {
        data: root.clone(),
        cache: root.clone(),
        home: root.clone(),
    };
    let app = App::new(dirs, crate::test_mac::facts(), mpsc::unbounded_channel().0);
    let session = beep_fleet::Session::new(fleet.reach().clone(), beep_fleet::Options::default())
        .expect("a session");
    app.manage(fleet.clone());
    app.manage(session);
    app.manage(Arc::new(fleet::session_mirror::SessionMirror::start(
        fleet::session_mirror::Desk {
            app: app.clone(),
            fleet: fleet.clone(),
        },
        Vec::new(),
    )));
    app.manage(fleet::view_signal::ViewSignal::new().0);
    app.manage(fleet::events::Events::default());
    app.manage(fleet::outbox::WindowOutbox::new(fleet.id()));
    app.manage(OnScreen::default());
    app.manage(agents::follow::Follows::default());
    app.manage(Arc::new(agents::kept_transcripts::KeptTranscripts::new(
        app.dirs().data.join("transcripts"),
    )));
    app.manage(agents::kept_transcripts::AgentsShown::default());
    app.manage(projects::live::Followed::default());
    app.manage(projects::team_live::TeamLive::default());
    app.manage(fleet::session_lists::SessionLists::start(
        app.clone(),
        fleet.clone(),
    ));
    app.manage(machines::terminals::Attached::default());
    app.manage(machines::devices::Attached::default());
    app.open_view(
        "a",
        Sink {
            emit: Box::new(|_, _| true),
            visible: Box::new(|| true),
        },
    );
    app
}

/// Command `name` from view `a`.
fn command(app: &App, name: &str, args: Value) -> BoxFuture<'static, Result<(), Value>> {
    let call = Call {
        app: app.clone(),
        view: app.view("a").expect("the view is open"),
        args: args.as_object().cloned().expect("an object"),
        channels: Arc::new(|_| Some(Channel::<Body>::new(|_| Ok(())))),
    };
    let Ran::Later(running) = crate::run(name, call) else {
        panic!("{name} is unknown");
    };

    Box::pin(async move { running.await.map(drop) })
}

#[tokio::test]
async fn a_closed_view_leaves_nothing() {
    let (mac, dir) = crate::test_mac::start("build-box").await;
    let record = ProjectRecord {
        url: "https://example.com/example/repo".into(),
        ..ProjectRecord::default()
    };
    mac.mesh()
        .expect("a mesh")
        .set(
            Key::Project("example/repo".into()),
            Some(record.to_bytes().expect("bytes")),
        )
        .await
        .expect("recorded");
    let app = app(&mac, dir.path().to_owned());

    let project = json!({ "projectId": beep_fleet::project_id("example/repo") });
    command(&app, "follow_project", project)
        .await
        .expect("follows the project");

    // A follow registers its window before it first waits.
    let session = json!({
        "id": uuid::Uuid::new_v4(), "machineId": mac.id().to_string(), "agent": "codex",
        "session": "s1", "last": 10, "after": null, "onEvent": "__CHANNEL__:1",
    });
    let mut following = command(&app, "agent_follow", session);
    assert!(futures::poll!(&mut following).is_pending());

    let topics = json!({
        "id": uuid::Uuid::new_v4(), "onEvent": "__CHANNEL__:2",
        "topics": [{ "machine": null, "topic": "machines" }],
    });
    let watching = tokio::spawn(command(&app, "mesh_watch", topics));
    timeout(LIMIT, async {
        while !app.state::<fleet::outbox::WindowOutbox>().has_window("a") {
            yield_now().await;
        }
    })
    .await
    .expect("the reader registers");

    assert!(app.state::<agents::follow::Follows>().holds("a"));
    assert!(app.state::<projects::live::Followed>().holds("a"));

    closed(&app, "a");

    assert!(app.view("a").is_none());
    assert!(!app.state::<agents::follow::Follows>().holds("a"));
    assert!(!app.state::<projects::live::Followed>().holds("a"));
    assert!(!app.state::<fleet::outbox::WindowOutbox>().has_window("a"));
    timeout(LIMIT, following)
        .await
        .expect("the follow ends")
        .ok();
    timeout(LIMIT, watching)
        .await
        .expect("the watch ends")
        .expect("it does not panic")
        .ok();
}
