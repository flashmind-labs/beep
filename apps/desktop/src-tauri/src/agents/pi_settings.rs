//! The pi settings every machine shares (`settings/pi`) on the Coding agents page. The page
//! sends the protocol's record as JSON and names the revision it read; a save over a newer
//! record is refused.

use crate::{
    error::Result,
    fleet::projects::{FleetState, desk},
};
use beep_proto::node::mesh_state::PiSettings;

/// The shared pi settings, `None` until one machine saves them.
#[tauri::command]
pub async fn pi_settings_get(fleet: FleetState<'_>) -> Result<Option<PiSettings>> {
    Ok(desk(&fleet).await?.pi())
}

/// Saves them for every machine and gives what was written.
#[tauri::command]
pub async fn pi_settings_save(fleet: FleetState<'_>, settings: PiSettings) -> Result<PiSettings> {
    Ok(desk(&fleet).await?.save_pi(settings).await?)
}
