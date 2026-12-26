//! Project groups: folders the sidebar and the Projects page list projects
//! under, in place of their org. The page matches projects to them.

use crate::host::State;
use crate::{
    error::Result,
    fleet::projects::desk,
    store::kept,
    store::view_cache::{View, ViewCache},
};
use beep_fleet::Session;
use beep_proto::ProjectGroup;
use std::sync::Arc;
use uuid::Uuid;

/// The user's groups, oldest first.
pub async fn project_groups(
    fleet: State<Arc<Session>>,
    cache: State<Arc<ViewCache>>,
) -> Result<Option<Vec<ProjectGroup>>> {
    let groups = desk(&fleet).await.map(|desk| Some(desk.groups()));
    kept(&cache, View::Groups, groups)
}

/// Makes a group without `id`, else changes the group `id`.
pub async fn project_group_save(
    fleet: State<Arc<Session>>,
    id: Option<Uuid>,
    name: String,
    paths: Vec<String>,
) -> Result<ProjectGroup> {
    Ok(desk(&fleet).await?.save_group(id, &name, &paths).await?)
}

pub async fn project_group_delete(fleet: State<Arc<Session>>, id: Uuid) -> Result<()> {
    Ok(desk(&fleet).await?.delete_group(id).await?)
}
