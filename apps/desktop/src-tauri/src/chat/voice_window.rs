//! The voice window: a small card that floats above every window and space, never takes focus,
//! and owns the whole voice session (microphone, playback, provider channel and direct tools).
//! The command center only asks it to open or close.

use crate::{
    beep::state::Prefs,
    chat::voice::{self, Voices},
    error::Result,
};
#[cfg(target_os = "macos")]
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Monitor, PhysicalPosition,
    PhysicalSize, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window,
};

pub(crate) const LABEL: &str = "voice";
/// The card is 320 px wide; 24 px each side carries its shadow.
const WIDTH: f64 = 368.0;
const MIN_HEIGHT: f64 = 200.0;
/// Told to every window with whether the voice window is open.
const EVENT: &str = "voice-orb";

/// The part of a screen a window may sit in, in desktop units.
type Area = (PhysicalPosition<i32>, PhysicalSize<u32>);

/// How many physical pixels of `monitor` make one desktop unit: the units windows are placed in.
/// macOS places windows in points across every screen, and Windows and Linux in physical pixels.
/// A window's own scale is not used: before it is on a screen macOS can report 1 for it.
fn unit(monitor: &Monitor) -> f64 {
    if cfg!(target_os = "macos") {
        monitor.scale_factor()
    } else {
        1.0
    }
}

/// A rectangle of `monitor` in physical pixels, in desktop units.
fn in_units(monitor: &Monitor, origin: PhysicalPosition<i32>, extent: PhysicalSize<u32>) -> Area {
    let unit = unit(monitor);
    let scale = |v: f64| (v / unit).round();

    (
        PhysicalPosition::new(
            scale(f64::from(origin.x)) as i32,
            scale(f64::from(origin.y)) as i32,
        ),
        PhysicalSize::new(
            scale(f64::from(extent.width)) as u32,
            scale(f64::from(extent.height)) as u32,
        ),
    )
}

/// `monitor`'s work area in desktop units.
fn work_area(monitor: &Monitor) -> Area {
    let area = monitor.work_area();

    in_units(monitor, area.position, area.size)
}

/// The card's size in desktop units on `monitor` for a page `height` tall, at the page zoom.
fn card_size(app: &AppHandle, monitor: &Monitor, height: f64) -> PhysicalSize<u32> {
    let zoom = app
        .state::<beep_app::App>()
        .state::<Prefs>()
        .zoom()
        .factor();
    let per_point = monitor.scale_factor() / unit(monitor);

    PhysicalSize::new(
        (WIDTH * zoom * per_point).round() as u32,
        (height.max(MIN_HEIGHT) * zoom * per_point).round() as u32,
    )
}

/// The card's size in points for a page `height` tall, at the page zoom.
fn logical_size(app: &AppHandle, height: f64) -> LogicalSize<f64> {
    let zoom = app
        .state::<beep_app::App>()
        .state::<Prefs>()
        .zoom()
        .factor();

    LogicalSize::new(WIDTH * zoom, height.max(MIN_HEIGHT) * zoom)
}

/// Moves `window` to `pos` in desktop units.
fn set_position(window: &WebviewWindow, pos: PhysicalPosition<i32>) -> Result<()> {
    if cfg!(target_os = "macos") {
        window
            .set_position(LogicalPosition::new(f64::from(pos.x), f64::from(pos.y)))
            .map_err(crate::host::failed)?;
    } else {
        window.set_position(pos).map_err(crate::host::failed)?;
    }

    Ok(())
}

/// Where `window` is, in desktop units.
fn position(window: &WebviewWindow) -> Result<PhysicalPosition<i32>> {
    let at = window.outer_position().map_err(crate::host::failed)?;

    Ok(desk_position(
        at,
        window.scale_factor().map_err(crate::host::failed)?,
    ))
}

/// A window position the system reports in physical pixels at `scale`, in desktop units.
fn desk_position(at: PhysicalPosition<i32>, scale: f64) -> PhysicalPosition<i32> {
    if cfg!(target_os = "macos") {
        let at = at.to_logical::<f64>(scale);
        PhysicalPosition::new(at.x.round() as i32, at.y.round() as i32)
    } else {
        at
    }
}

/// Shows the voice window, building it the first time. The page starts the session itself.
pub(crate) fn open(app: &AppHandle) -> Result<()> {
    if let Some(window) = app.get_webview_window(LABEL) {
        window.show().map_err(crate::host::failed)?;
        return Ok(());
    }

    let size = logical_size(app, MIN_HEIGHT);
    let builder = crate::host::attach_storage(
        app,
        crate::navigation::guard(WebviewWindowBuilder::new(
            app,
            LABEL,
            WebviewUrl::App("voice.html".into()),
        )),
    )
    .title("Voice")
    .inner_size(size.width, size.height)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .resizable(false)
    .maximizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible_on_all_workspaces(true)
    .accept_first_mouse(true)
    .focused(false)
    .visible(false);
    #[cfg(target_os = "macos")]
    let builder = builder.background_throttling(BackgroundThrottlingPolicy::Disabled);
    let window = builder.build().map_err(crate::host::failed)?;
    crate::host::open_view(&app.state::<beep_app::App>(), &window);
    voice::window_built();

    window.set_focusable(false).map_err(crate::host::failed)?;
    let wanted = app.state::<beep_app::App>().state::<Prefs>().voice_window();
    place(app, &window, wanted, MIN_HEIGHT, None)?;
    window.show().map_err(crate::host::failed)?;
    app.emit(EVENT, true).map_err(crate::host::failed)?;

    Ok(())
}

/// Puts `window`, holding a page `height` tall, at `wanted`, or in the top right corner of the
/// primary screen when there is none, kept inside the work area of `screen`, or of the screen
/// that holds its centre when no screen is given.
fn place(
    app: &AppHandle,
    window: &WebviewWindow,
    wanted: Option<PhysicalPosition<i32>>,
    height: f64,
    screen: Option<Monitor>,
) -> Result<()> {
    let Some(start) = wanted else {
        let Some(monitor) = app.primary_monitor().map_err(crate::host::failed)? else {
            return Ok(());
        };
        let (origin, extent) = work_area(&monitor);
        let size = card_size(app, &monitor, height);
        let x = origin.x + px(extent.width) - px(size.width);

        return set_position(
            window,
            clamp(PhysicalPosition::new(x, origin.y), size, (origin, extent)),
        );
    };
    let monitor = match screen {
        Some(monitor) => Some(monitor),
        None => app
            .available_monitors()
            .map_err(crate::host::failed)?
            .into_iter()
            .find(|monitor| {
                let size = card_size(app, monitor, height);
                let centre = PhysicalPosition::new(
                    start.x + px(size.width / 2),
                    start.y + px(size.height / 2),
                );
                let (origin, extent) = in_units(monitor, *monitor.position(), *monitor.size());

                holds(&origin, &extent, centre)
            }),
    };
    let Some(monitor) = monitor.or(app.primary_monitor().map_err(crate::host::failed)?) else {
        return Ok(());
    };
    let size = card_size(app, &monitor, height);

    set_position(window, clamp(start, size, work_area(&monitor)))
}

/// A length in physical pixels as a coordinate offset; a screen is never wider than `i32::MAX`.
fn px(length: u32) -> i32 {
    i32::try_from(length).unwrap_or(i32::MAX)
}

/// Whether `point` is inside the rectangle at `origin` of `extent`.
fn holds(
    origin: &PhysicalPosition<i32>,
    extent: &PhysicalSize<u32>,
    point: PhysicalPosition<i32>,
) -> bool {
    let right = i64::from(origin.x) + i64::from(extent.width);
    let bottom = i64::from(origin.y) + i64::from(extent.height);

    point.x >= origin.x
        && point.y >= origin.y
        && i64::from(point.x) < right
        && i64::from(point.y) < bottom
}

/// Keeps a window of `size` at `pos` inside `area`, pinning it to the top left when it does not
/// fit. All in physical pixels.
fn clamp(pos: PhysicalPosition<i32>, size: PhysicalSize<u32>, area: Area) -> PhysicalPosition<i32> {
    let (origin, extent) = area;
    let right = i64::from(origin.x) + i64::from(extent.width) - i64::from(size.width);
    let bottom = i64::from(origin.y) + i64::from(extent.height) - i64::from(size.height);
    let x = i64::from(pos.x).min(right).max(i64::from(origin.x));
    let y = i64::from(pos.y).min(bottom).max(i64::from(origin.y));

    PhysicalPosition::new(
        i32::try_from(x).unwrap_or(origin.x),
        i32::try_from(y).unwrap_or(origin.y),
    )
}

/// Notes where the voice window was dragged to, in desktop units; `closed` writes it.
pub(crate) fn moved(window: &Window) {
    // Moves while it is built and placed, before it shows, are Beep's own. The spot is read
    // with the scale it has now: the one the event carried may have changed since.
    if window.label() != LABEL || !window.is_visible().unwrap_or(false) {
        return;
    }
    let (Ok(at), Ok(scale)) = (window.outer_position(), window.scale_factor()) else {
        return;
    };

    if let Some(prefs) = window
        .app_handle()
        .try_state::<beep_app::App>()
        .and_then(|backend| backend.try_state::<Prefs>())
    {
        prefs.note_voice_window(desk_position(at, scale));
    }
}

/// The voice window is gone: its spot is written and every window hears it.
pub(crate) fn closed(app: &AppHandle, label: &str) {
    if label != LABEL {
        return;
    }

    if let Some(prefs) = app
        .try_state::<beep_app::App>()
        .and_then(|backend| backend.try_state::<Prefs>())
    {
        prefs.save();
    }

    if let Err(e) = app.emit(EVENT, false) {
        log::warn!("telling the windows the voice window closed: {e}");
    }
}

// WebView2 must build the new webview outside the calling window's IPC handler.
#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub fn voice_orb_open(app: AppHandle) -> Result<()> {
    open(&app)
}

/// Ends the voice session and closes the window.
#[tauri::command]
pub fn voice_orb_close(app: AppHandle, voices: State<'_, Voices>) -> Result<()> {
    voices.clear(LABEL);

    if let Some(window) = app.get_webview_window(LABEL) {
        window.close().map_err(crate::host::failed)?;
    }

    Ok(())
}

/// Whether the voice window is open.
#[tauri::command]
pub fn voice_orb_shown(app: AppHandle) -> bool {
    app.get_webview_window(LABEL).is_some()
}

/// Sizes the window to the page's `height` at the page zoom, never under the minimum, and keeps
/// it on screen. A window that already has the size stays where it is.
#[tauri::command]
pub fn voice_orb_fit(app: AppHandle, height: f64) -> Result<()> {
    let Some(window) = app.get_webview_window(LABEL) else {
        return Ok(());
    };
    let size = logical_size(&app, height);
    let now = window
        .inner_size()
        .map_err(crate::host::failed)?
        .to_logical::<f64>(window.scale_factor().map_err(crate::host::failed)?);

    if (now.width - size.width).abs() < 1.0 && (now.height - size.height).abs() < 1.0 {
        return Ok(());
    }

    let at = position(&window)?;
    window.set_size(size).map_err(crate::host::failed)?;

    place(
        &app,
        &window,
        Some(at),
        height,
        window.current_monitor().map_err(crate::host::failed)?,
    )
}

#[cfg(test)]
#[path = "../tests/chat_voice_window.rs"]
mod tests;
