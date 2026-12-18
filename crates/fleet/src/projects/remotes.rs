//! Reading, adding, moving and removing Git remotes across a project's checkouts.

use crate::{
    AsyncMutex,
    desk::Desk,
    error::{FleetError, Result},
    records::{Stored, WRITES, find_project, project_key, projects, write},
};
use beep_projects::{
    branches::{READ_LIMIT, run_script},
    imports::{
        clone::{PushScriptOutcome, parse_push_outcome, push_current_branch_script},
        hosts::{create_empty_repository, credential_of, forgejo_of},
        preview::{parse_remotes, remotes_script},
        repo::{Host, RepoRef, same_remote_target, valid_part, valid_remote_name},
    },
    model::plain_path,
    quote,
};
use beep_proto::{NewRepository, node::mesh_state::RemoteChange};
use futures::{StreamExt, stream};
use iroh::EndpointId;
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

static REMOTES: AsyncMutex<()> = AsyncMutex::const_new(());

/// How long pushing a branch may take.
const PUSH_LIMIT: Duration = Duration::from_secs(120);

/// One checkout whose URL for a remote disagrees with the main URL shown.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RemoteConflict {
    pub machine: String,
    pub url: String,
}

/// One named Git remote aggregated across a project's online checkouts.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProjectRemote {
    pub name: String,
    pub url: String,
    pub conflicts: Vec<RemoteConflict>,
    pub machines: Vec<String>,
}

/// Summary of a project's Git remotes across its checkouts.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProjectRemotes {
    /// Current repository web URL saved on the project record (empty for local-only).
    pub url: String,
    pub remotes: Vec<ProjectRemote>,
    /// Machines that are currently offline; saved changes replay when they reconnect.
    pub offline: Vec<String>,
}

/// Where a new or replacement remote points: an existing URL or a brand-new empty repository.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteSource {
    Url {
        url: String,
    },
    Create {
        host: String,
        owner: String,
        repo: String,
        private: bool,
    },
}

/// Request to add or replace a named remote across a project's checkouts.
#[derive(Debug, Clone, Deserialize)]
pub struct SaveRemoteRequest {
    pub name: String,
    pub source: RemoteSource,
    #[serde(default)]
    pub push: bool,
}

/// Per-machine status after saving or removing a remote.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteOutcomeStatus {
    Updated,
    PendingOffline,
    Failed,
}

/// Outcome of a remote operation on one machine.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RemoteMachineOutcome {
    pub machine: String,
    pub status: RemoteOutcomeStatus,
    pub message: Option<String>,
}

/// Outcome of pushing the current branch after adding or moving a remote.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PushOutcome {
    Pushed { machine: String, branch: String },
    EmptyRepo,
    DetachedHead { machine: String },
    Failed { machine: String, message: String },
}

/// Result of saving or removing a project remote.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SaveRemoteResult {
    pub name: String,
    pub url: Option<String>,
    pub web_url: Option<String>,
    pub pushed: Option<PushOutcome>,
    pub machines: Vec<RemoteMachineOutcome>,
}

struct MachineRemotes {
    id: EndpointId,
    name: String,
    folder: String,
    online: bool,
    remotes: Vec<(String, String)>,
}

impl Desk {
    /// Reads current Git remotes across all checkouts of `project`.
    pub async fn project_remotes(&self, project: &str) -> Result<ProjectRemotes> {
        let stored = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
        let scanned = self.scan_checkouts(&stored).await;
        let offline = scanned
            .iter()
            .filter(|entry| !entry.online)
            .map(|entry| entry.name.clone())
            .collect();
        let remotes = aggregate_remotes(&scanned, &stored.record.url);
        Ok(ProjectRemotes {
            url: stored.record.url,
            remotes,
            offline,
        })
    }

    /// Adds or replaces a named Git remote on all checkouts of `project`, records it for offline
    /// machines, updates the project URL when `origin` changes, and optionally pushes.
    pub async fn save_project_remote(
        &self,
        project: &str,
        request: &SaveRemoteRequest,
    ) -> Result<SaveRemoteResult> {
        let name = request.name.trim();
        if !valid_remote_name(name) {
            return Err(FleetError::refused(
                "Use a valid Git remote name (letters, digits, '.', '_' or '-').",
            ));
        }

        let _lock = REMOTES.lock().await;
        let stored = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
        let credentials = self.opened();
        let servers = forgejo_of(&credentials);

        let (remote_url, parsed_repo) = match &request.source {
            RemoteSource::Url { url } => {
                let cleaned = normalize_remote_url(url, &servers)?;
                let repo = RepoRef::from_remote(&cleaned, &servers).ok();
                (cleaned, repo)
            }
            RemoteSource::Create {
                host,
                owner,
                repo,
                private,
            } => {
                let repo_name = repo.trim();
                if !valid_part(repo_name) || repo_name.ends_with(".git") {
                    return Err(FleetError::refused(
                        "Use letters, digits, '.', '_' or '-' for the repository name.",
                    ));
                }
                let created = create_empty_repository(
                    &self.hosts.http,
                    &credentials,
                    &NewRepository {
                        host: host.trim().to_owned(),
                        owner: owner.trim().to_owned(),
                        private: *private,
                    },
                    repo_name,
                )
                .await?;
                (created.clone_url(), Some(created))
            }
        };

        let scanned = self.scan_checkouts(&stored).await;
        let previous = previous_url_of(&scanned, name);
        let web_url = parsed_repo.as_ref().map(RepoRef::web_url);

        // Update online checkouts before writing `RemoteChange` to the mesh so nodes'
        // mesh-driven remote sync sees the finished state instead of racing `.git/config`.
        let script_name = name.to_owned();
        let script_url = remote_url.clone();
        let outcomes: Vec<(EndpointId, String, RemoteMachineOutcome)> = stream::iter(scanned)
            .map(|entry| {
                let script_name = &script_name;
                let script_url = &script_url;
                async move {
                    if !entry.online {
                        return (
                            entry.id,
                            entry.folder,
                            RemoteMachineOutcome {
                                machine: entry.name,
                                status: RemoteOutcomeStatus::PendingOffline,
                                message: None,
                            },
                        );
                    }
                    let outcome = self
                        .apply_remote_set(
                            entry.id,
                            &entry.name,
                            &entry.folder,
                            script_name,
                            script_url,
                        )
                        .await;
                    (entry.id, entry.folder, outcome)
                }
            })
            .buffer_unordered(4)
            .collect()
            .await;

        {
            let _write = WRITES.lock().await;
            let mut latest = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
            let change = RemoteChange {
                name: name.to_owned(),
                from: previous.clone(),
                to: Some(remote_url.clone()),
            };
            if latest.record.remote_changes.last() != Some(&change) {
                latest.record.remote_changes.push(change);
            }
            if name == "origin" {
                if let Some(new_web) = &web_url {
                    let taken = projects(&self.mesh).iter().any(|other| {
                        other.name != latest.name && other.record.url.eq_ignore_ascii_case(new_web)
                    });
                    if !taken {
                        latest.record.url.clone_from(new_web);
                    }
                } else {
                    latest.record.url.clear();
                }
            }
            write(&self.mesh, project_key(&latest.name), Some(&latest.record)).await?;
        }

        let pushed = if request.push {
            self.push_first_updated(&outcomes, name, parsed_repo.as_ref(), &credentials)
                .await
        } else {
            None
        };

        Ok(SaveRemoteResult {
            name: name.to_owned(),
            url: Some(remote_url),
            web_url,
            pushed,
            machines: outcomes
                .into_iter()
                .map(|(_, _, outcome)| outcome)
                .collect(),
        })
    }

    /// Removes a named Git remote from all checkouts of `project` and records the removal for
    /// offline machines.
    pub async fn remove_project_remote(
        &self,
        project: &str,
        name: &str,
    ) -> Result<SaveRemoteResult> {
        let name = name.trim();
        if !valid_remote_name(name) {
            return Err(FleetError::refused("Use a valid Git remote name."));
        }

        let _lock = REMOTES.lock().await;
        let stored = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
        let scanned = self.scan_checkouts(&stored).await;
        let previous = previous_url_of(&scanned, name);

        // Remove from online checkouts before writing `RemoteChange` to the mesh so nodes'
        // mesh-driven remote sync sees the finished state instead of racing `.git/config`.
        let script_name = name.to_owned();
        let machines: Vec<RemoteMachineOutcome> = stream::iter(scanned)
            .map(|entry| {
                let script_name = &script_name;
                async move {
                    if !entry.online {
                        return RemoteMachineOutcome {
                            machine: entry.name,
                            status: RemoteOutcomeStatus::PendingOffline,
                            message: None,
                        };
                    }
                    self.apply_remote_remove(entry.id, &entry.name, &entry.folder, script_name)
                        .await
                }
            })
            .buffer_unordered(4)
            .collect()
            .await;

        {
            let _write = WRITES.lock().await;
            let mut latest = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
            if let Some(from) = previous {
                let change = RemoteChange {
                    name: name.to_owned(),
                    from: Some(from),
                    to: None,
                };
                if latest.record.remote_changes.last() != Some(&change) {
                    latest.record.remote_changes.push(change);
                }
            }
            if name == "origin" {
                latest.record.url.clear();
            }
            write(&self.mesh, project_key(&latest.name), Some(&latest.record)).await?;
        }

        Ok(SaveRemoteResult {
            name: name.to_owned(),
            url: None,
            web_url: None,
            pushed: None,
            machines,
        })
    }

    async fn scan_checkouts(&self, stored: &Stored) -> Vec<MachineRemotes> {
        let members: Vec<_> = stored
            .places
            .iter()
            .filter(|(id, _)| self.mesh.is_member(**id))
            .map(|(id, place)| (*id, place.clone()))
            .collect();
        stream::iter(members)
            .map(|(id, place)| async move {
                let folder = plain_path(&place.folder).into_owned();
                let label = self.machine_label(id).await;
                let Some(seen) = self.seen_one(id).await else {
                    return MachineRemotes {
                        id,
                        name: label,
                        folder,
                        online: false,
                        remotes: Vec::new(),
                    };
                };
                let Ok(shell) = seen.machine.shell() else {
                    return MachineRemotes {
                        id,
                        name: seen.machine.name,
                        folder,
                        online: false,
                        remotes: Vec::new(),
                    };
                };
                let remotes = run_script(
                    shell,
                    &remotes_script(std::slice::from_ref(&folder)),
                    READ_LIMIT,
                )
                .await
                .ok()
                .and_then(|out| {
                    parse_remotes(&out)
                        .into_iter()
                        .find(|row| row.folder == folder)
                        .map(|row| row.remotes)
                })
                .unwrap_or_default();
                MachineRemotes {
                    id,
                    name: seen.machine.name,
                    folder,
                    online: true,
                    remotes,
                }
            })
            .buffer_unordered(4)
            .collect()
            .await
    }

    async fn machine_label(&self, id: EndpointId) -> String {
        if let Some(seen) = self.seen_one(id).await {
            return seen.machine.name;
        }
        self.mesh.name_of(id)
    }

    async fn apply_remote_set(
        &self,
        id: EndpointId,
        machine_name: &str,
        folder: &str,
        name: &str,
        url: &str,
    ) -> RemoteMachineOutcome {
        let Some(seen) = self.seen_one(id).await else {
            return RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::PendingOffline,
                message: None,
            };
        };
        let Ok(shell) = seen.machine.shell() else {
            return RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::PendingOffline,
                message: None,
            };
        };
        let script = set_remote_script(folder, name, url);
        match shell.run(&script, READ_LIMIT).await {
            Ok(ran) if ran.exit_code == Some(0) => RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::Updated,
                message: None,
            },
            Ok(ran) => RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::Failed,
                message: Some(non_empty_or(
                    &ran.output,
                    "Git could not update the remote.",
                )),
            },
            Err(error) => RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::Failed,
                message: Some(error.to_string()),
            },
        }
    }

    async fn apply_remote_remove(
        &self,
        id: EndpointId,
        machine_name: &str,
        folder: &str,
        name: &str,
    ) -> RemoteMachineOutcome {
        let Some(seen) = self.seen_one(id).await else {
            return RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::PendingOffline,
                message: None,
            };
        };
        let Ok(shell) = seen.machine.shell() else {
            return RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::PendingOffline,
                message: None,
            };
        };
        let script = remove_remote_script(folder, name);
        match shell.run(&script, READ_LIMIT).await {
            Ok(ran) if ran.exit_code == Some(0) => RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::Updated,
                message: None,
            },
            Ok(ran) => RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::Failed,
                message: Some(non_empty_or(
                    &ran.output,
                    "Git could not remove the remote.",
                )),
            },
            Err(error) => RemoteMachineOutcome {
                machine: machine_name.to_owned(),
                status: RemoteOutcomeStatus::Failed,
                message: Some(error.to_string()),
            },
        }
    }

    async fn push_first_updated(
        &self,
        outcomes: &[(EndpointId, String, RemoteMachineOutcome)],
        remote: &str,
        repo: Option<&RepoRef>,
        credentials: &[beep_projects::credentials::Opened],
    ) -> Option<PushOutcome> {
        let mut updated: Vec<_> = outcomes
            .iter()
            .filter(|(_, _, outcome)| outcome.status == RemoteOutcomeStatus::Updated)
            .collect();
        // Prefer the local machine when it has a checkout.
        let local = self.local();
        updated.sort_by_key(|(id, _, _)| *id != local);
        let (id, folder, outcome) = updated.first()?;
        let seen = self.seen_one(*id).await?;
        let shell = seen.machine.shell().ok()?;
        let token =
            repo.and_then(|repo| credential_of(repo, credentials).map(|opened| &opened.secret));
        let github = repo.is_some_and(|repo| repo.host == Host::GitHub);
        let script = push_current_branch_script(folder, remote, token, github);
        match shell.run(script.expose_secret(), PUSH_LIMIT).await {
            Ok(ran) => match parse_push_outcome(&ran.output, ran.exit_code, ran.timed_out) {
                PushScriptOutcome::Pushed(branch) => Some(PushOutcome::Pushed {
                    machine: outcome.machine.clone(),
                    branch,
                }),
                PushScriptOutcome::Empty => Some(PushOutcome::EmptyRepo),
                PushScriptOutcome::Detached => Some(PushOutcome::DetachedHead {
                    machine: outcome.machine.clone(),
                }),
                PushScriptOutcome::Failed(message) => Some(PushOutcome::Failed {
                    machine: outcome.machine.clone(),
                    message,
                }),
            },
            Err(error) => Some(PushOutcome::Failed {
                machine: outcome.machine.clone(),
                message: error.to_string(),
            }),
        }
    }
}

fn normalize_remote_url(raw: &str, servers: &[beep_projects::model::ForgejoUrl]) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(FleetError::refused(
            "Enter a Git remote URL (for example https://... or git@host:org/repo.git).",
        ));
    }
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("ssh://")
        || trimmed.starts_with("git://")
        || trimmed.starts_with("git@")
    {
        return Ok(trimmed.to_owned());
    }
    if let Ok(repo) = RepoRef::parse(trimmed, servers) {
        return Ok(repo.clone_url());
    }
    Err(FleetError::refused(
        "Enter a Git remote URL (https://..., ssh://..., git@host:org/repo.git, or org/repo).",
    ))
}

fn set_remote_script(folder: &str, name: &str, url: &str) -> String {
    format!(
        "d={folder}; n={name}; u={url}; \
         test -e \"$d/.git\" || {{ echo 'Not a git repository'; exit 1; }}; \
         if cur=$(git -C \"$d\" remote get-url -- \"$n\" 2>/dev/null); then \
           [ \"$cur\" = \"$u\" ] || git -C \"$d\" remote set-url -- \"$n\" \"$u\"; \
         else \
           git -C \"$d\" remote add -- \"$n\" \"$u\"; \
         fi",
        folder = quote(folder),
        name = quote(name),
        url = quote(url),
    )
}

fn remove_remote_script(folder: &str, name: &str) -> String {
    format!(
        "d={folder}; n={name}; \
         test -e \"$d/.git\" || {{ echo 'Not a git repository'; exit 1; }}; \
         if git -C \"$d\" remote get-url -- \"$n\" >/dev/null 2>&1; then \
           git -C \"$d\" remote remove -- \"$n\"; \
         fi",
        folder = quote(folder),
        name = quote(name),
    )
}

fn non_empty_or(text: &str, fallback: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed[..trimmed.floor_char_boundary(300)].to_owned()
    }
}

fn previous_url_of(scanned: &[MachineRemotes], name: &str) -> Option<String> {
    scanned
        .iter()
        .filter(|entry| entry.online)
        .find_map(|entry| {
            entry
                .remotes
                .iter()
                .find(|(remote, _)| remote == name)
                .map(|(_, url)| url.clone())
        })
}

fn aggregate_remotes(scanned: &[MachineRemotes], saved_url: &str) -> Vec<ProjectRemote> {
    let mut by_name: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for entry in scanned.iter().filter(|entry| entry.online) {
        for (name, url) in &entry.remotes {
            by_name
                .entry(name.clone())
                .or_default()
                .push((entry.name.clone(), url.clone()));
        }
    }

    let mut rows: Vec<ProjectRemote> = by_name
        .into_iter()
        .map(|(name, entries)| {
            let primary = entries
                .iter()
                .find(|(_, url)| !saved_url.is_empty() && same_remote_target(url, saved_url))
                .map(|(_, url)| url.clone())
                .unwrap_or_else(|| entries[0].1.clone());
            let mut conflicts = Vec::new();
            let mut machines = Vec::new();
            for (machine, url) in entries {
                if !same_remote_target(&url, &primary) {
                    conflicts.push(RemoteConflict {
                        machine: machine.clone(),
                        url,
                    });
                }
                machines.push(machine);
            }
            ProjectRemote {
                name,
                url: primary,
                conflicts,
                machines,
            }
        })
        .collect();
    rows.sort_by(|a, b| (a.name != "origin", &a.name).cmp(&(b.name != "origin", &b.name)));
    rows
}

#[cfg(test)]
#[path = "../tests/project_remotes.rs"]
mod tests;
