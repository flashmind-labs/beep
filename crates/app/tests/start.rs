//! The app started as a host starts it, on folders of its own.
#![cfg(not(any(target_os = "android", target_os = "ios")))]

use beep_app::{
    App, Call, Capabilities, Dirs, HostFacts, Parts, Ran, Reply, Running, Sink, fleet::Fleet,
    start, unmanaged,
};
use beep_mesh::{DeviceKind, JOIN_ALPN, Mesh, PEER_ALPN, transport_config};
use beep_proto::node::desktop::Permissions;
use iroh::{Endpoint, SecretKey, endpoint::presets, protocol::Router};
use std::{
    path::Path,
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// One app at a time: it keeps some things for the whole process. Taking the lock the first
/// time gives the process a home of its own, since a started app writes skills and settings
/// there.
static ONE: LazyLock<(Mutex<()>, tempfile::TempDir)> = LazyLock::new(|| {
    let home = tempfile::tempdir().expect("a home folder");
    // SAFETY: every test takes this lock before anything reads the environment, and waits
    // here until it is set.
    unsafe {
        std::env::set_var("HOME", home.path());
        // Loopback only, with no relay and no discovery.
        std::env::set_var("BEEP_TEST_BIND", "127.0.0.1:0");
    }
    (Mutex::new(()), home)
});

fn parts() -> Parts {
    Parts {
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
        },
        preview_origin: "https://beep.example.com/preview/".into(),
        extra: Vec::new(),
        always_lent: false,
        logs: None,
    }
}

/// Starts an app on `root`, as a host does, and does `with` it before stopping it.
fn started<T>(root: &Path, with: impl AsyncFnOnce(&App) -> T) -> T {
    named(root, &Arc::new(Mutex::new("build-box".to_owned())), with)
}

/// `started` on a computer whose name is what `name` holds.
fn named<T>(root: &Path, name: &Arc<Mutex<String>>, with: impl AsyncFnOnce(&App) -> T) -> T {
    let name = name.clone();
    let read = move || name.lock().unwrap_or_else(PoisonError::into_inner).clone();

    start_named(root, Arc::new(read), with)
}

/// `started` on a computer whose name `name` reads.
fn start_named<T>(
    root: &Path,
    name: Arc<dyn Fn() -> String + Send + Sync>,
    with: impl AsyncFnOnce(&App) -> T,
) -> T {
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
            name,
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
    let _one = ONE.0.lock().unwrap_or_else(PoisonError::into_inner);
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
    let _one = ONE.0.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tempfile::tempdir().expect("a folder");

    let missing = started(root.path(), async |app| unmanaged(app));

    assert_eq!(missing, Vec::<String>::new());
}

/// A desktop of its own mesh, made here, which answers joins.
async fn desktop(dir: &Path) -> (Mesh, Router) {
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .expect("loopback")
        .bind()
        .await
        .expect("binds");
    let mesh = Mesh::create(dir, endpoint.clone(), "desktop")
        .await
        .expect("a mesh");
    let (peer, join) = mesh.protocols();
    let router = Router::builder(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();

    (mesh, router)
}

#[test]
fn a_computer_renamed_while_beep_runs_joins_under_its_new_name() {
    let _one = ONE.0.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tempfile::tempdir().expect("a folder");
    let name = Arc::new(Mutex::new("build-box".to_owned()));
    let renamed = name.clone();

    named(root.path(), &name, async |app| {
        let fleet = app.state::<Arc<Fleet>>();
        fleet.ready().await.expect("a mesh");
        let dir = tempfile::tempdir().expect("a folder");
        let (mesh, router) = desktop(dir.path()).await;
        let ticket = mesh
            .invite(DeviceKind::Desktop, Duration::from_secs(60))
            .await
            .expect("a ticket");

        *renamed.lock().unwrap_or_else(PoisonError::into_inner) = "gpu-box".into();
        fleet
            .join(&ticket, &fleet.name().await)
            .await
            .expect("joins");

        let joined = mesh
            .devices()
            .into_iter()
            .find(|status| status.device.id == fleet.id())
            .expect("a member");
        assert_eq!(joined.device.name, "gpu-box");
        router.shutdown().await.expect("stops");
        mesh.close().await.expect("closes");
    });
}

/// A Mac's name comes from a program, which the main thread, where an inline command runs,
/// does not wait for.
#[test]
fn reading_the_settings_waits_for_no_name() {
    let _one = ONE.0.lock().unwrap_or_else(PoisonError::into_inner);
    let root = tempfile::tempdir().expect("a folder");
    let stuck = Arc::new(AtomicBool::new(false));
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let name = {
        let stuck = stuck.clone();
        move || {
            if !stuck.load(Ordering::SeqCst) {
                return "build-box".to_owned();
            }
            let held = held.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = held.recv_timeout(Duration::from_secs(20));
            "late".to_owned()
        }
    };

    start_named(root.path(), Arc::new(name), async |app| {
        app.state::<Arc<Fleet>>().ready().await.expect("a mesh");
        let view = app.open_view(
            "a",
            Sink {
                emit: Box::new(|_, _| true),
                visible: Box::new(|| true),
            },
        );
        stuck.store(true, Ordering::SeqCst);
        let call = Call {
            app: app.clone(),
            view,
            args: Default::default(),
            channels: Arc::new(|_| None),
        };

        let Ran::Later(reply) = beep_app::run("settings", call) else {
            panic!("the settings are read inline");
        };
        let Ok(Reply::Json(settings)) = reply.await else {
            panic!("the settings are not read");
        };

        assert!(
            settings.get().contains(r#""name":"build-box""#),
            "{}",
            settings.get()
        );
        release.send(()).expect("waiting");
    });
}
