//! The project tools of the Beep MCP server (`projects_hosts`,
//! `projects_create`...), as this desktop answers them for the home assistant: the Git hosts, making and cloning projects, making
//! projects of the checkouts the machines have, and removing one. Each action
//! does what the Add a project, New project and Remove project sheets do.

use crate::host::App;
use crate::{
    error::DesktopError,
    fleet::{Fleet, projects::desk},
    machines::list::MachineLists,
};
use beep_fleet::{Desk, ImportJob, Imported, Session};
use beep_node::tools::{ProjectTools, command_name};
use beep_proto::{
    ApiError, ApiKey, CreateProject, FoundPlace, FoundProject, ImportedProject, NewRepository,
    ProjectFolder,
    node::tools::{ImportKeysArgs, ImportPiSettingsArgs, Reply},
    settings::Settings,
};
use futures::{
    StreamExt,
    future::{BoxFuture, join_all},
    stream,
};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, future::Future, sync::Arc};

/// Projects imported at once, as the Add a project sheet does
/// (`IMPORTS_AT_ONCE` in `addproject-state.ts`).
const IMPORTS_AT_ONCE: usize = 3;

/// Why a name `import` was given is not imported.
const NOT_FOUND: &str = "No checkout found has that name; call found first.";
/// Why a project with no checkout on the machines named is not imported.
const NOT_THERE: &str = "It has no checkout on the machines named.";

/// What the assistant asks: the tool's action, which its node adds, and the
/// tool's arguments.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Action {
    Hosts,
    Create {
        name: String,
        #[serde(default)]
        machines: Vec<String>,
        folder: Option<String>,
        repository: Option<RepositoryArg>,
    },
    Clone {
        url: String,
        #[serde(default)]
        machines: Vec<String>,
        name: Option<String>,
        folder: Option<String>,
    },
    Found {
        #[serde(default)]
        machines: Vec<String>,
    },
    Import {
        projects: Vec<String>,
        #[serde(default)]
        machines: Vec<String>,
    },
    Remove {
        project: String,
    },
    JoinTeam {
        ticket: String,
        machine: Option<String>,
        folder: Option<String>,
    },
}

/// The repository `create` makes, private unless the assistant says not.
#[derive(Deserialize)]
struct RepositoryArg {
    host: String,
    owner: String,
    private: Option<bool>,
}

impl From<RepositoryArg> for NewRepository {
    fn from(arg: RepositoryArg) -> Self {
        Self {
            host: arg.host,
            owner: arg.owner,
            private: arg.private.unwrap_or(true),
        }
    }
}

/// A project that landed on a machine, as a reply names it.
#[derive(Serialize)]
struct Landed {
    project: String,
    machine: String,
    folder: String,
    cloned: bool,
}

impl From<ImportedProject> for Landed {
    fn from(imported: ImportedProject) -> Self {
        Self {
            project: imported.project,
            machine: imported.machine_name,
            folder: imported.folder,
            cloned: imported.cloned,
        }
    }
}

/// A checkout or clone that did not land, on the machine by its name; no
/// machine when Beep was to pick one.
#[derive(Serialize)]
struct Failure {
    project: String,
    machine: Option<String>,
    why: String,
}

/// The desktop's answer to the assistant's project tools, for its node.
pub fn tools(app: &App) -> Arc<dyn ProjectTools> {
    Arc::new(Tools(app.clone()))
}

struct Tools(App);

impl ProjectTools for Tools {
    fn call(&self, args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async move { answer(&self.0, &args).await })
    }

    fn settings(&self, args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async move {
            match set_setting(&self.0, &args).await {
                Ok(text) => Reply::Done {
                    text,
                    failed: false,
                },
                Err(text) => Reply::Done { text, failed: true },
            }
        })
    }

    fn import_keys(&self, args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async move {
            match import_keys(&self.0, &args).await {
                Ok(text) => Reply::Done {
                    text,
                    failed: false,
                },
                Err(text) => Reply::Done { text, failed: true },
            }
        })
    }

    fn import_pi_settings(&self, args: String) -> BoxFuture<'_, Reply> {
        Box::pin(async move {
            match import_pi_settings(&self.0, &args).await {
                Ok(text) => Reply::Done {
                    text,
                    failed: false,
                },
                Err(text) => Reply::Done { text, failed: true },
            }
        })
    }
}

/// Saves the pi fields a node's file changed, and only those, where the mesh has not moved on.
async fn import_pi_settings(app: &App, args: &str) -> Result<String, String> {
    let ImportPiSettingsArgs { settings, fields } =
        serde_json::from_str(args).map_err(|e| format!("The arguments do not fit: {e}"))?;
    let Some(session) = app.try_state::<Arc<Session>>() else {
        return Err("The desktop's mesh did not start.".to_owned());
    };
    let imported = desk(&session)
        .await
        .map_err(|e| e.to_string())?
        .import_pi(&settings, &fields)
        .await
        .map_err(|e| e.to_string())?;

    // Fields behind the mesh are skipped: the node offers them again once it has caught up.
    if imported.written == 0 && imported.skipped > 0 {
        return Err("The mesh has newer pi settings.".to_owned());
    }

    Ok(format!("Saved {} pi settings.", imported.written))
}

/// Saves the keys a node's coding agents are signed in with, which the mesh lacks.
async fn import_keys(app: &App, args: &str) -> Result<String, String> {
    let ImportKeysArgs { keys } =
        serde_json::from_str(args).map_err(|e| format!("The arguments do not fit: {e}"))?;
    let Some(session) = app.try_state::<Arc<Session>>() else {
        return Err("The desktop's mesh did not start.".to_owned());
    };
    let agents: Vec<(ApiKey, String)> = keys
        .iter()
        .map(|key| (key.provider, key.agent.clone()))
        .collect();
    let desk = desk(&session).await.map_err(|e| e.to_string())?;
    let done = desk
        .import_api_keys(keys)
        .await
        .map_err(|e| e.to_string())?;
    // What was read with the old keys is not served to the new ones.
    session.forget();

    Ok(done
        .iter()
        .zip(&agents)
        .map(|((provider, outcome), (_, agent))| match outcome {
            Imported::Saved => format!("Saved the {provider} key from {agent}."),
            Imported::Kept => format!("Kept the saved {provider} key."),
            Imported::Removed => format!("Skipped the {provider} key you removed."),
            Imported::Refused => {
                format!("The {provider} key from {agent} does not look like a key.")
            }
        })
        .collect::<Vec<_>>()
        .join(" "))
}

/// What `beep_settings` sets: a setting's dotted key and its new value, `null` for Beep's
/// default. The user approved it on the node that asked.
#[derive(Deserialize)]
struct SettingArgs {
    key: String,
    value: Value,
    /// The value the user was shown, `null` included; absent when there was none to show.
    #[serde(default, deserialize_with = "shown")]
    before: Option<Value>,
}

/// A present `before`, which is `Some` even when it is `null`.
fn shown<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// Sets one setting. A key in the mesh is written by the desk; one this desktop keeps for itself
/// (theme, layout) is checked by the desk and drawn by every window, which hears it as
/// `settings-set`.
async fn set_setting(app: &App, args: &str) -> Result<String, String> {
    let SettingArgs { key, value, before } =
        serde_json::from_str(args).map_err(|e| format!("The arguments do not fit: {e}"))?;
    let Some(session) = app.try_state::<Arc<Session>>() else {
        return Err("The desktop's mesh did not start.".to_owned());
    };
    let desk = desk(&session).await.map_err(|e| e.to_string())?;
    desk.set_setting(&key, value.clone(), before)
        .await
        .map_err(|e| e.to_string())?;

    if Settings::is_local(&key) {
        crate::store::on_screen::emit_keyed(
            app,
            "settings-set",
            key.clone(),
            json!({ "key": key, "value": value }),
        )
        .map_err(|e| format!("Could not tell the windows: {e}"))?;

        return Ok(format!("Set {key} on this desktop."));
    }

    Ok(format!(
        "Set {key}. It applies from the next session start."
    ))
}

/// The answer to one call, as JSON text of what happened.
async fn answer(app: &App, args: &str) -> Reply {
    match run(app, args).await {
        Ok(reply) => Reply::Done {
            text: reply.to_string(),
            failed: false,
        },
        Err(text) => Reply::Done { text, failed: true },
    }
}

async fn run(app: &App, args: &str) -> Result<Value, String> {
    let action: Action =
        serde_json::from_str(args).map_err(|e| format!("The arguments do not fit: {e}"))?;
    let (Some(fleet), Some(session), Some(held)) = (
        app.try_state::<Arc<Fleet>>(),
        app.try_state::<Arc<Session>>(),
        app.try_state::<MachineLists>(),
    ) else {
        return Err("The desktop's mesh did not start.".to_owned());
    };
    let desk = desk(&session).await.map_err(|e| e.to_string())?;

    match action {
        Action::Hosts => {
            let forges = desk.forges().await.map_err(|e| e.to_string())?;

            Ok(json!(forges))
        }
        Action::Create {
            name,
            machines,
            folder,
            repository,
        } => {
            let ids = machine_ids(&fleet, &machines)?;
            let request = CreateProject {
                folders: folders(&ids, folder.as_deref()),
                machine_ids: ids,
                name,
                repository: repository.map(NewRepository::from),
            };
            let created = desk.create(&request).await.map_err(|e| e.to_string())?;

            Ok(json!(created))
        }
        Action::Clone {
            url,
            machines,
            name,
            folder,
        } => {
            let ids = machine_ids(&fleet, &machines)?;
            Ok(clone(
                &fleet,
                &desk,
                &url,
                &ids,
                name.as_deref(),
                folder.as_deref(),
            )
            .await)
        }
        Action::Found { machines } => {
            let machines = if machines.is_empty() {
                fleet.online()
            } else {
                machine_ids(&fleet, &machines)?
                    .iter()
                    .filter_map(|id| fleet.member(id))
                    .collect()
            };
            Ok(found(&fleet, &desk, &held, machines).await)
        }
        Action::Import { projects, machines } => {
            let ids = machine_ids(&fleet, &machines)?;
            let found = desk.group_found(held.found_last());
            let import = |repo: String, place: FoundPlace| {
                let desk = &desk;
                async move {
                    let job = ImportJob {
                        repo: &repo,
                        machine_id: Some(&place.machine_id),
                        folder: Some(&place.folder),
                        parent: None,
                        worktrees: &[],
                    };
                    desk.import(job).await.map_err(|e| e.to_string())
                }
            };

            Ok(import_found(&found, &projects, &ids, import).await)
        }
        Action::Remove { project } => {
            super::list::remove_project(app.clone(), session, project.clone())
                .await
                .map_err(|e| match e {
                    DesktopError::Api(ApiError::NotFound {}) => {
                        format!("There is no project {project}: see list_projects.")
                    }
                    e => e.to_string(),
                })?;

            Ok(json!({ "removed": project }))
        }
        Action::JoinTeam {
            ticket,
            machine,
            folder,
        } => {
            let machine_id = match machine.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                Some(name) => machine_ids(&fleet, &[name.to_owned()])?.into_iter().next(),
                None => None,
            };
            let folder = folder
                .as_deref()
                .map(str::trim)
                .filter(|dir| !dir.is_empty());
            let (repo, existing) = desk.team_ticket(&ticket).map_err(|e| e.to_string())?;
            let prepared = super::team::ensure_team_project(
                &fleet,
                &desk,
                &held,
                &repo,
                existing,
                machine_id.as_deref(),
                folder,
            )
            .await
            .map_err(|e| e.to_string())?;
            let record = desk.team_join(&ticket).await.map_err(|e| e.to_string())?;

            if let Ok(invites) = desk.team_invites().await {
                for invite in invites.into_iter().filter(|invite| invite.repo == repo) {
                    if let Err(e) = desk.team_invite_drop(invite).await {
                        log::warn!("invite drop after join_team: {e}");
                    }
                }
            }

            let view = super::team::TeamView::of(record, desk.mesh_id());
            let members: Vec<String> = view.members.into_iter().map(|m| m.login).collect();

            Ok(json!({
                "repo": view.repo,
                "project": prepared.project,
                "machine": prepared.machine_name,
                "folder": prepared.folder,
                "added_project": prepared.added,
                "cloned": prepared.cloned,
                "me": view.me,
                "members": members,
            }))
        }
    }
}

/// The machine ids `names` name, by name as `list_machines` gives it or by
/// id. Phones are no such machines: they hold no checkouts.
fn machine_ids(fleet: &Fleet, names: &[String]) -> Result<Vec<String>, String> {
    let machines = fleet
        .mesh()
        .map(|mesh| mesh.code_hosts())
        .unwrap_or_default();

    names
        .iter()
        .map(|named| {
            let wanted = command_name(named);
            machines
                .iter()
                .find(|status| {
                    status.device.id.to_string() == named.trim()
                        || command_name(&status.device.name) == wanted
                })
                .map(|status| status.device.id.to_string())
                .ok_or_else(|| format!("There is no machine {named}."))
        })
        .collect()
}

/// `folder` on each machine, when one is given.
fn folders(machine_ids: &[String], folder: Option<&str>) -> Vec<ProjectFolder> {
    let Some(folder) = folder.map(str::trim).filter(|folder| !folder.is_empty()) else {
        return Vec::new();
    };

    machine_ids
        .iter()
        .map(|machine_id| ProjectFolder {
            machine_id: machine_id.clone(),
            folder: folder.to_owned(),
        })
        .collect()
}

/// Clones `url` onto each machine, or the one that fits best, under
/// `folder`, then names the project `name`.
async fn clone(
    fleet: &Fleet,
    desk: &Desk,
    url: &str,
    machine_ids: &[String],
    name: Option<&str>,
    folder: Option<&str>,
) -> Value {
    let targets: Vec<Option<&str>> = if machine_ids.is_empty() {
        vec![None]
    } else {
        machine_ids.iter().map(|id| Some(id.as_str())).collect()
    };
    let jobs = targets.iter().map(|machine_id| {
        desk.import(ImportJob {
            repo: url,
            machine_id: *machine_id,
            folder: None,
            parent: folder,
            worktrees: &[],
        })
    });
    let (mut imported, mut failed) = (Vec::new(), Vec::new());

    for (machine_id, done) in targets.iter().zip(join_all(jobs).await) {
        match done {
            Ok(project) => imported.push(Landed::from(project)),
            Err(e) => failed.push(Failure {
                project: url.to_owned(),
                machine: machine_id
                    .and_then(|id| fleet.member(id))
                    .map(|machine| fleet.name_of(machine)),
                why: e.to_string(),
            }),
        }
    }

    let named = match (name.map(str::trim), imported.first()) {
        (Some(name), Some(first)) if !name.is_empty() => desk
            .rename_project(&first.project, name, &[])
            .await
            .err()
            .map(|e| format!("It kept its name: {e}")),
        _ => None,
    };

    json!({ "imported": imported, "failed": failed, "name_failed": named })
}

/// Has `machines` look for checkouts again, then gives those that are no
/// project yet, with the machines that could not say.
async fn found(
    fleet: &Fleet,
    desk: &Desk,
    held: &MachineLists,
    machines: Vec<EndpointId>,
) -> Value {
    let asks = machines
        .iter()
        .map(|machine| super::import::rescan_machine(fleet, held, *machine));
    let problems: Vec<Value> = machines
        .iter()
        .zip(join_all(asks).await)
        .filter_map(|(machine, why)| {
            Some(json!({ "machine": fleet.name_of(*machine), "why": why? }))
        })
        .collect();

    json!({ "found": desk.group_found(held.found_last()), "problems": problems })
}

/// Makes projects of the found checkouts `names` names, a few at a time,
/// with `import` linking each checkout, on `machine_ids` when given.
async fn import_found<F, Fut>(
    found: &[FoundProject],
    names: &[String],
    machine_ids: &[String],
    import: F,
) -> Value
where
    F: Fn(String, FoundPlace) -> Fut,
    Fut: Future<Output = Result<ImportedProject, String>>,
{
    // A name and its remote resolve to the same project: keep it once, by remote.
    let mut seen = HashSet::new();
    let wanted: Vec<Result<usize, String>> = names
        .iter()
        .map(|name| {
            let name = name.trim();
            found
                .iter()
                .position(|project| {
                    project.project.eq_ignore_ascii_case(name) || project.remote == name
                })
                .ok_or_else(|| name.to_owned())
        })
        .filter(|wanted| match wanted {
            Ok(at) => seen.insert(found[*at].remote.clone()),
            Err(name) => seen.insert(name.to_ascii_lowercase()),
        })
        .collect();
    let import = &import;
    let outcomes: Vec<Outcome> = stream::iter(wanted)
        .map(|wanted| async move {
            let project = match wanted {
                Ok(at) => &found[at],
                Err(name) => return Outcome::Skipped(name, NOT_FOUND),
            };

            let places = project
                .places
                .iter()
                .filter(|place| machine_ids.is_empty() || machine_ids.contains(&place.machine_id));
            let (mut landed, mut failed) = (Vec::new(), Vec::new());

            // One checkout after another, as the sheet links them.
            for place in places {
                match import(project.remote.clone(), place.clone()).await {
                    Ok(imported) => landed.push(Landed::from(imported)),
                    Err(why) => failed.push(Failure {
                        project: project.project.clone(),
                        machine: Some(place.machine_name.clone()),
                        why,
                    }),
                }
            }

            if landed.is_empty() && failed.is_empty() {
                Outcome::Skipped(project.project.clone(), NOT_THERE)
            } else {
                Outcome::Linked { landed, failed }
            }
        })
        .buffered(IMPORTS_AT_ONCE)
        .collect()
        .await;

    let (mut imported, mut skipped, mut failed) = (Vec::new(), Vec::new(), Vec::new());

    for outcome in outcomes {
        match outcome {
            Outcome::Linked {
                landed,
                failed: missed,
            } => {
                imported.extend(landed);
                failed.extend(missed);
            }
            Outcome::Skipped(project, why) => {
                skipped.push(json!({ "project": project, "why": why }))
            }
        }
    }

    json!({ "imported": imported, "skipped": skipped, "failed": failed })
}

/// What `import_found` did with one name.
enum Outcome {
    /// The checkouts it linked and those that failed.
    Linked {
        landed: Vec<Landed>,
        failed: Vec<Failure>,
    },
    Skipped(String, &'static str),
}

#[cfg(test)]
#[path = "../tests/projects_agent.rs"]
mod tests;
