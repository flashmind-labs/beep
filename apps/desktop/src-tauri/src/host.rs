//! The Tauri app as the backend's host: its folders, its windows and the commands
//! the pages send.

use crate::error::DesktopError;
use anyhow::Context;
use beep_app::{
    App, Body, Call, Channel, ChannelMaker, Dirs, Ran, Reply, Sink, View,
    store::ui_storage::UiStorage,
};
use serde_json::{Map, Value, value::RawValue};
use std::{str::FromStr, sync::Arc};
use tauri::{
    AppHandle, Emitter, Manager, Runtime, Webview, WebviewWindow, WebviewWindowBuilder,
    ipc::{
        Invoke, InvokeBody, InvokeError, InvokeResolver, InvokeResponseBody, JavaScriptChannelId,
        Response,
    },
};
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
    tauri::async_runtime::spawn(async move {
        // The backend asks nothing of this host yet: `HostEvent` has no variant.
        while asked.recv().await.is_some() {}
    });

    Ok(App::new(dirs, events))
}

/// Lets the backend reach `window`, until `App::close_view`.
pub(crate) fn open_view<R: Runtime>(app: &App, window: &WebviewWindow<R>) {
    let (to, asked) = (window.clone(), window.clone());

    app.open_view(
        window.label(),
        Sink {
            // Tauri's `emit` also reaches the other windows and Rust's listeners, as the
            // backend's events always have.
            emit: Box::new(move |event, payload| {
                to.emit(event, payload.as_ref())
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
