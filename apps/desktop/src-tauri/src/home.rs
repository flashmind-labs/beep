//! Home: machines, what runs, what needs the user and projects, gathered
//! from the mesh in one go. Entry point: `center_home`; `section` and
//! `is_unsupported` read any list.

use crate::markdown::inline_html;
use crate::store::view_cache::{View, ViewCache, cache_view};
use crate::{
    agents::{
        overlay::overlaid,
        sessions::{MoveView, agent_sessions, moves as list_moves},
    },
    beep::epoch_ms,
    error::{DesktopError, Result},
    fleet::{
        Fleet, projects::FleetState, session_lists::SessionRow, session_mirror::SessionMirror,
    },
};
use beep_app::home::{is_unsupported, mesh_imports, section};
use beep_proto::node::agent::LineChanges;
use beep_proto::{
    AgentNoticeKey, AgentQuestion, AgentStatus, ApiError, ImportedProject, Machine, MachineApp,
    MachineDetails, MachineDisk, MachineEnv, MachineGpu, MachineSession, MachineStats,
};
use beep_proto::{SessionId, watched};
use iroh::EndpointId;
use serde::Serialize;
use std::{cmp::Reverse, collections::HashMap, sync::Arc, time::Duration};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tokio::{join, time::timeout};

/// How long Home waits for the first machine's rows when it has none.
const WAIT: Duration = Duration::from_millis(1500);

/// Answers a question an agent session asks. Its notice is answered too, as
/// is one the session no longer asks, and the tray looks again.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn center_answer_agent(
    window: WebviewWindow,
    fleet: State<'_, Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
    question: u32,
    reply: String,
) -> Result<()> {
    let key = AgentNoticeKey {
        machine_id,
        agent,
        session,
        question: Some(question),
        machine_name: String::new(),
    };

    crate::agents::outbox::answer(
        &window.state::<beep_app::App>(),
        &fleet,
        window.label(),
        &key,
        reply,
    )
    .await
}

/// Answers the question ask note `id` is about, as Allow and Deny on its
/// macOS notification do. One answered elsewhere counts as answered.
#[tauri::command]
pub async fn notes_answer(app: AppHandle, id: String, allow: bool) -> Result<()> {
    let key: AgentNoticeKey = id
        .parse()
        .map_err(|_| DesktopError::BadRequest("not a question".into()))?;
    match crate::notices::answer_agent(&app, key.clone(), allow).await {
        Ok(()) | Err(DesktopError::Api(ApiError::Conflict { .. } | ApiError::NotFound {})) => {
            crate::notes::answered(&app.state::<beep_app::App>(), &key);
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// What Home shows. A section is `None` when it cannot be listed.
#[derive(Debug, Serialize)]
pub struct HomeView {
    machines: Option<Vec<MachineCard>>,
    running: Option<Vec<RunningRow>>,
    needs_you: Vec<NeedsYou>,
    /// The projects imported onto the user's machines.
    projects: Option<Vec<ImportedProject>>,
}

/// A machine with what it reported and what runs on it.
#[derive(Debug, Serialize)]
struct MachineCard {
    can_host: bool,
    companion: bool,
    id: String,
    name: String,
    online: bool,
    /// Not on yet, and the mesh is still trying to reach it after it opened
    /// or the link went.
    connecting: bool,
    /// In milliseconds since the Unix epoch.
    seen_at: u64,
    version: String,
    env: Option<MachineEnv>,
    apps: Vec<MachineApp>,
    gpus: Vec<MachineGpu>,
    capabilities: Vec<&'static str>,
    /// Agent sessions on it that have not ended.
    agents: u32,
    /// Its live resources; `None` while offline, before its first sample,
    /// or from a node from before them.
    stats: Option<CardStats>,
}

/// What a machine last said it has free.
#[derive(Debug, Serialize)]
struct CardStats {
    /// In milliseconds since the Unix epoch.
    sampled_at: u64,
    /// The workspace's volume first, then home's when it is another.
    disks: Vec<MachineDisk>,
    memory_used_mb: u64,
    memory_total_mb: u64,
    load: Option<f64>,
}

impl From<MachineStats> for CardStats {
    fn from(stats: MachineStats) -> Self {
        Self {
            sampled_at: epoch_ms(stats.sampled_at),
            disks: stats.disks,
            memory_used_mb: stats.memory_used_mb,
            memory_total_mb: stats.memory_total_mb,
            load: stats.load,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RunningRow {
    Agent {
        machine_id: String,
        machine_name: String,
        id: SessionId,
        agent: String,
        title: Option<String>,
        cwd: String,
        status: &'static str,
        doing: Option<String>,
        /// The first line of its last reply, shown while it is idle, as inline HTML.
        reply_html: Option<String>,
        /// The lines changed in its checkout when its last turn ended.
        changes: Option<LineChanges>,
        started_at: u64,
        last_activity: u64,
        external: bool,
        /// Its subagents that still run.
        subagents: u32,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum NeedsYou {
    Agent {
        machine_id: String,
        machine_name: String,
        agent: String,
        session: SessionId,
        title: Option<String>,
        question: AgentQuestion,
    },
}

/// What Home is made of, as the mesh answered.
struct HomeParts {
    machines: Result<Vec<Machine>>,
    details: Result<Vec<MachineDetails>>,
    stats: Result<Vec<MachineStats>>,
    sessions: Result<Vec<MachineSession>>,
    projects: Result<Vec<ImportedProject>>,
}

/// Home, from the mesh. The agent sessions wait only as long as `WAIT`, and not at all with rows kept.
#[tauri::command]
pub async fn center_home(app: AppHandle) -> Result<HomeView> {
    let fleet = app.state::<Arc<Fleet>>();
    let cache = app.state::<Arc<ViewCache>>();
    let session: FleetState<'_> = app.state();

    if fleet.mesh().is_none()
        && let Err(e) = fleet.ready().await
    {
        log::debug!("Home without the mesh: {e}");
    }

    let mirror = app.state::<Arc<SessionMirror>>();
    let mut rows = mirror.watch();
    mirror.list_now();
    let (_, projects) = join!(
        timeout(WAIT, watched::wait_for(&mut rows, |rows| !rows.is_empty())),
        mesh_imports(&fleet, &session),
    );
    let rows = watched::read(&rows, Arc::clone);
    let sessions = Ok(overlaid(&app.state::<beep_app::App>(), &fleet, &rows));
    let status = fleet.status();
    let mut view = home_view(HomeParts {
        machines: Ok(status.machines()),
        details: Ok(status.details()),
        stats: Ok(status.stats()),
        sessions,
        projects: Ok(projects),
    })?;

    let connecting = status.connecting();

    for card in view.machines.iter_mut().flatten() {
        let id = card.id.parse::<EndpointId>().ok();
        card.connecting = id.is_some_and(|id| connecting.contains(&id));
        card.can_host = id.is_none_or(|id| !fleet.mesh().is_some_and(|mesh| mesh.is_observer(id)));
        card.companion =
            id.is_some_and(|id| fleet.mesh().is_some_and(|mesh| mesh.is_companion(id)));
    }

    cache_view(&cache, View::Home, &view);
    Ok(view)
}

pub(crate) async fn sessions(app: &AppHandle) -> Result<Vec<SessionRow>> {
    let backend = app.state::<beep_app::App>();
    agent_sessions(backend.inner().clone(), backend.state()).await
}

pub(crate) async fn moves(app: &AppHandle) -> Result<Vec<MoveView>> {
    list_moves(app.state::<beep_app::App>().state()).await
}

/// Home from the mesh's answers. A failed machine list that is not a plain
/// "not here" means the link itself is down, so the whole Home is stale and
/// the caller keeps what it showed.
fn home_view(parts: HomeParts) -> Result<HomeView> {
    let machines = match parts.machines {
        Err(e) if !is_unsupported(&e) => return Err(e),
        other => other,
    };
    let sessions = section("agent sessions", parts.sessions);
    let live: Vec<&MachineSession> = sessions
        .iter()
        .flatten()
        .filter(|s| !matches!(s.status, AgentStatus::Ended {}))
        .collect();
    let running = sessions
        .as_ref()
        .map(|_| live.iter().map(|s| RunningRow::from(*s)).collect());
    Ok(HomeView {
        machines: section("machines", machines).map(|machines| {
            let details = section("machine details", parts.details).unwrap_or_default();
            let stats = section("machine stats", parts.stats).unwrap_or_default();
            machine_cards(machines, details, stats, &live)
        }),
        running,
        needs_you: needs_you(sessions.iter().flatten()),
        projects: section("projects", parts.projects),
    })
}

/// Online machines first, then the busiest, then by name.
fn machine_cards(
    machines: Vec<Machine>,
    details: Vec<MachineDetails>,
    stats: Vec<MachineStats>,
    live: &[&MachineSession],
) -> Vec<MachineCard> {
    let mut agents: HashMap<&str, u32> = HashMap::new();

    for session in live {
        *agents.entry(session.machine_id.as_str()).or_default() += 1;
    }

    let mut details: HashMap<String, MachineDetails> =
        details.into_iter().map(|d| (d.id.clone(), d)).collect();
    let mut stats: HashMap<String, MachineStats> =
        stats.into_iter().map(|s| (s.id.clone(), s)).collect();
    let mut cards: Vec<MachineCard> = machines
        .into_iter()
        .map(|machine| {
            let detail = details.remove(&machine.id);
            MachineCard {
                can_host: true,
                companion: false,
                stats: stats.remove(&machine.id).map(CardStats::from),
                agents: agents.get(machine.id.as_str()).copied().unwrap_or(0),
                seen_at: epoch_ms(machine.seen_at),
                apps: detail.as_ref().map(|d| d.apps.clone()).unwrap_or_default(),
                gpus: detail.as_ref().map(|d| d.gpus.clone()).unwrap_or_default(),
                capabilities: detail
                    .iter()
                    .flat_map(|d| &d.capabilities)
                    .map(|c| <&'static str>::from(*c))
                    .collect(),
                id: machine.id,
                name: machine.name,
                online: machine.online,
                connecting: false,
                version: machine.version,
                env: machine.env,
            }
        })
        .collect();
    cards.sort_by(|a, b| {
        (Reverse(a.online), Reverse(a.agents), &a.name).cmp(&(
            Reverse(b.online),
            Reverse(b.agents),
            &b.name,
        ))
    });
    cards
}

impl From<&MachineSession> for RunningRow {
    fn from(session: &MachineSession) -> Self {
        Self::Agent {
            machine_id: session.machine_id.clone(),
            machine_name: session.machine_name.clone(),
            id: session.id.clone(),
            agent: session.agent.clone(),
            title: session.title.clone(),
            cwd: session.cwd.clone(),
            status: session.status.into(),
            doing: session.doing.clone(),
            reply_html: session.reply.as_deref().map(inline_html),
            changes: session.changes,
            started_at: epoch_ms(session.started_at),
            last_activity: epoch_ms(session.last_activity),
            external: session.external,
            subagents: session.subagents,
        }
    }
}

/// Every question an agent session waits on, oldest first, counted from
/// its session's last activity.
pub(crate) fn needs_you<'a>(sessions: impl Iterator<Item = &'a MachineSession>) -> Vec<NeedsYou> {
    let mut waiting: Vec<(u64, NeedsYou)> = sessions
        .filter_map(|session| {
            let question = session.question.as_ref()?;
            Some((
                epoch_ms(session.last_activity),
                NeedsYou::Agent {
                    machine_id: session.machine_id.clone(),
                    machine_name: session.machine_name.clone(),
                    agent: session.agent.clone(),
                    session: session.id.clone(),
                    title: session.title.clone(),
                    question: question.clone(),
                },
            ))
        })
        .collect();
    waiting.sort_by_key(|(since, _)| *since);
    waiting.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
#[path = "tests/home.rs"]
mod tests;
