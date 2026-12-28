//! Keeps a followed session's newest page and cursor on disk, joined from the
//! updates as the webview joins them: when its run ends or it idles, when its
//! window hides, when the follow ends, and at most once a minute while it runs.

use super::pace::{Pushed, UpdateKind, running};
use crate::agents::{
    kept_transcripts::{KeptTranscript, KeptTranscripts, SessionKey},
    opened::{fold_start, shorten},
    sessions::{EntryRow, SessionPage},
};
use beep_mesh::machine;
use beep_proto::node::agent::{Entry, SessionCursor};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// How often, at most, a running session's page is written.
const RUNNING_EVERY: Duration = Duration::from_secs(60);
/// Minimum entries kept on disk even when an older node sends a short live-tail cursor.
const MIN_KEPT_ENTRIES: u64 = 1000;

/// A page with its updates joined, and where it ends.
pub(super) struct Held {
    pub(super) page: Value,
    pub(super) cursor: SessionCursor,
    /// Every entry of it is whole.
    pub(super) whole: bool,
}

pub(super) struct Keeper {
    kept: Arc<KeptTranscripts>,
    key: SessionKey,
    /// The page last written, or kept before this follow, with new updates joined in.
    held: Option<Held>,
    dirty: bool,
    written: Option<Instant>,
    /// The page kept before this follow was read as the base for its first update.
    loaded: bool,
}

impl Keeper {
    pub(super) fn new(kept: Arc<KeptTranscripts>, key: SessionKey) -> Self {
        Self {
            kept,
            key,
            held: None,
            dirty: false,
            written: None,
            loaded: false,
        }
    }

    /// Joins `pushed` to what changed and writes the page if due at `now`.
    pub(super) async fn take(&mut self, pushed: &Pushed, whole: bool, now: Instant) {
        let append = matches!(pushed.kind, UpdateKind::Delta) || pushed.resumed;

        // A follow going on from the webview's cursor joins the page kept before.
        if append {
            self.load().await;
        }

        let page = match serde_json::to_value(SessionPage::from(pushed.view.clone())) {
            Ok(page) => page,
            Err(e) => {
                log::warn!("keeping the transcript: {e}");
                self.held = None;
                self.dirty = false;
                return;
            }
        };
        self.held = join_with_window(
            self.held.take(),
            append,
            page,
            &pushed.cursor,
            whole,
            MIN_KEPT_ENTRIES,
        );
        self.dirty = self.held.is_some();

        if !running(&pushed.view)
            || self
                .written
                .is_none_or(|written| now.saturating_duration_since(written) >= RUNNING_EVERY)
        {
            self.write(now);
        }
    }

    async fn load(&mut self) {
        if self.held.is_some() || self.loaded {
            return;
        }

        self.loaded = true;
        self.held = match self.kept.read(self.key.clone()).await {
            Ok(Some(KeptTranscript {
                page,
                cursor: Some(cursor),
                whole,
            })) => Some(Held {
                page,
                cursor,
                whole,
            }),
            Ok(_) => None,
            Err(e) => {
                log::warn!("reading the kept transcript: {e}");
                None
            }
        };
    }

    /// Puts `entries`, which the user opened from position `at`, over those
    /// positions of the page and writes it.
    pub(super) async fn open(&mut self, at: u64, entries: &[Entry], now: Instant) {
        self.load().await;

        if let Some(held) = &mut self.held
            && put(&mut held.page, at, entries).is_some()
        {
            self.dirty = true;
            self.write(now);
        }
    }

    /// When the page is next due while the session runs.
    pub(super) fn due(&self) -> Option<Instant> {
        self.dirty.then_some(())?;
        self.written.map(|written| written + RUNNING_EVERY)
    }

    /// Writes the page at `now` if it changed.
    pub(super) fn write(&mut self, now: Instant) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let Some(held) = &self.held else {
            return;
        };
        self.kept.keep(
            self.key.clone(),
            KeptTranscript {
                page: held.page.clone(),
                cursor: Some(held.cursor.clone()),
                whole: held.whole,
            },
        );
        self.written = Some(now);
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.write(Instant::now());
    }
}

/// Overwrites the rows of `page` that `entries`, from position `at`, cover.
fn put(page: &mut Value, at: u64, entries: &[Entry]) -> Option<()> {
    let earlier = page.get("earlier")?.as_u64()?;
    let rows = page.get_mut("entries")?.as_array_mut()?;

    for (offset, entry) in machine::entries_for(entries.to_vec(), true)
        .into_iter()
        .enumerate()
    {
        let Some(index) = (at + offset as u64).checked_sub(earlier) else {
            continue;
        };
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|index| rows.get_mut(index))
        else {
            continue;
        };
        *row = serde_json::to_value(EntryRow::from(entry)).ok()?;
    }

    Some(())
}

pub(super) fn join_with_window(
    held: Option<Held>,
    append: bool,
    mut page: Value,
    cursor: &SessionCursor,
    whole: bool,
    min_window: u64,
) -> Option<Held> {
    let at = page.get("earlier")?.as_u64()?;
    let Value::Array(fresh) = page.get_mut("entries")?.take() else {
        return None;
    };

    if at.checked_add(fresh.len() as u64)? != cursor.next || cursor.start > cursor.next {
        return None;
    }

    let mut whole = whole;
    let (mut entries, earlier) = if append {
        let held = held?;
        whole &= held.whole;
        let mut held = held.page;
        let from = held.get("earlier")?.as_u64()?;
        let Value::Array(mut entries) = held.get_mut("entries")?.take() else {
            return None;
        };
        let keep = usize::try_from(at.checked_sub(from)?).ok()?;

        if keep > entries.len() {
            return None;
        }

        entries.truncate(keep);
        shorten(&mut entries, keep);
        entries.extend(fresh);
        (entries, from)
    } else {
        (fresh, at)
    };

    if cursor.start < earlier {
        return None;
    }

    let retain_start = cursor
        .start
        .min(cursor.next.saturating_sub(min_window))
        .max(earlier);
    let cut = usize::try_from(retain_start.checked_sub(earlier)?).ok()?;

    if cut > entries.len() {
        return None;
    }

    let cut = fold_start(&entries, cut);
    let retain_start = earlier + cut as u64;

    entries.drain(..cut);
    page["entries"] = Value::Array(entries);
    page["earlier"] = retain_start.into();
    Some(Held {
        page,
        cursor: cursor.clone(),
        whole,
    })
}
