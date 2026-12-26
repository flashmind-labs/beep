//! App-wide commands: this Mac's settings and control, opening links and
//! the log, and quitting.

use crate::{
    beep::state::Prefs,
    error::{DesktopError, Result},
    fleet::Machines,
    machines::{
        ThisMacView,
        this_mac::{self, Machine},
    },
    platform::logfile,
};
use beep_proto::node::desktop::Permission;
use serde::Serialize;
use tauri::{AppHandle, State};
#[cfg(desktop)]
use tauri_plugin_autostart::ManagerExt;

#[derive(Serialize)]
pub struct BuildCapabilities {
    local_host: bool,
    metrics_recording: bool,
    autostart: bool,
    image_clipboard: bool,
    desktop_control: bool,
    option_taps: bool,
}

#[tauri::command]
pub fn build_capabilities() -> BuildCapabilities {
    BuildCapabilities {
        local_host: cfg!(desktop),
        metrics_recording: true,
        autostart: cfg!(desktop),
        image_clipboard: cfg!(desktop),
        desktop_control: cfg!(target_os = "macos"),
        option_taps: cfg!(target_os = "macos"),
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
pub fn mac_control(
    backend: State<'_, beep_app::App>,
    machine: State<'_, Machine>,
    fleet: Machines<'_>,
) -> ThisMacView {
    machine.view(&backend.state::<Prefs>(), fleet.id())
}

#[tauri::command]
pub fn set_mac_control(
    backend: State<'_, beep_app::App>,
    machine: State<'_, Machine>,
    fleet: Machines<'_>,
    enabled: bool,
) -> Result<ThisMacView> {
    if !build_capabilities().local_host {
        return Err(DesktopError::BadRequest(
            "A phone does not host local work.".into(),
        ));
    }

    let prefs = backend.state::<Prefs>();
    prefs.set_use_mac(enabled);
    machine.sync(&prefs);
    Ok(machine.view(&prefs, fleet.id()))
}

#[tauri::command]
pub fn allow_mac_permission(permission: Permission) -> Result<()> {
    if !build_capabilities().desktop_control {
        return Err(DesktopError::BadRequest(
            "Desktop control is only available on macOS.".into(),
        ));
    }

    this_mac::allow(permission);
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
