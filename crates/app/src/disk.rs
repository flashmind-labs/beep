//! Helpers for the files the app keeps and the state in front of them.

use anyhow::Context;
use std::{
    fs,
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError, mpsc},
    thread,
};

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Spawns a named background disk-writer thread reading items from a channel.
pub fn spawn_worker<T: Send + 'static>(
    name: impl Into<String>,
    run: impl FnOnce(mpsc::Receiver<T>) + Send + 'static,
) -> mpsc::Sender<T> {
    let (tx, rx) = mpsc::channel();
    let name = name.into();
    if let Err(e) = thread::Builder::new()
        .name(name.clone())
        .spawn(move || run(rx))
    {
        log::warn!("starting the {name} worker: {e}");
    }
    tx
}

/// Writes `bytes` to `path` through a `.part` sibling so a reader never sees
/// half of it.
pub fn write_part(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }

    let mut partial = path.as_os_str().to_owned();
    partial.push(".part");
    fs::write(&partial, bytes).with_context(|| format!("writing {}", path.display()))?;
    fs::rename(&partial, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}
