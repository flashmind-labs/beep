//! Keep the Space UUID across restarts. WindowServer may reassign numeric Space IDs.
use objc2_app_kit::NSWindow;
use std::ffi::c_void;
use tauri::{AppHandle, Runtime, Window};
use uuid::Uuid;

pub(super) type Desktop = Uuid;

unsafe extern "C" {
    fn beep_window_space(window: *mut c_void, uuid: *mut u8) -> bool;
    fn beep_space_active(uuid: *const u8) -> bool;
    fn beep_place_window(window: *mut c_void, uuid: *const u8);
    fn beep_show_window_unfocused(window: *mut c_void, uuid: *const u8);
}

pub(super) fn current<R: Runtime>(window: &Window<R>) -> Option<Desktop> {
    let native = window.ns_window().ok()?;
    let mut bytes = [0; 16];
    // SAFETY: Tauri owns this live NSWindow on the UI thread; the output holds a UUID.
    unsafe { beep_window_space(native, bytes.as_mut_ptr()) }.then(|| Uuid::from_bytes(bytes))
}

pub(super) fn is_active<R: Runtime>(_: &AppHandle<R>, desktop: &Desktop) -> bool {
    // SAFETY: the 16 input bytes are live for this synchronous call.
    unsafe { beep_space_active(desktop.as_bytes().as_ptr()) }
}

pub(super) fn window_is_active<R: Runtime>(window: &Window<R>) -> bool {
    let Ok(native) = window.ns_window() else {
        return true;
    };
    // SAFETY: Tauri owns this live NSWindow on the UI thread.
    unsafe { &*native.cast::<NSWindow>() }.isOnActiveSpace()
}

pub(super) fn place<R: Runtime>(window: &Window<R>, desktop: &Desktop) {
    if let Ok(native) = window.ns_window() {
        // SAFETY: the NSWindow and the 16 input bytes are live for this synchronous call.
        unsafe { beep_place_window(native, desktop.as_bytes().as_ptr()) };
    }
}

pub(super) fn show_unfocused<R: Runtime>(window: &Window<R>, desktop: Option<&Desktop>) {
    if let Ok(native) = window.ns_window() {
        let ptr = desktop.map_or(std::ptr::null(), |d| d.as_bytes().as_ptr());
        // SAFETY: the NSWindow and optional 16-byte UUID are live for this synchronous call on the UI thread.
        unsafe { beep_show_window_unfocused(native, ptr) };
    }
}
