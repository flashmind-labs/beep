use super::*;
use crate::agents::{
    kept_transcripts::SessionKey,
    outbox::{Draft, Kind, Outbox},
};
use crate::store::ui_storage::UiStorage;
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

fn bare_app(root: PathBuf) -> App {
    let dirs = Dirs {
        data: root.join("data"),
        cache: root.join("cache"),
        home: root,
    };

    App::new(dirs, crate::test_mac::facts(), mpsc::unbounded_channel().0)
}

#[tokio::test]
async fn a_stop_that_hangs_still_writes_what_is_kept() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("ui-storage.json");
    let storage = UiStorage::load(file.clone());
    storage.set("skin".into(), "calm".into());

    stop_within(Duration::from_millis(10), std::future::pending(), || {
        storage.flush();
    })
    .await;

    assert_eq!(UiStorage::load(file).all()["skin"], "calm");
}

/// A host's page may ask before `start`, and a window may close before it returns.
#[test]
fn a_prepared_app_answers_pages_and_closes_them() {
    let dir = tempfile::tempdir().expect("a folder");
    let app = bare_app(dir.path().to_owned());
    closed(&app, "a");
    let parts = Parts {
        version: "0.0.0",
        capabilities: Capabilities {
            local_host: true,
            metrics_recording: false,
            autostart: false,
            image_clipboard: false,
            desktop_control: false,
            option_taps: false,
            native_files: false,
            syncthing: false,
            plugins: false,
            forwards: false,
            app_window: false,
            voice: false,
            reports: false,
            login_sessions: false,
            auto_projects: false,
        },
        preview_origin: "https://beep.example.com/preview/".into(),
        extra: Vec::new(),
        always_lent: false,
        logs: None,
    };

    prepare(&app, &parts).expect("prepared");

    assert!(app.try_state::<Capabilities>().is_some());
    assert!(app.try_state::<agents::artifacts::Pages>().is_some());
    closed(&app, "a");
}

/// A window's page reads a message's files; the page goes before it hands them over.
#[tokio::test]
async fn a_window_that_closes_or_reloads_fails_what_it_was_reading() {
    for gone in [closed as fn(&App, &str), reloaded] {
        let dir = tempfile::tempdir().expect("a folder");
        let app = bare_app(dir.path().to_owned());
        let outbox = Arc::new(Outbox::load(
            dir.path().join("outbox"),
            dir.path().join("cache"),
            tokio::runtime::Handle::current(),
        ));
        app.manage(outbox.clone());
        let session = SessionKey {
            machine_id: "build-box".into(),
            agent: "claude".into(),
            session: "s1".into(),
        };
        outbox.with(|held| {
            held.push(
                &session,
                Draft {
                    how: Kind::Prompt,
                    text: "look".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    root: String::new(),
                    mentions: Vec::new(),
                    resume: None,
                    seen: None,
                    reading: Some("read-1".into()),
                    window: "a".into(),
                },
            )
        });
        let state = || outbox.with(|held| held.listed(&session)).rows[0].state;

        gone(&app, "b");
        assert_eq!(state(), "reading");
        gone(&app, "a");
        assert_eq!(state(), "failed");
    }
}
