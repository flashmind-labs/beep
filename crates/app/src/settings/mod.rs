//! Settings: credentials, git host sign-ins and what syncs to the machines.

pub(crate) mod app;
pub mod cli_login;
pub(crate) mod credentials;
pub(crate) mod gh_sign_in;
pub(crate) mod skill_libraries;
pub(crate) mod skill_sync;

use crate::{
    error::Result,
    fleet::projects::{FleetState, desk},
};
use beep_proto::node::mesh_state::{DictationSettings, EditorSettings};

pub async fn editor_settings_get(fleet: FleetState) -> Result<EditorSettings> {
    Ok(desk(&fleet).await?.editor())
}

pub async fn editor_settings_save(fleet: FleetState, settings: EditorSettings) -> Result<()> {
    Ok(desk(&fleet).await?.save_editor(&settings).await?)
}

pub async fn dictation_settings_get(fleet: FleetState) -> Result<DictationSettings> {
    Ok(desk(&fleet).await?.dictation())
}

pub async fn dictation_settings_save(fleet: FleetState, settings: DictationSettings) -> Result<()> {
    Ok(desk(&fleet).await?.save_dictation(&settings).await?)
}
