//! The backend as the Tauri app makes it: its folders, what it can tell of this computer,
//! and what it asks of the app, carried out.

use crate::{bar, center, platform, tray, tray::waiting::WaitingList};
use anyhow::Context;
use beep_app::{App, Dirs, HostEvent, HostFacts, OpenTarget, WaitingRow, targets::CenterTarget};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
#[cfg(desktop)]
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::mpsc;

/// The backend, keeping its files in Tauri's folders.
pub(crate) fn start(handle: &AppHandle) -> anyhow::Result<App> {
    let paths = handle.path();
    let data = paths.app_data_dir().context("finding the data folder")?;
    #[cfg(target_os = "macos")]
    beep_node::agents::profiles::init(&data, &handle.config().identifier)?;
    // A phone, or a Linux with no user folders set up, may have no home.
    let home = paths.home_dir().unwrap_or_else(|_| data.clone());
    let dirs = Dirs {
        cache: paths.app_cache_dir().context("finding the cache folder")?,
        data,
        home,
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

    Ok(App::new(dirs, facts(handle), events))
}

fn facts(handle: &AppHandle) -> HostFacts {
    let (saving, looking) = (handle.clone(), handle.clone());
    #[cfg(desktop)]
    let launching = handle.clone();

    HostFacts {
        version: handle.package_info().version.to_string(),
        name: Arc::new(beep_app::beep::identity::computer_name),
        #[cfg(desktop)]
        autostart: Box::new(move || launching.autolaunch().is_enabled().unwrap_or(false)),
        #[cfg(mobile)]
        autostart: Box::new(|| false),
        #[cfg(desktop)]
        permissions: crate::machines::desktop::permissions,
        #[cfg(mobile)]
        permissions: Default::default,
        downloads: Box::new(move || saving.path().download_dir().ok()),
        looking_at: Box::new(move || looking_at(&looking)),
    }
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
fn looking_at(handle: &AppHandle) -> Vec<String> {
    let mut labels: Vec<String> = handle
        .webview_windows()
        .into_iter()
        .find(|(label, w)| center::is_center(label) && w.is_focused().unwrap_or(false))
        .map(|(label, _)| label)
        .into_iter()
        .collect();

    if bar::is_open(handle) {
        labels.push(bar::LABEL.to_owned());
    }

    labels
}

/// An address goes through the opener plugin, which also opens it on a phone, where the
/// `open` crate cannot.
fn open(handle: &AppHandle, target: OpenTarget) -> beep_app::error::Result<()> {
    match target {
        OpenTarget::Url(url) => Ok(handle
            .opener()
            .open_url(url.as_str(), None::<&str>)
            .map_err(anyhow::Error::from)?),
        OpenTarget::File(path) => platform::open(&path),
    }
}
