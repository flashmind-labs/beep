//! Cross-platform login autostart management backed by `auto_launch`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use auto_launch::{
    AutoLaunch, AutoLaunchBuilder, LinuxLaunchMode, MacOSLaunchMode, WindowsEnableMode,
};

/// Argument passed to the Beep executable when started automatically at OS login.
pub const AUTOSTART_ARG: &str = "--login";

/// Default application display name registered with the OS login item store.
pub const DEFAULT_APP_NAME: &str = "Beep";

/// macOS bundle identifier associated with the LaunchAgent plist.
pub const MACOS_BUNDLE_ID: &str = "com.flashmind.beep.desktop";

/// Cross-platform login autostart controller launching the current executable with `--login`.
#[derive(Debug, Clone)]
pub struct Autostart {
    inner: AutoLaunch,
}

impl Autostart {
    /// Builds an `Autostart` controller for the running executable using `"Beep"`.
    pub fn new() -> Result<Self> {
        Self::with_name(DEFAULT_APP_NAME)
    }

    /// Builds an `Autostart` controller for the running executable using `app_name`.
    pub fn with_name(app_name: &str) -> Result<Self> {
        let exe = resolve_executable_path()?;
        Self::with_executable(app_name, &exe)
    }

    /// Builds an `Autostart` controller targeting an explicit `exe_path` with `--login`.
    pub fn with_executable(app_name: &str, exe_path: &Path) -> Result<Self> {
        anyhow::ensure!(
            !app_name.trim().is_empty(),
            "autostart app_name must not be empty"
        );
        anyhow::ensure!(
            exe_path.is_absolute(),
            "autostart executable path must be absolute: {}",
            exe_path.display()
        );

        let exe_str = exe_path.to_str().with_context(|| {
            format!("executable path is not valid UTF-8: {}", exe_path.display())
        })?;

        let mut builder = AutoLaunchBuilder::new();
        builder
            .set_app_name(app_name)
            .set_app_path(exe_str)
            .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
            .set_bundle_identifiers(&[MACOS_BUNDLE_ID])
            .set_linux_launch_mode(LinuxLaunchMode::XdgAutostart)
            .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
            .set_args(&[AUTOSTART_ARG]);

        let inner = builder.build().context("configuring OS login autostart")?;

        Ok(Self { inner })
    }

    /// Returns whether login autostart is currently enabled for this app.
    pub fn is_enabled(&self) -> Result<bool> {
        self.inner
            .is_enabled()
            .context("querying OS login autostart state")
    }

    /// Enables or disables launching this executable with `--login` on user sign-in.
    pub fn set_enabled(&self, enabled: bool) -> Result<()> {
        if enabled {
            self.inner.enable().context("enabling OS login autostart")
        } else {
            self.inner.disable().context("disabling OS login autostart")
        }
    }

    /// Registered application name.
    pub fn app_name(&self) -> &str {
        self.inner.get_app_name()
    }

    /// Registered executable path.
    pub fn app_path(&self) -> &str {
        self.inner.get_app_path()
    }

    /// Registered command-line arguments (`["--login"]`).
    pub fn args(&self) -> &[String] {
        self.inner.get_args()
    }

    /// Returns true when the current process was launched with `--login`.
    pub fn launched_at_login() -> bool {
        std::env::args().skip(1).any(|arg| arg == AUTOSTART_ARG)
    }
}

fn resolve_executable_path() -> Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        let candidate = PathBuf::from(appimage);
        if candidate.is_absolute() && candidate.exists() {
            return Ok(candidate);
        }
    }

    std::env::current_exe().context("resolving current executable path for autostart")
}

#[cfg(test)]
mod tests {
    use super::{AUTOSTART_ARG, Autostart, DEFAULT_APP_NAME};
    use std::path::Path;

    #[test]
    fn configures_current_exe_with_login_flag() {
        let auto = Autostart::new().expect("Autostart::new");
        assert_eq!(auto.app_name(), DEFAULT_APP_NAME);
        assert_eq!(auto.args(), &[AUTOSTART_ARG.to_owned()]);
        assert!(Path::new(auto.app_path()).is_absolute());
    }

    #[test]
    fn rejects_empty_name_or_relative_executable_path() {
        let exe = std::env::current_exe().expect("current_exe");
        assert!(Autostart::with_executable("", &exe).is_err());
        assert!(Autostart::with_executable("Beep", Path::new("relative/beep-gpui")).is_err());
    }
}
