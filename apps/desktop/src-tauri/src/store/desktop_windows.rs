//! Explorer's virtual desktop manager addresses a desktop by its persistent GUID.
use tauri::{AppHandle, Manager, Runtime, Window};
use uuid::Uuid;
use windows::{
    Win32::{
        System::Com::{CLSCTX_ALL, CoCreateInstance},
        UI::{
            Shell::{IVirtualDesktopManager, VirtualDesktopManager},
            WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindow},
        },
    },
    core::GUID,
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const VIRTUAL_DESKTOPS_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

pub(super) type Desktop = Uuid;

fn manager() -> Option<IVirtualDesktopManager> {
    // SAFETY: Tauri initializes COM on the UI thread. The CLSID implements this interface.
    unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok() }
}

pub(super) fn current<R: Runtime>(window: &Window<R>) -> Option<Desktop> {
    let hwnd = window.hwnd().ok()?;
    // SAFETY: the handle belongs to this live Tauri window.
    let id = unsafe { manager()?.GetWindowDesktopId(hwnd) }.ok()?;
    Some(Uuid::from_u128(id.to_u128())).filter(|id| !id.is_nil())
}

pub(super) fn is_active<R: Runtime>(app: &AppHandle<R>, desktop: &Desktop) -> bool {
    let ids = desktop_ids();
    if ids.len() <= 1 {
        return true;
    }

    let target = if ids.contains(desktop) {
        *desktop
    } else {
        ids[0]
    };
    active_desktop(app).is_none_or(|active| active == target)
}

pub(super) fn window_is_active<R: Runtime>(window: &Window<R>) -> bool {
    let (Ok(hwnd), Some(manager)) = (window.hwnd(), manager()) else {
        return true;
    };
    // SAFETY: the handle belongs to this live Tauri window on the UI thread.
    unsafe { manager.IsWindowOnCurrentVirtualDesktop(hwnd) }
        .ok()
        .is_none_or(|on_current| on_current.as_bool())
}

pub(super) fn place<R: Runtime>(window: &Window<R>, desktop: &Desktop) {
    let (Ok(hwnd), Some(manager)) = (window.hwnd(), manager()) else {
        return;
    };
    // SAFETY: the handle is our own live window and both GUIDs live through their calls.
    unsafe {
        if manager
            .MoveWindowToDesktop(hwnd, &GUID::from_u128(desktop.as_u128()))
            .is_err()
            && let Some(first) = first_desktop().or_else(|| {
                let main = window.get_webview_window(crate::store::window_label::LABEL)?;
                manager.GetWindowDesktopId(main.hwnd().ok()?).ok()
            })
            && let Err(error) = manager.MoveWindowToDesktop(hwnd, &first)
        {
            log::debug!("placing a window on the first desktop: {error}");
        }
    }
}

pub(super) fn show_unfocused<R: Runtime>(window: &Window<R>, desktop: Option<&Desktop>) {
    if let Some(desktop) = desktop {
        place(window, desktop);
    }

    if let Ok(hwnd) = window.hwnd() {
        // SAFETY: the handle belongs to this live Tauri window on the UI thread.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

fn desktop_ids() -> Vec<Uuid> {
    let Some(key) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(VIRTUAL_DESKTOPS_KEY)
        .ok()
    else {
        return Vec::new();
    };
    let Some(list) = key.get_raw_value("VirtualDesktopIDs").ok() else {
        return Vec::new();
    };
    list.bytes
        .chunks_exact(16)
        .filter_map(|chunk| <[u8; 16]>::try_from(chunk).ok().map(Uuid::from_bytes_le))
        .filter(|id| !id.is_nil())
        .collect()
}

fn first_desktop() -> Option<GUID> {
    desktop_ids()
        .into_iter()
        .next()
        .map(|first| GUID::from_u128(first.as_u128()))
}

fn active_desktop<R: Runtime>(app: &AppHandle<R>) -> Option<Uuid> {
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(VIRTUAL_DESKTOPS_KEY)
        && let Ok(raw) = key.get_raw_value("CurrentVirtualDesktop")
        && let Some(bytes) = raw
            .bytes
            .get(..16)
            .and_then(|b| <[u8; 16]>::try_from(b).ok())
    {
        let current = Uuid::from_bytes_le(bytes);
        if !current.is_nil() {
            return Some(current);
        }
    }

    let manager = manager()?;
    for window in app.webview_windows().values() {
        let Ok(hwnd) = window.hwnd() else {
            continue;
        };
        // SAFETY: each handle belongs to a live Tauri window owned by this process.
        if unsafe { manager.IsWindowOnCurrentVirtualDesktop(hwnd) }
            .is_ok_and(|on_current| on_current.as_bool())
            && let Ok(id) = unsafe { manager.GetWindowDesktopId(hwnd) }
        {
            let uuid = Uuid::from_u128(id.to_u128());
            if !uuid.is_nil() {
                return Some(uuid);
            }
        }
    }

    None
}
