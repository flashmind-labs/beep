//! The projects the sidebar, Home and the Projects page list: imported
//! rows, pins to the top, and removing one.

use crate::{
    error::Result,
    fleet::projects::{FleetState, desk},
    store::kept,
    store::view_cache::{View, ViewCache},
};
use beep_fleet::{
    ProjectRemotes, RenameRepositoryTarget, RepositoryRename, RepositoryRenameResult,
    SaveRemoteRequest, SaveRemoteResult,
};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

/// The projects pinned to the top of the sidebar, oldest pin first.
#[tauri::command]
pub async fn projects_on_top(
    fleet: FleetState<'_>,
    cache: State<'_, Arc<ViewCache>>,
) -> Result<Vec<String>> {
    let names = desk(&fleet).await.map(|desk| desk.on_top());
    kept(&cache, View::Top, names)
}

/// Pins `project` (`org/repo`) to the top of the sidebar, or unpins it.
#[tauri::command]
pub async fn pin_project_to_top(
    fleet: FleetState<'_>,
    project: String,
    pinned: bool,
) -> Result<()> {
    Ok(desk(&fleet).await?.pin(&project, pinned).await?)
}

/// Removes `project` (`org/repo`) from Beep: it is forgotten and no longer synced. No files are
/// deleted on any machine.
#[tauri::command]
pub async fn remove_project(app: AppHandle, fleet: FleetState<'_>, project: String) -> Result<()> {
    let cache = app
        .state::<beep_app::App>()
        .state::<crate::palette_store::PaletteStore>();
    let desk = desk(&fleet).await?;
    // Record locations even if the menu has not read this new import yet.
    let read = cache.ticket();
    cache.project_list(&app.state::<beep_app::App>(), read, desk.imported().await);
    desk.remove(&project).await?;
    // Nothing read of it is kept.
    fleet.forget();
    cache.forget_project(&app.state::<beep_app::App>(), &project);
    Ok(())
}

/// Changes the visible name while preserving the project's mesh identity.
#[tauri::command]
pub async fn rename_project(
    fleet: FleetState<'_>,
    project: String,
    name: String,
    repositories: Vec<RepositoryRename>,
) -> Result<Vec<RepositoryRenameResult>> {
    let results = desk(&fleet)
        .await?
        .rename_project(&project, &name, &repositories)
        .await?;
    fleet.forget();
    Ok(results)
}

/// Lists repository copies that can be selected independently for renaming.
#[tauri::command]
pub async fn project_rename_repositories(
    fleet: FleetState<'_>,
    project: String,
) -> Result<Vec<RenameRepositoryTarget>> {
    Ok(desk(&fleet).await?.rename_repositories(&project).await?)
}

/// Lists a project's Git remotes across its checkouts.
#[tauri::command]
pub async fn project_remotes(fleet: FleetState<'_>, project: String) -> Result<ProjectRemotes> {
    Ok(desk(&fleet).await?.project_remotes(&project).await?)
}

/// Adds or replaces a named Git remote on every checkout of `project`.
#[tauri::command]
pub async fn save_project_remote(
    fleet: FleetState<'_>,
    project: String,
    request: SaveRemoteRequest,
) -> Result<SaveRemoteResult> {
    let result = desk(&fleet)
        .await?
        .save_project_remote(&project, &request)
        .await?;
    fleet.forget();
    Ok(result)
}

/// Removes a named Git remote from every checkout of `project`.
#[tauri::command]
pub async fn remove_project_remote(
    fleet: FleetState<'_>,
    project: String,
    name: String,
) -> Result<SaveRemoteResult> {
    let result = desk(&fleet)
        .await?
        .remove_project_remote(&project, &name)
        .await?;
    fleet.forget();
    Ok(result)
}
