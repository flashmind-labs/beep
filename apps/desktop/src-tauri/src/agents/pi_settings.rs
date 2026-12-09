//! The pi settings every machine shares (`settings/pi/<field>`) on the Coding agents page. The page
//! sends the settings as JSON and names the fields the user changed; only those are written.

use crate::{
    error::Result,
    fleet::projects::{FleetState, desk},
};
use beep_proto::node::mesh_state::{PiField, PiSettings};

/// The shared pi settings, each field as the mesh holds it.
#[tauri::command]
pub async fn pi_settings_get(fleet: FleetState<'_>) -> Result<PiSettings> {
    Ok(desk(&fleet).await?.pi())
}

/// Saves the `fields` for every machine and gives what the mesh holds now.
#[tauri::command]
pub async fn pi_settings_save(
    fleet: FleetState<'_>,
    settings: PiSettings,
    fields: Vec<PiField>,
) -> Result<PiSettings> {
    Ok(desk(&fleet).await?.save_pi(&settings, &fields).await?)
}
