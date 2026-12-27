//! The settings a Mac brings when it leaves its own mesh for another. They
//! wait in one file, written before the swap and removed once every one is
//! set in the new mesh, so a crash between the two loses none: the next
//! start sets them.

use crate::error::{DesktopError, Result};
use beep_mesh::{Key, Mesh};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    str::FromStr,
};

fn file(dir: &Path) -> PathBuf {
    dir.join("carry.json")
}

/// Writes the settings to disk, readable by this user only.
pub(super) fn save(dir: &Path, settings: &[(Key, Vec<u8>)]) -> Result<()> {
    let texts: Vec<(String, &[u8])> = settings
        .iter()
        .map(|(key, value)| (key.to_string(), value.as_slice()))
        .collect();
    let bytes = serde_json::to_vec(&texts).map_err(anyhow::Error::from)?;
    let write = || -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut out = options.open(file(dir))?;
        out.write_all(&bytes)?;
        out.sync_all()
    };
    write().map_err(|e| anyhow::Error::from(e).into())
}

/// Whether what a join carried is not yet set in a mesh.
pub(super) fn waits(dir: &Path) -> bool {
    file(dir).exists()
}

fn mark(dir: &Path) -> PathBuf {
    dir.join("carry.joining")
}

/// Marks that a join is under way. A start that finds the mark knows the join was cut short.
pub(super) fn begin(dir: &Path) -> Result<()> {
    File::create(mark(dir))
        .and_then(|mark| mark.sync_all())
        .and_then(|()| sync_dir(dir))
        .map_err(|e| anyhow::Error::from(e).into())
}

/// Whether a join was cut short before it ended.
pub(super) fn cut_short(dir: &Path) -> bool {
    mark(dir).exists()
}

/// Takes the mark of a join that ended away.
pub(super) fn end(dir: &Path) {
    remove(&mark(dir), "the mark of a join");
}

/// So that a new file is found after a power cut.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;

    Ok(())
}

fn remove(path: &Path, what: &str) {
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            log::warn!("could not remove {what}: {e}");
        }
        _ => {}
    }
}

/// Forgets the file.
pub(super) fn discard(dir: &Path) {
    remove(&file(dir), "the settings a join carried");
}

/// Sets what the file holds in `mesh`, if there is a file, for the keys the mesh never held: a
/// value the mesh has, or deleted, is newer than what this Mac carried. Every setting is
/// tried. The file goes once all are set; otherwise it stays for the next
/// start and the error names each one that failed.
pub(super) async fn replay(dir: &Path, mesh: &Mesh) -> Result<()> {
    let bytes = match fs::read(file(dir)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(anyhow::Error::from(e).into()),
    };
    let settings: Vec<(String, Vec<u8>)> =
        serde_json::from_slice(&bytes).map_err(anyhow::Error::from)?;
    let mut failed = Vec::new();

    for (text, value) in settings {
        let set = match Key::from_str(&text) {
            Ok(key) => mesh.set_if_new(key, value).await.map(|_| ()),
            Err(e) => Err(e),
        };
        if let Err(e) = set {
            failed.push(format!("{text}: {e}"));
        }
    }

    if failed.is_empty() {
        discard(dir);
        return Ok(());
    }

    Err(DesktopError::BadRequest(format!(
        "settings not carried over: {}",
        failed.join("; ")
    )))
}
