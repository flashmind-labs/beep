//! UI preferences, layout state, drafts and picks kept on disk in one file
//! instead of WebView localStorage so browser storage quotas never drop state.

use crate::error::{self, DesktopError};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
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
use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow, WebviewWindowBuilder};

/// Raised whenever the file's own layout changes.
const FORMAT: u32 = 1;
/// How long a change waits for disk, so rapid updates write once.
const WRITE_AFTER: Duration = Duration::from_secs(2);
/// Upper bound for one key and one entry so a runaway payload cannot fill disk.
const MAX_KEY_BYTES: usize = 4096;
const MAX_VALUE_BYTES: usize = 512 * 1024;
const CHANGED_EVENT: &str = "ui-storage-changed";

#[derive(Serialize, Deserialize)]
struct StorageFile {
    format: u32,
    entries: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct StorageFileRef<'a> {
    format: u32,
    entries: &'a BTreeMap<String, String>,
}

#[derive(Clone, Serialize)]
struct StorageChanged {
    key: String,
    value: Option<String>,
}

pub struct UiStorage {
    path: PathBuf,
    entries: Mutex<BTreeMap<String, String>>,
    /// Changes not yet written. A writer runs while it is above zero.
    unsaved: AtomicUsize,
    /// Held while the file is written, so an older write never lands last.
    saving: Mutex<()>,
}

impl UiStorage {
    /// Reads the file at `path`. A missing, unreadable or incompatible file
    /// starts empty.
    pub fn load(path: PathBuf) -> Self {
        let entries = match read(&path) {
            Ok(entries) => entries,
            Err(e) => {
                log::info!("starting without saved UI storage: {e:#}");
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

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, String>> {
        super::lock(&self.entries)
    }

    /// Every saved entry.
    pub fn all(&self) -> BTreeMap<String, String> {
        self.lock().clone()
    }

    /// Initialization script that seeds `window.__BEEP_UI_STORAGE__` before page
    /// scripts run, so synchronous first-paint reads (skin, sidebar, layout) see
    /// disk state immediately. Android and Windows run it in subframes too, where an
    /// artifact's page must not read it.
    pub fn init_script(&self) -> String {
        let json = {
            let entries = self.lock();
            serde_json::to_string(&*entries).unwrap_or_else(|_| String::from("{}"))
        };
        let safe = json
            .replace('<', "\\u003c")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
        format!("if (window === window.top) window.__BEEP_UI_STORAGE__ = {safe};")
    }

    /// Stores `value` under `key`. Returns `(changed, schedule_write)`.
    pub fn set(&self, key: String, value: String) -> (bool, bool) {
        {
            let mut entries = self.lock();
            if entries.get(&key) == Some(&value) {
                return (false, false);
            }
            entries.insert(key, value);
        }
        (true, self.unsaved.fetch_add(1, Ordering::AcqRel) == 0)
    }

    /// Removes `key`. Returns `(removed, schedule_write)`.
    pub fn remove(&self, key: &str) -> (bool, bool) {
        let removed = self.lock().remove(key).is_some();
        if !removed {
            return (false, false);
        }
        (true, self.unsaved.fetch_add(1, Ordering::AcqRel) == 0)
    }

    /// Imports entries for keys not already present on disk. Returns the
    /// entries inserted and whether the caller must schedule a write.
    pub fn import_missing(
        &self,
        incoming: BTreeMap<String, String>,
    ) -> (Vec<(String, String)>, bool) {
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

    /// Writes the file until every change is in it. Runs off async workers,
    /// one at a time.
    pub fn write_unsaved(&self) {
        loop {
            let seen = self.unsaved.load(Ordering::Acquire);
            if let Err(e) = self.save() {
                log::warn!("saving UI storage: {e:#}");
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
            log::warn!("saving UI storage: {e:#}");
        }
    }

    fn save(&self) -> anyhow::Result<()> {
        let _saving = super::lock(&self.saving);
        let bytes = {
            let entries = self.lock();
            serde_json::to_vec(&StorageFileRef {
                format: FORMAT,
                entries: &entries,
            })?
        };
        super::write_part(&self.path, &bytes)?;
        metrics::counter!("beep_persist_writes_total", "file" => "ui_storage").increment(1);
        Ok(())
    }
}

/// Seeds a webview window builder with the current disk-backed UI storage snapshot.
pub(crate) fn attach<'a, R: Runtime, M: Manager<R>>(
    app: &AppHandle<R>,
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    if let Some(storage) = app.try_state::<Arc<UiStorage>>() {
        builder.initialization_script(storage.init_script())
    } else {
        builder
    }
}

fn read(path: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let file: StorageFile =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    if file.format != FORMAT {
        bail!("{} has unsupported format {}", path.display(), file.format);
    }
    Ok(file.entries)
}

fn check_key(key: &str) -> error::Result<()> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(DesktopError::BadRequest(format!(
            "UI storage key length {} is out of bounds",
            key.len()
        )));
    }
    Ok(())
}

fn check_entry(key: &str, value: &str) -> error::Result<()> {
    check_key(key)?;
    if value.len() > MAX_VALUE_BYTES {
        return Err(DesktopError::BadRequest(format!(
            "UI storage entry is {} bytes, over the {MAX_VALUE_BYTES} limit",
            value.len()
        )));
    }
    Ok(())
}

async fn write_later(storage: Arc<UiStorage>) {
    tokio::time::sleep(WRITE_AFTER).await;

    if let Err(e) = tokio::task::spawn_blocking(move || storage.write_unsaved()).await {
        log::warn!("saving UI storage stopped: {e}");
    }
}

fn emit_other_windows(app: &AppHandle, sender: &str, payload: StorageChanged) {
    for (label, target) in app.webview_windows() {
        if label != sender {
            let _ = target.emit(CHANGED_EVENT, payload.clone());
        }
    }
}

/// Every persisted UI storage entry, loaded once per window.
#[tauri::command]
pub fn ui_storage_all(storage: State<'_, Arc<UiStorage>>) -> BTreeMap<String, String> {
    storage.all()
}

/// Persists one UI storage entry to disk and shares it with other windows.
#[tauri::command]
pub fn ui_storage_set(
    app: AppHandle,
    window: WebviewWindow,
    storage: State<'_, Arc<UiStorage>>,
    key: String,
    value: String,
) -> error::Result<()> {
    check_entry(&key, &value)?;
    let (changed, schedule) = storage.set(key.clone(), value.clone());
    if schedule {
        tauri::async_runtime::spawn(write_later(storage.inner().clone()));
    }
    if changed {
        emit_other_windows(
            &app,
            window.label(),
            StorageChanged {
                key,
                value: Some(value),
            },
        );
    }
    Ok(())
}

/// Removes one UI storage entry from disk and shares the removal with other windows.
#[tauri::command]
pub fn ui_storage_remove(
    app: AppHandle,
    window: WebviewWindow,
    storage: State<'_, Arc<UiStorage>>,
    key: String,
) -> error::Result<()> {
    check_key(&key)?;
    let (removed, schedule) = storage.remove(&key);
    if schedule {
        tauri::async_runtime::spawn(write_later(storage.inner().clone()));
    }
    if removed {
        emit_other_windows(&app, window.label(), StorageChanged { key, value: None });
    }
    Ok(())
}

/// Imports legacy UI storage entries for keys not yet on disk.
#[tauri::command]
pub fn ui_storage_import(
    app: AppHandle,
    window: WebviewWindow,
    storage: State<'_, Arc<UiStorage>>,
    entries: BTreeMap<String, String>,
) -> error::Result<()> {
    let valid: BTreeMap<String, String> = entries
        .into_iter()
        .filter(|(key, value)| check_entry(key, value).is_ok())
        .collect();
    if valid.is_empty() {
        return Ok(());
    }
    let (added, schedule) = storage.import_missing(valid);
    if schedule {
        tauri::async_runtime::spawn(write_later(storage.inner().clone()));
    }
    for (key, value) in added {
        emit_other_windows(
            &app,
            window.label(),
            StorageChanged {
                key,
                value: Some(value),
            },
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/store_ui_storage.rs"]
mod tests;
