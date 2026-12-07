//! Small files the node keeps in its folder: written whole or not at all,
//! and read back as nothing, with a warning, when they cannot be.

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    ffi::OsString,
    fs,
    io::{self, ErrorKind, Write as _},
    path::{Path, PathBuf},
};

/// The folder a node keeps its state in when none is given.
pub fn default_dir() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("this system has no config folder; pass --dir")?
        .join("beep-node"))
}

/// The JSON at `path`, or the default when there is none or it cannot be
/// read.
pub(crate) fn read<T: DeserializeOwned + Default>(path: &Path) -> T {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return T::default(),
        Err(e) => {
            log::warn!("could not read {}: {e}", path.display());
            return T::default();
        }
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        log::warn!("ignored {}: {e}", path.display());
        T::default()
    })
}

/// Writes `value` to `path` as JSON.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    write(path, &serde_json::to_vec(value)?)
}

/// Writes `bytes` to `path` through a temporary file beside it, renamed
/// over it once on disk.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    // Each sync project has its own state file; one label covers them all.
    let file = match path.extension().and_then(|extension| extension.to_str()) {
        Some("state") => "sync.state".to_owned(),
        _ => path.file_name().map_or_else(
            || "other".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        ),
    };
    metrics::counter!("beep_persist_writes_total", "file" => file).increment(1);
    let mut temp = OsString::from(path);
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    let mut out = fs::File::create(&temp).with_context(|| format!("writing {}", temp.display()))?;
    out.write_all(bytes)?;
    out.sync_data()?;
    fs::rename(&temp, path).with_context(|| format!("writing {}", path.display()))
}

/// Replaces `path` with `bytes` in one rename, so a reader never sees half a
/// file. The new file keeps the permissions `path` had; when there is none,
/// `new` sets them.
pub(crate) fn replace(
    path: &Path,
    bytes: &[u8],
    new: fn(&fs::File) -> io::Result<()>,
) -> Result<()> {
    let dir = path.parent().context("a config file has a folder")?;
    let name = path
        .file_name()
        .context("a config file has a name")?
        .to_string_lossy();
    let temp = dir.join(format!(".{name}.beep-{}.tmp", std::process::id()));
    let written = (|| -> io::Result<()> {
        let mut file = fs::File::create(&temp)?;

        match fs::metadata(path) {
            Ok(meta) => file.set_permissions(meta.permissions())?,
            Err(e) if e.kind() == ErrorKind::NotFound => new(&file)?,
            Err(e) => return Err(e),
        }

        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();

    if let Err(e) = written {
        // The temporary file is ours; a failed removal leaves only it.
        if let Err(removed) = fs::remove_file(&temp)
            && removed.kind() != ErrorKind::NotFound
        {
            log::debug!(
                "temporary file kept; path={} error={removed}",
                temp.display()
            );
        }

        return Err(e).with_context(|| format!("writing {}", path.display()));
    }

    Ok(())
}

/// Only the owner may read a new file.
#[cfg(unix)]
pub(crate) fn private(file: &fs::File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
pub(crate) fn private(_: &fs::File) -> io::Result<()> {
    Ok(())
}
