//! An app whose machine runs on this computer's node, for the tests of its terminals.

use beep_app::Body;
use beep_app::{
    App, Call, Channel, Dirs, Ran, Reply, View,
    fleet::{Fleet, view_signal::ViewSignal},
    machines::{list::MachineLists, terminals::Attached},
    run,
};
use beep_node::machine::provision::Provision;
use iroh::{Endpoint, SecretKey, endpoint::presets};
use serde_json::{Map, Value};
use std::{sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::sync::mpsc;

/// Runs `test` with a home of its own: its node and the shells it opens write where they
/// find the home, and never in the one of whoever runs the tests.
///
/// The only test of its binary, so nothing else reads the environment meanwhile.
pub fn in_a_scratch_home(test: impl Future<Output = ()>) {
    let home = TempDir::new().expect("a home folder");
    let folders = [
        ("HOME", ""),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_RUNTIME_DIR", "run"),
    ];
    for (name, folder) in folders {
        let path = home.path().join(folder);
        std::fs::create_dir_all(&path).expect("made");
        // SAFETY: nothing else runs yet: the runtime is built below.
        unsafe { std::env::set_var(name, path) };
    }
    // SAFETY: as above.
    unsafe {
        std::env::set_var("SHELL", "/bin/sh");
        std::env::remove_var("HISTFILE");
        std::env::remove_var("ENV");
    }

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(test);
}

pub const LIMIT: Duration = Duration::from_secs(30);

/// An app whose machine has started, on loopback with no relay and no discovery.
pub async fn start() -> (App, Arc<Fleet>, TempDir) {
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
pub async fn call(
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
