//! History of an imported project, read over its existing mesh shell.

use super::{
    branches::placed,
    diff_view::{DiffView, view},
};
use crate::host::State;
use crate::{
    error::{DesktopError, Result},
    fleet::{
        Fleet,
        files::{Place, shell_on, snapshot_git},
    },
};
use beep_projects::history::{self, ChangedFile, CommitId, History, HistoryAsk};
use beep_proto::{
    WorkDiff,
    node::{agent::DiffAsk, events::GitRead},
};
use serde::Serialize;
use std::str::FromStr;
use std::sync::Arc;

#[derive(Serialize)]
pub struct HistoryView {
    machine_id: String,
    machine_name: String,
    #[serde(flatten)]
    history: History,
}

fn location(fleet: &Fleet, project: &str, machine: Option<&str>) -> Result<Place> {
    placed(fleet, project)?
        .into_iter()
        .find(|p| machine.is_none_or(|id| p.machine.to_string() == id))
        .ok_or_else(|| {
            DesktopError::BadRequest("The checkout used for this history is offline.".to_owned())
        })
}

pub async fn project_git_history(
    fleet: State<Arc<Fleet>>,
    project: String,
    machine_id: Option<String>,
    revision: Option<String>,
    offset: u32,
    search: String,
    fresh: Option<bool>,
) -> Result<HistoryView> {
    let place = location(&fleet, &project, machine_id.as_deref())?;
    let shell = shell_on(&fleet, place.machine).await?.complete_output();
    let shell = if fresh == Some(true) {
        shell
    } else {
        snapshot_git(
            shell,
            &place.folder,
            GitRead::History {
                revision: revision.clone(),
                offset,
                search: search.clone(),
            },
        )
        .await?
    };
    let revision = revision.as_deref().map(CommitId::from_str).transpose()?;
    let ask = HistoryAsk {
        folder: &place.folder,
        revision: revision.as_ref(),
        offset,
        search: &search,
    };
    let history = history::parse_history(
        history::run(&shell, &history::history_script(&ask)).await?,
        offset,
    )?;
    Ok(HistoryView {
        machine_id: place.machine.to_string(),
        machine_name: fleet.name_of(place.machine),
        history,
    })
}

pub async fn project_git_files(
    fleet: State<Arc<Fleet>>,
    project: String,
    machine_id: String,
    commit: String,
) -> Result<Vec<ChangedFile>> {
    let place = location(&fleet, &project, Some(&machine_id))?;
    let shell = snapshot_git(
        shell_on(&fleet, place.machine).await?,
        &place.folder,
        GitRead::Files {
            commit: commit.clone(),
        },
    )
    .await?
    .complete_output();
    let id = CommitId::from_str(&commit)?;
    let mut parts = history::run(&shell, &history::files_script(&place.folder, &id)).await?;
    let files = parts.remove("files").ok_or_else(|| {
        DesktopError::BadRequest("Git did not list the changed files.".to_owned())
    })?;
    Ok(history::parse_files(&files)?)
}

#[allow(clippy::too_many_arguments)] // Tauri exposes each argument to the web view.
pub async fn project_git_diff(
    fleet: State<Arc<Fleet>>,
    project: String,
    machine_id: String,
    commit: String,
    only: Vec<String>,
    lockfiles: bool,
    context: Option<u32>,
) -> Result<DiffView> {
    commit_diff(
        &fleet,
        &project,
        &machine_id,
        commit,
        only,
        lockfiles,
        context,
    )
    .await
    .map(view)
}

/// What `commit` changed, before a view of it.
pub async fn commit_diff(
    fleet: &Fleet,
    project: &str,
    machine_id: &str,
    commit: String,
    only: Vec<String>,
    lockfiles: bool,
    context: Option<u32>,
) -> Result<WorkDiff> {
    let place = location(fleet, project, Some(machine_id))?;
    let shell = shell_on(fleet, place.machine).await?.complete_output();
    let id = CommitId::from_str(&commit)?;
    let mut parts = history::run(
        &shell,
        &history::patch_context_script(&place.folder, &id, &only, context.unwrap_or(3)),
    )
    .await?;
    let patch = parts.remove("patch").ok_or_else(|| {
        DesktopError::BadRequest("Git did not return the commit diff.".to_owned())
    })?;
    let root = parts.remove("root").unwrap_or(place.folder);
    let root = root.strip_suffix('\n').unwrap_or(&root).to_owned();
    let parent = parts
        .get("parents")
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default()
        .to_owned();
    let ask = DiffAsk {
        root,
        base: parent,
        head: commit,
        only,
        lockfiles,
        context: 3,
    };
    Ok(beep_node::agents::parse_git_patch(&ask, &patch))
}
