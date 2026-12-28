//! App-wide commands: this Mac's settings and control, opening links and
//! the log, and quitting.

use crate::platform::logfile;
use beep_app::Capabilities;
use beep_app::{
    beep::state::Prefs,
    error::{DesktopError, Result},
};
use beep_proto::node::desktop::Permission;
use tauri::{AppHandle, State};
#[cfg(desktop)]
use tauri_plugin_autostart::ManagerExt;

/// What this build of the desktop app can do.
pub(crate) fn capabilities() -> Capabilities {
    Capabilities {
        local_host: cfg!(desktop),
        metrics_recording: true,
        autostart: cfg!(desktop),
        image_clipboard: cfg!(desktop),
        desktop_control: cfg!(target_os = "macos"),
        option_taps: cfg!(target_os = "macos"),
        // The page and the files are on one device, a phone's too.
        native_files: true,
        syncthing: true,
        plugins: cfg!(desktop),
        forwards: cfg!(desktop),
        app_window: true,
        own_window: false,
        notices: false,
        // The phone app keeps what it has, though it has no dictation.
        voice: true,
        reports: true,
        login_sessions: false,
        assistants: false,
        auto_projects: false,
    }
}

/// Developer mode: updates to every release instead of minor releases only.
#[tauri::command]
pub fn set_developer_mode(app: AppHandle, backend: State<'_, beep_app::App>, enabled: bool) {
    backend.state::<Prefs>().set_developer(enabled);
    crate::platform::update::follow_feed(&app);
}

#[cfg(mobile)]
#[tauri::command]
pub fn set_autostart(_enabled: bool) -> Result<()> {
    Err(DesktopError::BadRequest(
        "A phone has no login item.".into(),
    ))
}

#[cfg(desktop)]
#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<()> {
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    result.map_err(|e| DesktopError::Other(e.into()))
}

#[tauri::command]
pub fn allow_mac_permission(permission: Permission) -> Result<()> {
    if !capabilities().desktop_control {
        return Err(DesktopError::BadRequest(
            "Desktop control is only available on macOS.".into(),
        ));
    }

    #[cfg(desktop)]
    crate::machines::desktop::request(permission);
    #[cfg(mobile)]
    let _ = permission;
    Ok(())
}

/// The app has no menu bar of its own, so the bar handles ⌘Q.
#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}

/// Shows the app's log folder in Finder, for Show log in the tray and on Home.
#[tauri::command]
pub fn open_log() -> Result<()> {
    let dir = logfile::dir().ok_or_else(|| DesktopError::BadRequest("no home folder".into()))?;
    crate::platform::open(&dir)
}
