//! The backend's mesh, with the types Tauri commands take its states by.

pub(crate) use beep_app::fleet::*;
use std::sync::Arc;

/// The machines of the mesh, as a command takes them.
pub(crate) type Machines<'a> = tauri::State<'a, Arc<Fleet>>;

pub(crate) mod projects {
    pub(crate) use beep_app::fleet::projects::*;

    /// The session over the mesh, as a command takes it: one HTTP client and the last reads of
    /// the projects, for the whole run of the app.
    pub(crate) type FleetState<'a> = tauri::State<'a, std::sync::Arc<beep_fleet::Session>>;
}
