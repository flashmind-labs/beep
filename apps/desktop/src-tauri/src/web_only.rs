//! The commands of the web version alone. The page asks for them only where the build says
//! `auto_projects`; here they are refused.

const UNAVAILABLE: &str = "This is not available on the desktop.";

#[tauri::command]
pub(crate) fn web_projects() -> Result<(), &'static str> {
    Err(UNAVAILABLE)
}

#[tauri::command]
pub(crate) fn web_projects_set() -> Result<(), &'static str> {
    Err(UNAVAILABLE)
}

#[tauri::command]
pub(crate) fn web_sync_here() -> Result<(), &'static str> {
    Err(UNAVAILABLE)
}
