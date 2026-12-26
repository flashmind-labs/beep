//! Files and pictures the windows hand to the user: saved to Downloads,
//! shown in Finder or copied to the clipboard.

use super::clipboard::ImageClipboard;
use crate::error::{DesktopError, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
pub(crate) use beep_app::files::{GONE, file_name, free_name, gone, image_mime};
use std::{fs, path::PathBuf, sync::Arc};
use tauri::{AppHandle, Manager, State};

/// Shows a file a save put in Downloads in Finder, or on an iPhone opens
/// the share sheet for it.
#[tauri::command]
pub fn reveal_file(app: AppHandle, window: tauri::WebviewWindow, path: PathBuf) -> Result<()> {
    let saves = crate::platform::saves_dir(&app.state::<beep_app::App>())?;

    if path.parent() != Some(saves.as_path()) || !path.exists() {
        return Err(DesktopError::BadRequest("not a saved file".into()));
    }

    #[cfg(target_os = "ios")]
    window
        .with_webview(move |webview| {
            crate::platform::ios_share::share(webview.view_controller(), &path)
        })
        .map_err(crate::host::failed)?;
    #[cfg(not(target_os = "ios"))]
    {
        let _ = window;
        crate::platform::reveal(&path)?;
    }
    Ok(())
}

/// Saves a picture the bar holds as a data URL to Downloads, as `name`
/// with the extension its type gives, and returns where it went.
#[tauri::command]
pub fn save_picture(app: AppHandle, name: String, url: String) -> Result<PathBuf> {
    let (mime, data) = url
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,"))
        .filter(|(mime, _)| image_mime(mime))
        .ok_or_else(|| DesktopError::BadRequest("bad picture".into()))?;
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| DesktopError::BadRequest("bad picture".into()))?;
    let to = free_name(
        &crate::platform::saves_dir(&app.state::<beep_app::App>())?,
        &picture_name(&name, mime),
    );
    fs::write(&to, bytes).map_err(anyhow::Error::from)?;
    Ok(to)
}

/// Copies the renderer's PNG through the native clipboard, without webview permissions.
#[tauri::command]
pub async fn copy_diagram_image(
    clipboard: State<'_, Arc<ImageClipboard>>,
    png: String,
) -> Result<()> {
    let clipboard = clipboard.inner().clone();
    tauri::async_runtime::spawn_blocking(move || clipboard.copy_png(&png))
        .await
        .map_err(anyhow::Error::from)??;
    Ok(())
}

/// `name` as a file name, with the extension of `mime` when it has none.
fn picture_name(name: &str, mime: &str) -> String {
    let name = file_name(name);

    if name.contains('.') {
        return name;
    }

    let ext = match mime {
        "image/jpeg" => "jpg",
        "image/svg+xml" => "svg",
        other => other.trim_start_matches("image/"),
    };
    format!("{name}.{ext}")
}

#[cfg(test)]
#[path = "../tests/chat_files.rs"]
mod tests;
