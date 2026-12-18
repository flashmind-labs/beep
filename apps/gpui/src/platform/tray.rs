//! Cross-platform system tray controller (`tray-icon` + `muda`) with an
//! in-memory 22x22 monochrome icon and event-driven action delivery.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tokio::sync::mpsc;
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Side length in pixels of the in-memory RGBA tray icon.
pub const TRAY_ICON_SIZE: u32 = 22;

const MENU_ID_OPEN: &str = "beep.tray.open";
const MENU_ID_NEW_SESSION: &str = "beep.tray.new_session";
const MENU_ID_QUIT: &str = "beep.tray.quit";

type TrayCallback = Arc<dyn Fn(TrayAction) + Send + Sync>;

static NEXT_OWNER_ID: AtomicU64 = AtomicU64::new(1);
static TRAY_DISPATCH: OnceLock<Mutex<Option<(u64, TrayCallback)>>> = OnceLock::new();

/// Typed user actions emitted by the Beep system tray icon and context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayAction {
    Open,
    NewSession,
    Quit,
}

impl TrayAction {
    /// Maps a `muda` menu item identifier string to a `TrayAction`.
    pub fn from_menu_id(id: &str) -> Option<Self> {
        match id {
            MENU_ID_OPEN => Some(Self::Open),
            MENU_ID_NEW_SESSION => Some(Self::NewSession),
            MENU_ID_QUIT => Some(Self::Quit),
            _ => None,
        }
    }
}

/// Owns the live `tray_icon::TrayIcon` and `muda::Menu` handles.
///
/// Dropping `TrayController` removes the icon from the OS tray and unhooks its
/// action callback.
pub struct TrayController {
    tray: TrayIcon,
    menu: Menu,
    owner_id: u64,
}

impl TrayController {
    #[cfg(not(target_os = "linux"))]
    pub fn start() -> Result<(Self, mpsc::UnboundedReceiver<TrayAction>)> {
        Self::new()
    }

    // GTK needs its own event loop alongside GPUI's Linux dispatcher.
    #[cfg(target_os = "linux")]
    pub fn start() -> Result<(
        tokio::sync::oneshot::Sender<()>,
        mpsc::UnboundedReceiver<TrayAction>,
    )> {
        ensure_tray_environment()?;
        let (stop, shutdown) = tokio::sync::oneshot::channel();
        let (tx, rx) = mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name("system-tray".into())
            .spawn(move || {
                let _tray = match Self::with_callback(move |action| {
                    let _ = tx.send(action);
                }) {
                    Ok(tray) => tray,
                    Err(error) => {
                        tracing::warn!("System tray unavailable: {error:#}");
                        return;
                    }
                };
                gtk::glib::MainContext::default().spawn_local(async move {
                    let _ = shutdown.await;
                    gtk::main_quit();
                });
                gtk::main();
            })?;
        Ok((stop, rx))
    }

    /// Creates the Beep system tray icon and returns an unbounded async receiver
    /// delivering `TrayAction` events with zero polling.
    pub fn new() -> Result<(Self, mpsc::UnboundedReceiver<TrayAction>)> {
        let (tx, rx) = mpsc::unbounded_channel();
        let controller = Self::with_callback(move |action| {
            let _ = tx.send(action);
        })?;
        Ok((controller, rx))
    }

    /// Creates the Beep system tray icon and invokes `on_action` directly from
    /// the OS menu/tray event callback.
    pub fn with_callback<F>(on_action: F) -> Result<Self>
    where
        F: Fn(TrayAction) + Send + Sync + 'static,
    {
        ensure_tray_environment()?;

        #[cfg(target_os = "linux")]
        gtk::init().map_err(|error| anyhow::anyhow!("Initializing tray display: {error}"))?;
        let icon = build_tray_icon()?;
        let (tray, menu) = catch_unwind(AssertUnwindSafe(move || -> Result<(TrayIcon, Menu)> {
            let menu = Menu::new();
            let open_item = MenuItem::with_id(MENU_ID_OPEN, "Open Beep", true, None);
            let new_session_item =
                MenuItem::with_id(MENU_ID_NEW_SESSION, "New Session", true, None);
            let separator = PredefinedMenuItem::separator();
            let quit_item = MenuItem::with_id(MENU_ID_QUIT, "Quit Beep", true, None);

            menu.append_items(&[&open_item, &new_session_item, &separator, &quit_item])
                .context("populating system tray menu")?;

            let show_menu_on_left_click = cfg!(target_os = "macos");
            let tray = TrayIconBuilder::new()
                .with_tooltip("Beep")
                .with_icon(icon)
                .with_icon_as_template(cfg!(target_os = "macos"))
                .with_menu(Box::new(menu.clone()))
                .with_menu_on_left_click(show_menu_on_left_click)
                .with_menu_on_right_click(true)
                .build()
                .context("building OS system tray icon")?;

            Ok((tray, menu))
        }))
        .map_err(|payload| {
            anyhow::anyhow!(
                "system tray initialization panicked: {}",
                panic_text(payload)
            )
        })??;

        let owner_id = NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed);
        install_tray_callback(owner_id, Arc::new(on_action));

        Ok(Self {
            tray,
            menu,
            owner_id,
        })
    }

    /// Updates the tray tooltip text where supported by the OS backend.
    pub fn set_tooltip(&self, tooltip: Option<&str>) -> Result<()> {
        self.tray
            .set_tooltip(tooltip)
            .context("updating system tray tooltip")
    }

    /// Shows or hides the tray icon.
    pub fn set_visible(&self, visible: bool) -> Result<()> {
        self.tray
            .set_visible(visible)
            .context("updating system tray visibility")
    }

    /// Underlying `tray_icon::TrayIcon` handle.
    pub fn tray_icon(&self) -> &TrayIcon {
        &self.tray
    }

    /// Underlying `muda::Menu` handle.
    pub fn menu(&self) -> &Menu {
        &self.menu
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        if let Some(slot) = TRAY_DISPATCH.get() {
            let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
            if guard.as_ref().is_some_and(|(id, _)| *id == self.owner_id) {
                *guard = None;
            }
        }
    }
}

fn install_tray_callback(owner_id: u64, callback: TrayCallback) {
    let slot = TRAY_DISPATCH.get_or_init(|| {
        MenuEvent::set_event_handler(Some(|event: MenuEvent| {
            if let Some(action) = TrayAction::from_menu_id(event.id().as_ref()) {
                dispatch_tray_action(action);
            }
        }));

        TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
            if cfg!(target_os = "macos") {
                return;
            }
            let should_open = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if should_open {
                dispatch_tray_action(TrayAction::Open);
            }
        }));

        Mutex::new(None)
    });

    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((owner_id, callback));
}

fn dispatch_tray_action(action: TrayAction) {
    let callback = TRAY_DISPATCH.get().and_then(|slot| {
        let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|(_, cb)| Arc::clone(cb))
    });

    if let Some(cb) = callback {
        cb(action);
    }
}

fn ensure_tray_environment() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        if !linux_has_display() {
            anyhow::bail!(
                "headless Linux session (DISPLAY and WAYLAND_DISPLAY unset); skipping system tray"
            );
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn linux_has_display_vars(
    display: Option<&std::ffi::OsStr>,
    wayland: Option<&std::ffi::OsStr>,
) -> bool {
    display.is_some_and(|v| !v.is_empty()) || wayland.is_some_and(|v| !v.is_empty())
}

#[cfg(target_os = "linux")]
fn linux_has_display() -> bool {
    let display = std::env::var_os("DISPLAY");
    let wayland = std::env::var_os("WAYLAND_DISPLAY");
    linux_has_display_vars(display.as_deref(), wayland.as_deref())
}

/// Builds a `tray_icon::Icon` from [`generate_monochrome_icon_rgba`].
pub fn build_tray_icon() -> Result<Icon> {
    let rgba = generate_monochrome_icon_rgba();
    Icon::from_rgba(rgba, TRAY_ICON_SIZE, TRAY_ICON_SIZE).context("creating 22x22 RGBA tray icon")
}

/// Generates a crisp anti-aliased 22x22 monochrome RGBA Beep emblem in memory
/// (rounded squircle ring + centered pulse dot) with zero external PNG assets.
pub fn generate_monochrome_icon_rgba() -> Vec<u8> {
    let dim = TRAY_ICON_SIZE as usize;
    let mut rgba = vec![0u8; dim * dim * 4];

    // macOS NSImage template icons read alpha over black pixels; Windows and Linux
    // panels render RGB directly and expect a light monochrome glyph.
    #[cfg(target_os = "macos")]
    let tone = [0u8, 0u8, 0u8];
    #[cfg(not(target_os = "macos"))]
    let tone = [0xF4u8, 0xF4u8, 0xF5u8];

    let center = (TRAY_ICON_SIZE as f32 - 1.0) * 0.5;
    // Align straight strokes to integer pixel centers (x/y = 3 and 18) for razor-sharp 1x rendering.
    let half_extent = 7.5_f32;
    let corner_radius = 3.5_f32;
    let ring_half_stroke = 0.9_f32;
    let dot_radius = 2.2_f32;

    for y in 0..dim {
        for x in 0..dim {
            let px = x as f32 - center;
            let py = y as f32 - center;

            let box_sdf = rounded_box_sdf(px, py, half_extent, corner_radius);
            let ring_sdf = box_sdf.abs() - ring_half_stroke;
            let dot_sdf = (px * px + py * py).sqrt() - dot_radius;
            let sdf = ring_sdf.min(dot_sdf);

            let coverage = (0.5 - sdf).clamp(0.0, 1.0);
            let alpha = (coverage * 255.0).round() as u8;

            if alpha > 0 {
                let idx = (y * dim + x) * 4;
                rgba[idx] = tone[0];
                rgba[idx + 1] = tone[1];
                rgba[idx + 2] = tone[2];
                rgba[idx + 3] = alpha;
            }
        }
    }

    rgba
}

fn rounded_box_sdf(px: f32, py: f32, half_extent: f32, radius: f32) -> f32 {
    let inner = half_extent - radius;
    let qx = px.abs() - inner;
    let qy = py.abs() - inner;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - radius
}

fn panic_text(payload: Box<dyn Any + Send>) -> String {
    if let Some(msg) = payload.downcast_ref::<&str>() {
        (*msg).to_owned()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "unknown tray backend panic".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MENU_ID_NEW_SESSION, MENU_ID_OPEN, MENU_ID_QUIT, TRAY_ICON_SIZE, TrayAction,
        build_tray_icon, generate_monochrome_icon_rgba, linux_has_display_vars,
    };
    use std::ffi::OsStr;

    #[test]
    fn monochrome_22x22_icon_is_valid_with_transparent_corners_and_opaque_glyph() {
        let rgba = generate_monochrome_icon_rgba();
        let dim = TRAY_ICON_SIZE as usize;
        assert_eq!(TRAY_ICON_SIZE, 22);
        assert_eq!(rgba.len(), dim * dim * 4);

        // Outer corners stay fully transparent.
        assert_eq!(rgba[3], 0);
        assert_eq!(rgba[((dim - 1) * dim + (dim - 1)) * 4 + 3], 0);

        // Center dot and pixel-snapped squircle border strokes are fully opaque.
        let center_alpha = rgba[(10 * dim + 10) * 4 + 3];
        let border_alpha = rgba[(10 * dim + 3) * 4 + 3];
        assert_eq!(center_alpha, 255);
        assert_eq!(border_alpha, 255);

        build_tray_icon().expect("22x22 RGBA buffer constructs a valid tray_icon::Icon");
    }

    #[test]
    fn menu_ids_map_to_typed_tray_actions() {
        assert_eq!(
            TrayAction::from_menu_id(MENU_ID_OPEN),
            Some(TrayAction::Open)
        );
        assert_eq!(
            TrayAction::from_menu_id(MENU_ID_NEW_SESSION),
            Some(TrayAction::NewSession)
        );
        assert_eq!(
            TrayAction::from_menu_id(MENU_ID_QUIT),
            Some(TrayAction::Quit)
        );
        assert_eq!(TrayAction::from_menu_id("unknown"), None);
    }

    #[test]
    fn headless_display_probe_rejects_empty_env_vars() {
        assert!(!linux_has_display_vars(None, None));
        assert!(!linux_has_display_vars(
            Some(OsStr::new("")),
            Some(OsStr::new(""))
        ));
        assert!(linux_has_display_vars(Some(OsStr::new(":0")), None));
        assert!(linux_has_display_vars(None, Some(OsStr::new("wayland-0"))));
    }

    #[test]
    fn tray_controller_new_never_panics_without_tray_daemon() {
        let _ = super::TrayController::new();
    }
}
