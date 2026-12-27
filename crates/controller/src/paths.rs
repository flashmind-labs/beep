//! Platform-neutral Beep data directory paths.

use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Well-known files under Beep's application data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub data_dir: PathBuf,
}

impl AppPaths {
    /// Creates `AppPaths` rooted at `data_dir`, ensuring the directory exists.
    pub fn new(data_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&data_dir)
            .with_context(|| format!("creating data directory {}", data_dir.display()))?;
        Ok(Self { data_dir })
    }

    /// Platform data folder name matching Beep desktop's production and `--apart` identifiers.
    pub const fn desktop_folder_name(apart: bool) -> &'static str {
        if apart {
            "com.flashmind.beep.desktop.dev"
        } else {
            "com.flashmind.beep.desktop"
        }
    }

    /// Resolves the default desktop data directory, honoring `BEEP_DATA_DIR` or `--apart`.
    pub fn desktop_default(apart: bool) -> Result<Self> {
        if let Ok(explicit) = std::env::var("BEEP_DATA_DIR")
            && !explicit.trim().is_empty()
        {
            return Self::new(PathBuf::from(explicit));
        }

        let base = dirs::data_dir()
            .or_else(dirs::home_dir)
            .context("could not determine platform data directory")?;
        Self::new(base.join(Self::desktop_folder_name(apart)))
    }

    pub fn identity_key(&self) -> PathBuf {
        self.data_dir.join("identity.key")
    }

    pub fn state_file(&self) -> PathBuf {
        self.data_dir.join("state.json")
    }

    pub fn usage_file(&self) -> PathBuf {
        self.data_dir.join("usage.msgpack")
    }

    pub fn mesh_dir(&self) -> PathBuf {
        self.data_dir.join("mesh")
    }

    pub fn local_node_dir(&self) -> PathBuf {
        self.data_dir.join("node")
    }

    pub fn root(&self) -> &Path {
        &self.data_dir
    }
}

#[cfg(test)]
#[path = "tests/paths.rs"]
mod tests;
