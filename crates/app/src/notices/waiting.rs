//! What waits on the user, for a host's tray or badge: the questions coding agents
//! ask, as Home lists them under Needs you.

use crate::{
    App, HostEvent, WaitingRow,
    agents::overlay::overlaid,
    beep::epoch_ms,
    fleet::{Fleet, session_mirror::SessionMirror, view_signal::ViewSignal},
    notes,
    targets::{AgentTarget, CenterTarget},
};
use beep_proto::{AgentQuestion, MachineSession, SessionId};
use serde::Serialize;
use std::{sync::Arc, time::Duration};
use tokio::{select, time::sleep};

/// The ids of Waiting's items start with this.
pub const ITEM: &str = "wait:";
/// The longest label, in characters, so a menu keeps its width.
const LABEL_MAX: usize = 60;
/// The least time between two reads of the mirror, so a burst of changes makes one.
const GAP: Duration = Duration::from_secs(2);

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NeedsYou {
    Agent {
        machine_id: String,
        machine_name: String,
        agent: String,
        session: SessionId,
        title: Option<String>,
        question: AgentQuestion,
    },
}

/// Tells the host what waits as it changes, for as long as the app runs: it follows the
/// mirror's rows and the signal Home follows, and reads the rows as they stand. Alerts and
/// pushes reach the rows, so nothing asks the machines.
pub async fn follow(app: App) {
    let fleet = app.state::<Arc<Fleet>>().inner().clone();
    let mirror = app.state::<Arc<SessionMirror>>();
    let mut rows = mirror.watch();
    let mut pokes = app.state::<ViewSignal>().follow_home();
    let mut listed: Vec<WaitingRow> = Vec::new();

    loop {
        let sessions = overlaid(&app, &fleet, &mirror.current());
        let waiting = entries(needs_you(sessions.iter()));

        if waiting != listed {
            let gone: Vec<String> = listed
                .into_iter()
                .map(|e| e.id)
                .filter(|id| !waiting.iter().any(|e| &e.id == id))
                .collect();
            listed = waiting;
            app.tell(HostEvent::Waiting(listed.clone()));
            no_longer_waiting(&app, &gone);
        }

        sleep(GAP).await;
        select! {
            changed = rows.changed() => if changed.is_err() { return },
            changed = pokes.changed() => if changed.is_err() { return },
        }
    }
}

/// Every question an agent session waits on, oldest first, counted from
/// its session's last activity.
pub fn needs_you<'a>(sessions: impl Iterator<Item = &'a MachineSession>) -> Vec<NeedsYou> {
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

/// The entries for what Home lists under Needs you, in its order.
fn entries(needs: Vec<NeedsYou>) -> Vec<WaitingRow> {
    needs
        .into_iter()
        .map(|need| match need {
            NeedsYou::Agent {
                machine_id,
                machine_name,
                agent,
                session,
                title,
                question,
            } => WaitingRow {
                id: agent_item(&machine_id, &session, question.id),
                label: shorten(&question.text),
                target: CenterTarget::Agent(AgentTarget::asking(
                    &machine_id,
                    &machine_name,
                    &agent,
                    &session,
                    title.as_deref(),
                )),
            },
        })
        .collect()
}

/// The menu id of `question` of `session` on `machine_id`.
pub(crate) fn agent_item(machine_id: &str, session: &SessionId, question: u32) -> String {
    format!("{ITEM}agent:{machine_id}:{session}:{question}")
}

/// What was listed as waiting and no longer is, by its ids: those questions were
/// answered, here or anywhere.
fn no_longer_waiting(app: &App, gone: &[String]) {
    if gone.is_empty() {
        return;
    }

    notes::finish(app, |note| {
        notes::asked(note).is_some_and(|key| {
            key.question.is_some_and(|question| {
                gone.contains(&agent_item(&key.machine_id, &key.session, question))
            })
        })
    });
}

/// `text` on one line, cut to `LABEL_MAX` characters.
fn shorten(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");

    if line.chars().count() <= LABEL_MAX {
        return line;
    }

    let mut cut: String = line.chars().take(LABEL_MAX - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

#[cfg(test)]
#[path = "../tests/notices_waiting.rs"]
mod tests;
