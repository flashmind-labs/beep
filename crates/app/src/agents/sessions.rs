//! Coding-agent sessions on the user's machines, for the bar's and the
//! window's agent views: which machines can run one, starting one and
//! reading one in full. `steer` steers it, `media` reads its files.

use crate::host::{App, State, View};
use crate::{
    agents::{
        kept_folder::PastedImage,
        kept_transcripts::{AgentsShown, KeptTranscripts, SessionKey},
        opened::{self, Opened, Row, Taken},
        overlay::{overlaid, overlaid_rows},
        starts::{Start, Started, Starts, start_request},
        steering::DevicePick,
    },
    error::{DesktopError, Result},
    fleet::{
        Fleet, agents as direct,
        asked::{BEFORE_SET_DEVICE, ORDER_LIMIT, READ_LIMIT, SMALL_LIMIT, newer_than},
        jobs::{FAST_JOB_WAIT, JobKind},
        projects::desk,
        session_lists::{SessionLists, SessionRow},
        session_mirror::{SessionMirror, StartId},
        work_copy,
    },
    markdown,
    projects::known,
};
use beep_fleet::Session;
use beep_mesh::machine::sessions::{self, NodeWork};
use beep_node::tags::own_words;
use beep_proto::SessionId;
use beep_proto::node::mesh_state::SessionMove;
use beep_proto::{
    AgentEntry, AgentEntryKind, AgentMode, AgentModels, AgentPlanStep, AgentSessionModes,
    AgentSessionUsage, AgentSessionView, AgentTask, AgentToolCall, ApiError, Fold, GetAgentSession,
    GetAgentSessionModes, GetAgentSessionTasks, ListAgentModels, ModelId, ResumeAgentSession,
    node::agent::{CheckoutPlan, Effort, StopReason},
};
use iroh::EndpointId;
use serde::Serialize;
use std::{str::FromStr, sync::Arc, time::Instant};
use tokio::sync::broadcast;

#[derive(Debug, Serialize)]
pub(crate) struct EntryRow {
    kind: &'static str,
    text: String,
    /// What the agent said or thought, as the chat shows Beep's replies:
    /// its Markdown as cleaned HTML. On a user entry, the user's own words
    /// as Markdown with raw HTML left as text. On a subagent tool entry
    /// whose summary expands inline, that result as cleaned Markdown HTML.
    /// Not on other tools or plans.
    #[serde(skip_serializing_if = "Option::is_none")]
    html: Option<String>,
    /// Cleaned Markdown for child parts of a user entry, in source order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    child_html: Vec<String>,
    /// How long a thought took, in milliseconds, once it ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool: Option<AgentToolCall>,
    /// What a `folded` row stands for; none on the blank rows under it.
    #[serde(skip_serializing_if = "Option::is_none")]
    fold: Option<Fold>,
    /// Not there on a blank row, which holds only its kind and no text.
    #[serde(skip_serializing_if = "Option::is_none")]
    sent_at: Option<Option<u64>>,
}

impl From<AgentEntry> for EntryRow {
    fn from(entry: AgentEntry) -> Self {
        let child_html = if matches!(entry.kind, AgentEntryKind::User {}) {
            super::child_reply::replies(&entry.text)
        } else {
            Vec::new()
        };
        // The bar draws the pictures of image lines after the text.
        let (html, ms) = match entry.kind {
            AgentEntryKind::Agent {} => (
                Some(markdown::to_html(&without_image_lines(&entry.text))),
                None,
            ),
            AgentEntryKind::Thought { ms } => (Some(markdown::to_html(&entry.text)), ms),
            AgentEntryKind::User {} => (
                Some(markdown::user_html(&without_image_lines(&own_words(
                    &entry.text,
                )))),
                None,
            ),
            AgentEntryKind::Tool {} => (
                subagent_result(&entry.text).map(|result| markdown::to_html(&result)),
                None,
            ),
            _ => (None, None),
        };
        let blank = matches!(entry.kind, AgentEntryKind::Folded {}) && entry.fold.is_none();
        Self {
            kind: entry.kind.into(),
            text: entry.text,
            html,
            child_html,
            ms,
            tool: entry.tool,
            fold: entry.fold,
            sent_at: (!blank).then_some(entry.sent_at),
        }
    }
}

/// `text` without its `[image: name]` lines.
fn without_image_lines(text: &str) -> String {
    text.lines()
        .filter(|line| {
            let line = line.trim();
            !(line.starts_with("[image: ") && line.ends_with(']'))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The summary text of a subagent tool entry that expands inline (neither a
/// native subagent session nor a linked child), or `None`.
fn subagent_result(text: &str) -> Option<String> {
    let clean = without_image_lines(text);
    let mut lines = clean.split('\n');
    // Match the frontend's `parseTool`: the first line ending in a tool
    // status separates the title from its output.
    lines.find(|line| {
        [" [pending]", " [in_progress]", " [completed]", " [failed]"]
            .iter()
            .any(|status| line.ends_with(status))
    })?;

    let mut lines = lines.peekable();
    let count = lines.next()?.strip_prefix("[steps] ")?;
    if count.is_empty() || !count.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    while lines.peek().is_some_and(|line| {
        [
            "[step pending] ",
            "[step in_progress] ",
            "[step completed] ",
            "[step failed] ",
        ]
        .iter()
        .any(|prefix| line.starts_with(prefix))
    }) {
        lines.next();
    }

    if lines
        .peek()
        .and_then(|line| line.strip_prefix("[agent] "))
        .is_some_and(|name| !name.is_empty())
    {
        lines.next();
    }

    // Native and linked child subagents open their own session instead of
    // expanding an inline summary.
    if lines.peek().is_some_and(|line| {
        line.strip_prefix("[session] subagent:")
            .is_some_and(|rest| !rest.is_empty() && !rest.chars().any(char::is_whitespace))
    }) {
        return None;
    }

    if lines.peek().is_some_and(|line| {
        line.strip_prefix("[child] ").is_some_and(|rest| {
            let mut parts = rest.split(' ');
            let first = parts
                .next()
                .is_some_and(|p| !p.is_empty() && !p.chars().any(char::is_whitespace));
            let second = parts
                .next()
                .is_some_and(|p| !p.is_empty() && !p.chars().any(char::is_whitespace));
            let third = match parts.next() {
                None => true,
                Some(p) => !p.is_empty() && !p.chars().any(char::is_whitespace),
            };
            first && second && third && parts.next().is_none()
        })
    }) {
        return None;
    }

    if lines
        .peek()
        .and_then(|line| line.strip_prefix("[model] "))
        .is_some_and(|model| !model.is_empty())
    {
        lines.next();
    }

    let result = lines.collect::<Vec<_>>().join("\n");
    let result = result.trim();
    (!result.is_empty()).then(|| result.to_owned())
}

/// One session in full.
#[derive(Debug, Serialize)]
pub struct SessionPage {
    model: Option<String>,
    session: SessionRow,
    plan: Vec<AgentPlanStep>,
    error: Option<String>,
    queued: u32,
    queued_messages: Vec<String>,
    turns: u32,
    /// Why its last turn ended; none before the first.
    last_stop: Option<StopReason>,
    entries: Vec<EntryRow>,
    earlier: u32,
    usage: Option<AgentSessionUsage>,
}

impl From<AgentSessionView> for SessionPage {
    fn from(view: AgentSessionView) -> Self {
        Self {
            model: view.model,
            session: SessionRow::from(view.session),
            plan: view.plan,
            error: view.error,
            queued: view.queued,
            queued_messages: view.queued_messages,
            turns: view.turns,
            last_stop: view.last_stop,
            entries: view.entries.into_iter().map(EntryRow::from).collect(),
            earlier: view.earlier,
            usage: view.usage,
        }
    }
}

pub async fn agent_sessions(app: App, fleet: State<Arc<Fleet>>) -> Result<Vec<SessionRow>> {
    let rows = app
        .state::<Arc<SessionMirror>>()
        .rows_of_launch(&fleet)
        .await;
    Ok(overlaid_rows(&app, &fleet, &rows))
}

/// Normalizes a machine name to the lowercase hyphenated form agents use in
/// `<session>@<machine>` ids.
pub(crate) fn machine_slug(name: &str) -> String {
    let stripped: String = name
        .to_lowercase()
        .chars()
        .filter(|&c| c != '\'' && c != '\u{2019}')
        .collect();
    stripped
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Whether `machine` matches a machine with `id` and `name`.
pub(crate) fn machine_matches(wanted: &str, id: &str, name: &str) -> bool {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return true;
    }
    id == wanted || (!name.is_empty() && machine_slug(name) == machine_slug(wanted))
}

/// Finds a session by id (and optional machine name or id) so chat links can
/// open sessions that are not in the active sidebar list. Checks the session
/// mirror, the desktop search index copies, and then online machines.
pub async fn agent_session_find(
    app: App,
    fleet: State<Arc<Fleet>>,
    session: SessionId,
    machine: Option<String>,
    prefer_machine_id: Option<String>,
) -> Result<Option<SessionRow>> {
    if session.as_ref().trim().is_empty() {
        return Ok(None);
    }

    let wanted_machine = machine.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let prefer_id = prefer_machine_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let prefer_ep = prefer_id.and_then(|id| EndpointId::from_str(id).ok());

    // 1. Check the in-memory session mirror (live, recent external, and child sessions).
    let rows = app.state::<Arc<SessionMirror>>().current();
    let best_mirror = overlaid_rows(&app, &fleet, &rows)
        .into_iter()
        .filter(|cand| {
            cand.id == session
                && wanted_machine.is_none_or(|wanted| {
                    machine_matches(wanted, &cand.machine_id, &cand.machine_name)
                })
        })
        .max_by_key(|cand| {
            (
                prefer_id == Some(cand.machine_id.as_str()),
                cand.last_activity,
            )
        });

    if let Some(found) = best_mirror {
        return Ok(Some(found));
    }

    // Resolve optional machine filter to an EndpointId when a mesh is loaded.
    let target_ep = match wanted_machine {
        None => None,
        Some(wanted) => {
            if let Ok(ep) = EndpointId::from_str(wanted) {
                Some(ep)
            } else {
                let matched = fleet.mesh().and_then(|mesh| {
                    mesh.code_hosts().into_iter().find_map(|host| {
                        machine_matches(wanted, &host.device.id.to_string(), &host.device.name)
                            .then_some(host.device.id)
                    })
                });
                let Some(ep) = matched else {
                    return Ok(None);
                };
                Some(ep)
            }
        }
    };

    let titled = |mut found: beep_proto::MachineSession| {
        if let Some(mesh) = fleet.mesh() {
            beep_fleet::session_titles::apply(&mesh, &mut found);
        }
        SessionRow::from(found)
    };

    // 2. Check desktop search index copies (instant, includes archived & offline machines).
    #[cfg(desktop)]
    if let Some((peer, found_id, activity_ms, meta)) =
        crate::palette_store::copies::find_session(&app, &session, target_ep, prefer_ep).await
        && let Some(found) = crate::palette_store::indexed_session(
            peer.to_string(),
            fleet.host_of(peer).name,
            &found_id,
            activity_ms,
            &meta,
        )
    {
        return Ok(Some(titled(found)));
    }

    // 3. Query online nodes directly (covers mobile and newly created unindexed sessions).
    let online = fleet.online();
    let candidates: Vec<EndpointId> = match target_ep {
        Some(ep) => online.into_iter().filter(|&m| m == ep).collect(),
        None => online,
    };

    if candidates.is_empty() {
        return Ok(None);
    }

    // Check the preferred machine first to avoid unnecessary fan-out when local.
    if let Some(pref) = prefer_ep.filter(|p| candidates.contains(p))
        && let Some(found) = direct::find_session(&fleet, pref, &session).await
    {
        return Ok(Some(titled(found)));
    }

    use futures::{StreamExt, stream};
    let rest: Vec<EndpointId> = candidates
        .into_iter()
        .filter(|&m| Some(m) != prefer_ep)
        .collect();
    let mut found_all: Vec<beep_proto::MachineSession> = stream::iter(rest)
        .map(|machine| {
            let (fleet, session) = (fleet.inner().clone(), session.clone());
            async move { direct::find_session(&fleet, machine, &session).await }
        })
        .buffer_unordered(4)
        .filter_map(|res| async move { res })
        .collect()
        .await;
    found_all.sort_by_key(|s| std::cmp::Reverse(s.last_activity));

    Ok(found_all.into_iter().next().map(titled))
}

/// Saves the user's title independently of the agent's generated title.
pub async fn agent_title_save(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
    title: String,
) -> Result<()> {
    let mesh = fleet.ready().await?;
    // `follow_titles` hears the write and tells the windows.
    beep_fleet::session_titles::save(&mesh, &machine_id, &agent, &session, &title).await?;
    Ok(())
}

/// Tells the windows of each title saved here or on another app, with the
/// session and the title it shows (the agent's own once the user's is cleared), so an open
/// session retitles in place.
pub async fn follow_titles(app: App, fleet: Arc<Fleet>) {
    loop {
        let mesh = match fleet.ready().await {
            Ok(mesh) => mesh,
            Err(e) => {
                log::warn!("session titles saved elsewhere are not followed: {e}");
                return;
            }
        };
        // Let go of the mesh when it changes, so a join can close it.
        let mut moves = fleet.mesh_moves();
        let mut changes = mesh.changes();

        loop {
            let key = tokio::select! {
                _ = moves.changed() => break,
                key = changes.recv() => match key {
                    Ok(key) => key,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
            };
            let Some(mut retitled) = beep_fleet::session_titles::changed(&mesh, &key) else {
                continue;
            };

            // A cleared title shows the agent's own, which the mirror's rows hold.
            if retitled.title.is_none() {
                let rows = app.state::<Arc<SessionMirror>>().current();
                retitled.title = rows
                    .iter_of(None)
                    .find(|row| {
                        row.machine_id == retitled.machine_id
                            && row.agent == retitled.agent
                            && row.id == retitled.session
                    })
                    .and_then(|row| row.title.clone());
            }

            let slot = format!("{}:{}", retitled.machine_id, retitled.session);
            if let Err(e) =
                crate::store::on_screen::emit_keyed(&app, "agent-title-changed", slot, retitled)
            {
                log::warn!("could not tell the windows a session title changed: {e}");
            }
        }
    }
}

/// Starts a session; no `machine_id` lets the mesh pick. `model`, from
/// `agent_models`, picks the agent's model, `effort` how hard it thinks and
/// `checkout` the new branch or worktree it starts on. `images` go with the
/// prompt. `assistant` starts the home assistant.
// The arguments are the fields of the window's `invoke` call.
#[allow(clippy::too_many_arguments)]
pub async fn agent_start(
    fleet: State<Arc<Fleet>>,
    machine_id: Option<String>,
    agent: Option<String>,
    cwd: Option<String>,
    prompt: String,
    model: Option<String>,
    effort: Option<Effort>,
    fast: Option<bool>,
    checkout: Option<CheckoutPlan>,
    images: Option<Vec<PastedImage>>,
    assistant: Option<bool>,
    account: Option<String>,
) -> Result<Started> {
    let (request, images) = start_request(
        &fleet,
        machine_id,
        agent,
        cwd,
        prompt,
        model,
        effort,
        fast,
        checkout,
        &images.unwrap_or_default(),
        assistant,
        account,
        None,
    )?;
    let started = direct::start(&fleet, request, images).await?;
    Ok(Started {
        session: started.session.into(),
        why: started.why,
    })
}

/// The models `agent` can run on `machine_id`; failures retain their context
/// for the picker and the local log.
pub async fn agent_models(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
) -> Result<Option<AgentModels>> {
    let request = ListAgentModels {
        machine_id: machine_id.clone(),
        agent: agent.clone(),
    };
    let machine = fleet.machine(&machine_id)?;
    let fleet_arc = fleet.inner().clone();
    let key = (machine, agent.clone());
    let fetched = fleet
        .projections()
        .models
        .read(
            key,
            PartialEq::eq,
            || {},
            move || async move { direct::models(&fleet_arc, machine, &request).await },
        )
        .await;

    match fetched {
        Ok(list) => Ok(Some(list)),
        Err(e) => {
            log::warn!("model lookup failed: machine={machine_id} harness={agent}: {e:#}");
            Err(e)
        }
    }
}

/// Resumes a session that ran outside Beep, as a project lists it; it then
/// runs as one Beep started.
pub async fn agent_resume(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
    prompt: Option<String>,
    model: Option<ModelId>,
) -> Result<Started> {
    let request = ResumeAgentSession {
        machine_id,
        agent,
        session,
        prompt,
        model,
    };
    let machine = fleet.machine(&request.machine_id)?;
    resume_session(&fleet, machine, request).await
}

/// Resumes the session `request` names on `machine`, which answers with the
/// session that goes on from it.
pub(crate) async fn resume_session(
    fleet: &Fleet,
    machine: EndpointId,
    request: ResumeAgentSession,
) -> Result<Started> {
    let session = request.session.clone();
    let resume = direct::resume(fleet, machine, request);
    let started = fleet
        .asked(
            machine,
            &session,
            "resuming the session",
            ORDER_LIMIT,
            resume,
        )
        .await?;

    Ok(Started {
        session: started.session.into(),
        why: started.why,
    })
}

/// Whether this Mac can ask the machine to delete sessions: it is in the mesh.
pub fn agent_deletable(fleet: State<Arc<Fleet>>, machine_id: String) -> bool {
    fleet.member(&machine_id).is_some()
}

/// Deletes an ended session's conversation from the machine for good. Only a
/// machine in the mesh can: the node does it, and refuses one that still
/// runs, so the page offers Close first.
pub async fn agent_delete(
    app: App,
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Result<()> {
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("Only a machine in the mesh can delete sessions.".into())
    })?;
    let fleet_arc = fleet.inner().clone();
    fleet
        .node_ops()
        .submit(
            Some(app.clone()),
            fleet_arc,
            machine,
            JobKind::DeleteSession {
                agent,
                session: session.clone(),
            },
            FAST_JOB_WAIT,
        )
        .await?;

    app.state::<Arc<SessionMirror>>()
        .deleted(&machine_id, &session);
    fleet.projections().forget_session(machine, &session);
    app.state::<SessionLists>().forget(machine, session);

    Ok(())
}

/// Why a session could not be read, which the session view tells apart:
/// `{ kind: "lost" }`, `{ kind: "gone" }`, `{ kind: "moved" }` or
/// `{ kind: "failed", message }`.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewError {
    /// The machine could not be reached or the link dropped: read again.
    Lost,
    /// The machine has no such session.
    Gone,
    /// What stands there now is not what was to be opened.
    Moved,
    /// What the machine or the app said.
    Failed { message: String },
}

impl From<DesktopError> for ViewError {
    fn from(e: DesktopError) -> Self {
        if e.is_transport() {
            Self::Lost
        } else if matches!(e, DesktopError::Api(ApiError::NotFound {})) {
            Self::Gone
        } else {
            Self::Failed {
                message: e.to_string(),
            }
        }
    }
}

/// One session in full. The calling webview's session view shows it, so
/// its notices stay quiet while the view keeps reading it. `before` reads
/// the `last` entries before that entry, to load older ones.
// The arguments are the fields of the window's `invoke` call.
#[allow(clippy::too_many_arguments)]
pub async fn agent_view(
    app: App,
    window: View,
    fleet: State<Arc<Fleet>>,
    shown: State<AgentsShown>,
    machine_id: String,
    agent: String,
    session: SessionId,
    opened: State<Arc<Opened>>,
    last: u32,
    before: Option<u64>,
    full: Option<bool>,
) -> Result<SessionPage, ViewError> {
    // A start is read from this device, before its machine has the session.
    if let Ok(start) = session.as_ref().parse::<StartId>() {
        return app
            .state::<Arc<Starts>>()
            .read(|held| held.get(start).map(Start::page))
            .map(SessionPage::from)
            .ok_or(ViewError::Gone);
    }

    shown.read(
        window.label(),
        &machine_id,
        &agent,
        &session,
        Instant::now(),
    );
    crate::notes::agent_viewed(&app, &machine_id, &agent, &session);
    let request = GetAgentSession {
        machine_id,
        agent,
        session,
        last,
        before,
    };
    let machine = fleet.machine(&request.machine_id)?;
    let key = SessionKey {
        machine_id: request.machine_id.clone(),
        agent: request.agent.clone(),
        session: request.session.clone(),
    };
    let unfold = |earlier, entries| opened.page(&key, earlier, entries);
    let unfold: Option<direct::Unfold<'_>> = (!full.unwrap_or(false)).then_some(&unfold);
    let read = direct::session(&fleet, machine, &request, unfold);
    let mut view = fleet
        .asked(
            machine,
            &request.session,
            "reading the session",
            READ_LIMIT,
            read,
        )
        .await?;

    if before.is_none() && !view.session.external {
        let earlier = u64::from(view.earlier);
        super::outbox::settled(
            &app,
            &key,
            &view.queued_messages,
            earlier,
            earlier,
            &view.entries,
            false,
        );
    }

    if let Some(mesh) = fleet.mesh() {
        beep_fleet::session_titles::apply(&mesh, &mut view.session);
    }

    let rows = app.state::<Arc<SessionMirror>>().current();
    rows.apply_children(&mut view.session);
    let mirrored = overlaid(&app, &fleet, &rows)
        .iter()
        .any(|s| s.machine_id == view.session.machine_id && s.id == view.session.id);
    app.state::<crate::palette_store::PaletteStore>()
        .found_session(&app, view.session.clone(), mirrored);
    Ok(view.into())
}

/// Older entries of a session, as `agent_view` with `before` reads them.
#[derive(Debug, Serialize)]
pub struct OlderPage {
    entries: Vec<EntryRow>,
    earlier: u32,
    at_start: bool,
}

/// The newest `last` entries of a session, or the entries before `before`.
/// Reads only the transcript, without marking the session as viewed.
// The arguments are the fields of the window's `invoke` call.
#[allow(clippy::too_many_arguments)]
pub async fn agent_older(
    fleet: State<Arc<Fleet>>,
    opened: State<Arc<Opened>>,
    machine_id: String,
    agent: String,
    session: SessionId,
    last: u32,
    before: Option<u64>,
    full: Option<bool>,
) -> Result<OlderPage, ViewError> {
    let request = GetAgentSession {
        machine_id,
        agent,
        session,
        last,
        before,
    };
    let machine = fleet.machine(&request.machine_id)?;
    let key = SessionKey {
        machine_id: request.machine_id.clone(),
        agent: request.agent.clone(),
        session: request.session.clone(),
    };
    let unfold = |earlier, entries| opened.page(&key, earlier, entries);
    let unfold: Option<direct::Unfold<'_>> = (!full.unwrap_or(false)).then_some(&unfold);
    let read = direct::older(&fleet, machine, &request, unfold);
    let (entries, earlier, at_start) = fleet
        .asked(
            machine,
            &request.session,
            "reading older entries",
            READ_LIMIT,
            read,
        )
        .await?;

    Ok(OlderPage {
        entries: entries.into_iter().map(EntryRow::from).collect(),
        earlier,
        at_start,
    })
}

/// The entries behind a fold or a call, to put at `[at, at + entries.len())`.
#[derive(Debug, Serialize)]
pub struct OpenedPage {
    at: u64,
    entries: Vec<EntryRow>,
}

/// Loads what stands behind the row the window shows at `at`: a fold's
/// entries or one call's body, and keeps it opened.
// The arguments are the fields of the window's `invoke` call.
#[allow(clippy::too_many_arguments)]
pub async fn agent_open(
    window: View,
    fleet: State<Arc<Fleet>>,
    opened: State<Arc<Opened>>,
    machine_id: String,
    agent: String,
    session: SessionId,
    at: u64,
    row: Row,
) -> Result<OpenedPage, ViewError> {
    let key = SessionKey {
        machine_id,
        agent,
        session,
    };
    // The body of a call that still runs goes to the window and no further.
    let mut kept = true;
    let mut entries = match opened.held(&key, at, &row) {
        Some(entries) => entries,
        None => {
            let machine = fleet.machine(&key.machine_id)?;
            let entries = opened::read(&fleet, machine, &key.session, at, &row).await?;

            if !row.answered_by(&entries) {
                return Err(ViewError::Moved);
            }

            kept = opened.take(&key, row.fold().cloned(), at, entries.clone());
            entries
        }
    };

    opened.apply(&key, at, &mut entries);
    let rows = beep_mesh::machine::entries_for(entries.clone(), true)
        .into_iter()
        .map(EntryRow::from)
        .collect();

    if kept {
        opened.tell(Taken {
            key,
            window: window.label().to_owned(),
            at,
            entries,
        });
    }

    Ok(OpenedPage { at, entries: rows })
}

/// Drops what was kept of a session and what was opened in it, when it is
/// deleted.
pub async fn transcript_forget(
    kept: State<Arc<KeptTranscripts>>,
    opened: State<Arc<Opened>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Result<()> {
    let key = SessionKey {
        machine_id,
        agent,
        session,
    };
    opened.forget(&key);
    kept.forget(key).await
}

/// The folder on this Mac for a session's folder, to open in an editor; `None`
/// when this Mac does not have it.
pub async fn session_folder_here(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    cwd: String,
) -> Result<Option<String>> {
    let folder = work_copy::folder_here(&fleet, &machine_id, &cwd).await;
    Ok(folder.map(|f| f.to_string_lossy().into_owned()))
}

/// The device a session uses, as its machine keeps it.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeptDevice {
    Kept {
        pick: Option<DevicePick>,
    },
    /// The machine's beep-node is too old to keep one.
    Unsupported,
}

pub async fn agent_device(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Result<KeptDevice> {
    let machine = fleet.machine(&machine_id)?;
    let version = fleet.status().version(machine);

    if !newer_than(version.as_deref(), &BEFORE_SET_DEVICE) {
        return Ok(KeptDevice::Unsupported);
    }

    let read = direct::device(&fleet, machine, &agent, &session);
    let step = "reading the session's device";
    let device = fleet
        .asked(machine, &session, step, SMALL_LIMIT, read)
        .await?;
    let pick = device.map(|used| DevicePick {
        machine: used.machine.to_string(),
        device: used.device.0,
    });
    Ok(KeptDevice::Kept { pick })
}

/// A session's modes for the page.
#[derive(Debug, Serialize)]
pub struct ModesRow {
    current: Option<String>,
    modes: Vec<AgentMode>,
    /// The plan waiting for approval, as cleaned HTML.
    plan: Option<String>,
}

impl From<AgentSessionModes> for ModesRow {
    fn from(modes: AgentSessionModes) -> Self {
        Self {
            current: modes.current,
            modes: modes.modes,
            plan: modes.plan.as_deref().map(markdown::to_html),
        }
    }
}

/// The modes of a Beep session and the plan it waits on approval of; `None`
/// from a machine too old to say.
pub async fn agent_modes(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Result<Option<ModesRow>> {
    let request = GetAgentSessionModes {
        machine_id,
        agent,
        session,
    };
    let machine = fleet.machine(&request.machine_id)?;
    let modes = known(
        fleet
            .asked(
                machine,
                &request.session,
                "reading the session's modes",
                SMALL_LIMIT,
                direct::modes(&fleet, machine, &request),
            )
            .await,
    )?;
    Ok(modes.map(Into::into))
}

/// The commands a Beep session's agent has in the background, oldest
/// first; none from a node too old to say.
pub async fn agent_tasks(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Result<Vec<AgentTask>> {
    let request = GetAgentSessionTasks {
        machine_id,
        agent,
        session,
    };
    let machine = fleet.machine(&request.machine_id)?;
    let tasks = known(
        fleet
            .asked(
                machine,
                &request.session,
                "reading the session's background commands",
                SMALL_LIMIT,
                direct::tasks(&fleet, machine, &request),
            )
            .await,
    )?;
    Ok(tasks.map(|tasks| tasks.tasks).unwrap_or_default())
}

/// Moves a closed conversation to a project folder on its current machine.
pub async fn agent_relocate(
    app: App,
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
    folder: String,
) -> Result<()> {
    let machine = fleet
        .member(&machine_id)
        .ok_or_else(|| DesktopError::BadRequest("The machine must be in the mesh.".into()))?;
    let fleet_arc = fleet.inner().clone();
    fleet
        .node_ops()
        .submit(
            Some(app.clone()),
            fleet_arc,
            machine,
            JobKind::RelocateSession {
                agent,
                session,
                folder,
            },
            FAST_JOB_WAIT,
        )
        .await?;
    // The settled job lists the machine again and has the lists ask it.
    crate::fleet::view_signal::poke_home(&app);
    Ok(())
}

/// A move record as the window shows it.
#[derive(Debug, Serialize, PartialEq)]
pub struct MoveView {
    /// The agent's own id for the session.
    pub session: SessionId,
    pub agent: String,
    /// The machine that ran it, and the one that takes it over.
    pub from: String,
    pub to: String,
    pub project: String,
    /// Milliseconds since the Unix epoch.
    pub at: u64,
}

impl From<SessionMove> for MoveView {
    fn from(record: SessionMove) -> Self {
        Self {
            session: record.id,
            agent: record.agent.to_string(),
            from: record.from.to_string(),
            to: record.to.to_string(),
            project: record.project,
            at: record.at,
        }
    }
}

/// The moves in the mesh: the latest record of each session.
pub async fn moves(fleet: State<Arc<Session>>) -> Result<Vec<MoveView>> {
    Ok(desk(&fleet)
        .await?
        .moves()
        .into_iter()
        .map(Into::into)
        .collect())
}

/// Has the node of the running session `manager` on `manager_machine` make
/// `session`, which runs on `machine`, its child.
pub async fn agent_adopt(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    manager: SessionId,
    machine: String,
    session: SessionId,
) -> Result<()> {
    let host = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("The manager's machine is not in the mesh.".into())
    })?;
    let target = fleet.member(&machine).ok_or_else(|| {
        DesktopError::BadRequest("The session's machine is not in the mesh.".into())
    })?;
    let client = tokio::time::timeout(std::time::Duration::from_secs(3), fleet.client(host))
        .await
        .map_err(|_| {
            DesktopError::TimedOut(format!("{} did not answer in time.", fleet.name_of(host)))
        })??;
    let target = Some(target).filter(|target| *target != host);

    match sessions::adopt_session(&client, &manager, &session, target).await? {
        NodeWork::Done(()) => Ok(()),
        NodeWork::Refused(why) => Err(DesktopError::BadRequest(why)),
    }
}

#[cfg(test)]
#[path = "../tests/agents_sessions.rs"]
mod tests;
