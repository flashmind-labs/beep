//! Native desktop notifications and external URL/file opener.

use anyhow::{Context, Result};

/// Sends an OS desktop notification with `title` and `body`.
///
/// Uses `notify-rust` (XDG D-Bus notifications) on Linux, `osascript` with safe
/// `argv` parameter passing on macOS, and a quiet no-op fallback on Windows.
pub fn send_notification(title: &str, body: &str) -> Result<()> {
    if title.trim().is_empty() && body.trim().is_empty() {
        return Ok(());
    }

    send_notification_platform(title, body)
}

#[cfg(target_os = "linux")]
fn send_notification_platform(title: &str, body: &str) -> Result<()> {
    notify_rust::Notification::new()
        .appname("Beep")
        .summary(title)
        .body(body)
        .show()
        .context("showing XDG desktop notification")?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn send_notification_platform(title: &str, body: &str) -> Result<()> {
    use std::process::{Command, Stdio};

    let output = Command::new("osascript")
        .args(macos_osascript_args(title, body))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("spawning osascript for macOS notification")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("osascript notification failed: {}", stderr.trim());
    }

    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn send_notification_platform(title: &str, body: &str) -> Result<()> {
    tracing::debug!(title, body, "desktop notification skipped on this platform");
    Ok(())
}

/// Argument list passing `title` and `body` via `argv` rather than interpolating
/// untrusted strings into AppleScript source.
#[cfg(any(target_os = "macos", test))]
fn macos_osascript_args<'a>(title: &'a str, body: &'a str) -> [&'a str; 5] {
    [
        "-e",
        "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run",
        "--",
        title,
        body,
    ]
}

/// Opens a URL, file, or folder in the user's configured default desktop application.
pub fn open_external(target: &str) -> Result<()> {
    let trimmed = target.trim();
    anyhow::ensure!(!trimmed.is_empty(), "external target must not be empty");
    open::that(trimmed).with_context(|| format!("opening external target {trimmed}"))
}

/// Opens an external HTTP/HTTPS/mailto URL in the user's default browser or handler.
pub fn open_external_url(url: &str) -> Result<()> {
    open_external(url)
}

#[cfg(test)]
mod tests {
    use super::{macos_osascript_args, open_external, send_notification};

    #[test]
    fn empty_notification_is_noop_and_empty_open_target_errors() {
        send_notification("   ", "").expect("blank notification succeeds quietly");
        assert!(open_external("").is_err());
        assert!(open_external("   ").is_err());
    }

    #[test]
    fn macos_osascript_passes_untrusted_text_via_argv() {
        let title = "Session \"alpha\" \\ finished";
        let body = "Line 1\nLine 2 & 'quotes'";
        let args = macos_osascript_args(title, body);
        assert_eq!(args[0], "-e");
        assert!(!args[1].contains("alpha"));
        assert_eq!(args[2], "--");
        assert_eq!(args[3], title);
        assert_eq!(args[4], body);
    }
}
