//! Local development only. The watcher publishes one self-contained JS bundle
//! and styles into a private app directory. Never load arbitrary paths or URLs.
use notify::{RecursiveMode, Watcher};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager, Runtime};

#[derive(Clone)]
pub(super) struct Assets(PathBuf);

impl Assets {
    fn revision(&self) -> Option<String> {
        let revision = fs::read_to_string(self.0.join("revision")).ok()?;
        let pid = revision.split_once(' ')?.0.parse::<i32>().ok()?;
        // SAFETY: signal zero only checks that the local watcher still exists.
        (pid > 1 && unsafe { libc::kill(pid, 0) } == 0).then_some(revision)
    }

    pub(super) fn get(&self, path: &str) -> Option<Vec<u8>> {
        let file = path.strip_prefix('/')?;
        if file != "center.js" && !file.ends_with(".css") {
            return None;
        }
        if !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return None;
        }
        self.revision()?;
        let path = self.0.join(file);
        if !fs::symlink_metadata(&path).ok()?.is_file() {
            return None;
        }
        fs::read(path).ok()
    }
}

pub(crate) fn watch<R: Runtime>(app: &AppHandle<R>) -> anyhow::Result<()> {
    if app.config().identifier != "com.flashmind.beep.desktop.dev" {
        return Ok(());
    }
    let dir = app.path().app_data_dir()?.join("live-ui");
    fs::create_dir_all(&dir)?;
    anyhow::ensure!(
        fs::symlink_metadata(&dir)?.is_dir(),
        "Invalid live UI folder"
    );
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    let assets = Assets(dir.clone());
    app.manage(assets.clone());
    let handle = app.clone();
    let mut previous = assets.revision();
    let mut watcher = notify::recommended_watcher(move |change: notify::Result<notify::Event>| {
        let Ok(event) = change else { return };
        if !event.paths.iter().any(|p| p.ends_with("revision")) {
            return;
        }
        let current = assets.revision();
        if current == previous {
            return;
        }
        let styles = previous.is_some() && current.as_deref().is_some_and(|v| v.ends_with(" css"));
        previous = current;
        for (label, window) in handle.webview_windows() {
            if !crate::store::window_label::is_center(&label) {
                continue;
            }
            if styles {
                let _ = window.eval(r#"document.querySelectorAll('link[rel="stylesheet"]').forEach(link => { const url = new URL(link.href); url.searchParams.set("live",Date.now()); link.href = url.href; })"#);
            } else {
                let _ = window.reload();
            }
        }
    })?;
    watcher.watch(&dir, RecursiveMode::NonRecursive)?;
    app.manage(Mutex::new(watcher));
    Ok(())
}
