//! A window's terminal through the commands, on the node of this computer.
//!
//! A test binary of its own: the node's terminals are one per process, and they stop with
//! the runtime that first used them.

#![cfg(all(unix, desktop))]

use beep_app::{
    App, Body, Call, Channel, Dirs, Ran, Reply, Sink, View,
    fleet::{Fleet, view_signal::ViewSignal},
    machines::{list::MachineLists, terminals::Attached},
    run,
};
use beep_node::machine::provision::Provision;
use iroh::{Endpoint, SecretKey, endpoint::presets};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::{sync::mpsc, time::timeout};

const LIMIT: Duration = Duration::from_secs(30);

/// An app whose machine has started, on loopback with no relay and no discovery.
async fn start() -> (App, Arc<Fleet>, TempDir) {
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let offers = beep_node::link::Offers::local(
        beep_node::agents::Parts::default(),
        Provision::new(dir.path()),
    )
    .bound(&endpoint, dir.path(), "build-box");
    let fleet = Arc::new(Fleet::new(endpoint, dir.path(), "build-box", offers).await);
    fleet.run().await;

    let (events, _) = mpsc::unbounded_channel();
    let at = dir.path().to_path_buf();
    let app = App::new(
        Dirs {
            data: at.clone(),
            cache: at.clone(),
            home: at.clone(),
        },
        beep_app::test_mac::facts(),
        events,
    );
    app.manage(fleet.clone());
    app.manage(Attached::default());
    app.manage(MachineLists::default());
    app.manage(ViewSignal::new().0);

    (app, fleet, dir)
}

/// Runs command `name` of view `view` with `args`; its channels feed `sent`.
async fn call(
    app: &App,
    view: &View,
    sent: &mpsc::UnboundedSender<Body>,
    name: &str,
    args: Value,
) -> Value {
    let sent = sent.clone();
    let call = Call {
        app: app.clone(),
        view: view.clone(),
        args: match args {
            Value::Object(args) => args,
            _ => Map::new(),
        },
        channels: Arc::new(move |_| {
            let sent = sent.clone();
            Some(Channel::new(move |body| {
                let _ = sent.send(body);
                Ok(())
            }))
        }),
    };
    let reply = match run(name, call) {
        Ran::Now(reply) => reply,
        Ran::Later(reply) => reply.await,
    };

    match reply.unwrap_or_else(|e| panic!("{name}: {e}")) {
        Reply::Json(json) => serde_json::from_str(json.get()).expect("JSON"),
        Reply::Raw(_) => panic!("{name} answered bytes"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_output_reaches_a_channel_as_bytes() {
    let (app, fleet, dir) = start().await;
    let view = app.open_view(
        "a",
        Sink {
            emit: Box::new(|_, _| true),
            visible: Box::new(|| true),
        },
    );
    let (sent, mut heard) = mpsc::unbounded_channel();

    let row = call(
        &app,
        &view,
        &sent,
        "terminal_open",
        json!({ "terminal": {
            "project": "", "machineId": fleet.me.to_string(), "name": "", "command": "",
            "cwd": dir.path(), "cols": 80, "rows": 24,
        }}),
    )
    .await;
    let id = row["id"].clone();
    let viewer = uuid::Uuid::new_v4();

    let attached = tokio::spawn({
        let (app, view, sent, id) = (app.clone(), view.clone(), sent.clone(), id.clone());
        let args = json!({
            "id": id, "view": viewer, "from": 0, "cols": 80, "rows": 24,
            "onEvent": "__CHANNEL__:1",
        });
        async move { call(&app, &view, &sent, "terminal_attach", args).await }
    });
    let first = timeout(LIMIT, heard.recv())
        .await
        .expect("attached in time");
    assert!(
        matches!(first, Some(Body::Json(_))),
        "a notice goes as JSON"
    );

    // The shell echoes what is typed, which does not spell `hi`; only the output does.
    call(
        &app,
        &view,
        &sent,
        "terminal_input",
        json!({ "id": id, "view": viewer, "data": "printf 'h''i\\n'\n" }),
    )
    .await;
    timeout(LIMIT, async {
        let mut text = Vec::new();

        while let Some(body) = heard.recv().await {
            if let Body::Raw(bytes) = body {
                // The offset, then the output.
                text.extend_from_slice(&bytes[8..]);
            }

            if text.windows(2).any(|pair| pair == b"hi") {
                return;
            }
        }

        panic!("the channel closed before the output");
    })
    .await
    .expect("the output arrives");

    call(&app, &view, &sent, "terminal_close", json!({ "id": id })).await;
    attached.abort();
}
