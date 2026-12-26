//! The pi settings every machine shares (`settings/pi/<field>`) on the Coding agents page. The page
//! sends the settings as JSON and names the fields the user changed; only those are written.

use crate::host::State;
use crate::{error::Result, fleet::projects::desk};
use beep_fleet::Session;
use beep_proto::node::mesh_state::{PiField, PiSettings};
use std::sync::Arc;

/// The shared pi settings, each field as the mesh holds it.
pub async fn pi_settings_get(fleet: State<Arc<Session>>) -> Result<PiSettings> {
    Ok(desk(&fleet).await?.pi())
}

/// Saves the `fields` for every machine and gives what the mesh holds now.
pub async fn pi_settings_save(
    fleet: State<Arc<Session>>,
    settings: PiSettings,
    fields: Vec<PiField>,
) -> Result<PiSettings> {
    Ok(desk(&fleet).await?.save_pi(&settings, &fields).await?)
}
