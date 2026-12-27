//! What the bell learns by looking at the mesh: sync conflicts on a machine, a session move that
//! failed, skills whose copies differ, and a temporary machine removed once gone for a day.

use super::{
    inner::{Inner, LiveCore},
    live::follow_topic,
};
use crate::notes::{Note, NoteKind, now_ms};
use beep_fleet::{
    MoveState, alerts,
    temporary::{Leftovers, sweep},
};
use beep_proto::node::{
    agent::{MoveEntry, MovePhase, SessionsReply},
    events::{MOVE_PROGRESS_TOPIC, Value},
    mesh_state::SessionMove,
    skills, sync,
};
use futures::future::join_all;
use iroh::EndpointId;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::{
    select,
    sync::{broadcast::error::RecvError, mpsc},
    time::{Instant, sleep_until},
};

/// Skill conflicts and silent moves are read after a change, at most this often, since each
/// read asks the machines.
const SLOW_GAP: Duration = Duration::from_secs(60);
/// How long a temporary machine's removal waits after it failed.
const RETRY: Duration = Duration::from_secs(60);
/// How old a move may be and still be asked about.
const MOVES_FOR_MS: u64 = 24 * 3600 * 1000;
/// How long after a move started its machine may leave it out of its pushes before the machine
/// is asked.
const LOST_AFTER_MS: u64 = 5 * 60 * 1000;

/// What a machine pushed on one of the followed topics.
type Pushed = (EndpointId, &'static str, Value);

/// When the reads that ask the machines run: soon after a change, but at most once per
/// `SLOW_GAP`.
struct Slow {
    last: Option<Instant>,
    wanted: bool,
}

impl Slow {
    fn due(&self, now: Instant) -> bool {
        self.wanted && self.wake().is_none_or(|wake| wake <= now)
    }

    /// When the read a change asked for is due; `None` when nothing waits, or at once.
    fn wake(&self) -> Option<Instant> {
        self.wanted
            .then(|| self.last.map(|last| last + SLOW_GAP))
            .flatten()
    }

    fn read(&mut self, now: Instant) {
        self.last = Some(now);
        self.wanted = false;
    }
}

/// What a set of conflicts means for its note.
#[derive(Debug, PartialEq)]
enum Settle {
    Same,
    /// One came that was not there before.
    Raise,
    /// Every conflict is gone.
    Settled,
}

/// The conflicts last seen, by note id.
#[derive(Default)]
struct Conflicts(HashMap<String, BTreeSet<String>>);

impl Conflicts {
    /// `now` are the conflicts; `kept` gives the ones the note holds, the first time an id is
    /// seen in this run.
    fn step(
        &mut self,
        id: &str,
        now: &BTreeSet<String>,
        kept: impl FnOnce() -> BTreeSet<String>,
    ) -> Settle {
        let before = self.0.entry(id.to_owned()).or_insert_with(kept);
        let settle = if now.is_empty() {
            if before.is_empty() {
                Settle::Same
            } else {
                Settle::Settled
            }
        } else if now.iter().any(|line| !before.contains(line)) {
            Settle::Raise
        } else {
            Settle::Same
        };
        before.clone_from(now);

        settle
    }
}

/// What a machine pushed of a move to it.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Failed(String),
    Over,
    Going,
    /// The machine pushes no moves: it is from before that.
    Silent,
    /// The machine pushes its moves but not this one, long after it began: it is asked once.
    Lost,
}

fn heard_of(record: &SessionMove, pushed: &HashMap<EndpointId, Vec<MoveEntry>>, now: u64) -> Heard {
    let Some(entries) = pushed.get(&record.to) else {
        return Heard::Silent;
    };
    let Some(entry) = entries
        .iter()
        .find(|entry| entry.session == record.id && entry.at == record.at)
    else {
        return if now.saturating_sub(record.at) > LOST_AFTER_MS {
            Heard::Lost
        } else {
            Heard::Going
        };
    };

    match entry.progress.phase {
        MovePhase::Failed => Heard::Failed(entry.progress.reason.clone().unwrap_or_default()),
        MovePhase::Done | MovePhase::Cancelled => Heard::Over,
        _ => Heard::Going,
    }
}

/// What the machines pushed that the bell takes news from.
#[derive(Default)]
struct Looks {
    conflicts: Conflicts,
    /// The moves already told, or over.
    told: HashSet<String>,
    moves: HashMap<EndpointId, Vec<MoveEntry>>,
}

/// What a push asks of the bell.
#[derive(Debug, PartialEq)]
enum Took {
    Nothing,
    /// A machine's sync, whose conflicts are told at once.
    Synced(Box<sync::Reply>),
    /// The pushed moves changed.
    Moves,
    /// A move of a machine that does not push them changed, so it is read again.
    Read,
}

impl Looks {
    fn hear(&mut self, machine: EndpointId, topic: &str, value: Value) -> Took {
        match (topic, value) {
            ("sync", Value::Sync(reply)) => Took::Synced(reply),
            (MOVE_PROGRESS_TOPIC, Value::Sessions(reply)) => {
                let SessionsReply::Moves { moves } = *reply else {
                    return Took::Nothing;
                };
                self.moves.insert(machine, moves);

                Took::Moves
            }
            // A machine that pushes its moves says what changed itself.
            ("moves", _) if !self.moves.contains_key(&machine) => Took::Read,
            _ => Took::Nothing,
        }
    }
}

impl Inner {
    /// Keeps a note of what the mesh shows, read when another app read it.
    fn record_note(&self, core: &LiveCore, note: Note) {
        self.take_reads(core);
        self.notes.put(note);
        self.notes_moved(true);
    }

    fn settle_note(&self, id: &str) {
        self.notes_moved(self.notes.finish(|note| note.id == id));
    }

    /// The lines the open note `id` holds.
    fn kept_lines(&self, id: &str) -> BTreeSet<String> {
        self.notes
            .get(id)
            .filter(|note| !note.done)
            .map(|note| note.text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }
}

/// Tells the conflicts `machine` pushed of its projects. A machine that says nothing of a
/// project, as an offline one does, leaves its note as it is.
fn synced(
    inner: &Inner,
    core: &LiveCore,
    looks: &mut Looks,
    machine: EndpointId,
    reply: sync::Reply,
) {
    let sync::Reply::Status { projects } = reply else {
        return;
    };

    for project in projects {
        let paths: BTreeSet<String> = project.conflicts.iter().cloned().collect();
        let note = Note::conflict(
            &project.name,
            &machine.to_string(),
            core.mesh.name_of(machine),
            &paths,
        );
        match looks
            .conflicts
            .step(&note.id, &paths, || inner.kept_lines(&note.id))
        {
            Settle::Same => {}
            Settle::Settled => inner.settle_note(&note.id),
            Settle::Raise => inner.record_note(core, note),
        }
    }
}

/// The skills this computer's node found differing across the mesh: one note per name, told
/// again only when the copies change.
async fn skill_conflicts(inner: &Inner, core: &LiveCore, looks: &mut Looks) {
    let asked = match core.machines.client(core.me).await {
        Ok(client) => client
            .call::<_, skills::Reply>(skills::PROTOCOL, &skills::Request::Conflicts {})
            .await
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    let found = match asked {
        Ok(skills::Reply::Conflicts { conflicts }) => conflicts,
        Ok(_) => return,
        Err(error) => {
            tracing::debug!("skill conflicts not read: {error}");
            return;
        }
    };
    let mut notes: HashMap<String, Note> = found
        .iter()
        .map(|conflict| {
            let note = Note::skill_conflict(conflict);
            (note.id.clone(), note)
        })
        .collect();
    // A note still open for a name that no longer differs is settled.
    let open = inner
        .notes
        .list()
        .iter()
        .filter(|note| note.kind == NoteKind::SkillConflict && !note.done)
        .map(|note| note.id.clone())
        .collect::<Vec<_>>();
    let ids: HashSet<String> = notes.keys().cloned().chain(open).collect();

    for id in ids {
        let copies: BTreeSet<String> = found
            .iter()
            .find(|conflict| format!("skill:{}", conflict.name) == id)
            .map(|conflict| conflict.copies.iter().cloned().collect())
            .unwrap_or_default();
        match looks.conflicts.step(&id, &copies, || inner.kept_lines(&id)) {
            Settle::Same => {}
            Settle::Settled => inner.settle_note(&id),
            Settle::Raise => {
                if let Some(note) = notes.remove(&id) {
                    inner.record_note(core, note);
                }
            }
        }
    }
}

/// Tells the moves that failed, from what the target machines pushed. A target from before
/// that is asked, when `ask` allows it.
async fn failed_moves(inner: &Inner, core: &LiveCore, looks: &mut Looks, ask: bool) {
    let now = now_ms();
    let mut silent = Vec::new();
    let tell = |record: &SessionMove, reason: String| {
        let to = core.mesh.name_of(record.to);
        inner.record_note(core, Note::move_failed(record, &to, reason));
    };

    for record in core.desk.moves() {
        let id = format!("move:{}:{}", record.id, record.at);
        if now.saturating_sub(record.at) > MOVES_FOR_MS
            || looks.told.contains(&id)
            || inner.notes.get(&id).is_some()
        {
            continue;
        }

        match heard_of(&record, &looks.moves, now) {
            Heard::Failed(reason) => {
                tell(&record, reason);
                looks.told.insert(id);
            }
            Heard::Over => {
                looks.told.insert(id);
            }
            Heard::Going => {}
            Heard::Silent => silent.push((record, id, false)),
            Heard::Lost => silent.push((record, id, true)),
        }
    }

    if !ask {
        return;
    }

    // Each target is asked at once: a slow one holds up no other.
    let states = join_all(
        silent
            .iter()
            .map(|(record, _, _)| core.desk.move_state(&record.id)),
    )
    .await;

    for ((record, id, lost), state) in silent.into_iter().zip(states) {
        let progress = match state {
            Ok(MoveState::Known(progress)) => progress,
            Ok(MoveState::NeedsUpdate) => {
                looks.told.insert(id);
                continue;
            }
            // A move the machine does not know long after it began has no outcome to tell.
            Ok(MoveState::Unknown) if lost => {
                looks.told.insert(id);
                continue;
            }
            // Not heard of yet, or the target is away: asked again later.
            Ok(MoveState::Unknown) | Err(_) => continue,
        };

        match progress.phase {
            MovePhase::Failed => {
                tell(&record, progress.reason.unwrap_or_default());
                looks.told.insert(id);
            }
            MovePhase::Done | MovePhase::Cancelled => {
                looks.told.insert(id);
            }
            _ => {}
        }
    }
}

/// Removes the temporary machines offline for a day, with a note for each this computer
/// removed.
async fn temporaries(inner: &Inner, core: &LiveCore, leftovers: &mut Leftovers<EndpointId>) {
    match sweep(&core.mesh, leftovers, std::time::Instant::now()).await {
        Ok(removed) => {
            for device in removed {
                let note = Note::removed(&device.id.to_string(), device.name);
                inner.record_note(core, note);
            }
        }
        Err(error) => tracing::warn!("temporary machines not removed: {error}"),
    }
}

/// Keeps one machine pushing its syncs and moves.
async fn follow_machine(
    core: Arc<LiveCore>,
    machine: EndpointId,
    out: mpsc::UnboundedSender<Pushed>,
) {
    let topic = |topic: &'static str| {
        let out = out.clone();
        follow_topic(&core, machine, topic, move |value| {
            out.send((machine, topic, value)).is_ok()
        })
    };

    tokio::join!(topic("sync"), topic("moves"), topic(MOVE_PROGRESS_TOPIC));
}

/// Looks at the mesh until it closes: again on each change to it and to what the machines push,
/// and when a temporary machine is due.
pub(super) async fn follow(inner: Arc<Inner>, core: Arc<LiveCore>) {
    // Subscribed before the first read, so no change falls between the two.
    let mut changes = core.mesh.changes();
    let mut updates = core.mesh.updates();
    let (out, mut pushed) = mpsc::unbounded_channel();
    let following = alerts::each_machine(&core.mesh, |id| {
        tokio::spawn(follow_machine(core.clone(), id, out.clone()))
    });
    tokio::pin!(following);
    let mut looks = Looks::default();
    let mut leftovers = Leftovers::default();
    let mut slow = Slow {
        last: None,
        wanted: true,
    };
    let mut moved = false;

    loop {
        beep_proto::watched::read_and_update(&mut updates, |_| ());
        temporaries(&inner, &core, &mut leftovers).await;
        let now = Instant::now();
        let reads = slow.due(now);
        if reads {
            skill_conflicts(&inner, &core, &mut looks).await;
        }
        if reads || std::mem::take(&mut moved) {
            failed_moves(&inner, &core, &mut looks, reads).await;
        }
        if reads {
            slow.read(now);
        }

        // A removal that failed stays due: it is tried again after `RETRY`, not in a loop.
        let removal = leftovers
            .due()
            .map(|due| Instant::from_std(due).max(now + RETRY));
        let wake = [removal, slow.wake()].into_iter().flatten().min();

        select! {
            () = &mut following => return,
            change = changes.recv() => match change {
                Ok(_) | Err(RecvError::Lagged(_)) => slow.wanted = true,
                Err(RecvError::Closed) => return,
            },
            changed = updates.changed() => {
                if changed.is_err() {
                    return;
                }
                slow.wanted = true;
            }
            Some((machine, topic, value)) = pushed.recv() => {
                match looks.hear(machine, topic, value) {
                    Took::Nothing => {}
                    Took::Synced(reply) => synced(&inner, &core, &mut looks, machine, *reply),
                    Took::Moves => moved = true,
                    Took::Read => slow.wanted = true,
                }
            }
            () = sleep_until(wake.unwrap_or(now)), if wake.is_some() => {}
        }
    }
}

#[cfg(test)]
#[path = "../tests/controller_watch_notes.rs"]
mod tests;
