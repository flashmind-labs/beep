//! The session rows as this app shows them: the mirror's rows with presence, deletes and moves
//! under way, the user's titles and the starts it holds on top.

use super::starts::Starts;
use crate::fleet::{
    Fleet,
    agents::{IN_FLIGHT, MACHINE_LIMIT, OutdatedMachine, TimelineTurnRow, hosts, timeline_row},
    asked::{BEFORE_FAMILY, newer_than},
    session_lists::{SessionRow, overlay},
    session_mirror::{Link, Rows, SessionParent, matches_parent, showing},
};
use crate::{State, error::Result, host::App};
use beep_mesh::machine::{listing, sessions};
use beep_proto::{AgentStatus, MachineSession, SessionId, node::agent};
use futures::{StreamExt, stream};
use iroh::EndpointId;
use serde::Serialize;
use std::{collections::HashSet, sync::Arc};
use tokio::time::timeout;

/// `rows` with what this app knows on top: presence, deletes and moves under
/// way, the user's titles and the starts it holds.
pub fn overlaid(app: &App, fleet: &Fleet, rows: &Rows) -> Vec<MachineSession> {
    let mut sessions: Vec<MachineSession> = rows.iter_of(shown(fleet).as_ref()).cloned().collect();
    sessions.retain_mut(|session| overlay(fleet, session));

    sessions.extend(app.state::<Arc<Starts>>().rows());
    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_activity));
    sessions
}

/// `overlaid` with the independent children whose parent is gone, which are
/// chats of their own.
pub fn overlaid_chats(app: &App, fleet: &Fleet, rows: &Rows) -> Vec<MachineSession> {
    let mut sessions = overlaid(app, fleet, rows);
    let children = overlaid_children(fleet, rows);
    let open = |parent: &SessionParent| {
        sessions
            .iter()
            .chain(children.iter().map(|(session, _)| session))
            .any(|session| {
                matches_parent(parent, session) && !matches!(session.status, AgentStatus::Ended {})
            })
    };
    let released: Vec<MachineSession> = children
        .iter()
        .filter(|(session, link)| {
            link.parent(&session.machine_id)
                .is_some_and(|parent| parent.independent && !open(&parent))
        })
        .map(|(session, _)| session.clone())
        .collect();

    sessions.extend(released);
    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_activity));
    sessions
}

/// Every top-level and child session in `rows` as `SessionRow`s.
pub fn overlaid_rows(app: &App, fleet: &Fleet, rows: &Rows) -> Vec<SessionRow> {
    overlaid(app, fleet, rows)
        .into_iter()
        .map(SessionRow::from)
        .chain(
            overlaid_children(fleet, rows)
                .into_iter()
                .map(|(session, link)| SessionRow {
                    parent: link.parent(&session.machine_id),
                    reviewer: link.reviewer,
                    background: link.background(),
                    ..SessionRow::from(session)
                }),
        )
        .collect()
}

/// The child and reviewer sessions in `rows`, under the same overlays as
/// the other rows.
pub(super) fn overlaid_children(fleet: &Fleet, rows: &Rows) -> Vec<(MachineSession, Link)> {
    rows.children_of(shown(fleet).as_ref())
        .map(|(session, link)| (session.clone(), link.clone()))
        .filter_map(|(mut session, link)| overlay(fleet, &mut session).then_some((session, link)))
        .collect()
}

/// The machines whose rows show. Once the mesh is open, a machine that is
/// off shows no sessions: the mirror keeps them for when it is back.
fn shown(fleet: &Fleet) -> Option<HashSet<EndpointId>> {
    fleet
        .mesh()
        .map(|_| showing(&fleet.online(), &fleet.status().connecting(), fleet.id()))
}

/// A member of a family: its row, and what it used.
#[derive(Debug, Serialize)]
pub struct FamilyAgent {
    #[serde(flatten)]
    session: SessionRow,
    tokens: u64,
    turns: u32,
}

/// The sessions under one root, across machines.
#[derive(Debug, Serialize)]
pub struct FamilyPage {
    agents: Vec<FamilyAgent>,
    more: bool,
    needs_update: Vec<OutdatedMachine>,
    turns: Vec<TimelineTurnRow>,
}

/// The sessions under the root `session`, live and finished, on the online
/// agent machines (or the one named).
pub async fn agent_family(
    fleet: State<Arc<Fleet>>,
    machine_id: Option<String>,
    session: SessionId,
) -> Result<FamilyPage> {
    let targets = hosts(&fleet)
        .into_iter()
        .filter(|host| machine_id.as_ref().is_none_or(|id| host.machine_id == *id));

    let (fleet_ref, session) = (&*fleet, &session);
    let asks = targets.map(|host| async move {
        let Some(machine) = fleet_ref.member(&host.machine_id) else {
            return (Vec::new(), Vec::new(), false, None);
        };
        let outdated = OutdatedMachine {
            machine_id: host.machine_id.clone(),
            machine_name: host.machine_name.clone(),
        };
        let supported = machine == fleet_ref.id()
            || newer_than(
                fleet_ref.status().version(machine).as_deref(),
                &BEFORE_FAMILY,
            );
        // One that has not said its version may only be away.
        if !supported && fleet_ref.status().version(machine).is_none() {
            return (Vec::new(), Vec::new(), false, None);
        }
        if !supported {
            return (Vec::new(), Vec::new(), false, Some(outdated));
        }

        let Ok(client) = fleet_ref.client(machine).await else {
            return (Vec::new(), Vec::new(), false, None);
        };
        match timeout(MACHINE_LIMIT, sessions::family(&client, session.clone())).await {
            Ok(Ok((members, more, turns))) => {
                let rows = members
                    .into_iter()
                    .filter_map(|info| family_agent(fleet_ref, machine, info))
                    .collect();
                let turns = turns
                    .into_iter()
                    .map(|turn| timeline_row(&host, turn))
                    .collect();
                (rows, turns, more, None)
            }
            Ok(Err(_)) | Err(_) => (Vec::new(), Vec::new(), false, None),
        }
    });

    let results = stream::iter(asks)
        .buffer_unordered(IN_FLIGHT)
        .collect::<Vec<_>>()
        .await;

    let mut page = FamilyPage {
        agents: Vec::new(),
        more: false,
        needs_update: Vec::new(),
        turns: Vec::new(),
    };
    for (agents, turns, more, outdated) in results {
        page.agents.extend(agents);
        page.turns.extend(turns);
        page.more |= more;
        page.needs_update.extend(outdated);
    }
    page.agents.sort_by(|a, b| {
        let (a, b) = (&a.session, &b.session);
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    page.needs_update
        .sort_by(|a, b| a.machine_name.cmp(&b.machine_name));

    Ok(page)
}

/// `info` of `machine` as a member row; `None` when it is being deleted.
fn family_agent(
    fleet: &Fleet,
    machine: EndpointId,
    info: agent::SessionInfo,
) -> Option<FamilyAgent> {
    let link = Link {
        parent: info.parent.clone(),
        reviewer: info.reviewer,
    };
    let (tokens, turns) = (info.tokens, info.turns);
    let mut session = listing::beep_session(&fleet.host_of(machine), info);

    overlay(fleet, &mut session).then(|| FamilyAgent {
        session: SessionRow {
            parent: link.parent(&session.machine_id),
            background: link.background(),
            ..SessionRow::from(session)
        },
        tokens,
        turns,
    })
}
