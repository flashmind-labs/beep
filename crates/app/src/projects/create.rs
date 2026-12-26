//! The New project sheet: the git hosts a repository can go on, and making
//! the project.

use crate::host::State;
use crate::{error::Result, fleet::projects::desk};
use beep_fleet::Session;
use beep_proto::{CreateProject, CreatedProject, NewRepository, ProjectFolder, ProjectForge};
use std::sync::Arc;

/// The git hosts the user has a token for.
pub async fn project_forges(fleet: State<Arc<Session>>) -> Result<Option<Vec<ProjectForge>>> {
    Ok(Some(desk(&fleet).await?.forges().await?))
}

/// Makes the project `name`: on `repository` and cloned onto `machine_ids`, or
/// with no repository, `git init` on the one machine given; on each machine
/// under its folder in `folders`, else its projects folder.
pub async fn create_project(
    fleet: State<Arc<Session>>,
    name: String,
    repository: Option<NewRepository>,
    machine_ids: Vec<String>,
    folders: Option<Vec<ProjectFolder>>,
) -> Result<CreatedProject> {
    let request = CreateProject {
        name,
        repository,
        machine_ids,
        folders: folders.unwrap_or_default(),
    };
    Ok(desk(&fleet).await?.create(&request).await?)
}
