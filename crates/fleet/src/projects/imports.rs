//! Discovering and importing repositories through the machines' shells.

use super::checkouts::FALLBACK_DEFAULT;
use crate::{desk::Desk, error::Result};
use beep_projects::{
    Shell,
    branches::add_worktree,
    imports::{
        flow::{self, Env, Import, Nesting},
        found::{self, MachineFound},
        host_repos::{HostSources, has_github_tokens, read_hosts},
        hosts::{find_fork, forgejo_of, project_forges},
        machine::Machine,
        preview as previews,
        repo::RepoRef,
    },
    model::branch_name,
};
use beep_proto::{
    BranchPlace, CreateProject, CreatedProject, FoundProject, HostRepos, ImportFork, ImportPreview,
    ImportedProject, ProjectForge,
};
use iroh::EndpointId;
use std::{collections::HashMap, sync::Arc};

/// An import as the Add a project sheet asks for it.
pub struct ImportJob<'a> {
    pub repo: &'a str,
    pub machine_id: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub parent: Option<&'a str>,
    /// Branches to give a worktree after, on this machine or another.
    pub worktrees: &'a [BranchPlace],
}

impl Desk {
    /// The imported projects, one row per machine that has one.
    pub async fn imported(&self) -> Vec<ImportedProject> {
        let names: HashMap<EndpointId, String> = self
            .mesh
            .code_hosts()
            .into_iter()
            .map(|status| (status.device.id, status.device.name))
            .collect();
        let labels: HashMap<String, Option<String>> = crate::records::projects(&self.mesh)
            .into_iter()
            .map(|stored| (stored.name, stored.record.display_name))
            .collect();
        self.import_rows()
            .into_iter()
            .filter_map(|row| {
                let id: EndpointId = row.endpoint.parse().ok()?;
                let name = names.get(&id)?.clone();
                let display_name = labels.get(&row.project).cloned().flatten();
                Some(ImportedProject {
                    display_name,
                    ..flow::project(row, name, false)
                })
            })
            .collect()
    }

    /// Clones or finds `job.repo` on its machine and records it, then adds the worktrees asked for.
    pub async fn import(&self, job: ImportJob<'_>) -> Result<ImportedProject> {
        let (credentials, mut machines) = (self.opened(), self.machines().await);
        let placed = [job.folder, job.parent]
            .into_iter()
            .flatten()
            .any(|folder| !folder.trim().is_empty());

        if !placed {
            let only = job.machine_id.map(|id| [id]);
            self.learn_projects_in(&mut machines, only.as_ref().map(|id| &id[..]))
                .await;
        }

        let env = Env {
            store: self,
            hosts: &self.hosts.http,
            credentials: &credentials,
            machines: &machines,
        };
        let imported = flow::import(
            &env,
            Import {
                repo: job.repo,
                machine_id: job.machine_id,
                folder: job.folder,
                parent: job.parent,
                nesting: Nesting::Org,
            },
        )
        .await?;
        self.add_import_worktrees(&machines, &imported, job.worktrees)
            .await;
        Ok(imported)
    }

    /// One worktree that fails is logged and the import stands.
    async fn add_import_worktrees(
        &self,
        machines: &[Machine],
        imported: &ImportedProject,
        worktrees: &[BranchPlace],
    ) {
        let usable: Vec<Machine> = machines
            .iter()
            .filter(|machine| machine.shell.is_some())
            .cloned()
            .collect();
        let servers = forgejo_of(&self.opened());

        for place in worktrees {
            let on = place.machine_id.as_deref().unwrap_or(&imported.machine_id);
            let Some(branch) = branch_name(&place.branch) else {
                log::info!("import: not a branch name for a worktree");
                continue;
            };
            let folder = if on == imported.machine_id {
                Some(imported.folder.clone())
            } else {
                previews::checkout_for_worktree(self, &usable, &servers, &imported.project, on)
                    .await
                    .unwrap_or_else(|e| {
                        log::info!("import: no checkout for a worktree; node={on}: {e}");
                        None
                    })
            };
            let machine = usable.iter().find(|machine| machine.id == on);
            let (Some(folder), Some(machine)) = (folder, machine) else {
                log::info!("import: worktree skipped, no checkout online; node={on}");
                continue;
            };
            let Ok(shell) = machine.shell() else { continue };

            if let Err(why) =
                add_worktree(shell, &machine.name, &folder, branch, FALLBACK_DEFAULT).await
            {
                log::info!("import: worktree not added; node={on}: {why}");
            }
        }
    }

    /// Makes the project `request` asks for.
    pub async fn create(&self, request: &CreateProject) -> Result<CreatedProject> {
        let (credentials, mut machines) = (self.opened(), self.machines().await);
        let unplaced: Vec<&str> = request
            .machine_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| {
                !request
                    .folders
                    .iter()
                    .any(|f| f.machine_id == *id && !f.folder.trim().is_empty())
            })
            .collect();
        self.learn_projects_in(&mut machines, Some(&unplaced)).await;

        let env = Env {
            store: self,
            hosts: &self.hosts.http,
            credentials: &credentials,
            machines: &machines,
        };
        Ok(flow::create_project(&env, request).await?)
    }

    /// The git hosts the user has a token for, and who a repository there can belong to.
    pub async fn forges(&self) -> Result<Vec<ProjectForge>> {
        Ok(project_forges(&self.hosts.http, &self.opened()).await?)
    }

    /// Whether importing `input` would clone the user's fork of it.
    pub async fn find_fork(&self, input: &str) -> Result<ImportFork> {
        let credentials = self.opened();
        let repo = RepoRef::parse(input, &forgejo_of(&credentials))?;
        let found = find_fork(&self.hosts.http, &credentials, &repo).await;
        Ok(ImportFork {
            project: repo.project(),
            fork: found.as_ref().map(|fork| fork.repo.project()),
            branches: found.map(|fork| fork.found.branches).unwrap_or_default(),
        })
    }

    /// Where `input` is checked out on the online machines, and its branches with work.
    pub async fn preview(&self, input: &str) -> Result<ImportPreview> {
        let usable: Vec<Machine> = self
            .machines()
            .await
            .into_iter()
            .filter(|machine| machine.shell.is_some())
            .collect();
        let servers = forgejo_of(&self.opened());
        let imports = self.import_rows();
        Ok(previews::preview(&usable, &imports, &servers, input).await?)
    }

    /// The checkouts the machines' coding agents worked in that are not projects yet: `found`
    /// grouped by repository, leaving out what the mesh already has as a project.
    pub fn group_found(&self, found: Vec<MachineFound>) -> Vec<FoundProject> {
        let servers = forgejo_of(&self.opened());
        found::group(found, &self.import_rows(), &servers)
    }

    /// The user's repositories per git host, newest update first, without those imported.
    pub async fn host_repos(&self) -> Result<Vec<HostRepos>> {
        let credentials = self.opened();
        let need_gh = !has_github_tokens(&credentials);
        let need_tea = !forgejo_of(&credentials).is_empty();
        let (mut gh, mut tea) = (Vec::new(), Vec::new());

        if need_gh || need_tea {
            for seen in self.seen().await {
                let (Some(shell), Some(env)) = (seen.machine.shell, seen.env) else {
                    continue;
                };
                let has = |tool: &str| env.tools.iter().any(|known| known.name == tool);
                let signed_in = |tool: &str| {
                    env.logins
                        .iter()
                        .any(|login| login.tool == tool && login.signed_in)
                };
                if need_gh && has("gh") {
                    gh.push((!signed_in("gh"), shell.clone()));
                }
                if need_tea && has("teacli") {
                    tea.push((!signed_in("teacli"), shell));
                }
            }
        }

        let signed_in_first = |mut shells: Vec<(bool, Arc<dyn Shell>)>| {
            shells.sort_by_key(|(signed_out, _)| *signed_out);
            shells
                .into_iter()
                .map(|(_, shell)| shell)
                .collect::<Vec<_>>()
        };
        let gh = signed_in_first(gh);
        let tea = signed_in_first(tea);
        let mut hosts = read_hosts(HostSources {
            hosts: &self.hosts.http,
            credentials: &credentials,
            github_api: self.github_api.as_deref(),
            gh: &gh,
            tea: &tea,
        })
        .await;
        let imported: Vec<String> = self
            .import_rows()
            .into_iter()
            .map(|row| row.project.to_ascii_lowercase())
            .collect();
        for host in &mut hosts {
            host.repos
                .retain(|repo| !imported.contains(&repo.name.to_ascii_lowercase()));
        }

        Ok(hosts)
    }
}
