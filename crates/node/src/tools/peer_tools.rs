//! `tools/1` as a node answers it for another device of its mesh: the agent
//! tools that act on this machine. The server runs the same calls for a node
//! that has one; between nodes there is no server to ask, and no rules to
//! check, since the mesh's members are the user's own machines.
//!
//! `approved` and `args` are the calling node's word. `Tool::Projects` and `Tool::BeepSettings`
//! write controller state for a paired node on that word, and `commands_off` withholds only
//! this machine's compute.

use super::{
    caller::Caller,
    desktop::answer as answer_projects,
    send::{SendArgs, send_files},
    settings::answer as answer_settings,
    team::answer as answer_team,
};
use crate::{
    agents::{
        machine_list::find_or_id_named,
        reply::{fail, from_result, parse},
    },
    files::transfer::Incoming,
    run::tasks::{self, Table},
};
use anyhow::{Context, Result};
use beep_proto::node::{
    LinkRx, LinkTx,
    process::{Reply as TaskReply, Request as TaskRequest, TaskId},
    sync::{ProjectStatus, State as SyncState},
    tools::{Reply, Request, Tool},
};
use serde::Deserialize;
use std::{fmt::Write, time::Duration};
use tokio::{
    select,
    sync::{Semaphore, broadcast::error::RecvError},
    time::{Instant, sleep_until, timeout},
};

/// How long a peer has to send its call.
const READ_LIMIT: Duration = Duration::from_secs(10);
/// The default time a command runs when the call sets none.
const DEFAULT_RUN_SECS: u64 = 600;

/// Serves one `tools/1` call: its request, then its reply.
pub(crate) async fn serve(mut tx: LinkTx, mut rx: LinkRx, caller: Caller) -> Result<()> {
    let request: Request = timeout(READ_LIMIT, rx.recv())
        .await
        .context("the peer sent no call")??
        .context("the stream closed before its call")?;
    tx.send(&answer(request, caller).await).await?;
    tx.finish().await
}

/// Saves the pi settings another node offers, on the same terms as its keys.
async fn answer_import_pi_settings(caller: &Caller, request: &Request) -> Reply {
    if caller.from.is_none() {
        return fail("Only another node offers pi settings, an agent cannot.");
    }

    match &caller.project_tools {
        Some(projects) => projects.import_pi_settings(request.args.clone()).await,
        None => fail("Only the Beep desktop saves pi settings."),
    }
}

/// Saves the keys another node offers. Only the desktop writes the mesh, and a session of this
/// node never calls this.
async fn answer_import_keys(caller: &Caller, request: &Request) -> Reply {
    if caller.from.is_none() {
        return fail("Only another node offers keys, an agent cannot.");
    }

    match &caller.project_tools {
        Some(projects) => projects.import_keys(request.args.clone()).await,
        None => fail("Only the Beep desktop saves keys."),
    }
}

/// How many of a machine's Codex chats outside Beep a companion is shown.
const OUTSIDE_CHATS: usize = 20;

/// A result for the agent, or why the call did not work.
type Outcome = Result<String, String>;

pub(crate) async fn answer(request: Request, caller: Caller) -> Reply {
    if caller.is_companion() {
        if let Some(reason) = &caller.commands_off {
            return fail(reason);
        }
        if matches!(
            request.tool,
            Tool::ImportKeys
                | Tool::ImportPiSettings
                | Tool::TeamJoin
                | Tool::TeamRoster
                | Tool::TeamInvite
                | Tool::TeamApp
                | Tool::Team
                | Tool::TeamAsk
                | Tool::TeamDeliver
                | Tool::TeamPickup
                | Tool::AgentAdopt
                | Tool::AgentParent
                | Tool::AgentCount
                | Tool::AgentNote
        ) {
            return fail("Companions do not have mesh-admin or team rights.");
        }
        if request.tool == Tool::Projects && !companion_project_action_allowed(&request.args) {
            return fail("Companions do not have mesh-admin or team rights.");
        }
    }

    if request.tool == Tool::HarnessInfo {
        return match &caller.agents {
            Some(agents) => super::harness::answer(agents, &request).await,
            None => fail("This machine has no coding harnesses available."),
        };
    }

    if request.tool == Tool::BeepSettings {
        return answer_settings(caller.project_tools.as_ref(), &request).await;
    }

    if request.tool == Tool::ImportKeys {
        return answer_import_keys(&caller, &request).await;
    }

    if request.tool == Tool::ImportPiSettings {
        return answer_import_pi_settings(&caller, &request).await;
    }

    if request.tool == Tool::Projects {
        return answer_projects(caller.project_tools.as_ref(), &request).await;
    }

    // Only the user's desktops join teams; nodes ask and deliver.
    if request.tool == Tool::TeamJoin {
        let team = caller
            .team
            .as_ref()
            .filter(|_| !matches!(caller.table, Table::Peer(_)));
        return crate::team::join::answer(team, &request).await;
    }

    if matches!(
        request.tool,
        Tool::TeamRoster | Tool::TeamInvite | Tool::TeamApp
    ) {
        return crate::team::apps::answer(
            caller.team.as_ref(),
            caller.mesh.as_ref(),
            caller.desktop_here,
            &request,
        )
        .await;
    }

    if matches!(
        request.tool,
        Tool::Team | Tool::TeamAsk | Tool::TeamDeliver | Tool::TeamPickup
    ) {
        return match (&caller.team, &caller.agents) {
            (Some(team), Some(agents)) => {
                let from = match caller.table {
                    Table::Peer(peer) => Some(peer),
                    Table::Shared => None,
                };
                answer_team(team, agents, from, &request).await
            }
            _ => fail("This machine does not act for a team."),
        };
    }

    if matches!(
        request.tool,
        Tool::StartAgent
            | Tool::StartAgentWorktree
            | Tool::AgentStatus
            | Tool::SendToAgent
            | Tool::AnswerAgent
            | Tool::StopAgent
            | Tool::ListAgents
            | Tool::AgentParent
            | Tool::AgentCount
            | Tool::AgentNote
            | Tool::AgentAdopt
    ) {
        return agent_call(request, &caller).await;
    }

    if request.tool == Tool::Review {
        return review_call(request, &caller).await;
    }
    if request.tool == Tool::ForgeReach {
        return from_result(match &caller.agents {
            Some(agents) => serde_json::to_string(&agents.ci.reach()).map_err(|e| e.to_string()),
            None => Err("This node watches no CI runs.".to_owned()),
        });
    }

    if request.tool == Tool::SendFilesFrom {
        return send_call(&request, &caller).await.unwrap_or_else(fail);
    }

    let args = request.args.as_str();
    from_result(match request.tool {
        Tool::RunOn => match (&caller.commands_off, parse(args)) {
            (Some(off), _) => Err(off.clone()),
            (None, Ok(args)) => run_on(args, caller.table).await,
            (None, Err(e)) => Err(e),
        },
        Tool::JobStatus => job(args, false, caller.table).await,
        Tool::Cancel => job(args, true, caller.table).await,
        Tool::SyncProject => sync_project(args, &caller).await,
        Tool::SendFiles => match &caller.commands_off {
            Some(off) => Err(off.clone()),
            None => receive_files(args, &caller).await,
        },
        other => Err(format!("A node does not serve {other} for another node.")),
    })
}

/// Another machine's agent has this one send files. Reading any path here is
/// compute, as `remote_run` is, so `commands_off` refuses it.
async fn send_call(request: &Request, caller: &Caller) -> Result<Reply, String> {
    if let Some(off) = &caller.commands_off {
        return Err(off.clone());
    }

    let mesh = caller.mesh.as_ref().ok_or("This machine is in no mesh.")?;
    let args: SendArgs = parse(&request.args)?;
    let target = find_or_id_named(mesh, &args.machine)?;
    let transfers = caller.transfers.as_ref();

    send_files(transfers, mesh, &target, request, args, None).await
}

/// An agent tool another device's agent calls on this machine.
async fn agent_call(request: Request, caller: &Caller) -> Reply {
    let Some(agents) = &caller.agents else {
        return fail("Agents are started through the node's own Beep MCP server.");
    };

    if request.tool == Tool::ListAgents {
        if caller.is_companion() && crate::agents::family::peer::asks_outside(&request.args) {
            return from_result(outside_chats(agents).await);
        }

        return crate::agents::family::peer::listed(&agents.sessions, &agents.links, &request.args);
    }

    let Some(peer) = caller.from else {
        return fail("Agents are started through the node's own Beep MCP server.");
    };

    if matches!(request.tool, Tool::StartAgent | Tool::StartAgentWorktree)
        && let Some(reason) = &caller.commands_off
    {
        return fail(reason);
    }

    super::children::answer_peer(agents, peer, request).await
}

fn companion_project_action_allowed(args: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(args) else {
        return false;
    };
    matches!(
        parsed.get("action").and_then(serde_json::Value::as_str),
        Some("hosts" | "create" | "clone" | "found" | "import" | "remove")
    )
}

/// The Codex chats started outside Beep that a companion may message: those Codex's app server
/// has loaded, whether or not a process holds their file.
#[cfg(unix)]
async fn outside_chats(agents: &crate::agents::Agents) -> Outcome {
    use beep_proto::node::agent::Presence;

    let loaded = crate::agents::native_thread::loaded()
        .await
        .map_err(|e| format!("{e:#}"))?;
    let mut chats = Vec::new();

    for id in loaded.into_iter().take(OUTSIDE_CHATS) {
        let found = agents
            .listings
            .external_of("codex", 1, Some(id))
            .await
            .map_err(|e| format!("{e:#}"))?;
        chats.extend(found);
    }

    chats.retain(|chat| chat.taken_over.is_none() && !chat.assistant);

    for chat in &mut chats {
        if chat.presence != Presence::Working {
            chat.presence = Presence::Waiting;
        }
    }

    Ok(serde_json::json!({ "outside": chats }).to_string())
}

/// A Windows node cannot send to one, so it lists none.
#[cfg(not(unix))]
async fn outside_chats(_: &crate::agents::Agents) -> Outcome {
    Ok(serde_json::json!({ "outside": [] }).to_string())
}

async fn review_call(request: Request, caller: &Caller) -> Reply {
    let Some(agents) = &caller.agents else {
        return fail("Reviews run on a machine with coding agents.");
    };
    let Some(peer) = caller.from else {
        return fail("Reviews are started through the node's own Beep MCP server.");
    };

    super::review::answer_peer(agents, peer, caller.commands_off.as_deref(), &request).await
}

#[derive(Deserialize)]
struct RunOn {
    command: Option<String>,
    prompt: Option<String>,
    agent: Option<String>,
    cwd: Option<String>,
    #[serde(default)]
    background: bool,
    timeout_secs: Option<u64>,
}

async fn run_on(args: RunOn, table: Table) -> Outcome {
    // An older node sends `prompt` (and `agent`) to start an agent. That would
    // skip the parent link and every limit `start_agent` keeps, so it is refused.
    if args.prompt.is_some() || args.agent.is_some() {
        return Err("remote_run starts commands only. Start an agent with start_agent.".into());
    }

    let command = match args.command {
        Some(command) if !command.trim().is_empty() => command,
        _ => return Err("Give `command`.".into()),
    };

    let secs = args.timeout_secs.unwrap_or(DEFAULT_RUN_SECS).max(1);
    let limit = Duration::from_secs(secs);

    if args.background {
        return match tasks::start_for(table, command, args.cwd, limit).await {
            TaskReply::Started { id } => Ok(format!(
                "Started it in the background. Job id: {id}. Check it with remote_run_status, \
                 stop it with remote_run_cancel."
            )),
            other => Err(task_error(other)),
        };
    }

    status_text(tasks::run_for(table, command, args.cwd, limit).await)
}

#[derive(Deserialize)]
struct JobArgs {
    id: String,
}

async fn job(args: &str, cancel: bool, table: Table) -> Outcome {
    let JobArgs { id } = parse(args)?;
    let id = id
        .trim()
        .parse()
        .map(TaskId)
        .map_err(|_| format!("{id:?} is not a job id."))?;
    let request = if cancel {
        TaskRequest::Stop { id }
    } else {
        TaskRequest::Status { id }
    };
    status_text(tasks::answer(table, request).await)
}

#[derive(Deserialize)]
struct SyncArgs {
    project: String,
}

/// How long `sync_project` waits for the project to settle.
const SYNC_WAIT: Duration = Duration::from_secs(90);

/// The most `sync_project` calls waiting on a project at once, from every
/// peer together.
const MAX_SYNCS: usize = 4;
static SYNC_SLOTS: Semaphore = Semaphore::const_new(MAX_SYNCS);

/// Scans the project here, then waits until it has what the other machines
/// have, and says how it stands.
async fn sync_project(args: &str, caller: &Caller) -> Outcome {
    let SyncArgs { project } = parse(args)?;
    // Capped for node peers only; the server's calls are not theirs to crowd.
    let _slot = if matches!(caller.table, Table::Peer(_)) {
        Some(
            SYNC_SLOTS
                .acquire()
                .await
                .map_err(|_| "sync stopped".to_owned())?,
        )
    } else {
        None
    };
    let Some(transfers) = &caller.transfers else {
        return Err("Sync did not start on this machine, so it syncs no projects.".to_owned());
    };
    let syncs = transfers.syncs();
    // Listening before the scan starts, so no change in between is missed.
    let mut rings = crate::events::system().subscribe();
    let mut projects = syncs.changes();
    let mut status = syncs.rescan(&project).await.map_err(|e| format!("{e:#}"))?;
    let deadline = Instant::now() + SYNC_WAIT;

    while !settled(&status) {
        let woke = select! {
            _ = sleep_until(deadline) => break,
            ring = rings.recv() => match ring {
                Ok(change) => change.topic.name() == "sync",
                // Rings were missed: look again.
                Err(RecvError::Lagged(_)) => true,
                Err(RecvError::Closed) => break,
            },
            () = projects.changed() => true,
        };

        if !woke {
            continue;
        }

        match syncs.status_for(&project) {
            Some(now) => status = now,
            None => return Err(format!("{project} stopped syncing here.")),
        }
    }

    if status.git_only && status.state != SyncState::Idle {
        return Err(sync_line(&status));
    }

    Ok(sync_line(&status))
}

/// Whether a project has nothing left to bring in line.
fn settled(status: &ProjectStatus) -> bool {
    match status.state {
        SyncState::Idle => status.pending == 0 && status.progress.is_none(),
        SyncState::Failed | SyncState::Paused => true,
        _ => false,
    }
}

fn sync_line(status: &ProjectStatus) -> String {
    let mut line = match status.state {
        SyncState::Idle if status.pending == 0 && status.git_only =>
            "Git checkout ready; selected ignored folders are in sync. Other uncommitted edits stay on their machine and require an explicit handoff".to_owned(),
        SyncState::Idle if status.pending == 0 => format!("in sync, {} files", status.files),
        SyncState::Failed => format!(
            "failed: {}",
            status.error.as_deref().unwrap_or("no reason given")
        ),
        SyncState::Paused => "paused by the user".to_owned(),
        _ => match &status.progress {
            Some(progress) => format!(
                "syncing, {} of {} files",
                progress.files_done, progress.files_total
            ),
            None => format!("syncing, {} files pending", status.pending),
        },
    };

    if !status.conflicts.is_empty() {
        // Writing to a string cannot fail.
        let _ = write!(line, "; {} conflict copies", status.conflicts.len());
    }

    line
}

/// Takes the file another node's agent offers: the call's args are the
/// `Incoming` that node built after offering it.
async fn receive_files(args: &str, caller: &Caller) -> Outcome {
    let Some(transfers) = &caller.transfers else {
        return Err(
            "This machine's file transfers did not start, so it takes no files.".to_owned(),
        );
    };
    let incoming: Incoming = parse(args)?;
    let name = incoming.name.clone();
    let received = transfers
        .receive(incoming)
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(format!(
        "{name} landed at {} ({} bytes)",
        received.path.display(),
        received.size
    ))
}

fn status_text(reply: TaskReply) -> Outcome {
    let TaskReply::Status {
        task,
        lines,
        earlier,
    } = reply
    else {
        return Err(task_error(reply));
    };
    let mut text = format!("{}: {}", task.command, task.state);

    if earlier {
        text.push_str("\n(earlier output left out)");
    }

    for line in lines {
        write!(text, "\n{line}").map_err(|e| e.to_string())?;
    }

    Ok(text)
}

fn task_error(reply: TaskReply) -> String {
    match reply {
        TaskReply::Error { message } => message,
        other => format!("This node answered {other:?}"),
    }
}

#[cfg(test)]
#[path = "../tests/link_peer_tools.rs"]
mod tests;
