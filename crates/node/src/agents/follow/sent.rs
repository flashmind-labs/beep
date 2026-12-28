//! What a reader of less than `Detail::Full` holds, kept as a hash of each
//! entry as sent, so only what it shows differently goes out again.
//! `Window` keeps the full entries; this rewrites the updates made from them.

use super::fields;
use crate::agents::detail::{End, failed, project, slim, span, turn_runs};
use anyhow::{Context, Result};
use beep_proto::node::agent::{
    Detail, Entry, EntryKind, EntryPatch, Presence, SessionCursor, SessionPatch, SessionSnapshot,
    SessionSource, SessionUpdate,
};
use std::collections::BTreeSet;

/// The full entries a reader holds, as its window has them now.
#[derive(Clone, Copy)]
pub(super) struct Kept<'a> {
    /// Position of `entries[0]`.
    pub(super) earlier: u64,
    pub(super) entries: &'a [Entry],
    pub(super) cursor: &'a SessionCursor,
    pub(super) source: &'a SessionSource,
}

impl Kept<'_> {
    fn entry_at(&self, position: u64) -> Option<&Entry> {
        let index = usize::try_from(position.checked_sub(self.earlier)?).ok()?;
        self.entries.get(index)
    }
}

/// Compact 64-bit BLAKE3 prefix of an entry's encoding.
pub(super) fn entry_hash(bytes: &[u8]) -> u64 {
    let digest = blake3::hash(bytes);
    let mut prefix = [0u8; 8];
    prefix.copy_from_slice(&digest.as_bytes()[..8]);
    u64::from_le_bytes(prefix)
}

#[derive(Debug, Default)]
pub(super) struct Sent {
    /// Position of `marks[0]`.
    from: u64,
    marks: Vec<Mark>,
    /// The calls it asked to have whole, among those in its window.
    open: BTreeSet<u64>,
    /// The first position this stream has carried entries from. A resumed
    /// reader starts past what it holds, and no patch can name those.
    low: u64,
    source: Option<SessionSource>,
}

/// One position as the reader holds it.
#[derive(Debug, Clone, Copy)]
struct Mark {
    hash: u64,
    /// The length of its text; `None` under a fold, where nothing appends.
    text: Option<usize>,
}

fn mark(entry: &Entry) -> Result<Mark> {
    let bytes = rmp_serde::to_vec(entry).context("measuring a sent entry")?;
    Ok(Mark {
        hash: entry_hash(&bytes),
        text: Some(entry.text.len()),
    })
}

/// Whether the newest turn of `source` runs. A session outside Beep that only
/// its process tells of counts as running, which folds less.
pub(in crate::agents) fn running(source: &SessionSource) -> bool {
    match source {
        SessionSource::Owned(info) => turn_runs(&info.state),
        SessionSource::External(session) => matches!(
            session.presence,
            Presence::Working | Presence::Waiting | Presence::Running
        ),
    }
}

fn end(source: &SessionSource) -> End {
    if running(source) {
        End::Running
    } else {
        End::Done
    }
}

/// The failed call the running turn's newest step is: the apps show it open.
fn failed_step(window: Kept<'_>) -> Option<u64> {
    if !running(window.source) {
        return None;
    }

    let (at, entry) = window
        .entries
        .iter()
        .enumerate()
        .rev()
        .take_while(|(_, entry)| entry.kind != EntryKind::User)
        .find(|(_, entry)| matches!(entry.kind, EntryKind::Tool | EntryKind::Thought))?;
    failed(entry).then(|| window.earlier + at as u64)
}

/// The position to open at, so the entries from it show about two screens:
/// `last` rows is one. A fold or a call is a row, a message a row for each
/// 100 characters of each line.
pub(super) fn opening_start(window: Kept<'_>, detail: Detail, last: usize) -> u64 {
    let shown = project(window.entries, end(window.source), detail);
    let mut start = window.cursor.next;
    let mut rows = 0usize;

    for entry in shown.iter().rev() {
        if rows >= last.saturating_mul(2) {
            break;
        }

        rows = rows.saturating_add(match entry.kind {
            EntryKind::User | EntryKind::Agent | EntryKind::Question => entry
                .text
                .lines()
                .map(|line| line.chars().count().div_ceil(100).max(1))
                .sum::<usize>()
                .max(1),
            _ => 1,
        });
        start = start.saturating_sub(span(entry));
    }

    start
}

impl Sent {
    /// `update` as this reader takes it, `None` when it would show nothing
    /// new. `open` is what it asked to have whole.
    pub(super) fn rewrite(
        &mut self,
        update: SessionUpdate,
        window: Kept<'_>,
        detail: Detail,
        open: &[u64],
    ) -> Result<Option<SessionUpdate>> {
        let open: BTreeSet<u64> = open
            .iter()
            .copied()
            .filter(|&at| {
                at >= window.cursor.start
                    && window
                        .entry_at(at)
                        .is_some_and(|entry| entry.kind == EntryKind::Tool)
            })
            .collect();
        let opened: Vec<u64> = open.difference(&self.open).copied().collect();
        self.open = open;
        let failed = failed_step(window);

        match update {
            SessionUpdate::Snapshot(mut snapshot) => {
                self.marks.clear();
                self.from = window.cursor.start;
                self.low = u64::MAX;
                self.send(&mut snapshot, window, detail, failed)?;
                Ok(Some(SessionUpdate::Snapshot(snapshot)))
            }
            SessionUpdate::Delta(mut delta) => {
                self.trim(window.cursor.start);
                let mut first = None;

                // One just opened can lie before what changed.
                let from = opened
                    .first()
                    .map_or(delta.earlier, |&at| at.min(delta.earlier));

                for at in from..window.cursor.next {
                    let form = self.form(window, at, failed)?;
                    let new = mark(&form)?;

                    if self.held(at).is_none_or(|held| held.hash != new.hash) {
                        first = Some(at);
                        break;
                    }
                }

                let cut = self.from + self.marks.len() as u64 > window.cursor.next;
                let first = first.or(cut.then_some(window.cursor.next));

                if first.is_none() && self.source.as_ref() == Some(&delta.source) {
                    return Ok(None);
                }

                delta.earlier = first.unwrap_or(window.cursor.next);
                self.send(&mut delta, window, detail, failed)?;
                Ok(Some(SessionUpdate::Delta(delta)))
            }
            SessionUpdate::Patch(patch) => self.patch(*patch, window, detail, &opened, failed),
            other => Ok(Some(other)),
        }
    }

    /// The bodies due that `update`, a snapshot or a delta, left out: those
    /// before what it carries, which the reader may hold slim, and those under
    /// its folds.
    pub(super) fn owed(
        &mut self,
        update: &SessionUpdate,
        window: Kept<'_>,
        detail: Detail,
    ) -> Result<Option<SessionUpdate>> {
        match update {
            SessionUpdate::Snapshot(snapshot) | SessionUpdate::Delta(snapshot)
                if snapshot.controls => {}
            _ => return Ok(None),
        }

        // The failed step can lie before where the reader's entries start.
        let failed = failed_step(window).filter(|&at| at >= window.cursor.start);
        let due: Vec<u64> = self.open.iter().copied().chain(failed).collect();
        let patch = SessionPatch {
            source: None,
            cursor: window.cursor.clone(),
            ops: Vec::new(),
            fields: Vec::new(),
        };

        self.patch(patch, window, detail, &due, failed)
    }

    fn held(&self, at: u64) -> Option<Mark> {
        let index = usize::try_from(at.checked_sub(self.from)?).ok()?;
        self.marks.get(index).copied()
    }

    /// Forgets the positions before `start`, which the window left.
    fn trim(&mut self, start: u64) {
        let gone = usize::try_from(start.saturating_sub(self.from)).unwrap_or(usize::MAX);
        self.marks.drain(..gone.min(self.marks.len()));
        self.from = self.from.max(start);
    }

    fn set(&mut self, at: u64, new: Mark) -> Result<()> {
        let index = usize::try_from(at.checked_sub(self.from).context("an entry left")?)?;

        match self.marks.get_mut(index) {
            Some(held) => *held = new,
            None => {
                anyhow::ensure!(index == self.marks.len(), "sent entries are not dense");
                self.marks.push(new);
            }
        }

        Ok(())
    }

    /// The entry at `at` as this reader takes it on its own.
    fn form(&self, window: Kept<'_>, at: u64, failed: Option<u64>) -> Result<Entry> {
        let entry = window
            .entry_at(at)
            .context("an entry is not in the window")?;

        Ok(if self.open.contains(&at) || failed == Some(at) {
            entry.clone()
        } else {
            slim(entry)
        })
    }

    /// Fills `snapshot` with the entries from its `earlier` on, projected, and
    /// records what the reader then holds. Positions before them that it has
    /// no mark for it holds from before: slim for all this knows, or whole, so
    /// nothing is appended to them.
    fn send(
        &mut self,
        snapshot: &mut SessionSnapshot,
        window: Kept<'_>,
        detail: Detail,
        failed: Option<u64>,
    ) -> Result<()> {
        let from = snapshot.earlier;
        self.low = self.low.min(from);

        // Slim first: a body counts as sent only once it goes out below.
        for at in window.cursor.start..window.cursor.next {
            let held = self.held(at);

            if at < from && held.is_some() {
                continue;
            }

            let entry = window
                .entry_at(at)
                .context("an entry is not in the window")?;
            let mut new = mark(&slim(entry))?;

            if at < from {
                new.text = None;
            }

            self.set(at, new)?;
        }

        self.marks.truncate(usize::try_from(
            window.cursor.next.saturating_sub(self.from),
        )?);
        let index = usize::try_from(from.saturating_sub(window.earlier))?;
        let entries = window.entries.get(index..).unwrap_or_default();
        let mut shown = project(entries, end(window.source), detail);
        let mut at = from;

        for entry in &mut shown {
            let next = at + span(entry);

            if entry.fold.is_some() {
                for under in at..next {
                    if let Some(mut held) = self.held(under) {
                        held.text = None;
                        self.set(under, held)?;
                    }
                }
            } else if self.open.contains(&at) || failed == Some(at) {
                *entry = self.form(window, at, failed)?;
                self.set(at, mark(entry)?)?;
            }

            at = next;
        }

        snapshot.entries = shown;
        snapshot.detail = detail;
        self.source = Some(snapshot.source.clone());
        Ok(())
    }

    /// The patch of the entries `patch` changed and those just opened, one a
    /// position, never a fold. When one lies before what this stream carried,
    /// a delta from there instead.
    fn patch(
        &mut self,
        mut patch: SessionPatch,
        window: Kept<'_>,
        detail: Detail,
        opened: &[u64],
        failed: Option<u64>,
    ) -> Result<Option<SessionUpdate>> {
        self.trim(window.cursor.start);
        let mut changed: BTreeSet<u64> = opened.iter().copied().collect();
        let mut truncate = None;

        for op in patch.ops.drain(..) {
            match op {
                EntryPatch::AppendText { index, .. } | EntryPatch::Replace { index, .. } => {
                    changed.insert(index);
                }
                EntryPatch::Truncate { next } => truncate = Some(next),
            }
        }

        for at in changed {
            let mut form = self.form(window, at, failed)?;
            let new = mark(&form)?;
            let held = self.held(at);

            if held.is_some_and(|held| held.hash == new.hash) {
                continue;
            }

            if at < self.low {
                let mut delta = SessionSnapshot {
                    source: window.source.clone(),
                    entries: Vec::new(),
                    earlier: at,
                    cursor: patch.cursor,
                    resumed: false,
                    controls: true,
                    detail,
                };
                // Slim folds nothing, so what was opened comes whole.
                self.send(&mut delta, window, Detail::Slim, failed)?;
                delta.detail = detail;
                return Ok(Some(SessionUpdate::Delta(Box::new(delta))));
            }

            self.set(at, new)?;

            patch
                .ops
                .push(match held.map(|held| appended(&mut form, held)) {
                    Some(Some(text)) => EntryPatch::AppendText { index: at, text },
                    _ => EntryPatch::Replace {
                        index: at,
                        entry: form,
                    },
                });
        }

        if let Some(next) = truncate {
            self.marks
                .truncate(usize::try_from(next.saturating_sub(self.from))?);
            patch.ops.push(EntryPatch::Truncate { next });
        }

        patch.source = None;

        if self.source.as_ref() != Some(window.source) {
            if let Some(old) = &self.source {
                // What cannot be told field by field goes whole.
                match fields::patches(old, window.source) {
                    Ok(Some(changed)) => patch.fields = changed,
                    Ok(None) => patch.source = Some(window.source.clone()),
                    Err(error) => {
                        log::debug!("session fields not compared: {error:#}");
                        patch.source = Some(window.source.clone());
                    }
                }
            }

            self.source = Some(window.source.clone());
        }

        let quiet = patch.ops.is_empty() && patch.fields.is_empty() && patch.source.is_none();

        Ok((!quiet).then(|| SessionUpdate::Patch(Box::new(patch))))
    }
}

/// The text `entry` adds to what the reader holds, when nothing else of it
/// changed: cut back to the held length, it is the held entry.
fn appended(entry: &mut Entry, held: Mark) -> Option<String> {
    let len = held.text?;

    if entry.text.len() <= len || !entry.text.is_char_boundary(len) {
        return None;
    }

    let added = entry.text.split_off(len);

    if mark(entry).is_ok_and(|cut| cut.hash == held.hash) {
        Some(added)
    } else {
        entry.text.push_str(&added);
        None
    }
}
