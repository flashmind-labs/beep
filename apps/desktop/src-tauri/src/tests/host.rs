use super::*;
use beep_app::Dirs;
#[cfg(desktop)]
use beep_app::fleet::{
    events::Events,
    outbox::WindowOutbox,
    session_mirror::{Desk, SessionMirror},
    view_signal::ViewSignal,
};
#[cfg(desktop)]
use std::time::Duration;
#[cfg(desktop)]
use tauri::{
    ipc::CallbackFn,
    test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets},
    webview::InvokeRequest,
};
use tokio::sync::mpsc;

fn backend() -> App {
    let (events, _) = mpsc::unbounded_channel();
    App::new(
        Dirs {
            data: Default::default(),
            cache: Default::default(),
            home: Default::default(),
        },
        beep_app::test_mac::facts(),
        events,
    )
}

/// A page can call before its window's builder has returned.
#[test]
fn a_window_that_calls_before_its_view_opened_gets_one_and_a_gone_one_none() {
    let app = tauri::test::mock_app();
    let backend = backend();
    tauri::WebviewWindowBuilder::new(&app, "center", Default::default())
        .build()
        .expect("a window");

    let view = view_of(&backend, app.handle(), "center").expect("a view");
    assert_eq!(view.label(), "center");
    assert!(backend.view("center").is_some());

    assert!(view_of(&backend, app.handle(), "gone").is_none());
    assert!(backend.view("gone").is_none());
}

/// The page names a channel as `__CHANNEL__:<id>`, and the command's updates reach it.
#[cfg(desktop)]
#[test]
fn mesh_watch_sends_to_the_channel_the_page_names() {
    let (fleet, _dir) = tauri::async_runtime::block_on(beep_app::test_mac::start("build-box"));
    let backend = backend();
    let session = beep_fleet::Session::new(fleet.reach().clone(), beep_fleet::Options::default())
        .expect("a session");
    backend.manage(session);
    backend.manage(tauri::async_runtime::block_on(async {
        Arc::new(SessionMirror::start(
            Desk {
                app: backend.clone(),
                fleet: fleet.clone(),
            },
            Vec::new(),
        ))
    }));
    backend.manage(ViewSignal::new().0);
    backend.manage(Events::default());
    backend.manage(WindowOutbox::new(fleet.id()));
    backend.manage(fleet);

    let (sent, heard) = std::sync::mpsc::channel();
    let dispatched = backend.clone();
    let app = mock_builder()
        .channel_interceptor(move |_, callback, index, body| {
            if let InvokeResponseBody::Json(json) = body {
                let _ = sent.send((callback.0, index, json.clone()));
            }
            true
        })
        .invoke_handler(move |invoke| dispatch(&dispatched, invoke).is_none())
        .build(mock_context(noop_assets()))
        .expect("an app");
    let webview = tauri::WebviewWindowBuilder::new(&app, "center", Default::default())
        .build()
        .expect("a window");

    let request = InvokeRequest {
        cmd: "mesh_watch".into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        }
        .parse()
        .expect("a URL"),
        body: InvokeBody::Json(serde_json::json!({
            "id": uuid::Uuid::new_v4(),
            "topics": [{ "machine": null, "topic": "telemetry" }],
            "onEvent": "__CHANNEL__:7",
        })),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    let (replied, reply) = std::sync::mpsc::channel();
    // The command stays open while the window reads, and this waits for its answer.
    std::thread::spawn(move || replied.send(get_ipc_response(&webview, request)));

    let limit = Duration::from_secs(30);
    let (callback, index, json) = heard.recv_timeout(limit).expect("an update");
    assert_eq!((callback, index), (7, 0));
    let update: Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(update["topic"], "telemetry.*", "{update}");

    backend.close_view("center");

    let answered = reply
        .recv_timeout(limit)
        .expect("the command returns")
        .expect("it succeeds");
    assert!(matches!(answered, InvokeResponseBody::Json(json) if json == "null"));
}

/// Tauri's `window.emit` reaches every window, so each of N views would send N
/// copies to every page. A window's `listen` hears what a page's own `listen` does.
#[test]
fn a_window_hears_each_event_once() {
    use beep_app::store::{
        on_screen::{OnScreen, emit_latest, flush_held},
        ui_storage::UiStorage,
    };
    use std::sync::{Arc, Mutex};
    use tauri::Listener;

    const EVENTS: [&str; 3] = ["reconnected", "notes", "ui-storage-changed"];
    // A storage write is saved later, on the runtime.
    let runtime = tauri::async_runtime::handle();
    let _entered = runtime.inner().enter();
    let app = tauri::test::mock_app();
    let backend = backend();
    let dir = tempfile::tempdir().expect("a folder");
    backend.manage(OnScreen::default());
    backend.manage(Arc::new(UiStorage::load(
        dir.path().join("ui-storage.json"),
    )));

    let [center, bar] = ["center", "bar"].map(|label| {
        let window = tauri::WebviewWindowBuilder::new(&app, label, Default::default())
            .build()
            .expect("a window");
        open_view(&backend, &window);
        let heard = Arc::new(Mutex::new(Vec::new()));
        for event in EVENTS {
            let heard = heard.clone();
            window.listen(event, move |e| {
                heard
                    .lock()
                    .expect("heard")
                    .push((event, e.payload().to_owned()));
            });
        }
        heard
    });
    let told = Arc::new(Mutex::new(0));
    for event in EVENTS {
        let told = told.clone();
        backend.listen(event, move |_| *told.lock().expect("told") += 1);
    }
    let take = |heard: &Arc<Mutex<Vec<(&'static str, String)>>>| {
        std::mem::take(&mut *heard.lock().expect("heard"))
    };
    let told = || std::mem::take(&mut *told.lock().expect("told"));
    let once = |event: &'static str, payload: &str| vec![(event, payload.to_owned())];

    backend.emit("reconnected", 1).expect("sent");
    assert_eq!(take(&center), once("reconnected", "1"));
    assert_eq!(take(&bar), once("reconnected", "1"));
    assert_eq!(told(), 1);

    emit_latest(&backend, "notes", 2).expect("sent");
    assert_eq!(take(&center), once("notes", "2"));
    assert_eq!(take(&bar), once("notes", "2"));
    assert_eq!(told(), 1);

    let view = backend.view("center").expect("a view");
    let storage = backend.state::<Arc<UiStorage>>();
    beep_app::store::ui_storage::ui_storage_set(
        backend.clone(),
        view,
        storage,
        "skin".to_owned(),
        "calm".to_owned(),
    )
    .expect("set");
    assert_eq!(take(&center), []);
    assert_eq!(take(&bar).len(), 1);
    told();

    backend.state::<OnScreen>().record("bar", false);
    emit_latest(&backend, "notes", 3).expect("sent");
    assert_eq!(take(&center), once("notes", "3"));
    assert_eq!(take(&bar), []);
    assert_eq!(told(), 1);

    backend.state::<OnScreen>().record("bar", true);
    flush_held(&backend, "bar");
    assert_eq!(take(&bar), once("notes", "3"));
    assert_eq!(take(&center), []);
    assert_eq!(told(), 0);
}
