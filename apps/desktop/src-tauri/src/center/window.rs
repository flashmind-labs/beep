//! The command center windows: the main one, hidden instead of closed, and
//! one per project, labelled by what it shows. Entry
//! points: `open`, `open_detached`, `hide_on_close`, `is_center`.

use crate::bar;
use crate::store::window_label::{Alone, alone};
use beep_app::App;
use beep_app::store::on_screen::OnScreen;
use beep_app::store::on_screen::{emit_latest, flush_held};
use beep_app::{beep::state::Prefs, error::Result};
use serde::Deserialize;
#[cfg(target_os = "macos")]
use std::collections::HashMap;
#[cfg(desktop)]
use tauri::utils::config::WindowEffectsConfig;
#[cfg(desktop)]
use tauri::window::{Effect, EffectState, EffectsBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Runtime, Webview, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, Window, WindowEvent,
    utils::config::BackgroundThrottlingPolicy,
};

pub(crate) use crate::store::window_label::{LABEL, is_center};
/// The window never shrinks below this.
#[cfg_attr(mobile, allow(dead_code))]
const MIN_WIDTH: f64 = 1000.0;
#[cfg_attr(mobile, allow(dead_code))]
const MIN_HEIGHT: f64 = 640.0;
/// Share of the screen the window opens at.
#[cfg_attr(mobile, allow(dead_code))]
const SHARE: f64 = 0.95;
/// How far each project or chat window opens down and right of the one before.
const CASCADE: f64 = 28.0;
/// Told to a command center page when its window hides, minimizes, is
/// covered or goes to the background, and when it shows again, which pauses
/// and resumes what it draws.
const HIDDEN_EVENT: &str = "center-hidden";
const SHOWN_EVENT: &str = "center-shown";
const REOPENED_EVENT: &str = "center-reopened";
const WINDOWS_EVENT: &str = "center-windows";

/// Where a window opens on the screen under the mouse: at `size`, or
/// `SHARE` of the screen without one, at least the minimum where the
/// screen allows, centered.
#[cfg_attr(mobile, allow(dead_code))]
fn frame<R: Runtime>(
    app: &AppHandle<R>,
    size: Option<LogicalSize<f64>>,
) -> Option<(LogicalPosition<f64>, LogicalSize<f64>)> {
    let cursor = app.cursor_position().ok()?;
    let monitor = app
        .monitor_from_point(cursor.x, cursor.y)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let left = f64::from(area.position.x) / scale;
    let top = f64::from(area.position.y) / scale;
    let full_w = f64::from(area.size.width) / scale;
    let full_h = f64::from(area.size.height) / scale;
    let size = size.unwrap_or(LogicalSize::new(full_w * SHARE, full_h * SHARE));
    let width = size.width.max(MIN_WIDTH).min(full_w);
    let height = size.height.max(MIN_HEIGHT).min(full_h);
    let x = left + ((full_w - width) / 2.0).min(full_w - width).max(0.0);
    let y = top + ((full_h - height) / 2.0).min(full_h - height).max(0.0);
    Some((LogicalPosition::new(x, y), LogicalSize::new(width, height)))
}

fn bring_up<R: Runtime>(window: &WebviewWindow<R>) -> Result<()> {
    #[cfg(desktop)]
    if window.is_minimized().map_err(crate::host::failed)? {
        window.unminimize().map_err(crate::host::failed)?;
    }

    window.show().map_err(crate::host::failed)?;
    window.set_focus().map_err(crate::host::failed)?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn join_dock<R: Runtime>(app: &AppHandle<R>) {
    if let Err(e) = app.set_activation_policy(tauri::ActivationPolicy::Regular) {
        log::warn!("joining the Dock: {e}");
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn join_dock<R: Runtime>(_: &AppHandle<R>) {}

/// Keeps macOS WebKit from suspending occluded windows, which detaches the
/// `WKWebView` root layer (`hideContentUntilPendingUpdate`) and leaves bare
/// vibrancy in Mission Control and when switching Spaces. Occlusion and page
/// visibility still pause spinners, paintings and off-screen reads.
#[cfg_attr(mobile, allow(dead_code))]
const fn background_throttling(macos: bool) -> Option<BackgroundThrottlingPolicy> {
    if macos {
        Some(BackgroundThrottlingPolicy::Disabled)
    } else {
        None
    }
}

/// Builds command center window `label` titled `title`, moved down and
/// right by `offset` from where the main window opens. While it is open
/// Beep sits in the Dock.
#[cfg_attr(mobile, allow(dead_code, unused_variables, unused_mut))]
fn build<R: Runtime>(
    app: &AppHandle<R>,
    label: &str,
    title: &str,
    offset: f64,
    focus: bool,
    restoring: bool,
) -> Result<()> {
    #[cfg(desktop)]
    let focus = focus && crate::store::window_session::opens_on_active_desktop(app, label);
    #[cfg(mobile)]
    let _ = restoring;
    join_dock(app);
    let mut builder = crate::host::attach_storage(
        app,
        crate::navigation::guard(WebviewWindowBuilder::new(
            app,
            label,
            WebviewUrl::App("center.html".into()),
        )),
    )
    .title(title)
    .resizable(true)
    // Files dragged in from Finder reach the page as HTML drops, as in
    // the bar: a coding agent session uploads them to its machine.
    .disable_drag_drop_handler();
    // A phone window fills the screen: a desktop minimum leaves its webview at zero size.
    #[cfg(desktop)]
    {
        builder = builder
            .focused(focus)
            .maximizable(true)
            .min_inner_size(MIN_WIDTH, MIN_HEIGHT);
        if let Some(policy) = background_throttling(cfg!(target_os = "macos")) {
            builder = builder.background_throttling(policy);
        }
    }
    #[cfg(desktop)]
    if restoring {
        builder = builder.initialization_script("window.__BEEP_RESTORING_WINDOW__ = true;");
    }
    // The UI reads this to know it runs on a phone, before its scripts load.
    #[cfg(mobile)]
    {
        builder = builder.initialization_script("window.__BEEP_PHONE__ = true;");
    }
    // The last Home is on the page before its scripts run.
    #[cfg(desktop)]
    if label == LABEL
        && let Some(frame) = super::home_frame::load(app)
    {
        builder = builder.initialization_script(super::home_frame::script(&frame));
    }
    #[cfg(target_os = "macos")]
    {
        // The window starts on the system's sidebar material; the page tells its
        // styles so before they load, and switches to glass when a glass skin is active.
        builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .transparent(true)
            .effects(material_effects(WindowMaterial::Sidebar))
            .initialization_script("document.documentElement.dataset.material = 'vibrant';");
    }
    // Windows and Linux draw their own title bar, light when the system is: it
    // starts dark like the default skin, and the page sets it for a light one.
    #[cfg(all(desktop, not(target_os = "macos")))]
    {
        builder = builder.theme(Some(tauri::Theme::Dark));
    }
    // A project window takes the last one's size; one opened before
    // comes back where it was (the window-state plugin).
    #[cfg(desktop)]
    {
        let size = app
            .try_state::<App>()
            .and_then(|backend| backend.try_state::<Prefs>())
            .filter(|_| alone(label))
            .and_then(|prefs| prefs.project_window());
        builder = match frame(app, size) {
            Some((position, size)) => builder
                .position(position.x + offset, position.y + offset)
                .inner_size(size.width, size.height),
            None => builder.inner_size(MIN_WIDTH, MIN_HEIGHT).center(),
        };
    }
    #[cfg(all(target_os = "macos", debug_assertions))]
    if let Some(live) = app.try_state::<super::live::Assets>() {
        let assets = live.inner().clone();
        builder = builder.on_web_resource_request(move |request, response| {
            if let Some(bytes) = assets.get(request.uri().path()) {
                *response.body_mut() = bytes.into();
                response.headers_mut().remove("content-length");
                response.headers_mut().insert(
                    "cache-control",
                    tauri::http::HeaderValue::from_static("no-store"),
                );
            }
        });
    }
    let window = builder.build().map_err(crate::host::failed)?;
    crate::host::open_view(&app.state::<App>(), &window);

    if let Err(e) = watch_occlusion(&window) {
        log::warn!("watching whether {label} is covered: {e}");
    }

    #[cfg(target_os = "ios")]
    window
        .with_webview(|webview| crate::platform::ios_keyboard::hide_bar(webview.inner()))
        .map_err(crate::host::failed)?;
    #[cfg(desktop)]
    {
        let is_alone = alone(label);
        let webview_window = window.clone();
        let window = window.as_ref().window();
        app.run_on_main_thread(move || {
            let on_active = crate::store::window_session::opened(&window);
            tell(
                window.app_handle(),
                window.label(),
                on_screen(&window),
                Tell::Always,
            );
            if focus
                && on_active
                && let Err(e) = webview_window.set_focus()
            {
                log::warn!("focusing {}: {e}", window.label());
            }
        })
        .map_err(crate::host::failed)?;
        if is_alone {
            tell_windows(app, None);
        }
    }
    #[cfg(mobile)]
    if focus {
        window.set_focus().map_err(crate::host::failed)?;
    }
    Ok(())
}

/// Opens the main window on launch unless it was left closed while detached
/// windows stayed open.
#[cfg(desktop)]
pub fn open_at_launch(app: &AppHandle) -> Result<()> {
    if !crate::store::window_session::should_open_main(app) {
        return Ok(());
    }
    open(app)
}

/// Shows the window, opening it if needed. A window that was closed is
/// only hidden, so it comes back with what it showed.
pub fn open<R: Runtime>(app: &AppHandle<R>) -> Result<()> {
    bar::hide(app);
    let Some(window) = app.get_webview_window(LABEL) else {
        return build(app, LABEL, "Beep", 0.0, true, false);
    };

    if !window.is_visible().map_err(crate::host::failed)? {
        join_dock(app);
        #[cfg(desktop)]
        if !crate::store::window_session::opens_on_active_desktop(app, LABEL) {
            let window = window.as_ref().window();
            app.run_on_main_thread(move || {
                crate::store::window_session::show_hidden_unfocused(&window);
                tell(window.app_handle(), LABEL, on_screen(&window), Tell::Always);
            })
            .map_err(crate::host::failed)?;
            if let Err(e) = app.emit_to(LABEL, REOPENED_EVENT, ()) {
                log::warn!("telling the command center it reopened: {e}");
            }
            return Ok(());
        }

        bring_up(&window)?;
        #[cfg(desktop)]
        {
            let window = window.as_ref().window();
            app.run_on_main_thread(move || {
                crate::store::window_session::opened(&window);
            })
            .map_err(crate::host::failed)?;
        }
        // WKWebView may still report a hidden window as visible, so the
        // page hears it from here.
        tell(app, LABEL, true, Tell::Always);
        if let Err(e) = app.emit_to(LABEL, REOPENED_EVENT, ()) {
            log::warn!("telling the command center it reopened: {e}");
        }
        return Ok(());
    }

    bring_up(&window)
}

/// Brings up detached window `label` when it is already open; `false` when it
/// is not.
pub(crate) fn focus_open<R: Runtime>(app: &AppHandle<R>, label: &str) -> Result<bool> {
    let Some(window) = app.get_webview_window(label) else {
        return Ok(false);
    };
    bar::hide(app);
    join_dock(app);
    bring_up(&window)?;
    Ok(true)
}

/// Closing the main window hides it instead, so it keeps its page and data
/// and reopens at once. Its data keeps syncing slowly while hidden.
/// False for any other window, which closes.
pub(crate) fn hide_on_close<R: Runtime>(window: &Window<R>) -> bool {
    if window.label() != LABEL {
        if alone(window.label()) {
            tell_windows(window.app_handle(), Some(window.label()));
        }
        return false;
    }

    let app = window.app_handle();

    if let Err(e) = window.hide() {
        log::warn!("hiding the window: {e}");
        return false;
    }
    // Only the focused window holds notices back.
    tell(app, LABEL, false, Tell::Always);
    closed(app, LABEL);
    true
}

/// Cmd-W: closes the window it came from, which for the main window hides
/// it (`hide_on_close`).
#[tauri::command]
pub fn center_close_window(window: Window) -> Result<()> {
    window.close().map_err(crate::host::failed)
}

/// Whether a command center window, the main one or a project's or chat's, is on
/// screen, leaving out `closing`, which may still be listed. The main
/// window hides when closed.
#[cfg(target_os = "macos")]
fn center_open<R: Runtime>(app: &AppHandle<R>, closing: &str) -> bool {
    app.webview_windows().iter().any(|(label, window)| {
        label != closing && is_center(label) && window.is_visible().unwrap_or(true)
    })
}

/// Command center windows are ordinary windows: while one is open Beep sits
/// in the Dock and Cmd-Tab, and goes back to the menu bar once the last
/// closes.
#[cfg(target_os = "macos")]
pub(crate) fn closed<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if is_center(label)
        && !center_open(app, label)
        && let Err(e) = app.set_activation_policy(tauri::ActivationPolicy::Accessory)
    {
        log::warn!("leaving the Dock: {e}");
    }
}

/// What opening a project or a chat in its own window does.
#[derive(Debug, PartialEq, Eq)]
enum Pick {
    /// Its window is open already: bring that one up.
    Focus(String),
    /// A new window, `cascade` project windows being open already, so it
    /// opens a step further down than the last and none hides another.
    Open { label: String, cascade: u32 },
}

/// What to do for project `name`, given the labels of the windows open.
fn pick<'a>(alone: &Alone, open: impl IntoIterator<Item = &'a str>) -> Pick {
    let label = alone.label();
    let mut cascade: u32 = 0;

    for open in open {
        if open == label {
            return Pick::Focus(label);
        }

        if self::alone(open) {
            cascade = cascade.saturating_add(1);
        }
    }

    Pick::Open { label, cascade }
}

/// Whether opening a detached window focused one already open or built a new one.
pub(super) enum DetachedOpen {
    Focused(String),
    Built,
}

/// Opens a project or a chat in a window of its own, or brings up the one
/// it has. Calls `prepare` with the window's label before building or focusing,
/// and `cancel` if that fails.
pub(super) fn open_detached<R: Runtime>(
    app: &AppHandle<R>,
    alone: &Alone,
    prepare: impl FnOnce(&str),
    cancel: impl FnOnce(&str),
) -> Result<DetachedOpen> {
    bar::hide(app);
    let labels: Vec<String> = app.webview_windows().into_keys().collect();

    match pick(alone, labels.iter().map(String::as_str)) {
        Pick::Focus(label) => match app.get_webview_window(&label) {
            Some(window) => {
                prepare(&label);
                if let Err(err) = bring_up(&window) {
                    cancel(&label);
                    return Err(err);
                }
                Ok(DetachedOpen::Focused(label))
            }
            None => {
                prepare(&label);
                if let Err(err) = build(app, &label, alone.title(), CASCADE, true, false) {
                    cancel(&label);
                    return Err(err);
                }
                Ok(DetachedOpen::Built)
            }
        },
        Pick::Open { label, cascade } => {
            // The first step is already one in, off the main window.
            let steps = f64::from(cascade % 8 + 1);
            prepare(&label);
            if let Err(err) = build(app, &label, alone.title(), CASCADE * steps, true, false) {
                cancel(&label);
                return Err(err);
            }
            Ok(DetachedOpen::Built)
        }
    }
}

#[cfg(desktop)]
pub(crate) fn restore_detached(app: &AppHandle) {
    for target in app
        .state::<crate::store::window_session::WindowSession>()
        .open_windows()
    {
        let label = target.label();
        if app.get_webview_window(&label).is_none()
            && let Err(error) = build(app, &label, target.title(), CASCADE, false, true)
        {
            log::warn!("reopening a detached window: {error}");
        }
    }
}

/// Backing window material requested by the active skin on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowMaterial {
    /// Standard translucent sidebar material; page panes stay opaque.
    Sidebar,
    /// Frosted dark glass (macOS 26 Liquid Glass Regular, HudWindow fallback).
    Glass,
    /// High-transparency dark glass (macOS 26 Liquid Glass Clear, UnderWindowBackground fallback).
    GlassClear,
    /// Frosted light glass (macOS 26 Liquid Glass Regular, UnderWindowBackground fallback).
    GlassLight,
}

#[cfg(desktop)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn material_effects(material: WindowMaterial) -> WindowEffectsConfig {
    match material {
        WindowMaterial::Sidebar => EffectsBuilder::new()
            .effect(Effect::Sidebar)
            .state(EffectState::FollowsWindowActiveState)
            .build(),
        WindowMaterial::Glass => EffectsBuilder::new()
            .effects([Effect::LiquidGlassRegular, Effect::HudWindow])
            .state(EffectState::FollowsWindowActiveState)
            .build(),
        WindowMaterial::GlassClear => EffectsBuilder::new()
            .effects([Effect::LiquidGlassClear, Effect::UnderWindowBackground])
            .state(EffectState::FollowsWindowActiveState)
            .build(),
        WindowMaterial::GlassLight => EffectsBuilder::new()
            .effects([Effect::LiquidGlassRegular, Effect::UnderWindowBackground])
            .state(EffectState::FollowsWindowActiveState)
            .build(),
    }
}

#[cfg(desktop)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const fn material_theme(material: WindowMaterial) -> Option<tauri::Theme> {
    match material {
        WindowMaterial::Sidebar => None,
        WindowMaterial::Glass | WindowMaterial::GlassClear => Some(tauri::Theme::Dark),
        WindowMaterial::GlassLight => Some(tauri::Theme::Light),
    }
}

/// Switches a command center window's macOS glass material and appearance to
/// match the active skin; no-op off macOS.
#[tauri::command]
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn center_window_material(window: WebviewWindow, material: WindowMaterial) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        window
            .set_theme(material_theme(material))
            .map_err(crate::host::failed)?;
        window
            .set_effects(material_effects(material))
            .map_err(crate::host::failed)?;
    }
    Ok(())
}

/// What the calling window shows alone, `None` in the main window.
#[tauri::command]
pub fn center_window_alone(window: WebviewWindow) -> Option<Alone> {
    Alone::of(window.label())
}

/// The detached project and chat windows open right now.
#[tauri::command]
pub fn center_open_windows(app: AppHandle) -> Vec<Alone> {
    let labels: Vec<String> = app.webview_windows().into_keys().collect();
    alone_windows(labels.iter().map(String::as_str), None)
}

/// The detached project and chat windows in `open`, leaving out `closing`.
fn alone_windows<'a>(open: impl IntoIterator<Item = &'a str>, closing: Option<&str>) -> Vec<Alone> {
    let mut list: Vec<Alone> = open
        .into_iter()
        .filter(|label| Some(*label) != closing)
        .filter_map(Alone::of)
        .collect();
    list.sort_by_cached_key(Alone::label);
    list
}

/// Tells shown windows which detached project and chat windows are open, and
/// holds the latest list for hidden ones.
fn tell_windows<R: Runtime>(app: &AppHandle<R>, closing: Option<&str>) {
    let labels: Vec<String> = app.webview_windows().into_keys().collect();
    let open = alone_windows(labels.iter().map(String::as_str), closing);
    if let Err(e) = emit_latest(&app.state::<App>(), WINDOWS_EVENT, open) {
        log::warn!("telling windows which detached windows are open: {e}");
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn closed<R: Runtime>(_: &AppHandle<R>, _: &str) {}

/// Tells a newly loaded command center page whether its window is on screen,
/// so windows restored off screen or on another Space pause immediately.
pub(crate) fn on_load<R: Runtime>(webview: &Webview<R>) {
    if !is_center(webview.label()) {
        return;
    }

    let window = webview.window();
    if let Err(e) = webview.app_handle().run_on_main_thread(move || {
        tell(
            window.app_handle(),
            window.label(),
            on_screen(&window),
            Tell::Always,
        );
    }) {
        log::warn!("syncing visibility on load for {}: {e}", webview.label());
    }
}

/// Whether a page hears its window's state again when nothing changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tell {
    /// A single event the page may have missed, or a page that was
    /// reloaded since it last heard.
    Always,
    /// One of a burst, such as a resize while dragging.
    #[cfg_attr(mobile, allow(dead_code))]
    Changed,
}

/// Tells page `label` whether its window is on screen.
fn tell<R: Runtime>(app: &AppHandle<R>, label: &str, shown: bool, when: Tell) {
    let changed = app
        .state::<App>()
        .try_state::<OnScreen>()
        .is_none_or(|told| told.record(label, shown));

    if !changed && when == Tell::Changed {
        return;
    }

    #[cfg(windows)]
    webview_shows(app, label, shown);

    let event = if shown { SHOWN_EVENT } else { HIDDEN_EVENT };

    if let Err(e) = app.emit_to(label, event, ()) {
        log::warn!("telling {label} whether it shows: {e}");
    }

    if shown {
        flush_held(&app.state::<App>(), label);
    }
}

/// Tells WebView2 whether window `label` shows. It throttles the page's
/// timers and frees memory only while told it is hidden; a minimized or
/// hidden window does not tell it.
#[cfg(windows)]
fn webview_shows<R: Runtime>(app: &AppHandle<R>, label: &str, shown: bool) {
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    let told = window.with_webview(move |webview| {
        // SAFETY: Tauri hands out the webview's live controller and runs
        // this on the main thread, where WebView2 expects its calls.
        if let Err(e) = unsafe { webview.controller().SetIsVisible(shown) } {
            log::warn!("telling WebView2 whether its window shows: {e}");
        }
    });

    if let Err(e) = told {
        log::warn!("reaching the webview of {label}: {e}");
    }
}

/// What a window event says about whether a command center window shows:
/// `None` when it says nothing. `on_screen` asks the window system.
fn shown_after(event: &WindowEvent, on_screen: impl FnOnce() -> bool) -> Option<(bool, Tell)> {
    // Phones learn it from suspend and resume alone.
    #[cfg(mobile)]
    let _ = on_screen;

    match event {
        // A phone app going to the background, and coming back. iOS sends
        // only focus when the app returns from Control Center.
        #[cfg(mobile)]
        WindowEvent::Suspended => Some((false, Tell::Always)),
        #[cfg(mobile)]
        WindowEvent::Resumed | WindowEvent::Focused(true) => Some((true, Tell::Always)),
        #[cfg(mobile)]
        _ => None,
        // Minimizing and restoring resize the window on Linux and Windows;
        // macOS says so through occlusion (`watch_occlusion`).
        #[cfg(desktop)]
        WindowEvent::Focused(true) => Some((true, Tell::Always)),
        #[cfg(desktop)]
        WindowEvent::Focused(false) | WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
            Some((on_screen(), Tell::Changed))
        }
        #[cfg(desktop)]
        _ => None,
    }
}

/// Follows a command center window's events, so its page pauses while it
/// is minimized, covered or in the background.
pub(crate) fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if !is_center(window.label()) {
        return;
    }

    // Back from the background, or from Control Center, which sends only
    // focus: the links come back as well.
    #[cfg(mobile)]
    if let Some(fleet) = window
        .app_handle()
        .try_state::<App>()
        .and_then(|backend| backend.try_state::<std::sync::Arc<beep_app::fleet::Fleet>>())
    {
        match event {
            WindowEvent::Suspended => fleet.went_away(),
            WindowEvent::Resumed | WindowEvent::Focused(true) => {
                let fleet = fleet.inner().clone();
                tauri::async_runtime::spawn(async move { fleet.came_back().await });
            }
            _ => {}
        }
    }

    #[cfg(desktop)]
    if let WindowEvent::Resized(size) = event {
        note_project_size(window, *size);
    }

    #[cfg(desktop)]
    if matches!(
        event,
        WindowEvent::Focused(_) | WindowEvent::Moved(_) | WindowEvent::Resized(_)
    ) {
        crate::store::window_session::changed(window);
    }

    if let Some((shown, when)) = shown_after(event, || on_screen(window)) {
        tell(window.app_handle(), window.label(), shown, when);
    }
}

/// Notes a project window's size for the next project window, unless it
/// fills the screen or is minimized.
#[cfg(desktop)]
fn note_project_size<R: Runtime>(window: &Window<R>, size: tauri::PhysicalSize<u32>) {
    let filled = || {
        window.is_maximized().unwrap_or(true)
            || window.is_fullscreen().unwrap_or(true)
            || window.is_minimized().unwrap_or(true)
    };

    if !alone(window.label()) || size.width == 0 || filled() {
        return;
    }

    if let (Some(prefs), Ok(scale)) = (
        window
            .app_handle()
            .try_state::<App>()
            .and_then(|backend| backend.try_state::<Prefs>()),
        window.scale_factor(),
    ) {
        prefs.note_project_window(size.to_logical(scale));
    }
}

/// Whether `window` is on screen: shown and not minimized.
#[cfg(all(desktop, not(target_os = "macos")))]
fn on_screen<R: Runtime>(window: &Window<R>) -> bool {
    window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false)
}

/// Whether any part of `window` is on screen: not hidden, minimized, fully
/// covered or on another Space. Main thread only.
#[cfg(target_os = "macos")]
fn on_screen<R: Runtime>(window: &Window<R>) -> bool {
    use objc2_app_kit::{NSWindow, NSWindowOcclusionState};

    let Ok(ns_window) = window.ns_window() else {
        return true;
    };
    // SAFETY: Tauri hands out the window's live NSWindow, and this runs on
    // the main thread, from a window event or an AppKit notification.
    let ns_window = unsafe { &*ns_window.cast::<NSWindow>() };
    ns_window
        .occlusionState()
        .contains(NSWindowOcclusionState::Visible)
}

#[cfg(mobile)]
fn on_screen<R: Runtime>(_: &Window<R>) -> bool {
    true
}

/// What `NSNotificationCenter` returns to remove an observer with.
#[cfg(target_os = "macos")]
type Observer =
    objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>;

#[cfg(target_os = "macos")]
thread_local! {
    /// The occlusion observer of each command center window. Main thread only.
    static OCCLUSION: std::cell::RefCell<HashMap<String, Observer>> =
        std::cell::RefCell::new(HashMap::new());
}

/// Tells the page when its window is minimized, covered, on another Space
/// or back, which macOS reports only as occlusion. Main thread only.
#[cfg(target_os = "macos")]
fn watch_occlusion<R: Runtime>(window: &WebviewWindow<R>) -> Result<()> {
    use block2::RcBlock;
    use objc2_app_kit::{NSWindow, NSWindowDidChangeOcclusionStateNotification};
    use objc2_foundation::{NSNotification, NSNotificationCenter};
    use std::ptr::NonNull;

    let ns_window = window.ns_window().map_err(crate::host::failed)?;
    let watched = window.as_ref().window();
    let label = watched.label().to_owned();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| {
        crate::store::window_session::changed(&watched);
        tell(
            watched.app_handle(),
            watched.label(),
            on_screen(&watched),
            Tell::Changed,
        );
    });
    // SAFETY: the object is the window's live NSWindow. With no queue the
    // block runs where AppKit posts the notification, on the main thread,
    // and `forget` removes it before the window goes.
    let observer = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidChangeOcclusionStateNotification),
            Some(&*ns_window.cast::<NSWindow>()),
            None,
            &block,
        )
    };
    OCCLUSION.with_borrow_mut(|observers| observers.insert(label, observer));
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn watch_occlusion<R: Runtime>(_: &WebviewWindow<R>) -> Result<()> {
    Ok(())
}

/// Window `label` is gone: stops watching it, and notes its size for the next one.
pub(crate) fn forget<R: Runtime>(app: &AppHandle<R>, label: &str) {
    // The next project window opens at the size this one had.
    if alone(label) {
        if let Some(prefs) = app
            .try_state::<App>()
            .and_then(|backend| backend.try_state::<Prefs>())
        {
            prefs.save();
        }
        tell_windows(app, Some(label));
    }

    #[cfg(target_os = "macos")]
    if let Some(observer) = OCCLUSION.with_borrow_mut(|observers| observers.remove(label)) {
        let observer: &objc2::runtime::AnyObject = (*observer).as_ref();
        // SAFETY: the observer came from `addObserverForName` on this center.
        unsafe { objc2_foundation::NSNotificationCenter::defaultCenter().removeObserver(observer) };
    }
}
