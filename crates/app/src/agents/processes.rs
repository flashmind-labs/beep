//! Commands left running by a session, stopped on its own machine,
//! and the process of a session started outside Beep, ended to continue it here.

use crate::fleet::Fleet;
use crate::host::{App, State};
use crate::{
    error::{DesktopError, Result},
    fleet::jobs::{FAST_JOB_WAIT, JobKind},
};
use beep_mesh::MeshError;
use beep_proto::node::agent::{SESSIONS_PROTOCOL, SessionsReply, SessionsRequest};
use beep_proto::{RoutineId, SessionId};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{error::Elapsed, timeout};

pub async fn agent_stop_process(
    app: App,
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    session: SessionId,
    pid: u32,
) -> Result<()> {
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("The session's machine is not in the mesh.".into())
    })?;
    let fleet_arc = fleet.inner().clone();
    fleet
        .node_ops()
        .submit(
            Some(app.clone()),
            fleet_arc,
            machine,
            JobKind::StopProcess { session, pid },
            FAST_JOB_WAIT,
        )
        .await
        .map(|_| ())
}

/// Cancels routine `id` of `session` on its machine.
pub async fn agent_cancel_routine(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    session: SessionId,
    id: RoutineId,
) -> Result<()> {
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("The session's machine is not in the mesh.".into())
    })?;
    let client = timeout(Duration::from_secs(3), fleet.client(machine))
        .await
        .map_err(|_| {
            DesktopError::TimedOut(format!(
                "{} did not answer in time.",
                fleet.name_of(machine)
            ))
        })??;
    let reply = client
        .call_within::<_, SessionsReply>(
            Duration::from_secs(5),
            SESSIONS_PROTOCOL,
            &SessionsRequest::CancelRoutine { session, id },
        )
        .await;
    let too_old = || {
        DesktopError::BadRequest(format!(
            "Update beep-node on {} to cancel routines.",
            fleet.name_of(machine)
        ))
    };

    match reply {
        Ok(SessionsReply::RoutineCancelled {}) => Ok(()),
        Ok(SessionsReply::Error { message }) => Err(DesktopError::BadRequest(message)),
        Ok(_) => Err(too_old()),
        // A node from before it closes the stream.
        Err(MeshError::Link(e)) if e.downcast_ref::<Elapsed>().is_none() => Err(too_old()),
        Err(e) => Err(e.into()),
    }
}

/// Ends the process running `agent`'s session `session` outside Beep, which
/// its machine finds itself, so the session continues here.
pub async fn agent_close_external(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Result<()> {
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("The session's machine is not in the mesh.".into())
    })?;
    let client = timeout(Duration::from_secs(3), fleet.client(machine))
        .await
        .map_err(|_| {
            DesktopError::TimedOut(format!(
                "{} did not answer in time.",
                fleet.name_of(machine)
            ))
        })??;
    let reply = client
        .call_within::<_, SessionsReply>(
            Duration::from_secs(5),
            SESSIONS_PROTOCOL,
            &SessionsRequest::CloseExternal { agent, session },
        )
        .await;
    let too_old = || {
        DesktopError::BadRequest(format!(
            "Update beep-node on {} to continue this session here.",
            fleet.name_of(machine)
        ))
    };

    match reply {
        Ok(SessionsReply::ProcessStopped {}) => Ok(()),
        Ok(SessionsReply::Error { message }) => Err(DesktopError::BadRequest(message)),
        Ok(_) => Err(too_old()),
        // A node from before it closes the stream.
        Err(MeshError::Link(e)) if e.downcast_ref::<Elapsed>().is_none() => Err(too_old()),
        Err(e) => Err(e.into()),
    }
}

/// Stops Docker container `id` that session `session` started, keeping it.
/// Docker gives it ten seconds to end before it kills it.
pub async fn agent_stop_container(
    fleet: State<Arc<Fleet>>,
    machine_id: String,
    session: SessionId,
    id: String,
) -> Result<()> {
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("The session's machine is not in the mesh.".into())
    })?;
    let client = timeout(Duration::from_secs(3), fleet.client(machine))
        .await
        .map_err(|_| {
            DesktopError::TimedOut(format!(
                "{} did not answer in time.",
                fleet.name_of(machine)
            ))
        })??;
    let reply = client
        .call_within::<_, SessionsReply>(
            Duration::from_secs(20),
            SESSIONS_PROTOCOL,
            &SessionsRequest::StopContainer { session, id },
        )
        .await;

    match reply {
        Ok(SessionsReply::ProcessStopped {}) => Ok(()),
        Ok(SessionsReply::Error { message }) => Err(DesktopError::BadRequest(message)),
        Ok(_) => Err(DesktopError::BadRequest(format!(
            "Update beep-node on {} to stop containers.",
            fleet.name_of(machine)
        ))),
        Err(e) => Err(e.into()),
    }
}

#[cfg(target_os = "macos")]
#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum NativeTarget {
    Available(bool),
    Pane { socket: String, pane: u32, pid: u32 },
    Herdr { terminal: u32, pid: u32 },
    Busy { busy: bool },
}

#[cfg(target_os = "macos")]
#[derive(serde::Serialize)]
pub struct NativeHistory {
    sessions: Vec<crate::fleet::session_lists::SessionRow>,
    next: Option<beep_proto::node::agent::HistoryCursor>,
}

/// Read local session metadata without creating a project, copying a checkout or enrolling it in sync.
#[cfg(target_os = "macos")]
pub async fn native_history(
    app: App,
    fleet: State<Arc<Fleet>>,
    capabilities: State<crate::host::Capabilities>,
    machine_id: String,
    before: Option<beep_proto::node::agent::HistoryCursor>,
) -> Result<NativeHistory> {
    use crate::fleet::{
        session_lists::{SessionRow, overlay},
        session_mirror::SessionMirror,
    };
    use beep_mesh::machine::listing::{merge_owned, past_session};
    if !capabilities.app_window {
        return Err(DesktopError::BadRequest(
            "Open Beep to view projects".into(),
        ));
    }
    let machine = fleet.machine(&machine_id)?;
    let host = fleet.host_of(machine);
    let client = fleet.client(machine).await?;
    let page = match client
        .call_within::<_, SessionsReply>(
            Duration::from_secs(40),
            SESSIONS_PROTOCOL,
            &SessionsRequest::NativeHistory { before },
        )
        .await?
    {
        SessionsReply::SessionPage { page } => page,
        SessionsReply::Error { message } => return Err(DesktopError::BadRequest(message)),
        _ => {
            return Err(DesktopError::BadRequest(
                "Update the machine to browse native sessions".into(),
            ));
        }
    };
    let mirror = app.state::<Arc<SessionMirror>>().rows();
    let mut history = page
        .sessions
        .into_iter()
        .map(|row| past_session(&host, row))
        .collect::<Vec<_>>();
    mirror.with_presence(machine, &mut history);
    let mut rows = merge_owned(history, mirror.linked());
    rows.retain_mut(|session| !session.assistant && overlay(&fleet, session));
    Ok(NativeHistory {
        sessions: rows.into_iter().map(SessionRow::from).collect(),
        next: page.next,
    })
}

#[cfg(target_os = "macos")]
pub async fn native_controls(
    fleet: State<Arc<Fleet>>,
    capabilities: State<crate::host::Capabilities>,
    machine_id: String,
    agent: String,
    session: SessionId,
) -> Result<Option<beep_proto::node::agent::NativeControls>> {
    if !capabilities.app_window {
        return Ok(None);
    }
    let client = fleet.client(fleet.machine(&machine_id)?).await?;
    match client
        .call_within::<_, SessionsReply>(
            Duration::from_secs(13),
            SESSIONS_PROTOCOL,
            &SessionsRequest::NativeControls { agent, session },
        )
        .await?
    {
        SessionsReply::NativeControls { controls } => Ok(Some(controls)),
        _ => Ok(None),
    }
}

/// Always check on the selected machine, including for a locally hosted chat.
#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
pub async fn native_thread(
    fleet: State<Arc<Fleet>>,
    capabilities: State<crate::host::Capabilities>,
    machine_id: String,
    agent: String,
    session: SessionId,
    prompt: Option<String>,
    choice: Option<beep_proto::node::agent::NativeChoice>,
    terminal: Option<(u32, u32)>,
) -> Result<NativeTarget> {
    if !capabilities.app_window {
        return Ok(NativeTarget::Available(false));
    }
    let client = fleet.client(fleet.machine(&machine_id)?).await?;
    let checking = prompt.is_none();
    let request = match (choice, terminal) {
        (None, Some((terminal, pid))) => SessionsRequest::NativeTerminalTurn {
            agent,
            session,
            terminal,
            pid,
            prompt: prompt.ok_or_else(|| DesktopError::BadRequest("Enter a message".into()))?,
        },
        (Some(choice), None) if agent == "codex" => SessionsRequest::NativeTurn {
            session,
            prompt: prompt.ok_or_else(|| DesktopError::BadRequest("Enter a message".into()))?,
            choice,
        },
        (Some(_), _) => {
            return Err(DesktopError::BadRequest(
                "Use the native model picker".into(),
            ));
        }
        (None, None) => SessionsRequest::NativeThread {
            agent,
            session,
            prompt,
        },
    };
    let reply = client
        .call_within::<_, SessionsReply>(
            Duration::from_secs(if terminal.is_some() { 90 } else { 13 }),
            SESSIONS_PROTOCOL,
            &request,
        )
        .await;
    match reply {
        Ok(SessionsReply::NativeThread { available }) => Ok(NativeTarget::Available(available)),
        Ok(SessionsReply::NativeHerdr { terminal, pid }) if checking => {
            Ok(NativeTarget::Herdr { terminal, pid })
        }
        Ok(SessionsReply::NativeBusy {}) if checking => Ok(NativeTarget::Busy { busy: true }),
        Ok(SessionsReply::NativePane { socket, pane, pid }) if checking => {
            Ok(NativeTarget::Pane { socket, pane, pid })
        }
        Ok(SessionsReply::Error { message }) => Err(DesktopError::BadRequest(message)),
        Ok(_) => Ok(NativeTarget::Available(false)),
        Err(e) if checking => Err(DesktopError::BadRequest(format!(
            "Could not check native sessions. {e}"
        ))),
        Err(_) => Err(DesktopError::BadRequest(
            "The connection dropped. Check the original thread before sending again.".into(),
        )),
    }
}
