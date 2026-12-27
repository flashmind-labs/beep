//! A project's own settings: its name, the harnesses it allows, and whether Beep knows it at all.

use super::inner::{AppController, Inner, LiveCore};
use crate::{events::AppEvent, state::ProjectSummary};
use anyhow::{Context as _, Result};
use beep_fleet::{RenameRepositoryTarget, RepositoryRename, RepositoryRenameResult};
use beep_proto::AgentSlug;
use std::sync::Arc;
use tokio::sync::oneshot;

impl AppController {
    /// The hosted copies of `project`'s repository, which a rename can rename too.
    pub fn rename_repositories(
        &self,
        project: String,
    ) -> oneshot::Receiver<Result<Vec<RenameRepositoryTarget>>> {
        self.project_reply(async move |inner| {
            if inner.offline_preview {
                return Ok(preview_repositories(&inner, &project));
            }

            Ok(live(&inner)?.desk.rename_repositories(&project).await?)
        })
    }

    /// Shows `project` as `name`, and renames each picked repository on its host.
    pub fn rename_project(
        &self,
        project: String,
        name: String,
        repositories: Vec<RepositoryRename>,
    ) -> oneshot::Receiver<Result<Vec<RepositoryRenameResult>>> {
        self.project_reply(async move |inner| {
            if inner.offline_preview {
                let label = (name != project).then_some(name);
                inner.edit_preview_projects(|projects| {
                    for row in projects.iter_mut().filter(|row| row.name == project) {
                        row.display_name.clone_from(&label);
                    }
                });
                return Ok(Vec::new());
            }

            Ok(live(&inner)?
                .desk
                .rename_project(&project, &name, &repositories)
                .await?)
        })
    }

    /// Forgets `project` and stops its sync. Its files stay on every machine.
    pub fn remove_project(&self, project: String) -> oneshot::Receiver<Result<()>> {
        self.project_reply(async move |inner| {
            if inner.offline_preview {
                inner.edit_preview_projects(|projects| projects.retain(|row| row.name != project));
                return Ok(());
            }

            Ok(live(&inner)?.desk.remove(&project).await?)
        })
    }

    /// Saves the harnesses whose sessions may run in `project`, on every machine; `None` is all.
    pub fn save_project_harnesses(
        &self,
        project: String,
        harnesses: Option<Vec<String>>,
    ) -> oneshot::Receiver<Result<()>> {
        self.project_reply(async move |inner| {
            if inner.offline_preview {
                inner.edit_preview_projects(|projects| {
                    for row in projects.iter_mut().filter(|row| row.name == project) {
                        row.harnesses.clone_from(&harnesses);
                    }
                });
                return Ok(());
            }
            let harnesses = harnesses.map(|names| names.into_iter().map(AgentSlug::from).collect());

            Ok(live(&inner)?
                .desk
                .save_project_harnesses(&project, harnesses)
                .await?)
        })
    }

    fn project_reply<T: Send + 'static, F: Future<Output = Result<T>> + Send + 'static>(
        &self,
        work: impl FnOnce(Arc<Inner>) -> F,
    ) -> oneshot::Receiver<Result<T>> {
        let (tx, rx) = oneshot::channel();
        let work = work(Arc::clone(&self.inner));
        let task = self.inner.runtime.spawn(async move {
            let _ = tx.send(work.await);
        });
        self.inner.track_task(task.abort_handle());

        rx
    }
}

impl Inner {
    fn edit_preview_projects(&self, edit: impl FnOnce(&mut Vec<ProjectSummary>)) {
        let mut snapshot = self.write_snapshot();
        let mut projects = snapshot.projects.to_vec();
        edit(&mut projects);
        snapshot.set_projects(projects);
        drop(snapshot);

        self.sink.emit(AppEvent::ProjectsChanged);
    }
}

fn live(inner: &Inner) -> Result<Arc<LiveCore>> {
    inner.live_core().context("Mesh is unavailable")
}

fn preview_repositories(inner: &Inner, project: &str) -> Vec<RenameRepositoryTarget> {
    let snapshot = inner.read_snapshot();
    let url = snapshot
        .projects
        .iter()
        .find(|row| row.name == project)
        .and_then(|row| row.url.clone());

    url.into_iter()
        .map(|url| RenameRepositoryTarget {
            host: "GitHub".to_owned(),
            name: project.rsplit('/').next().unwrap_or(project).to_owned(),
            url,
        })
        .collect()
}
