//! Tauri-free OS desktop platform services for native Beep GPUI:
//! single-instance locking, persistent window geometry, system tray, global
//! hotkeys, login autostart, desktop notifications, external URL opener, and
//! Minisign release update verification.

pub mod autostart;
pub mod editors;
pub mod hotkey;
pub mod notify;
pub mod tray;
pub mod updater;
pub mod window_state;

use anyhow::{Context, Result};

pub use autostart::{AUTOSTART_ARG, Autostart, DEFAULT_APP_NAME};
pub use hotkey::{
    Code, DEFAULT_TOGGLE_SHORTCUT, GlobalHotKeyEvent, HotKey, HotKeyState, HotkeyManager,
    Modifiers, default_toggle_hotkey, parse_shortcut, try_poll_hotkey_event,
};
pub use notify::{open_external, open_external_url, send_notification};
pub use single_instance::SingleInstance;
pub use tray::{
    TRAY_ICON_SIZE, TrayAction, TrayController, build_tray_icon, generate_monochrome_icon_rgba,
};
pub use updater::{
    BEEP_RELEASE_PUBLIC_KEY, PlatformUpdateAsset, UpdateFeedEntry, current_platform_key,
    default_feed_url, parse_public_key, parse_signature, verify_signature,
};
pub use window_state::{
    DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
    SavedWindowBounds, ViewportRect, WINDOW_STATE_FILE,
};

/// Default single-instance identifier for the primary Beep desktop process.
pub const DEFAULT_APP_ID: &str = "com.flashmind.beep.desktop";

/// Isolated single-instance identifier when launched with `--apart`.
pub const APART_APP_ID: &str = "com.flashmind.beep.desktop.dev";

/// Acquires an OS single-instance lock for `app_id`.
///
/// Returns `Ok(Some(guard))` when this process is the primary owner (keep the
/// returned `SingleInstance` alive until process exit), or `Ok(None)` when
/// another process already holds the lock.
pub fn acquire_single_instance(app_id: &str) -> Result<Option<SingleInstance>> {
    let trimmed = app_id.trim();
    anyhow::ensure!(
        !trimmed.is_empty(),
        "single-instance app_id must not be empty"
    );

    let lock_target = resolve_single_instance_target(trimmed)?;
    let instance = SingleInstance::new(&lock_target)
        .with_context(|| format!("acquiring single-instance lock for {trimmed}"))?;

    if instance.is_single() {
        Ok(Some(instance))
    } else {
        Ok(None)
    }
}

#[cfg(target_os = "macos")]
fn resolve_single_instance_target(app_id: &str) -> Result<String> {
    use std::path::Path;

    // `single-instance` on macOS opens `name` as a filesystem path and calls `flock`.
    // Resolve bare identifiers under a writable directory so launching a `.app` bundle
    // with `/` as the working directory never attempts to create a lockfile in `/`.
    if Path::new(app_id).is_absolute() {
        return Ok(app_id.to_owned());
    }

    let sanitized: String = app_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();

    let lock_dir = dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("com.flashmind.beep");
    std::fs::create_dir_all(&lock_dir).with_context(|| {
        format!(
            "creating single-instance lock directory {}",
            lock_dir.display()
        )
    })?;

    Ok(lock_dir
        .join(format!("{sanitized}.instance.lock"))
        .to_string_lossy()
        .into_owned())
}

#[cfg(not(target_os = "macos"))]
fn resolve_single_instance_target(app_id: &str) -> Result<String> {
    Ok(app_id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::acquire_single_instance;

    #[test]
    fn enforces_exclusive_single_instance_lock_until_dropped() {
        let unique_id = format!("com.flashmind.beep.gpui.test.{}", std::process::id());

        let first = acquire_single_instance(&unique_id)
            .expect("first acquire succeeds")
            .expect("first instance owns lock");

        let second = acquire_single_instance(&unique_id).expect("second acquire returns cleanly");
        assert!(second.is_none());

        drop(first);

        let third = acquire_single_instance(&unique_id)
            .expect("third acquire succeeds")
            .expect("lock released on drop");
        drop(third);
    }

    #[test]
    fn rejects_empty_app_id() {
        assert!(acquire_single_instance("").is_err());
        assert!(acquire_single_instance("   ").is_err());
    }
}
