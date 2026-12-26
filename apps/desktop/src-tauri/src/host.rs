//! The Tauri app as the backend's host: its folders, its windows and the commands
//! the pages send.

use crate::{bar, center, error::DesktopError, platform, tray, tray::waiting::WaitingList};
use anyhow::Context;
use beep_app::{
    App, Body, Call, Channel, ChannelMaker, Dirs, HostEvent, OpenTarget, Ran, Reply, Sink, View,
    agents::artifacts::{Pages, PreviewOrigin},
    notices::WaitingRow,
    settings::app::HostFacts,
    store::ui_storage::UiStorage,
    targets::CenterTarget,
};
use serde_json::{Map, Value, value::RawValue};
use std::{str::FromStr, sync::Arc};
use tauri::{
    AppHandle, Emitter, EventTarget, Manager, Runtime, Webview, WebviewWindow,
    WebviewWindowBuilder,
    ipc::{
        Invoke, InvokeBody, InvokeError, InvokeResolver, InvokeResponseBody, JavaScriptChannelId,
        Response,
    },
};
#[cfg(desktop)]
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::mpsc;

/// The backend, keeping its files in Tauri's folders.
pub(crate) fn start(handle: &AppHandle) -> anyhow::Result<App> {
    let paths = handle.path();
    let data = paths.app_data_dir().context("finding the data folder")?;
    // A phone, or a Linux with no user folders set up, may have neither.
    let home = paths.home_dir().unwrap_or_else(|_| data.clone());
    let downloads = paths
        .download_dir()
        .unwrap_or_else(|_| home.join("Downloads"));
    let dirs = Dirs {
        cache: paths.app_cache_dir().context("finding the cache folder")?,
        data,
        home,
        downloads,
    };
    let (events, mut asked) = mpsc::unbounded_channel();
    let answering = handle.clone();
    // A thread of its own: a command blocks its caller, maybe a runtime worker, on the answer.
    std::thread::Builder::new()
        .name("host".into())
        .spawn(move || {
            while let Some(event) = asked.blocking_recv() {
                carry_out(&answering, event);
            }
        })
        .context("starting the host thread")?;

    let app = App::new(dirs, events);
    app.manage(handle.clone());
    app.manage(Pages::default());
    app.manage(PreviewOrigin(
        crate::navigation::preview_origin!().to_owned(),
    ));
    app.manage(HostFacts {
        version: handle.package_info().version.to_string(),
        autostart,
        #[cfg(desktop)]
        permissions: crate::machines::desktop::permissions,
        #[cfg(mobile)]
        permissions: Default::default,
        looking_at,
    });

    Ok(app)
}

/// Does what the backend asked, and says how it went to a caller that waits.
fn carry_out(handle: &AppHandle, event: HostEvent) {
    let (done, answer) = match event {
        HostEvent::Open { target, answer, .. } => (open(handle, target), answer),
        HostEvent::Reveal { path, answer, .. } => (platform::reveal(&path), answer),
        HostEvent::Notify(notice) => return platform::notify::send(handle, notice),
        HostEvent::OpenCenter(target) => return open_center(handle, target),
        HostEvent::Waiting(rows) => return show_waiting(handle, rows),
        // `HostEvent` may gain variants: the compiler cannot list them here.
        _ => return,
    };

    match answer {
        Some(answer) => {
            // A caller that gave up hears nothing.
            let _ = answer.send(done);
        }
        None => {
            if let Err(e) = done {
                log::warn!("opening for the backend: {e}");
            }
        }
    }
}

/// Opens `target` in the command center, from the main thread as the tray does.
fn open_center(handle: &AppHandle, target: CenterTarget) {
    let opening = handle.clone();
    let opened = handle.run_on_main_thread(move || {
        let pending = opening.state::<center::Pending>();

        if let Err(e) = center::open_on(&opening, &pending, target) {
            log::warn!("opening what a notification is about: {e}");
        }
    });

    if let Err(e) = opened {
        log::warn!("opening what a notification is about: {e}");
    }
}

/// Keeps what waits for the tray and draws it. The draw goes to the main thread without
/// waiting: a command there may be waiting on this thread.
fn show_waiting(handle: &AppHandle, rows: Vec<WaitingRow>) {
    if !handle.state::<WaitingList>().set(rows) {
        return;
    }

    let drawing = handle.clone();

    if let Err(e) = handle.run_on_main_thread(move || tray::refresh(&drawing)) {
        log::warn!("drawing what waits: {e}");
    }
}

/// The focused command center window, and the bar while it is open.
fn looking_at(app: &App) -> Vec<String> {
    let handle = app.state::<AppHandle>();
    let mut labels: Vec<String> = handle
        .webview_windows()
        .into_iter()
        .find(|(label, w)| center::is_center(label) && w.is_focused().unwrap_or(false))
        .map(|(label, _)| label)
        .into_iter()
        .collect();

    if bar::is_open(&handle) {
        labels.push(bar::LABEL.to_owned());
    }

    labels
}

/// An address goes through the opener plugin, which also opens it on a phone, where the
/// `open` crate cannot.
fn open(handle: &AppHandle, target: OpenTarget) -> crate::error::Result<()> {
    match target {
        OpenTarget::Url(url) => Ok(handle
            .opener()
            .open_url(url.as_str(), None::<&str>)
            .map_err(anyhow::Error::from)?),
        OpenTarget::File(path) => platform::open(&path),
    }
}

#[cfg(desktop)]
fn autostart(app: &App) -> bool {
    app.state::<AppHandle>()
        .autolaunch()
        .is_enabled()
        .unwrap_or(false)
}

#[cfg(mobile)]
fn autostart(_: &App) -> bool {
    false
}

/// Lets the backend reach `window`, until `App::close_view`.
pub(crate) fn open_view<R: Runtime>(app: &App, window: &WebviewWindow<R>) {
    let (to, asked) = (window.clone(), window.clone());
    let target = EventTarget::webview_window(window.label());

    app.open_view(
        window.label(),
        Sink {
            // To this window only: the backend sends to each view in turn, and tells
            // its own listeners itself.
            emit: Box::new(move |event, payload| {
                to.emit_to(target.clone(), event, payload.as_ref())
                    .inspect_err(|e| log::debug!("sending {event}: {e}"))
                    .is_ok()
            }),
            visible: Box::new(move || asked.is_visible().unwrap_or(true)),
        },
    );
}

/// Runs `invoke` when it names one of the backend's commands, and gives it back
/// otherwise.
pub(crate) fn dispatch<R: Runtime>(app: &App, invoke: Invoke<R>) -> Option<Invoke<R>> {
    let name = invoke.message.command().to_owned();

    if !beep_app::known(&name) {
        return Some(invoke);
    }

    // A command spawns its writes, and a phone's calls arrive off the runtime.
    let runtime = tauri::async_runtime::handle();
    let _entered = runtime.inner().enter();
    let Invoke {
        message, resolver, ..
    } = invoke;
    let webview = message.webview();
    let Some(view) = view_of(app, webview.app_handle(), webview.label()) else {
        resolver.reject(format!("window {} has no view", webview.label()));
        return None;
    };
    let args = match message.payload() {
        InvokeBody::Json(Value::Object(args)) => args.clone(),
        _ => Map::new(),
    };
    let call = Call {
        app: app.clone(),
        view,
        args,
        channels: channels(webview),
    };

    match beep_app::run(&name, call) {
        Ran::Now(result) => answer(resolver, result),
        Ran::Later(result) => resolver.respond_async_serialized(async move {
            result.await.map(body).map_err(InvokeError::from)
        }),
    }

    None
}

/// The view of window `label`, opened now when the window calls before its builder
/// has returned. `None` for a destroyed window.
fn view_of<R: Runtime>(app: &App, handle: &AppHandle<R>, label: &str) -> Option<View> {
    if let Some(view) = app.view(label) {
        return Some(view);
    }

    open_view(app, &handle.get_webview_window(label)?);

    // Tauri drops a destroyed window before its handler closes the view: a window
    // gone since the lookup above would otherwise keep one.
    if handle.get_webview_window(label).is_none() {
        app.close_view(label);
    }

    app.view(label)
}

/// Seeds a window's page with the UI storage held now.
pub(crate) fn attach_storage<'a, R: Runtime, M: Manager<R>>(
    app: &AppHandle<R>,
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    let storage = app
        .try_state::<App>()
        .and_then(|backend| backend.try_state::<Arc<UiStorage>>());

    match storage {
        Some(storage) => builder.initialization_script(storage.init_script()),
        None => builder,
    }
}

/// Tauri's own errors, which the backend does not know.
pub(crate) fn failed(e: tauri::Error) -> DesktopError {
    DesktopError::Other(e.into())
}

/// The channels the page of `webview` names in its arguments.
fn channels<R: Runtime>(webview: Webview<R>) -> ChannelMaker {
    Arc::new(move |name| {
        let channel = JavaScriptChannelId::from_str(name)
            .ok()?
            .channel_on::<_, InvokeResponseBody>(webview.clone());

        Some(Channel::<Body>::new(move |body| {
            let body = match body {
                Body::Json(json) => InvokeResponseBody::Json(text(json)),
                Body::Raw(bytes) => InvokeResponseBody::Raw(bytes.into()),
            };
            channel.send(body).map_err(failed)
        }))
    })
}

fn body(reply: Reply) -> InvokeResponseBody {
    match reply {
        Reply::Json(json) => InvokeResponseBody::Json(text(json)),
        Reply::Raw(bytes) => InvokeResponseBody::Raw(bytes.into()),
    }
}

/// `json` as the text Tauri sends, without a copy.
fn text(json: Box<RawValue>) -> String {
    String::from(Box::<str>::from(json))
}

fn answer<R: Runtime>(resolver: InvokeResolver<R>, result: Result<Reply, Value>) {
    match result {
        Ok(reply) => resolver.resolve(Response::new(body(reply))),
        Err(error) => resolver.reject(error),
    }
}

#[cfg(test)]
#[path = "tests/host.rs"]
mod tests;
