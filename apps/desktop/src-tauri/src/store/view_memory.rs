//! Per-session pane, diff and scroll memory, kept on disk in one file instead
//! of WebView localStorage so it is not dropped when browser storage fills.

use crate::error::{self, DesktopError};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

/// Raised whenever the file's own layout changes.
const FORMAT: u32 = 1;
/// How long a change waits for disk, so scroll and tab bursts write once.
const WRITE_AFTER: Duration = Duration::from_secs(2);
/// Upper bound for one key and one entry so a runaway payload cannot fill disk.
const MAX_KEY_BYTES: usize = 4096;
const MAX_VALUE_BYTES: usize = 256 * 1024;
const CHANGED_EVENT: &str = "view-memory-changed";
const FORGOTTEN_EVENT: &str = "view-memory-forgotten";

#[derive(Serialize, Deserialize)]
struct MemoryFile {
    format: u32,
    entries: BTreeMap<String, Value>,
}

#[derive(Serialize)]
struct MemoryFileRef<'a> {
    format: u32,
    entries: &'a BTreeMap<String, Value>,
}

#[derive(Clone, Serialize)]
struct MemoryChanged {
    key: String,
    value: Value,
}

pub struct ViewMemory {
    path: PathBuf,
    entries: Mutex<BTreeMap<String, Value>>,
    /// Changes not yet written. A writer runs while it is above zero.
    unsaved: AtomicUsize,
    /// Held while the file is written, so an older write never lands last.
    saving: Mutex<()>,
}

impl ViewMemory {
    /// Reads the file at `path`. A missing, unreadable or incompatible file
    /// starts empty.
    pub fn load(path: PathBuf) -> Self {
        let entries = match read(&path) {
            Ok(entries) => entries,
            Err(e) => {
                log::info!("starting without saved view memory: {e:#}");
                BTreeMap::new()
            }
        };
        Self {
            path,
            entries: Mutex::new(entries),
            unsaved: AtomicUsize::new(0),
            saving: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Value>> {
        super::lock(&self.entries)
    }

    /// Every saved entry.
    pub fn all(&self) -> BTreeMap<String, Value> {
        self.lock().clone()
    }

    /// Stores `value` under `key`. Returns `(changed, schedule_write)`.
    pub fn set(&self, key: String, value: Value) -> (bool, bool) {
        {
            let mut entries = self.lock();
            if entries.get(&key) == Some(&value) {
                return (false, false);
            }
            entries.insert(key, value);
        }
        (true, self.unsaved.fetch_add(1, Ordering::AcqRel) == 0)
    }

    /// Imports entries for keys not already present on disk. Returns the
    /// entries inserted and whether the caller must schedule a write.
    pub fn import_missing(
        &self,
        incoming: BTreeMap<String, Value>,
    ) -> (Vec<(String, Value)>, bool) {
        let mut added = Vec::new();
        {
            let mut entries = self.lock();
            for (key, value) in incoming {
                if entries.contains_key(&key) {
                    continue;
                }
                entries.insert(key.clone(), value.clone());
                added.push((key, value));
            }
        }
        if added.is_empty() {
            return (added, false);
        }
        (added, self.unsaved.fetch_add(1, Ordering::AcqRel) == 0)
    }

    /// Removes `prefix` and every `<prefix>:*` entry. Returns
    /// `(removed_any, schedule_write)`.
    pub fn forget_prefix(&self, prefix: &str) -> (bool, bool) {
        let removed = {
            let mut entries = self.lock();
            let before = entries.len();
            let colon = format!("{prefix}:");
            entries.retain(|key, _| key != prefix && !key.starts_with(&colon));
            entries.len() != before
        };
        if !removed {
            return (false, false);
        }
        (true, self.unsaved.fetch_add(1, Ordering::AcqRel) == 0)
    }

    /// Writes the file until every change is in it. Runs off async workers,
    /// one at a time.
    pub fn write_unsaved(&self) {
        loop {
            let seen = self.unsaved.load(Ordering::Acquire);
            if let Err(e) = self.save() {
                log::warn!("saving view memory: {e:#}");
            }
            if self.unsaved.fetch_sub(seen, Ordering::AcqRel) == seen {
                return;
            }
        }
    }

    /// Writes pending changes when the app quits.
    pub fn flush(&self) {
        if self.unsaved.load(Ordering::Acquire) == 0 {
            return;
        }
        if let Err(e) = self.save() {
            log::warn!("saving view memory: {e:#}");
        }
    }

    fn save(&self) -> anyhow::Result<()> {
        let _saving = super::lock(&self.saving);
        let bytes = {
            let entries = self.lock();
            serde_json::to_vec(&MemoryFileRef {
                format: FORMAT,
                entries: &entries,
            })?
        };
        super::write_part(&self.path, &bytes)?;
        metrics::counter!("beep_persist_writes_total", "file" => "view_memory").increment(1);
        Ok(())
    }
}

fn read(path: &Path) -> anyhow::Result<BTreeMap<String, Value>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let file: MemoryFile =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    if file.format != FORMAT {
        bail!("{} has unsupported format {}", path.display(), file.format);
    }
    Ok(file.entries)
}

fn check_entry(key: &str, value: &Value) -> error::Result<()> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(DesktopError::BadRequest(format!(
            "view memory key length {} is out of bounds",
            key.len()
        )));
    }
    let size = serde_json::to_vec(value)
        .map_err(anyhow::Error::from)?
        .len();
    if size > MAX_VALUE_BYTES {
        return Err(DesktopError::BadRequest(format!(
            "view memory entry is {size} bytes, over the {MAX_VALUE_BYTES} limit"
        )));
    }
    Ok(())
}

async fn write_later(memory: Arc<ViewMemory>) {
    tokio::time::sleep(WRITE_AFTER).await;

    if let Err(e) = tokio::task::spawn_blocking(move || memory.write_unsaved()).await {
        log::warn!("saving view memory stopped: {e}");
    }
}

fn emit_other_windows<T: Serialize + Clone>(
    app: &AppHandle,
    sender: &str,
    event: &str,
    payload: T,
) {
    for (label, target) in app.webview_windows() {
        if label != sender {
            let _ = target.emit(event, payload.clone());
        }
    }
}

/// Every persisted view-memory entry, loaded once per window.
#[tauri::command]
pub fn view_memory_all(memory: State<'_, Arc<ViewMemory>>) -> BTreeMap<String, Value> {
    memory.all()
}

/// Persists one view-memory entry to disk and shares it with other windows.
#[tauri::command]
pub fn view_memory_set(
    app: AppHandle,
    window: WebviewWindow,
    memory: State<'_, Arc<ViewMemory>>,
    key: String,
    value: Value,
) -> error::Result<()> {
    check_entry(&key, &value)?;
    let (changed, schedule) = memory.set(key.clone(), value.clone());
    if schedule {
        tauri::async_runtime::spawn(write_later(memory.inner().clone()));
    }
    if changed {
        emit_other_windows(
            &app,
            window.label(),
            CHANGED_EVENT,
            MemoryChanged { key, value },
        );
    }
    Ok(())
}

/// Imports legacy view-memory entries for keys not yet on disk.
#[tauri::command]
pub fn view_memory_import(
    app: AppHandle,
    window: WebviewWindow,
    memory: State<'_, Arc<ViewMemory>>,
    entries: BTreeMap<String, Value>,
) -> error::Result<()> {
    let valid: BTreeMap<String, Value> = entries
        .into_iter()
        .filter(|(key, value)| check_entry(key, value).is_ok())
        .collect();
    if valid.is_empty() {
        return Ok(());
    }
    let (added, schedule) = memory.import_missing(valid);
    if schedule {
        tauri::async_runtime::spawn(write_later(memory.inner().clone()));
    }
    for (key, value) in added {
        emit_other_windows(
            &app,
            window.label(),
            CHANGED_EVENT,
            MemoryChanged { key, value },
        );
    }
    Ok(())
}

/// Removes a session's view-memory entries (`prefix` and `<prefix>:*`).
#[tauri::command]
pub fn view_memory_forget(
    app: AppHandle,
    window: WebviewWindow,
    memory: State<'_, Arc<ViewMemory>>,
    prefix: String,
) -> error::Result<()> {
    if prefix.is_empty() || prefix.len() > MAX_KEY_BYTES {
        return Err(DesktopError::BadRequest(format!(
            "view memory prefix length {} is out of bounds",
            prefix.len()
        )));
    }
    let (_, schedule) = memory.forget_prefix(&prefix);
    if schedule {
        tauri::async_runtime::spawn(write_later(memory.inner().clone()));
    }
    emit_other_windows(&app, window.label(), FORGOTTEN_EVENT, prefix);
    Ok(())
}

#[cfg(test)]
#[path = "../tests/store_view_memory.rs"]
mod tests;
