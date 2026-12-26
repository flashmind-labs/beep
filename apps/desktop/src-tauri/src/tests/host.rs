use super::*;
#[cfg(desktop)]
use crate::fleet::{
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

fn backend() -> App {
    let (events, _) = mpsc::unbounded_channel();
    App::new(
        Dirs {
            data: Default::default(),
            cache: Default::default(),
            home: Default::default(),
            downloads: Default::default(),
        },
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
    let (fleet, _dir) = tauri::async_runtime::block_on(crate::test_mac::start("build-box"));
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
