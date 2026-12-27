//! Device identity key storage, extracted cleanly without Tauri dependencies.

use anyhow::{Context, Result};
use beep_proto::MAX_MACHINE_NAME;
use iroh::SecretKey;
use secrecy::{ExposeSecret, SecretBox};
#[cfg(target_os = "macos")]
use std::process::Command;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

/// 32-byte device secret key that never prints in logs or Debug output.
pub type Identity = SecretBox<[u8; 32]>;

/// Loads the existing 32-byte key from `path`, or creates a new one with 0600 permissions.
pub fn load_or_create(path: &Path) -> Result<Identity> {
    if let Ok(bytes) = fs::read(path) {
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("{} is not a 32 byte key", path.display()))?;
        return Ok(SecretBox::new(Box::new(bytes)));
    }

    let key = SecretKey::generate().to_bytes();

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    file.write_all(&key)?;
    Ok(SecretBox::new(Box::new(key)))
}

pub fn secret_key(identity: &Identity) -> SecretKey {
    SecretKey::from_bytes(identity.expose_secret())
}

/// Human-friendly machine name for this computer.
pub fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    let mut name = Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Mac".into());
    #[cfg(not(target_os = "macos"))]
    let mut name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Computer".into());
    name.truncate(name.floor_char_boundary(MAX_MACHINE_NAME));
    name
}
