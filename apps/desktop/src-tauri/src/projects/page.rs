//! A project's page: its machines, folders and sessions.

use crate::{
    error::{DesktopError, Result},
    fleet::{
        Fleet, Machines, agents as direct_agents, files as direct,
        projects::{FleetState, desk},
        session_lists::{ListId, SessionLists, SessionRow, SessionsPage},
        session_mirror::SessionMirror,
        view_signal::{Change, View, ring},
    },
    palette_store::places::within,
};
use beep_app::App;
use beep_fleet::Session;
use beep_proto::{ProjectMachine, SyncthingPlace, node::events::Topic};
use futures::{StreamExt, stream};
use iroh::EndpointId;
use serde_json::json;
use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};
use tauri::{AppHandle, Manager, State, Window};

/// Where `project` has a checkout recorded in the mesh, nearest first.
fn recorded_places(fleet: &Fleet, project: &str) -> Result<Vec<direct::Place>> {
    let mesh = fleet
        .mesh()
        .filter(|mesh| beep_fleet::has_project(mesh, project))
        .ok_or_else(|| DesktopError::BadRequest("The project is not in the mesh.".into()))?;
    let mut recorded: Vec<direct::Place> = beep_fleet::places(&mesh, project)
        .into_iter()
        .map(|(machine, folder)| direct::Place { machine, folder })
        .collect();
    beep_fleet::nearest_first(&mesh, &mut recorded, |place| place.machine);
    Ok(recorded)
}

/// The sessions coding agents ran in `project`'s folders, newest first (one page per machine).
/// `None` until every machine with a checkout answered once; the list then comes as a
/// `session-list` event.
#[tauri::command]
pub async fn project_sessions(
    backend: State<'_, App>,
    fleet: Machines<'_>,
    window: Window,
    project: String,
) -> Result<Option<SessionsPage>> {
    let places = recorded_places(&fleet, &project)?;
    Ok(backend
        .state::<SessionLists>()
        .want(ListId::Project(project), window.label(), places)
        .await)
}

/// Loads the next page of older past sessions for `project` from each machine that still has more.
#[tauri::command]
pub async fn project_sessions_more(
    backend: State<'_, App>,
    project: String,
) -> Result<Option<SessionsPage>> {
    Ok(backend
        .state::<SessionLists>()
        .more(ListId::Project(project))
        .await)
}

/// Resolves the newest session of `project` whose saved mesh title equals
/// `title` (such as `Review #307` or `Issue #52`), independent of session list
/// pagination.
#[tauri::command]
pub async fn project_task_session(
    app: AppHandle,
    fleet: Machines<'_>,
    project: String,
    title: String,
) -> Result<Option<SessionRow>> {
    let title = title.trim();
    if title.is_empty() {
        return Ok(None);
    }

    let Some(mesh) = fleet.mesh() else {
        return Ok(None);
    };
    let mut folders_by_machine: HashMap<EndpointId, Vec<String>> = HashMap::new();
    for (machine, folder) in beep_fleet::places(&mesh, &project) {
        folders_by_machine.entry(machine).or_default().push(folder);
    }
    if folders_by_machine.is_empty() {
        return Ok(None);
    }

    let candidates: Vec<_> = beep_fleet::session_titles::list(&mesh)
        .into_iter()
        .filter(|saved| saved.title == title)
        .filter_map(|saved| {
            let ep = saved.machine_id.parse::<EndpointId>().ok()?;
            folders_by_machine.contains_key(&ep).then_some((ep, saved))
        })
        .collect();
    if candidates.is_empty() {
        return Ok(None);
    }

    let mirrored = app.state::<Arc<SessionMirror>>().current();
    let online: HashSet<EndpointId> = fleet.online().into_iter().collect();
    let fleet = fleet.inner().clone();
    let folders_by_machine = Arc::new(folders_by_machine);

    let mut matched: Vec<beep_proto::MachineSession> = stream::iter(candidates)
        .map(|(ep, saved)| {
            let app = app.clone();
            let fleet = fleet.clone();
            let folders = folders_by_machine.clone();
            let live = mirrored
                .iter()
                .find(|s| s.machine_id == saved.machine_id && s.id == saved.session)
                .cloned();
            let is_online = online.contains(&ep);

            async move {
                let session = if let Some(live) = live {
                    Some(live)
                } else {
                    #[cfg(desktop)]
                    let copied = crate::palette_store::copies::find_session(
                        &app.state::<beep_app::App>(),
                        &saved.session,
                        Some(ep),
                        Some(ep),
                    )
                    .await
                    .and_then(|(peer, found_id, activity_ms, meta)| {
                        crate::palette_store::indexed_session(
                            peer.to_string(),
                            fleet.host_of(peer).name,
                            &found_id,
                            activity_ms,
                            &meta,
                        )
                    });
                    #[cfg(not(desktop))]
                    let copied = {
                        let _ = app;
                        None
                    };

                    if copied.is_some() {
                        copied
                    } else if is_online {
                        direct_agents::find_session(&fleet, ep, &saved.session).await
                    } else {
                        None
                    }
                }?;

                let allowed = folders
                    .get(&ep)
                    .is_some_and(|list| list.iter().any(|folder| within(&session.cwd, folder)));
                allowed.then_some(session)
            }
        })
        .buffer_unordered(4)
        .filter_map(|res| async move { res })
        .collect()
        .await;

    matched.sort_by_key(|session| Reverse(session.last_activity));
    Ok(matched.into_iter().next().map(|mut session| {
        beep_fleet::session_titles::apply(&mesh, &mut session);
        SessionRow::from(session)
    }))
}

/// This window no longer shows `project`'s sessions: once no window does, the list is not
/// rebuilt or sent until `project_sessions` asks again. A window that closes lets go the same way.
#[tauri::command]
pub fn project_sessions_forget(backend: State<'_, App>, window: Window, project: String) {
    backend
        .state::<SessionLists>()
        .drop_list(ListId::Project(project), window.label());
}

/// The sessions coding agents ran in every project of the mesh, newest first: Home's Done
/// today. `None` as for `project_sessions`.
#[tauri::command]
pub async fn projects_sessions(
    backend: State<'_, App>,
    fleet: Machines<'_>,
    window: Window,
) -> Result<Option<Vec<SessionRow>>> {
    let Some(mesh) = fleet.mesh() else {
        return Ok(Some(Vec::new()));
    };
    let places: Vec<direct::Place> = beep_fleet::project_names(&mesh)
        .iter()
        .flat_map(|project| beep_fleet::places(&mesh, project))
        .map(|(machine, folder)| direct::Place { machine, folder })
        .collect();

    Ok(backend
        .state::<SessionLists>()
        .want(ListId::Home, window.label(), places)
        .await
        .map(|page| page.sessions))
}

/// What a project's page reads that a topic's views carry.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    /// The machines and the places the machines list changes.
    Machines,
    /// The sync status and the sync detail the sync topic changes.
    Sync,
}

/// What the pages of the projects a window follows read: `project_machines` for `Machines`,
/// `project_sync_detail` for `Sync`, and `project_syncthing` for both, each for the project it
/// is asked for. They ride the views of the topics that change them, so a page takes them from
/// the push instead of asking again.
pub(crate) async fn page_views(app: &AppHandle, page: Page) -> Vec<View> {
    let ids = app.state::<super::live::Followed>().ids();

    if ids.is_empty() {
        return Vec::new();
    }

    let Ok(desk) = desk(&app.state::<Arc<Session>>()).await else {
        return Vec::new();
    };
    let desk = &desk;
    let reads = ids
        .into_iter()
        .filter_map(|id| desk.project_name(id))
        .map(|project| async move {
            let args = json!({ "project": project });
            let mut views = Vec::new();

            match page {
                Page::Machines => match desk.project_machines(&project).await {
                    Ok(machines) => {
                        views.extend(View::new("project_machines", args.clone(), machines))
                    }
                    Err(error) => views.push(View::failed(
                        "project_machines",
                        args.clone(),
                        &error.to_string(),
                    )),
                },
                Page::Sync => match super::file_sync::sync_detail_of(desk, project.clone()).await {
                    Ok(detail) => {
                        views.extend(View::new("project_sync_detail", args.clone(), detail));
                    }
                    Err(error) => views.push(View::failed(
                        "project_sync_detail",
                        args.clone(),
                        &error.to_string(),
                    )),
                },
            }

            views.extend(View::new(
                "project_syncthing",
                args,
                syncthing_places(app, &project).await,
            ));
            views
        });

    futures::future::join_all(reads)
        .await
        .into_iter()
        .flatten()
        .collect()
}

fn same_syncthing(a: &[SyncthingPlace], b: &[SyncthingPlace]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(left, right)| {
            left.machine_id == right.machine_id
                && left.folder == right.folder
                && left.label == right.label
        })
}

async fn syncthing_places(app: &AppHandle, project: &str) -> Vec<SyncthingPlace> {
    let fleet = app.state::<Arc<Fleet>>().inner().clone();
    let session = app.state::<Arc<Session>>().inner().clone();
    let name = project.to_owned();
    let app_notify = app.clone();
    fleet
        .projections()
        .syncthing
        .read_or_default(
            name.clone(),
            Vec::new,
            |a, b| same_syncthing(a, b),
            move || {
                ring(
                    &app_notify.state::<App>(),
                    Change::Topic(Topic::new("sync")),
                );
                ring(
                    &app_notify.state::<App>(),
                    Change::Topic(Topic::new("projects")),
                );
            },
            move || async move {
                let desk = desk(&session).await?;
                Ok(desk.syncthing(&name).await)
            },
        )
        .await
}

/// `project_sync_detail` of each of `names` that no page follows, which `page_views` pushes for
/// the rest: Home shows the detail of a project that copies.
pub(crate) async fn sync_detail_views(app: &AppHandle, names: BTreeSet<String>) -> Vec<View> {
    if names.is_empty() {
        return Vec::new();
    }

    let Ok(desk) = desk(&app.state::<Arc<Session>>()).await else {
        return Vec::new();
    };
    let desk = &desk;
    let followed: BTreeSet<String> = app
        .state::<super::live::Followed>()
        .ids()
        .into_iter()
        .filter_map(|id| desk.project_name(id))
        .collect();
    let reads = names
        .into_iter()
        .filter(|project| !followed.contains(project))
        .map(|project| async move {
            let args = json!({ "project": project });

            match super::file_sync::sync_detail_of(desk, project).await {
                Ok(detail) => View::new("project_sync_detail", args, detail),
                Err(error) => Some(View::failed(
                    "project_sync_detail",
                    args,
                    &error.to_string(),
                )),
            }
        });

    futures::future::join_all(reads)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// Every machine of the user's for `project`'s page: its folder there, or
/// whether the machine is looking for one.
#[tauri::command]
pub async fn project_machines(
    fleet: FleetState<'_>,
    project: String,
) -> Result<Option<Vec<ProjectMachine>>> {
    Ok(Some(desk(&fleet).await?.project_machines(&project).await?))
}

/// Puts `project` on `machine_id` in `folder`: the machine makes the folder and joins the
/// project's sync, which brings the files and `.git`. Gives the folder as the machine spells it.
#[tauri::command]
pub async fn project_add_to_machine(
    fleet: FleetState<'_>,
    machines: Machines<'_>,
    project: String,
    machine_id: String,
    folder: String,
) -> Result<String> {
    let added = desk(&fleet)
        .await?
        .add_to_machine(&project, &machine_id, &folder)
        .await?;
    machines.projections().forget_syncthing(&project);
    Ok(added.folder)
}

/// Points `project` on `machine_id` at `folder`, empty or missing (the others fill it) or a
/// checkout of the same repository (it joins and merges). The old folder stays on disk as it is.
/// Gives the folder as the machine spells it.
#[tauri::command]
pub async fn project_change_folder(
    fleet: FleetState<'_>,
    machines: Machines<'_>,
    project: String,
    machine_id: String,
    folder: String,
) -> Result<String> {
    let changed = desk(&fleet)
        .await?
        .change_folder(&project, &machine_id, &folder)
        .await?;
    machines.projections().forget_syncthing(&project);
    Ok(changed.folder)
}

/// Takes `project` off `machine_id`: the machine stops syncing it and leaves its list, and the
/// folder there stays as it is, or with `delete_folder` is deleted once the node there stopped
/// syncing it; then says what became of it. Refused for the last machine, and while an agent
/// session is open in the project there, so no agent is left working in a folder that no longer
/// syncs.
#[tauri::command]
pub async fn project_remove_from_machine(
    app: AppHandle,
    fleet: FleetState<'_>,
    machines: Machines<'_>,
    mirror: State<'_, Arc<SessionMirror>>,
    project: String,
    machine_id: String,
    delete_folder: Option<bool>,
) -> Result<Option<String>> {
    let id = machines
        .member(&machine_id)
        .ok_or_else(|| DesktopError::BadRequest("That machine is not known.".into()))?;
    let folders: Vec<String> = machines
        .mesh()
        .map(|mesh| beep_fleet::places(&mesh, &project))
        .unwrap_or_default()
        .into_iter()
        .filter(|(machine, _)| *machine == id)
        .map(|(_, folder)| folder)
        .collect();
    let open = direct::has_open_project_session(&machines, id, &folders, &mirror.rows()).await?;
    if open {
        return Err(DesktopError::BadRequest(format!(
            "An agent is working in {project} on {}. Stop it first.",
            machines.name_of(id)
        )));
    }

    let cache = app
        .state::<beep_app::App>()
        .state::<crate::palette_store::PaletteStore>();
    let desk = desk(&fleet).await?;
    let removed = desk
        .remove_from_machine(&project, &machine_id, delete_folder.unwrap_or(false))
        .await?;
    machines.projections().forget_syncthing(&project);
    cache.place_removed(&app.state::<beep_app::App>());
    let read = cache.ticket();
    cache.project_list(&app.state::<beep_app::App>(), read, desk.imported().await);
    Ok(removed)
}

/// The machines on which Syncthing keeps `project`'s folder in step.
#[tauri::command]
pub async fn project_syncthing(app: AppHandle, project: String) -> Result<Vec<SyncthingPlace>> {
    Ok(syncthing_places(&app, &project).await)
}
