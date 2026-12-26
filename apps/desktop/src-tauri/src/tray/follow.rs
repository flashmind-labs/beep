//! Draws the menu again when an update has been downloaded.

use super::refresh;
use crate::platform::update;
use tauri::AppHandle;

pub(crate) async fn follow_update(app: AppHandle) {
    let mut ready = update::changes(&app);

    while ready.changed().await.is_ok() {
        refresh(&app);
    }
}
