//! The session rows as this app shows them: the mirror's rows with presence, deletes and moves
//! under way, the user's titles and the starts it holds on top.

use super::starts::Starts;
use crate::fleet::{
    Fleet,
    session_lists::{SessionRow, overlay},
    session_mirror::{Link, Rows, SessionParent, matches_parent, showing},
};
use crate::host::App;
use beep_proto::{AgentStatus, MachineSession};
use iroh::EndpointId;
use std::{collections::HashSet, sync::Arc};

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
