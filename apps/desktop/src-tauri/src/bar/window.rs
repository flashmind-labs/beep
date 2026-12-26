//! The bar's window: showing it on the screen under the mouse, sizing it to
//! the page, and handing focus back when it hides.

use beep_app::App;
#[cfg(desktop)]
use beep_app::store::on_screen::flush_held;
use beep_app::{beep::state::Prefs, error::Result, store::on_screen::OnScreen};
#[cfg(desktop)]
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, Runtime, State, WebviewWindow};
#[cfg(desktop)]
use tauri::{PhysicalPosition, Webview};

pub(crate) const LABEL: &str = "bar";
const WIDTH: f64 = 680.0;
const MIN_HEIGHT: f64 = 64.0;
/// Share of the screen's height the bar may grow to.
const MAX_SHARE: f64 = 0.7;
/// Where the bar's top sits, as a share of the screen's height.
#[cfg(desktop)]
const TOP: f64 = 0.22;
#[cfg(desktop)]
static BUILDING: AtomicBool = AtomicBool::new(false);
#[cfg(desktop)]
static PENDING_VIEW: Mutex<Option<Option<String>>> = Mutex::new(None);

fn window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    app.get_webview_window(LABEL)
}

/// Shows the bar on the screen under the mouse, or hides it if it is open:
/// two taps of Option on macOS, the shortcut on Windows.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn toggle<R: Runtime>(app: &AppHandle<R>) {
    if let Some(bar) = window(app)
        && bar.is_visible().unwrap_or(false)
    {
        dismiss(app);
        return;
    }

    show(app, None);
}

/// Shows the bar, building its window on the first open so an unused bar runs
/// no hidden WebView process. `view` asks the page to open a view.
#[cfg(desktop)]
pub fn show<R: Runtime>(app: &AppHandle<R>, view: Option<&str>) {
    if let Some(bar) = window(app) {
        present(app, &bar, view);
        return;
    }

    *beep_app::store::lock(&PENDING_VIEW) = Some(view.map(str::to_owned));
    if BUILDING.swap(true, Ordering::AcqRel) {
        return;
    }

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        // Off the main thread, as Windows needs of a window made while the app runs.
        let built = tauri::async_runtime::spawn_blocking(move || build(&handle)).await;
        BUILDING.store(false, Ordering::Release);
        match built {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                *beep_app::store::lock(&PENDING_VIEW) = None;
                log::warn!("making the bar: {e:#}");
            }
            Err(e) => {
                *beep_app::store::lock(&PENDING_VIEW) = None;
                log::warn!("making the bar stopped: {e}");
            }
        }
    });
}

#[cfg(desktop)]
fn present<R: Runtime>(app: &AppHandle<R>, bar: &WebviewWindow<R>, view: Option<&str>) {
    if let Err(e) = place(app, bar) {
        log::warn!("placing the bar: {e}");
    }

    if let Some(told) = app.state::<App>().try_state::<OnScreen>() {
        told.record(LABEL, true);
    }

    let _ = bar.show();
    activate();
    let _ = bar.set_focus();
    let _ = app.emit_to(LABEL, "bar-shown", view);
    flush_held(&app.state::<App>(), LABEL);
}

/// Finishes showing the bar once its lazily built page has loaded its listeners.
#[cfg(desktop)]
pub(crate) fn on_load<R: Runtime>(webview: &Webview<R>) {
    if webview.label() != LABEL {
        return;
    }

    let app = webview.app_handle();
    if let Some(view) = beep_app::store::lock(&PENDING_VIEW).take() {
        if let Some(bar) = window(app) {
            present(app, &bar, view.as_deref());
        }
        return;
    }

    if !is_open(app) {
        if let Some(told) = app.state::<App>().try_state::<OnScreen>() {
            told.record(LABEL, false);
        }
        let _ = app.emit_to(LABEL, "bar-hidden", ());
    }
}

/// Makes Beep the active app, so the bar it shows gets the keyboard. A
/// tray app opened from a hotkey is otherwise left behind the app in front:
/// the bar shows but typing and Escape still go there.
#[cfg(target_os = "macos")]
fn activate() {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    // macOS 14 and later ignore IgnoringOtherApps and activate on the
    // user's keypress anyway; 13 needs it.
    #[allow(deprecated)]
    let options = NSApplicationActivationOptions::ActivateAllWindows
        | NSApplicationActivationOptions::ActivateIgnoringOtherApps;
    if !NSRunningApplication::currentApplication().activateWithOptions(options) {
        log::warn!("macOS did not make Beep the active app");
    }
}

#[cfg(all(desktop, not(target_os = "macos")))]
fn activate() {}

/// Whether the bar is on screen.
pub fn is_open<R: Runtime>(app: &AppHandle<R>) -> bool {
    window(app)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

/// Hides the bar and tells its page, which stops what it follows on
/// screen (WKWebView may still report a hidden window as visible).
pub fn hide<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(desktop)]
    {
        *beep_app::store::lock(&PENDING_VIEW) = None;
    }

    if let Some(bar) = window(app) {
        if let Some(told) = app.state::<App>().try_state::<OnScreen>() {
            told.record(LABEL, false);
        }
        let _ = bar.hide();
        let _ = app.emit_to(LABEL, "bar-hidden", ());
    }
}

/// Hides the bar the user is done with. It took focus when it opened, so
/// focus goes back to the app the user was in, unless another window is
/// still up.
fn dismiss<R: Runtime>(app: &AppHandle<R>) {
    let focused = window(app).is_some_and(|bar| bar.is_focused().unwrap_or(false));
    hide(app);
    let others = app
        .webview_windows()
        .into_values()
        .any(|w| w.label() != LABEL && w.is_visible().unwrap_or(false));
    if focused && !others {
        give_back_focus(app);
    }
}

#[cfg(target_os = "macos")]
fn give_back_focus<R: Runtime>(app: &AppHandle<R>) {
    if let Err(e) = app.hide() {
        log::warn!("handing focus back: {e}");
    }
}

#[cfg(not(target_os = "macos"))]
fn give_back_focus<R: Runtime>(_: &AppHandle<R>) {}

#[cfg(desktop)]
fn place<R: Runtime>(app: &AppHandle<R>, bar: &WebviewWindow<R>) -> tauri::Result<()> {
    let cursor = app.cursor_position()?;
    let monitor = match app.monitor_from_point(cursor.x, cursor.y)? {
        Some(monitor) => monitor,
        None => match bar.primary_monitor()? {
            Some(monitor) => monitor,
            None => return Ok(()),
        },
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let width = WIDTH * scale;
    let x = f64::from(area.position.x) + (f64::from(area.size.width) - width) / 2.0;
    let y = f64::from(area.position.y) + f64::from(area.size.height) * TOP;
    bar.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32))
}

/// Sets the bar's height to fit the page, within the screen.
fn resize<R: Runtime>(app: &AppHandle<R>, height: f64) -> tauri::Result<()> {
    let Some(bar) = window(app) else {
        return Ok(());
    };
    let max = match bar.current_monitor()? {
        Some(monitor) => {
            f64::from(monitor.work_area().size.height) / monitor.scale_factor() * MAX_SHARE
        }
        None => 600.0,
    };
    bar.set_size(LogicalSize::new(WIDTH, height.clamp(MIN_HEIGHT, max)))
}

/// `height` is the page's, so the window takes it zoomed.
#[tauri::command]
pub fn resize_bar(app: AppHandle, backend: State<'_, App>, height: f64) -> Result<()> {
    let zoom = backend.state::<Prefs>().zoom();
    resize(&app, height * zoom.factor()).map_err(crate::host::failed)
}

#[tauri::command]
pub fn hide_bar(app: AppHandle) {
    dismiss(&app);
}

#[cfg(desktop)]
pub(crate) fn build<R: Runtime>(app: &AppHandle<R>) -> anyhow::Result<()> {
    if let Some(told) = app.state::<App>().try_state::<OnScreen>() {
        told.record(LABEL, false);
    }
    let bar = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == LABEL)
        .ok_or_else(|| anyhow::anyhow!("bar window config missing"))?;
    let window = crate::host::attach_storage(
        app,
        crate::navigation::guard(tauri::WebviewWindowBuilder::from_config(app, bar)?),
    )
    .build()?;
    crate::host::open_view(&app.state::<App>(), &window);
    Ok(())
}
