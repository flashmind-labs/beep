//! Command center windows to reopen, and the desktop to use next time even after
//! an explicit close. The window-state plugin owns each label's geometry.
use super::window_label::{Alone, LABEL, is_center};
use beep_app::store::{lock, write_part};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::ErrorKind, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager, Runtime, Window};
use tauri_plugin_window_state::AppHandleExt;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[path = "desktop_x11.rs"]
mod desktop;
#[cfg(target_os = "macos")]
#[path = "desktop_macos.rs"]
mod desktop;
#[cfg(target_os = "windows")]
#[path = "desktop_windows.rs"]
mod desktop;

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    open: bool,
    desktop: Option<desktop::Desktop>,
}

#[derive(Default)]
struct Session {
    windows: BTreeMap<String, Saved>,
    quitting: bool,
    pending: bool,
}

pub(crate) struct WindowSession {
    path: PathBuf,
    session: Mutex<Session>,
}

impl WindowSession {
    pub(crate) fn load(path: PathBuf) -> Self {
        let result = fs::read(&path).and_then(|bytes| Ok(serde_json::from_slice(&bytes)?));
        let windows = result.unwrap_or_else(|error| {
            if error.kind() != ErrorKind::NotFound {
                log::warn!("reading saved windows: {error}");
            }
            BTreeMap::new()
        });

        Self {
            path,
            session: Mutex::new(Session {
                windows,
                ..Session::default()
            }),
        }
    }

    pub(crate) fn open_windows(&self) -> Vec<Alone> {
        lock(&self.session)
            .windows
            .iter()
            .filter(|(_, saved)| saved.open)
            .filter_map(|(label, _)| Alone::of(label))
            .collect()
    }

    pub(crate) fn should_open_main(&self) -> bool {
        let session = lock(&self.session);
        match session.windows.get(LABEL) {
            Some(saved) => {
                saved.open
                    || !session
                        .windows
                        .iter()
                        .any(|(label, entry)| entry.open && Alone::of(label).is_some())
            }
            None => true,
        }
    }

    fn saved_desktop(&self, label: &str) -> Option<desktop::Desktop> {
        lock(&self.session)
            .windows
            .get(label)
            .and_then(|saved| saved.desktop.clone())
    }

    fn save(&self, session: &Session) {
        if let Err(error) = serde_json::to_vec(&session.windows)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| write_part(&self.path, &bytes))
        {
            log::warn!("saving detached windows: {error}");
        }
    }

    fn record(&self, label: &str, open: bool, desk: Option<desktop::Desktop>) {
        let mut session = lock(&self.session);
        if session.quitting {
            return;
        }

        let saved = session.windows.entry(label.to_owned()).or_default();
        saved.open = open;
        if desk.is_some() {
            saved.desktop = desk;
        }
        self.save(&session);
    }
}

pub(crate) fn should_open_main<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<WindowSession>()
        .is_none_or(|store| store.should_open_main())
}

pub(crate) fn opens_on_active_desktop<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    let Some(desk) = app
        .try_state::<WindowSession>()
        .and_then(|store| store.saved_desktop(label))
    else {
        return true;
    };
    desktop::is_active(app, &desk)
}

/// Runs on the window thread, where native desktop APIs can access the window.
/// Returns whether the window sits on an active desktop after placement.
pub(crate) fn opened<R: Runtime>(window: &Window<R>) -> bool {
    let Some(store) = window.try_state::<WindowSession>() else {
        return true;
    };
    if let Some(desk) = store.saved_desktop(window.label()) {
        desktop::place(window, &desk);
    }
    store.record(window.label(), true, desktop::current(window));
    desktop::window_is_active(window)
}

/// Shows a hidden window on its saved desktop without focusing it or switching desktops.
pub(crate) fn show_hidden_unfocused<R: Runtime>(window: &Window<R>) {
    let desk = window
        .try_state::<WindowSession>()
        .and_then(|store| store.saved_desktop(window.label()));
    desktop::show_unfocused(window, desk.as_ref());
    if let Some(store) = window.try_state::<WindowSession>() {
        store.record(window.label(), true, desktop::current(window));
    }
}

pub(crate) fn closing<R: Runtime>(window: &Window<R>) {
    if is_center(window.label())
        && let Some(store) = window.try_state::<WindowSession>()
    {
        store.record(window.label(), false, desktop::current(window));
    }
}

/// Coalesce geometry and focus changes. A system shutdown may stop the process
/// without going through the tray or the updater.
pub(crate) fn changed<R: Runtime>(window: &Window<R>) {
    if !is_center(window.label()) {
        return;
    }
    let app = window.app_handle();
    let Some(store) = app.try_state::<WindowSession>() else {
        return;
    };
    {
        let mut session = lock(&store.session);
        if session.pending || session.quitting {
            return;
        }
        session.pending = true;
    }

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let store = handle.state::<WindowSession>();
            {
                let mut session = lock(&store.session);
                session.pending = false;
                if session.quitting {
                    return;
                }
            }
            save_open(&handle, &store);
        });
    });
}

/// Capture desktop assignments before the updater or normal quit hides the windows.
pub(crate) fn checkpoint(app: &AppHandle) {
    let Some(store) = app.try_state::<WindowSession>() else {
        return;
    };
    {
        let mut session = lock(&store.session);
        if session.quitting {
            return;
        }
        session.quitting = true;
    }
    save_open(app, &store);
}

fn save_open<R: Runtime>(app: &AppHandle<R>, store: &WindowSession) {
    let windows = app.webview_windows();
    let desktops = windows
        .values()
        .filter(|w| is_center(w.label()) && w.is_visible().unwrap_or(true))
        .filter_map(|w| desktop::current(&w.as_ref().window()).map(|d| (w.label(), d)))
        .collect::<Vec<_>>();
    {
        let mut session = lock(&store.session);
        let mut changed = false;
        for (label, desktop) in desktops {
            if let Some(saved) = session.windows.get_mut(label)
                && saved.open
                && saved.desktop.as_ref() != Some(&desktop)
            {
                saved.desktop = Some(desktop);
                changed = true;
            }
        }
        if changed {
            store.save(&session);
        }
    }

    if let Err(error) = app.save_window_state(crate::WINDOW_GEOMETRY) {
        log::warn!("saving window positions: {error}");
    }
}

#[cfg(test)]
#[path = "../tests/window_session.rs"]
mod tests;
