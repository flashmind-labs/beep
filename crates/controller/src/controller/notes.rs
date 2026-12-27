//! The bell: what the machines and the git hosts tell the user becomes a note, and a system
//! notification while no app has read it. The first controller follows the mesh; every window
//! shows and changes the same notes.

use super::inner::{AppController, Inner, LiveCore};
use crate::{
    approvals::PendingQuestion,
    events::AppEvent,
    notes::{
        Asked, Changed, Flag, MACHINE, Marked, Note, NoteKind, NoteTarget, SessionKey, now_ms,
    },
    state::SessionRow,
};
use beep_fleet::alerts::{self, Heard};
use beep_mesh::Key;
use beep_proto::{
    AgentNoticeKey, LabeledGitItems, Notice,
    node::agent::{AnswerOption, OptionKind},
    watched,
};
use iroh::EndpointId;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};
use tokio::{
    select,
    sync::broadcast::error::RecvError,
    time::{Instant, sleep_until},
};

/// How long after a machine connects its notices wait, for the reads of other apps to arrive.
const SETTLE: Duration = Duration::from_secs(5);
/// How long a machine is offline before the bell says so, so a short drop says nothing.
const AWAY: Duration = Duration::from_secs(120);

impl AppController {
    /// The bell's notes, newest first.
    pub fn notes(&self) -> Arc<[Note]> {
        self.inner.notes.list()
    }

    /// Marks notes read, on every app of the mesh.
    pub fn read_notes(&self, ids: &[String]) {
        self.inner.notes_changed(self.inner.notes.read(ids));
    }

    /// Removes notes here; on every other app they are read.
    pub fn dismiss_notes(&self, ids: &[String]) {
        self.inner.notes_changed(self.inner.notes.dismiss(ids));
    }

    /// Tells which session, as `(machine, session)`, this window shows with focus. Its turns
    /// that end need no note.
    pub fn set_on_screen(&self, session: Option<SessionKey>) {
        let changed = self.inner.notes.show(self.inner.window, session);
        self.inner.notes_changed(changed);
    }

    /// Whether review requests and assignments make notes.
    pub fn set_forge_notes(&self, on: bool) {
        self.inner.notes.set_forge(on);
    }

    /// Answers the question of a note as its Allow and Deny do.
    pub fn answer_note(&self, id: &str, allow: bool) {
        let Ok(key) = id.parse::<AgentNoticeKey>() else {
            return;
        };
        let id = id.to_owned();
        let inner = self.inner.clone();

        if inner.offline_preview {
            inner.notes_moved(inner.notes.answered(&id));
            return;
        }

        let Some(core) = inner.live_core() else {
            return;
        };
        self.inner.runtime.spawn(async move {
            let reply = if allow { "allow" } else { "deny" };
            match alerts::answer(&core.machines, &key, reply).await {
                // The agent can have asked its next question by now, which still waits.
                Ok(()) => inner.notes_moved(inner.notes.answered(&id)),
                Err(error) => inner.sink.emit(AppEvent::Error(error.to_string())),
            }
        });
    }
}

impl Inner {
    /// Shares the reads of a change, and has the windows and the file take the new list.
    fn notes_changed(&self, changed: Changed) {
        if !changed.read.is_empty()
            && let Some(core) = self.live_core()
        {
            let read = changed.read;
            self.runtime.spawn(async move {
                if let Err(error) = beep_fleet::mark_read(&core.mesh, &read, now_ms()).await {
                    tracing::warn!("sharing notifications read here: {error}");
                }
            });
        }

        if !changed.any {
            return;
        }

        self.sink.emit(AppEvent::NotesChanged);
        if self.offline_preview {
            return;
        }

        let notes = self.notes.clone();
        self.runtime.spawn_blocking(move || {
            if let Err(error) = notes.save() {
                tracing::warn!("saving the notifications: {error}");
            }
        });
    }

    pub(super) fn notes_moved(&self, any: bool) {
        self.notes_changed(Changed {
            any,
            ..Changed::default()
        });
    }

    /// The question of `session` was answered.
    pub(super) fn settle_question(&self, session: &SessionKey) {
        self.notes_moved(self.notes.settle_questions(session, None));
    }

    /// Drops the questions the listed `rows` no longer ask. A list read just before a question
    /// came leaves it out, so a new note stays unless the list showed its question before.
    pub(super) fn settle_listed(
        &self,
        rows: &[SessionRow],
        questions: &HashMap<SessionKey, PendingQuestion>,
    ) {
        let settled = u64::try_from(SETTLE.as_millis()).unwrap_or(u64::MAX);
        let now = now_ms();
        let shown = self.read_snapshot();
        let any = self.notes.settle(|session, at_ms| {
            !questions.contains_key(session)
                && rows
                    .iter()
                    .any(|row| row.machine_id == session.0 && row.id == session.1)
                && (shown.pending_questions.contains_key(session)
                    || now.saturating_sub(at_ms) > settled)
        });
        drop(shown);
        self.notes_moved(any);
    }

    /// Takes the reads the mesh holds now.
    pub(super) fn take_reads(&self, core: &LiveCore) {
        self.notes_moved(self.notes.shared_reads(beep_fleet::read_marks(&core.mesh)));
    }

    /// Review requests and assignments that began or ended since the last read of the hosts.
    pub(super) fn forge_notes(self: &Arc<Self>, items: &LabeledGitItems) {
        let found = &items.found;
        let marked: Vec<Marked> = found
            .items
            .iter()
            .map(|item| Marked {
                host: item.host.clone(),
                repo: item.repo.clone(),
                number: item.number,
                title: item.title.clone(),
                url: item.url.clone(),
                updated_ms: item
                    .updated_at
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|at| u64::try_from(at.as_millis()).ok())
                    .unwrap_or_default(),
                review_requested: item.review_requested,
                assigned: item.assigned,
            })
            .collect();
        let answered: Vec<String> = found
            .hosts
            .iter()
            .filter(|host| host.error.is_none())
            .map(|host| host.host.clone())
            .collect();

        let Asked { raised, cleared } = self.notes.asked(&marked, &answered);
        let mut ended = false;
        for (flag, url) in cleared {
            let prefix = flag.note_id(&url, "");
            ended |= self.notes.finish(|note| note.id.starts_with(&prefix));
        }
        self.notes_moved(ended);

        for (flag, item) in raised {
            self.add_once(note_of(flag, &item), Instant::now(), |note| {
                note.text.clone()
            });
        }
    }

    /// Keeps `note` unless one with its id is kept, and shows it with the body it gets.
    fn add_once(self: &Arc<Self>, note: Note, settle: Instant, body: impl Fn(&Note) -> String) {
        if let Some(core) = self.live_core() {
            self.take_reads(&core);
        }

        if let Some(note) = self.notes.put_once(note) {
            self.notes_moved(true);
            let body = body(&note);
            self.show_unread(note, body, settle);
        }
    }

    /// Shows `note` now, or at `settle` when no app read it by then.
    fn show_unread(self: &Arc<Self>, note: Note, body: String, settle: Instant) {
        if !note.unread() {
            return;
        }

        let shown = AppEvent::Notify {
            title: note.title.clone(),
            body,
            agent: matches!(note.kind, NoteKind::Asks | NoteKind::Finished),
        };
        if Instant::now() >= settle {
            self.sink.emit(shown);
            return;
        }

        let inner = self.clone();
        self.runtime.spawn(async move {
            sleep_until(settle).await;
            if let Some(core) = inner.live_core() {
                inner.take_reads(&core);
            }
            if inner.notes.still_unread(&note) {
                inner.sink.emit(shown);
            }
        });
    }

    /// A coding agent asked something or finished a turn. A child's finished turn says nothing;
    /// a reviewer is not listed, so its review does.
    fn agent_note(
        self: &Arc<Self>,
        key: &AgentNoticeKey,
        notice: &Notice,
        allow_deny: bool,
        settle: Instant,
    ) {
        let child = self.read_snapshot().sessions.iter().any(|row| {
            row.machine_id == key.machine_id
                && row.id == key.session.as_ref()
                && row.parent_id.is_some()
        });
        if key.question.is_none() && child {
            return;
        }

        let (changed, note) = self.notes.agent_notice(key, notice, allow_deny);
        self.notes_changed(changed);
        if let Some(note) = note {
            self.show_unread(note, notice.body.clone(), settle);
        }
    }

    fn away_notes(&self, core: &LiveCore, away: &mut Away) {
        let temporary = core.mesh.temporaries();
        let online: HashMap<EndpointId, bool> = core
            .mesh
            .machines()
            .into_iter()
            .filter(|status| {
                let id = status.device.id;
                id != core.me && !temporary.contains(&id) && !core.mesh.is_observer(id)
            })
            .map(|status| (status.device.id, status.online))
            .collect();
        let mut any = false;

        for (machine, change) in away.step(&online, Instant::now()) {
            let id = format!("{MACHINE}{machine}");
            match change {
                Moved::Gone(since) => {
                    let name = core.mesh.name_of(machine);
                    let gone_ms = u64::try_from(since.elapsed().as_millis()).unwrap_or_default();
                    let title = format!("{name} went offline");
                    self.notes.put(Note {
                        at_ms: now_ms().saturating_sub(gone_ms),
                        ..Note::new(NoteKind::Offline, id, title, name)
                    });
                    any = true;
                }
                Moved::Back => any |= self.notes.finish(|note| note.id == id),
            }
        }

        self.notes_moved(any);
    }
}

fn note_of(flag: Flag, item: &Marked) -> Note {
    let (kind, title) = match flag {
        Flag::Review => (NoteKind::ReviewRequested, "Review requested"),
        Flag::Assigned => (NoteKind::Assigned, "Assigned"),
    };

    Note {
        text: format!("{}#{}", item.repo, item.number),
        target: Some(NoteTarget::Link(item.url.clone())),
        ..Note::new(
            kind,
            flag.note_id(&item.url, &item.updated_ms.to_string()),
            format!("{title}: {}", item.title),
            item.repo.clone(),
        )
    }
}

/// Follows what the machines tell and what other apps read, until the mesh closes.
pub(super) async fn follow_notes(inner: Arc<Inner>, core: Arc<LiveCore>) {
    // Subscribed before the first read, so no change falls between the two.
    let mut changes = core.mesh.changes();
    let mut updates = core.mesh.updates();
    let (following, mut heard) = alerts::follow(core.machines.clone(), core.mesh.clone());
    tokio::pin!(following);
    let mut settle = Instant::now();
    let mut away = Away::default();
    inner.take_reads(&core);

    loop {
        watched::read_and_update(&mut updates, |_| ());
        inner.away_notes(&core, &mut away);
        let wake = away.wake();

        // Only a machine that came or went, or was away long enough, needs a look again.
        loop {
            select! {
                () = &mut following => return,
                heard = heard.recv() => match heard {
                    Some(Heard::Connected) => settle = Instant::now() + SETTLE,
                    Some(Heard::Notice { key, notice, options }) => {
                        inner.agent_note(&key, &notice, allow_deny(&options), settle);
                    }
                    Some(Heard::Run(news)) => {
                        if let Some(note) = Note::from_run(&news) {
                            inner.add_once(note, settle, |note| {
                                format!("{}: {}", note.source, note.text)
                            });
                        }
                    }
                    None => return,
                },
                change = changes.recv() => match change {
                    Ok(Key::NoticeRead(_)) | Err(RecvError::Lagged(_)) => inner.take_reads(&core),
                    Ok(_) => {}
                    Err(RecvError::Closed) => return,
                },
                changed = updates.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    break;
                }
                () = sleep_until(wake.unwrap_or_else(Instant::now)), if wake.is_some() => break,
            }
        }
    }
}

/// Whether Allow and Deny answer a question with `options`: one allows once, one rejects once
/// and every option is a permission.
fn allow_deny(options: &[AnswerOption]) -> bool {
    let count = |kind: OptionKind| options.iter().filter(|o| o.kind == kind).count();

    count(OptionKind::AllowOnce) == 1
        && count(OptionKind::RejectOnce) == 1
        && options.iter().all(|o| o.kind != OptionKind::Other)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Presence {
    Online,
    /// Offline since, for less than `AWAY`.
    Leaving(Instant),
    /// Offline, and the bell said so or never saw it online.
    Away,
}

#[derive(Debug, PartialEq)]
enum Moved {
    Gone(Instant),
    Back,
}

/// Which machines are offline, and since when. One that is offline from the start is no news.
#[derive(Default)]
struct Away(HashMap<EndpointId, Presence>);

impl Away {
    fn step(
        &mut self,
        online: &HashMap<EndpointId, bool>,
        now: Instant,
    ) -> Vec<(EndpointId, Moved)> {
        let mut moved = Vec::new();
        self.0.retain(|id, _| online.contains_key(id));

        for (&id, &here) in online {
            let before = self.0.get(&id).copied();
            let after = match (before, here) {
                (_, true) => Presence::Online,
                (None | Some(Presence::Away), false) => Presence::Away,
                (Some(Presence::Online), false) => Presence::Leaving(now),
                (Some(Presence::Leaving(since)), false) => {
                    if now.saturating_duration_since(since) >= AWAY {
                        moved.push((id, Moved::Gone(since)));
                        Presence::Away
                    } else {
                        Presence::Leaving(since)
                    }
                }
            };
            // A note from an earlier run is still open the first time a machine is seen.
            if here && matches!(before, None | Some(Presence::Away)) {
                moved.push((id, Moved::Back));
            }
            self.0.insert(id, after);
        }

        moved
    }

    /// When a machine that left becomes news.
    fn wake(&self) -> Option<Instant> {
        self.0
            .values()
            .filter_map(|presence| match presence {
                Presence::Leaving(since) => Some(*since + AWAY),
                Presence::Online | Presence::Away => None,
            })
            .min()
    }
}

#[cfg(test)]
#[path = "../tests/controller_notes.rs"]
mod tests;
