//! Which library skills a project's checkouts get on every machine.

use super::{AppController, Inner};
use crate::events::AppEvent;
use anyhow::{Context as _, Result};
use beep_proto::node::mesh_state::{Pick, ProjectSkills, SkillLibrary};
use std::collections::BTreeMap;
use tokio::sync::oneshot;

/// What a project's Skills sheet starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLibraries {
    pub libraries: Vec<(String, SkillLibrary)>,
    /// Lists the installed skills in `.git/info/exclude`.
    pub keep_out_of_git: bool,
}

impl AppController {
    /// The skill libraries for `project`; `None` without a mesh.
    pub fn project_skills(&self, project: &str) -> Option<ProjectLibraries> {
        if self.inner.offline_preview {
            return Some(crate::preview::preview_libraries(project));
        }
        let core = self.inner.live_core()?;

        Some(ProjectLibraries {
            libraries: core.desk.skill_libraries(),
            keep_out_of_git: core.desk.project_skills(project).keep_out_of_git,
        })
    }

    /// Saves which skills of each library `project` gets, and whether Git sees them.
    pub fn save_project_skills(
        &self,
        project: String,
        picks: BTreeMap<String, Pick>,
        keep_out_of_git: bool,
    ) -> oneshot::Receiver<Result<()>> {
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        let task = self.inner.runtime.spawn(async move {
            let _ = tx.send(save(&inner, &project, picks, keep_out_of_git).await);
        });
        self.inner.track_task(task.abort_handle());

        rx
    }
}

async fn save(
    inner: &Inner,
    project: &str,
    picks: BTreeMap<String, Pick>,
    keep_out_of_git: bool,
) -> Result<()> {
    if inner.offline_preview {
        return Ok(());
    }
    let core = inner.live_core().context("Mesh is unavailable")?;
    let desk = &core.desk;

    // Only a library whose pick changed is written.
    for (name, pick) in picks {
        let Some(library) = desk.skill_library(&name) else {
            continue;
        };
        if library.projects.get(project).unwrap_or(&Pick::None) == &pick {
            continue;
        }
        desk.edit_skill_library(&name, |library| {
            if pick == Pick::None {
                library.projects.remove(project);
            } else {
                library.projects.insert(project.to_owned(), pick);
            }
        })
        .await?;
    }

    let settings = ProjectSkills { keep_out_of_git };
    if desk.project_skills(project) != settings {
        desk.set_project_skills(project, &settings).await?;
    }
    inner.sink.emit(AppEvent::SettingsChanged);

    Ok(())
}
