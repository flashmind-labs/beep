//! The app started as a host starts it, on folders of its own.
#![cfg(not(any(target_os = "android", target_os = "ios")))]

#[path = "../src/tests/scratch_home.rs"]
mod scratch_home;

use beep_app::{
    App, Capabilities, Dirs, HostFacts, Parts, Running, fleet::Fleet, start, unmanaged,
};
use beep_mesh::DeviceKind;
use beep_proto::node::desktop::Permissions;
use std::{
    path::Path,
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::Duration,
};

/// One app at a time: it keeps some things for the whole process. The process has a home of
/// its own from its start: see `scratch_home`.
static ONE: LazyLock<Mutex<()>> = LazyLock::new(|| {
    // SAFETY: every test takes this lock before anything reads the variable, and waits here
    // until it is set.
    unsafe {
        // Loopback only, with no relay and no discovery.
        std::env::set_var("BEEP_TEST_BIND", "127.0.0.1:0");
    }
    Mutex::new(())
});

fn parts() -> Parts {
    Parts {
        name: "desktop",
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
            own_window: false,
            notices: false,
            voice: false,
            reports: false,
            login_sessions: false,
            assistants: false,
            auto_projects: false,
        },
        preview_origin: "https://beep.example.com/preview/".into(),
        extra: Vec::new(),
        always_lent: false,
        log_dir: None,
        plugin_reach: beep_app::Reach::Any,
        plugin_dev_dir: None,
    }
}

/// Starts an app on `root`, as a host does, and does `with` it before stopping it.
fn started<T>(root: &Path, with: impl AsyncFnOnce(&App) -> T) -> T {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let out = runtime.block_on(async {
        let dirs = Dirs {
            data: root.join("data"),
            cache: root.join("cache"),
            home: root.join("home"),
        };
        let downloads = root.join("downloads");
        let facts = HostFacts {
            version: "0.0.0".into(),
            name: Arc::new(|| "build-box".to_owned()),
            autostart: Box::new(|| false),
            permissions: Permissions::default,
            downloads: Box::new(move || Some(downloads.clone())),
            looking_at: Box::new(Vec::new),
        };
        let app = App::new(dirs, facts, tokio::sync::mpsc::unbounded_channel().0);
        let running: Running = start(&app, parts()).await.expect("the app starts");
        let out = with(&app).await;
        running.stop(Duration::from_secs(10)).await;
        out
    });
    runtime.shutdown_timeout(Duration::from_secs(5));
    out
}

#[test]
fn start_makes_a_mesh_of_one_and_stop_saves_it() {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tempfile::tempdir().expect("a folder");
    let mesh_of_one = async |app: &App| {
        let fleet = app.state::<Arc<Fleet>>();
        let mesh = fleet.ready().await.expect("a mesh");
        let devices = mesh.devices();

        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].device.kind, DeviceKind::Desktop);
        assert_eq!(devices[0].device.name, "build-box");
        mesh.id()
    };

    let first = started(root.path(), mesh_of_one);
    let again = started(root.path(), mesh_of_one);

    assert_eq!(first, again);
}

#[test]
fn every_command_has_its_state() {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tempfile::tempdir().expect("a folder");

    let missing = started(root.path(), async |app| unmanaged(app));

    assert_eq!(missing, Vec::<String>::new());
}
