//! Handing a window a view to show: what the bar, the tray, a notice or
//! another window asks it to open. When the target belongs to a project whose
//! own window is open, that window takes it; the rest goes to the main window.

use super::window::{DetachedOpen, LABEL, focus_open, open, open_detached};
use crate::store::window_label::Alone;
use beep_app::{
    error::Result,
    fleet::{Fleet, session_mirror::SessionMirror},
    palette_store::PaletteStore,
    targets::{AgentTarget, CenterTarget},
};
use iroh::EndpointId;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow};

/// Report a Problem, in the tray menu and the app's Help menu.
#[cfg(desktop)]
pub(crate) const REPORT: &str = "report-problem";

/// The view each window goes to next, keyed by window label. Each is read once,
/// so a reload does not go back to it.
#[derive(Debug, Default)]
pub(crate) struct Pending(Mutex<HashMap<String, CenterTarget>>);

impl Pending {
    fn put(&self, label: &str, target: CenterTarget) {
        beep_app::store::lock(&self.0).insert(label.to_owned(), target);
    }

    fn take(&self, label: &str) -> Option<CenterTarget> {
        beep_app::store::lock(&self.0).remove(label)
    }

    pub(crate) fn clear(&self, label: &str) {
        beep_app::store::lock(&self.0).remove(label);
    }
}

/// The open project window for `project`, unless it is `except` (the window
/// handing the target away).
fn open_project_label<'a>(
    project: &str,
    except: Option<&str>,
    open: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    if project.is_empty() {
        return None;
    }

    let wanted = Alone::Project {
        project: project.to_owned(),
    }
    .label();

    (except != Some(wanted.as_str()) && open.into_iter().any(|label| label == wanted))
        .then_some(wanted)
}

fn mirror_of<R: Runtime>(app: &AppHandle<R>) -> Option<beep_app::State<Arc<SessionMirror>>> {
    app.try_state::<beep_app::App>()?.try_state()
}

fn mesh_of<R: Runtime>(app: &AppHandle<R>) -> Option<beep_mesh::Mesh> {
    app.try_state::<beep_app::App>()?
        .try_state::<Arc<Fleet>>()?
        .mesh()
}

/// Fills an agent target's `cwd` and `place` from the mirror or the opened
/// sessions list, or from `project`'s checkout on its machine when the session
/// is no longer listed, so a project window recognizes it as its own.
fn enrich_target<R: Runtime>(app: &AppHandle<R>, target: &mut CenterTarget, project: Option<&str>) {
    let CenterTarget::Agent(agent) = target else {
        return;
    };

    let from_mirror = mirror_of(app).and_then(|mirror| {
        let rows = mirror.current();
        rows.session(&agent.machine_id, &agent.id)
            .map(|row| (row.cwd.clone(), row.place.clone()))
    });
    let found = from_mirror.or_else(|| {
        app.try_state::<beep_app::App>()
            .and_then(|backend| backend.try_state::<PaletteStore>())
            .and_then(|store| {
                store.read(|lists| {
                    lists
                        .opened
                        .iter()
                        .find(|row| row.machine_id == agent.machine_id && row.id == agent.id)
                        .map(|row| (row.cwd.clone(), row.place.clone()))
                })
            })
    });

    if let Some((cwd, place)) = found {
        if !cwd.is_empty() {
            agent.cwd = cwd;
        }
        if place.is_some() {
            agent.place = place;
        }
    }

    if agent.cwd.is_empty()
        && let Some(project) = project.filter(|p| !p.is_empty())
        && let Some(folder) = project_folder_on(app, project, &agent.machine_id)
    {
        agent.cwd = folder;
    }
}

fn project_folder_on<R: Runtime>(
    app: &AppHandle<R>,
    project: &str,
    machine_id: &str,
) -> Option<String> {
    if let Ok(machine) = machine_id.parse::<EndpointId>()
        && let Some(mesh) = mesh_of(app)
        && let Some((_, folder)) = beep_fleet::places(&mesh, project)
            .into_iter()
            .find(|(id, _)| *id == machine)
    {
        return Some(folder);
    }

    app.try_state::<beep_app::App>()
        .and_then(|backend| backend.try_state::<PaletteStore>())
        .and_then(|store| {
            store.read(|lists| {
                lists
                    .projects
                    .iter()
                    .flatten()
                    .find(|p| p.project == project && p.machine_id == machine_id)
                    .map(|p| p.folder.clone())
            })
        })
}

/// The project `target` belongs to, when one can be resolved.
fn target_project<R: Runtime>(app: &AppHandle<R>, target: &CenterTarget) -> Option<String> {
    match target {
        CenterTarget::Projects { project, .. } => project.clone().filter(|p| !p.is_empty()),
        CenterTarget::Agent(agent) => agent_project(app, agent),
        _ => None,
    }
}

fn agent_project<R: Runtime>(app: &AppHandle<R>, agent: &AgentTarget) -> Option<String> {
    let main = agent.place.as_ref().map(|place| place.main.as_str());

    if let Ok(machine) = agent.machine_id.parse::<EndpointId>()
        && let Some(mesh) = mesh_of(app)
    {
        return beep_fleet::project_at(&mesh, machine, &agent.cwd)
            .or_else(|| main.and_then(|path| beep_fleet::project_at(&mesh, machine, path)));
    }

    app.try_state::<beep_app::App>()
        .and_then(|backend| backend.try_state::<PaletteStore>())
        .and_then(|store| {
            store.read(|lists| {
                let projects = lists.projects.as_deref()?;
                let places = projects
                    .iter()
                    .map(|p| (p.project.as_str(), p.machine_id.as_str(), p.folder.as_str()));
                beep_fleet::project_holding(&agent.machine_id, &agent.cwd, main, places)
                    .map(str::to_owned)
            })
        })
}

/// Opens `target` in `project`'s detached window when one other than `except`
/// is already open; `false` when none is.
fn open_in_project_window<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    except: Option<&str>,
    project: Option<&str>,
    target: &CenterTarget,
) -> Result<bool> {
    let resolved = project
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .or_else(|| target_project(app, target));
    let Some(project) = resolved else {
        return Ok(false);
    };
    let labels: Vec<String> = app.webview_windows().into_keys().collect();
    let Some(label) = open_project_label(&project, except, labels.iter().map(String::as_str))
    else {
        return Ok(false);
    };

    pending.put(&label, target.clone());
    if !focus_open(app, &label)? {
        pending.clear(&label);
        return Ok(false);
    }
    if let Err(e) = app.emit_to(&label, "center-open", target) {
        log::warn!("telling {label} what to open: {e}");
    }
    Ok(true)
}

fn open_from<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    except: Option<&str>,
    mut target: CenterTarget,
) -> Result<()> {
    enrich_target(app, &mut target, None);
    if open_in_project_window(app, pending, except, None, &target)? {
        return Ok(());
    }

    pending.put(LABEL, target.clone());
    open(app)?;
    // A window still loading reads `Pending` instead, so a lost event only
    // goes to the log.
    if let Err(e) = app.emit_to(LABEL, "center-open", &target) {
        log::warn!("telling the command center what to open: {e}");
    }

    Ok(())
}

/// Opens `target` in its project's window if one is open, else in the main
/// window. A window still loading reads it with `center_pending`; one already
/// open hears `center-open`.
pub(crate) fn open_on<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    target: CenterTarget,
) -> Result<()> {
    open_from(app, pending, None, target)
}

#[tauri::command]
pub fn center_open(
    window: WebviewWindow,
    pending: State<'_, Pending>,
    target: CenterTarget,
) -> Result<()> {
    open_from(window.app_handle(), &pending, Some(window.label()), target)
}

/// Opens `target` in another window when `project` (or `target`'s resolved
/// project) already has one open; `false` when the caller should open it
/// locally.
#[tauri::command]
pub fn center_open_other(
    window: WebviewWindow,
    pending: State<'_, Pending>,
    project: Option<String>,
    mut target: CenterTarget,
) -> Result<bool> {
    let app = window.app_handle();
    enrich_target(app, &mut target, project.as_deref());
    open_in_project_window(
        app,
        &pending,
        Some(window.label()),
        project.as_deref(),
        &target,
    )
}

/// Opens a project or a chat in a window of its own, or brings up the one
/// it has. With `target`, that window opens directly on `target`. The window
/// keeps its own history, and closing it leaves the rest.
// WebView2 must build the new webview outside the calling window's IPC handler.
#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub fn center_open_window(
    app: AppHandle,
    pending: State<'_, Pending>,
    alone: Alone,
    target: Option<CenterTarget>,
) -> Result<()> {
    let project = match &alone {
        Alone::Project { project } => Some(project.as_str()),
    };
    let target = target.map(|mut target| {
        enrich_target(&app, &mut target, project);
        target
    });

    let outcome = open_detached(
        &app,
        &alone,
        |label| {
            if let Some(target) = &target {
                pending.put(label, target.clone());
            }
        },
        |label| {
            if target.is_some() {
                pending.clear(label);
            }
        },
    )?;

    if let (DetachedOpen::Focused(label), Some(target)) = (outcome, target)
        && let Err(e) = app.emit_to(&label, "center-open", &target)
    {
        log::warn!("telling {label} what to open: {e}");
    }

    Ok(())
}

/// The view the calling window was asked to show, once.
#[tauri::command]
pub fn center_pending(window: WebviewWindow, pending: State<'_, Pending>) -> Option<CenterTarget> {
    pending.take(window.label())
}

/// The voice window's Open Keys: shows Settings, where the keys are, in the command center.
#[tauri::command]
pub fn voice_orb_keys(app: AppHandle, pending: State<'_, Pending>) -> Result<()> {
    open_on(&app, &pending, CenterTarget::Settings)
}

#[cfg(test)]
#[path = "../tests/center_targets.rs"]
mod tests;
