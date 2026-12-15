//! Global keyboard shortcut registration (`global-hotkey`) with event-driven
//! callback / async channel delivery and zero polling loops.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::str::FromStr as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use global_hotkey::GlobalHotKeyManager;
pub use global_hotkey::hotkey::{Code, HotKey, Modifiers};
pub use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use tokio::sync::mpsc;

/// Default global toggle shortcut (`Cmd+Shift+B` on macOS, `Ctrl+Shift+B` elsewhere).
#[cfg(target_os = "macos")]
pub const DEFAULT_TOGGLE_SHORTCUT: &str = "Cmd+Shift+B";

/// Default global toggle shortcut (`Cmd+Shift+B` on macOS, `Ctrl+Shift+B` elsewhere).
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_TOGGLE_SHORTCUT: &str = "Ctrl+Shift+B";

type HotkeyCallback = Arc<dyn Fn(GlobalHotKeyEvent) + Send + Sync>;

struct ActiveBinding {
    owner_id: u64,
    hotkey_id: u32,
    callback: HotkeyCallback,
}

static NEXT_OWNER_ID: AtomicU64 = AtomicU64::new(1);
static HOTKEY_DISPATCH: OnceLock<Mutex<Option<ActiveBinding>>> = OnceLock::new();

/// Returns the platform-default global toggle `HotKey` (`Cmd+Shift+B` / `Ctrl+Shift+B`).
pub fn default_toggle_hotkey() -> HotKey {
    #[cfg(target_os = "macos")]
    let mods = Modifiers::SUPER | Modifiers::SHIFT;
    #[cfg(not(target_os = "macos"))]
    let mods = Modifiers::CONTROL | Modifiers::SHIFT;

    HotKey::new(Some(mods), Code::KeyB)
}

/// Parses a shortcut string such as `"Cmd+Shift+B"` or `"Ctrl+Alt+Space"` into a `HotKey`.
pub fn parse_shortcut(shortcut: &str) -> Result<HotKey> {
    let trimmed = shortcut.trim();
    anyhow::ensure!(
        !trimmed.is_empty(),
        "hotkey shortcut string must not be empty"
    );
    HotKey::from_str(trimmed).with_context(|| format!("parsing global shortcut '{trimmed}'"))
}

/// Non-blocking check against `GlobalHotKeyEvent::receiver()` when no callback handler is installed.
pub fn try_poll_hotkey_event() -> Option<GlobalHotKeyEvent> {
    GlobalHotKeyEvent::receiver().try_recv().ok()
}

/// Owns the OS `GlobalHotKeyManager` registration for Beep's global toggle shortcut.
pub struct HotkeyManager {
    manager: GlobalHotKeyManager,
    toggle_hotkey: HotKey,
    owner_id: u64,
}

impl HotkeyManager {
    /// Registers `shortcut` (or [`DEFAULT_TOGGLE_SHORTCUT`] when `None`) and returns
    /// an unbounded async receiver of `GlobalHotKeyEvent`s with zero polling.
    pub fn new(
        shortcut: Option<&str>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<GlobalHotKeyEvent>)> {
        let (tx, rx) = mpsc::unbounded_channel();
        let manager = Self::with_callback(shortcut, move |event| {
            let _ = tx.send(event);
        })?;
        Ok((manager, rx))
    }

    /// Registers `shortcut` (or [`DEFAULT_TOGGLE_SHORTCUT`] when `None`) and forwards
    /// matching `GlobalHotKeyEvent`s directly to `on_event` without blocking or polling.
    pub fn with_callback<F>(shortcut: Option<&str>, on_event: F) -> Result<Self>
    where
        F: Fn(GlobalHotKeyEvent) + Send + Sync + 'static,
    {
        ensure_hotkey_environment()?;

        let toggle_hotkey = match shortcut {
            Some(spec) => parse_shortcut(spec)?,
            None => default_toggle_hotkey(),
        };

        let manager = catch_unwind(AssertUnwindSafe(GlobalHotKeyManager::new))
            .map_err(|payload| {
                anyhow::anyhow!(
                    "global hotkey manager panicked during initialization: {}",
                    panic_text(payload)
                )
            })?
            .context("initializing OS global hotkey manager")?;

        manager
            .register(toggle_hotkey)
            .with_context(|| format!("registering global shortcut {toggle_hotkey}"))?;

        let owner_id = NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed);
        install_hotkey_binding(ActiveBinding {
            owner_id,
            hotkey_id: toggle_hotkey.id(),
            callback: Arc::new(on_event),
        });

        Ok(Self {
            manager,
            toggle_hotkey,
            owner_id,
        })
    }

    /// Replaces the active global toggle shortcut at runtime.
    pub fn set_toggle_shortcut(&mut self, shortcut: &str) -> Result<HotKey> {
        let next = parse_shortcut(shortcut)?;
        if next == self.toggle_hotkey {
            return Ok(next);
        }

        self.manager
            .unregister(self.toggle_hotkey)
            .with_context(|| format!("unregistering previous shortcut {}", self.toggle_hotkey))?;

        if let Err(err) = self.manager.register(next) {
            let _ = self.manager.register(self.toggle_hotkey);
            return Err(err).with_context(|| format!("registering replacement shortcut {next}"));
        }

        self.toggle_hotkey = next;
        update_hotkey_id(self.owner_id, next.id());
        Ok(next)
    }

    /// Currently registered global toggle `HotKey`.
    pub fn toggle_hotkey(&self) -> HotKey {
        self.toggle_hotkey
    }

    /// Returns true when `event` is a `Pressed` transition for the registered toggle shortcut.
    pub fn is_toggle_pressed(&self, event: GlobalHotKeyEvent) -> bool {
        event.id == self.toggle_hotkey.id() && event.state == HotKeyState::Pressed
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        let _ = self.manager.unregister(self.toggle_hotkey);
        if let Some(slot) = HOTKEY_DISPATCH.get() {
            let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
            if guard.as_ref().is_some_and(|b| b.owner_id == self.owner_id) {
                *guard = None;
            }
        }
    }
}

fn install_hotkey_binding(binding: ActiveBinding) {
    let slot = HOTKEY_DISPATCH.get_or_init(|| {
        GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
            let callback = HOTKEY_DISPATCH.get().and_then(|slot| {
                let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .as_ref()
                    .filter(|b| b.hotkey_id == event.id)
                    .map(|b| Arc::clone(&b.callback))
            });

            if let Some(cb) = callback {
                cb(event);
            }
        }));

        Mutex::new(None)
    });

    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(binding);
}

fn update_hotkey_id(owner_id: u64, hotkey_id: u32) {
    if let Some(slot) = HOTKEY_DISPATCH.get() {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(binding) = guard.as_mut()
            && binding.owner_id == owner_id
        {
            binding.hotkey_id = hotkey_id;
        }
    }
}

fn ensure_hotkey_environment() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        // `global-hotkey` 0.8 on Linux connects to X11 directly via `DISPLAY`.
        let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
        if !has_x11 {
            anyhow::bail!(
                "X11 DISPLAY is not set; global hotkeys unavailable in headless/Wayland-only session"
            );
        }
    }
    Ok(())
}

fn panic_text(payload: Box<dyn Any + Send>) -> String {
    if let Some(msg) = payload.downcast_ref::<&str>() {
        (*msg).to_owned()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "unknown global-hotkey panic".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{Code, DEFAULT_TOGGLE_SHORTCUT, Modifiers, default_toggle_hotkey, parse_shortcut};

    #[test]
    fn default_shortcut_matches_platform_modifier_and_parses_identically() {
        let default_hk = default_toggle_hotkey();
        let parsed_hk = parse_shortcut(DEFAULT_TOGGLE_SHORTCUT).expect("default shortcut parses");

        assert_eq!(default_hk, parsed_hk);
        assert_eq!(default_hk.id(), parsed_hk.id());
        assert_eq!(default_hk.key, Code::KeyB);

        #[cfg(target_os = "macos")]
        assert_eq!(default_hk.mods, Modifiers::SUPER | Modifiers::SHIFT);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(default_hk.mods, Modifiers::CONTROL | Modifiers::SHIFT);
    }

    #[test]
    fn parse_shortcut_handles_custom_chords_and_rejects_malformed_inputs() {
        let chord = parse_shortcut("Alt+Shift+Space").expect("Alt+Shift+Space");
        assert_eq!(chord.mods, Modifiers::ALT | Modifiers::SHIFT);
        assert_eq!(chord.key, Code::Space);

        assert!(parse_shortcut("").is_err());
        assert!(parse_shortcut("   ").is_err());
        assert!(parse_shortcut("Ctrl+Shift").is_err());
        assert!(parse_shortcut("Ctrl+NotARealKey").is_err());
    }

    #[test]
    fn hotkey_manager_new_never_panics_when_headless() {
        let _ = super::HotkeyManager::new(None);
    }
}
