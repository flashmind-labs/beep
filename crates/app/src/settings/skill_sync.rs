//! The mesh-wide switches: project and coding agent skill sync, and the
//! Docker containers sessions list.

use crate::{
    error::Result,
    fleet::projects::{FleetState, desk},
};

pub async fn skill_sync_get(fleet: FleetState) -> Result<bool> {
    Ok(desk(&fleet).await?.skill_sync_enabled())
}

pub async fn skill_sync_set(fleet: FleetState, enabled: bool) -> Result<()> {
    desk(&fleet).await?.set_skill_sync_enabled(enabled).await?;
    Ok(())
}

pub async fn project_sync_get(fleet: FleetState) -> Result<bool> {
    Ok(desk(&fleet).await?.project_sync_enabled())
}

pub async fn project_sync_set(fleet: FleetState, enabled: bool) -> Result<()> {
    desk(&fleet)
        .await?
        .set_project_sync_enabled(enabled)
        .await?;
    Ok(())
}

pub async fn docker_containers_get(fleet: FleetState) -> Result<bool> {
    Ok(desk(&fleet).await?.docker_containers())
}

pub async fn tool_updates_get(fleet: FleetState) -> Result<bool> {
    Ok(desk(&fleet).await?.tool_patch_updates())
}

pub async fn tool_updates_set(fleet: FleetState, enabled: bool) -> Result<()> {
    desk(&fleet).await?.set_tool_patch_updates(enabled).await?;
    Ok(())
}

pub async fn docker_containers_set(fleet: FleetState, enabled: bool) -> Result<()> {
    desk(&fleet).await?.set_docker_containers(enabled).await?;
    Ok(())
}
