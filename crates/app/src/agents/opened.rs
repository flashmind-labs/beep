//! A node sends a reader of `Detail::Turns` folds and calls without their
//! bodies. Here a fold becomes one entry a position, and what the user opened
//! is kept and put back over later pages.

use super::kept_transcripts::{MAX_SESSIONS, SessionKey};
use crate::{error::Result, fleet::Fleet, store::lock};
use beep_mesh::{PeerClient, machine::sessions};
use beep_proto::{
    AgentEntry, Fold, FoldKind, SessionId,
    node::agent::{Detail, Entry, EntryKind},
};
use iroh::EndpointId;
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;

/// The most bytes of opened entries kept for all sessions together.
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// The most positions one read of a transcript asks for.
const PAGE: u64 = 200;
/// What an entry takes besides its texts.
const ENTRY_BYTES: usize = 128;

/// An entry that can stand for more positions than its own.
pub(crate) trait Folding {
    fn fold_len(&self) -> Option<usize>;
    fn set_fold_len(&mut self, len: usize);
}

fn to_len(len: u32) -> usize {
    usize::try_from(len).unwrap_or(usize::MAX)
}

fn from_len(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

impl Folding for Entry {
    fn fold_len(&self) -> Option<usize> {
        self.fold.as_ref().map(|fold| to_len(fold.len))
    }

    fn set_fold_len(&mut self, len: usize) {
        if let Some(fold) = &mut self.fold {
            fold.len = from_len(len);
        }
    }
}

impl Folding for AgentEntry {
    fn fold_len(&self) -> Option<usize> {
        self.fold.as_ref().map(|fold| to_len(fold.len))
    }

    fn set_fold_len(&mut self, len: usize) {
        if let Some(fold) = &mut self.fold {
            fold.len = from_len(len);
        }
    }
}

/// A row of a page as the window holds it.
impl Folding for Value {
    fn fold_len(&self) -> Option<usize> {
        usize::try_from(self.get("fold")?.get("len")?.as_u64()?).ok()
    }

    fn set_fold_len(&mut self, len: usize) {
        if let Some(held) = self.get_mut("fold").and_then(|fold| fold.get_mut("len")) {
            *held = len.into();
        }
    }
}

/// The fold that covers both the entry before `at` and the one at it: where
/// it starts.
fn covering<T: Folding>(entries: &[T], at: usize) -> Option<usize> {
    let before = entries.get(..at.min(entries.len()))?;
    let (head, len) = before
        .iter()
        .enumerate()
        .rev()
        .find_map(|(head, entry)| Some((head, entry.fold_len()?)))?;

    (head.saturating_add(len) > at).then_some(head)
}

/// Where to cut instead of `at`, so that no fold is cut in two.
pub(crate) fn fold_start<T: Folding>(entries: &[T], at: usize) -> usize {
    covering(entries, at).unwrap_or(at)
}

/// Ends the fold that covers `at` there, as the entries from `at` on are about
/// to be replaced.
pub(crate) fn shorten<T: Folding>(entries: &mut [T], at: usize) {
    if let Some(head) = covering(entries, at)
        && let Some(entry) = entries.get_mut(head)
    {
        entry.set_fold_len(at - head);
    }
}

/// A fold as `len` entries: itself, then blank `Folded` ones.
pub(crate) fn unfold(entries: Vec<Entry>) -> Vec<Entry> {
    let mut all = Vec::with_capacity(entries.len());

    for entry in entries {
        let blanks = entry.fold_len().unwrap_or(1).saturating_sub(1);
        all.push(entry);
        all.extend((0..blanks).map(|_| Entry::new(EntryKind::Folded, String::new())));
    }

    all
}

/// Whether a tool entry's text says the call still runs.
fn runs(text: &str) -> bool {
    text.lines()
        .find_map(|line| {
            let running = [" [pending]", " [in_progress]"]
                .iter()
                .any(|status| line.ends_with(status));
            let ended = [" [completed]", " [failed]"]
                .iter()
                .any(|status| line.ends_with(status));

            (running || ended).then_some(running)
        })
        .unwrap_or(false)
}

/// How much of its positions an entry shows: blank, turn fold, run fold, slim,
/// whole.
fn rank(entry: &Entry) -> u8 {
    match (&entry.fold, entry.kind) {
        (Some(fold), _) if fold.kind == FoldKind::Turn => 1,
        (Some(_), _) => 2,
        (None, EntryKind::Folded) => 0,
        (None, EntryKind::Tool) if entry.tool.as_ref().is_some_and(|call| call.omitted) => 3,
        _ => 4,
    }
}

fn calls(fold: &Fold) -> u64 {
    [
        fold.commands,
        fold.edits,
        fold.reads,
        fold.searches,
        fold.web,
        fold.beep,
        fold.mcp,
        fold.other,
    ]
    .iter()
    .map(|calls| u64::from(calls.calls))
    .sum()
}

/// Whether the fold `shown` now is the one `opened`, maybe shortened. A hash
/// of 0 matches nothing, so a fold without one is the same only when it holds
/// no call and nothing else of it changed.
fn same_fold(opened: &Fold, shown: &Fold) -> bool {
    if opened.first != 0 || shown.first != 0 {
        opened.first == shown.first
    } else {
        calls(shown) == 0 && opened == shown
    }
}

/// The hash of the first call among `entries`.
fn first_call(entries: &[Entry]) -> u32 {
    entries
        .iter()
        .find_map(|entry| match &entry.fold {
            Some(fold) => (calls(fold) > 0).then_some(fold.first),
            None => (entry.kind == EntryKind::Tool)
                .then(|| entry.tool.as_ref().map_or(0, |call| call.call)),
        })
        .unwrap_or(0)
}

/// What a position shows that can be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a page holds few of them, and one is read at a time"
)]
pub(crate) enum Shown {
    Fold(Fold),
    /// A call without its body, by its hash.
    Call(u32),
}

impl Shown {
    pub(crate) fn of(entry: &Entry) -> Option<Self> {
        if let Some(fold) = &entry.fold {
            return Some(Self::Fold(fold.clone()));
        }

        let call = entry.tool.as_ref().filter(|call| call.omitted)?;
        (entry.kind == EntryKind::Tool).then_some(Self::Call(call.call))
    }

    /// What the row at `at` of a kept page shows.
    pub(crate) fn in_page(page: &Value, at: u64) -> Option<Self> {
        let index = usize::try_from(at.checked_sub(page.get("earlier")?.as_u64()?)?).ok()?;
        let row = page.get("entries")?.get(index)?;

        if let Some(fold) = row.get("fold") {
            return serde_json::from_value(fold.clone()).ok().map(Self::Fold);
        }

        let tool = row.get("tool")?;
        tool.get("omitted")?.as_bool()?.then_some(())?;
        let call = u32::try_from(tool.get("call")?.as_u64()?).ok()?;
        Some(Self::Call(call))
    }

    pub(crate) fn fold(&self) -> Option<&Fold> {
        match self {
            Self::Fold(fold) => Some(fold),
            Self::Call(_) => None,
        }
    }

    /// The positions it stands for, and how to read them.
    fn read(&self) -> (u64, Detail) {
        match self {
            Self::Fold(fold) if fold.kind == FoldKind::Turn => (u64::from(fold.len), Detail::Runs),
            Self::Fold(fold) => (u64::from(fold.len), Detail::Slim),
            Self::Call(_) => (1, Detail::Full),
        }
    }

    /// Whether `entries`, one a position, are what stands behind it.
    pub(crate) fn answered_by(&self, entries: &[Entry]) -> bool {
        if u64::try_from(entries.len()).ok() != Some(self.read().0) {
            return false;
        }

        match self {
            Self::Call(call) => {
                *call != 0
                    && entries
                        .iter()
                        .all(|entry| entry.tool.as_ref().is_some_and(|got| got.call == *call))
            }
            Self::Fold(fold) if fold.first != 0 => first_call(entries) == fold.first,
            Self::Fold(fold) => {
                let count = |kind| entries.iter().filter(|entry| entry.kind == kind).count();
                let inner = || entries.iter().filter_map(|entry| entry.fold.as_ref());
                let messages = inner().map(|fold| u64::from(fold.messages)).sum::<u64>()
                    + count(EntryKind::Agent) as u64;
                let thoughts = inner().map(|fold| u64::from(fold.thoughts)).sum::<u64>()
                    + count(EntryKind::Thought) as u64;

                calls(fold) == 0
                    && count(EntryKind::Tool) == 0
                    && inner().all(|fold| calls(fold) == 0)
                    && messages == u64::from(fold.messages)
                    && thoughts == u64::from(fold.thoughts)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Turn,
    Run,
    Call,
}

impl Level {
    fn of(shown: &Shown) -> Self {
        match shown {
            Shown::Fold(fold) if fold.kind == FoldKind::Turn => Self::Turn,
            Shown::Fold(_) => Self::Run,
            Shown::Call(_) => Self::Call,
        }
    }
}

/// One thing the user opened: the fold it was, `None` for a call, and the
/// entries it gave.
#[derive(Debug, PartialEq)]
struct Record {
    fold: Option<Fold>,
    entries: Vec<Entry>,
}

impl Record {
    fn answers(&self, shown: &Shown) -> bool {
        match (shown, &self.fold) {
            (Shown::Fold(shown), Some(opened)) => same_fold(opened, shown),
            (Shown::Call(call), None) => {
                *call != 0
                    && self
                        .entries
                        .first()
                        .and_then(|entry| entry.tool.as_ref())
                        .is_some_and(|opened| opened.call == *call)
            }
            _ => false,
        }
    }

    fn bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| {
                let call = entry.tool.as_ref().map_or(0, |call| {
                    call.input.as_ref().map_or(0, String::len)
                        + call.result.as_ref().map_or(0, String::len)
                });
                ENTRY_BYTES + entry.text.len() + call
            })
            .sum()
    }
}

#[derive(Default)]
struct Session {
    records: BTreeMap<(u64, Level), Record>,
    /// The folds and slim calls of the pages the window got.
    shown: BTreeMap<u64, Shown>,
    bytes: usize,
}

impl Session {
    /// Puts the records back over less detailed `entries`, the first of them
    /// at `earlier`.
    fn raise(&mut self, earlier: u64, entries: &mut [Entry]) {
        for index in 0..entries.len() {
            let at = earlier + index as u64;

            // A fold opened can hold a run or a call opened too.
            while let Some(entry) = entries.get(index) {
                let Some(shown) = Shown::of(entry) else {
                    break;
                };
                let key = (at, Level::of(&shown));
                let Some(record) = self.records.get(&key) else {
                    break;
                };

                if !record.answers(&shown) {
                    if let Some(gone) = self.records.remove(&key) {
                        self.bytes -= gone.bytes();
                    }

                    break;
                }

                let span = entry.fold_len().unwrap_or(1);

                // One that grew since holds more than was opened.
                if record.entries.len() < span {
                    break;
                }

                let before = rank(entry);

                for (offset, (held, opened)) in entries[index..]
                    .iter_mut()
                    .zip(&record.entries)
                    .take(span)
                    .enumerate()
                {
                    // A fold opened inside takes the place of an entry that
                    // changed under the outer one: it shows once that opens.
                    let covers = opened.fold.is_some() && held.fold.is_none();

                    if rank(opened) > rank(held) || covers {
                        *held = opened.clone();

                        if let Some(len) = held.fold_len() {
                            held.set_fold_len(len.min(span - offset));
                        }
                    }
                }

                if entries.get(index).is_none_or(|now| rank(now) <= before) {
                    break;
                }
            }
        }
    }

    /// Notes what the page of `entries` from `earlier` shows.
    fn note(&mut self, earlier: u64, entries: &[Entry]) {
        let end = earlier + entries.len() as u64;
        self.shown.retain(|&at, _| at < earlier || at >= end);

        for (&at, shown) in self.shown.range_mut(..earlier) {
            if let Shown::Fold(fold) = shown
                && at + u64::from(fold.len) > earlier
            {
                fold.len = u32::try_from(earlier - at).unwrap_or(u32::MAX);
            }
        }

        for (offset, entry) in entries.iter().enumerate() {
            if let Some(shown) = Shown::of(entry) {
                self.shown.insert(earlier + offset as u64, shown);
            }
        }
    }
}

/// Entries the user just opened, as the window holds them now.
#[derive(Debug)]
pub(crate) struct Taken {
    pub(crate) key: SessionKey,
    pub(crate) at: u64,
    pub(crate) entries: Vec<Entry>,
}

/// What the user opened, by session, the one used last at the back. Bounded as
/// kept transcripts are.
pub struct Opened {
    sessions: Mutex<VecDeque<(SessionKey, Session)>>,
    taken: broadcast::Sender<Arc<Taken>>,
}

impl Default for Opened {
    fn default() -> Self {
        Self {
            sessions: Mutex::default(),
            taken: broadcast::Sender::new(16),
        }
    }
}

/// The session of `key`, moved to the back.
fn used<'a>(
    sessions: &'a mut VecDeque<(SessionKey, Session)>,
    key: &SessionKey,
) -> Option<&'a mut Session> {
    let index = sessions.iter().position(|(held, _)| held == key)?;
    let session = sessions.remove(index)?;
    sessions.push_back(session);
    sessions.back_mut().map(|(_, session)| session)
}

fn bound(sessions: &mut VecDeque<(SessionKey, Session)>) {
    let mut bytes: usize = sessions.iter().map(|(_, session)| session.bytes).sum();

    while sessions.len() > MAX_SESSIONS || bytes > MAX_BYTES {
        let Some((_, oldest)) = sessions.pop_front() else {
            break;
        };
        bytes -= oldest.bytes;
    }
}

impl Opened {
    /// Keeps `entries`, one a position from `at`, as what opening `fold`, or
    /// the call there, gave.
    pub(crate) fn take(&self, key: &SessionKey, fold: Option<Fold>, at: u64, entries: Vec<Entry>) {
        let level = match &fold {
            Some(fold) if fold.kind == FoldKind::Turn => Level::Turn,
            Some(_) => Level::Run,
            None => Level::Call,
        };
        let record = Record { fold, entries };
        let mut sessions = lock(&self.sessions);

        if used(&mut sessions, key).is_none() {
            sessions.push_back((key.clone(), Session::default()));
        }

        if let Some((_, session)) = sessions.back_mut() {
            session.bytes += record.bytes();

            if let Some(old) = session.records.insert((at, level), record) {
                session.bytes -= old.bytes();
            }
        }

        bound(&mut sessions);
    }

    /// Keeps the body of the call at `at` that the stream brought.
    pub(crate) fn take_call(&self, key: &SessionKey, at: u64, entry: &Entry) {
        let kept = used(&mut lock(&self.sessions), key).is_some_and(|session| {
            session
                .records
                .get(&(at, Level::Call))
                .is_some_and(|record| record.entries.first() == Some(entry))
        });

        if !kept && !runs(&entry.text) {
            self.take(key, None, at, vec![entry.clone()]);
        }
    }

    /// Puts what was opened back over less detailed entries of a page, the
    /// first of them at `earlier`, and notes what the page still folds.
    pub(crate) fn apply(&self, key: &SessionKey, earlier: u64, entries: &mut [Entry]) {
        let mut sessions = lock(&self.sessions);

        if used(&mut sessions, key).is_none() {
            if entries.iter().all(|entry| Shown::of(entry).is_none()) {
                return;
            }

            sessions.push_back((key.clone(), Session::default()));
        }

        if let Some((_, session)) = sessions.back_mut() {
            session.raise(earlier, entries);
            session.note(earlier, entries);
        }

        bound(&mut sessions);
    }

    /// A page as the node read it at `Detail::Turns`, one entry a position,
    /// with what was opened in place.
    pub(crate) fn page(&self, key: &SessionKey, earlier: u64, entries: Vec<Entry>) -> Vec<Entry> {
        let mut entries = unfold(entries);
        self.apply(key, earlier, &mut entries);
        entries
    }

    /// What the window was last shown at `at`.
    pub(crate) fn shown(&self, key: &SessionKey, at: u64) -> Option<Shown> {
        let mut sessions = lock(&self.sessions);
        used(&mut sessions, key)?.shown.get(&at).cloned()
    }

    /// Tells the session's follows what was opened, so the disk copy has it.
    pub(crate) fn tell(&self, taken: Taken) {
        // With no follow there is no copy to keep.
        let _ = self.taken.send(Arc::new(taken));
    }

    pub(crate) fn told(&self) -> broadcast::Receiver<Arc<Taken>> {
        self.taken.subscribe()
    }

    /// Drops what was opened of a session, when it is deleted.
    pub(crate) fn forget(&self, key: &SessionKey) {
        lock(&self.sessions).retain(|(held, _)| held != key);
    }
}

/// Reads what `shown` at `at` stands for, one entry a position. A node that
/// cannot answer for those positions gives none.
pub(crate) async fn read(
    fleet: &Fleet,
    machine: EndpointId,
    session: &SessionId,
    at: u64,
    shown: &Shown,
) -> Result<Vec<Entry>> {
    let client: PeerClient = fleet.client(machine).await?;
    let (len, detail) = shown.read();
    let mut before = at.saturating_add(len);
    let mut pages = Vec::new();

    while before > at {
        let last = u32::try_from((before - at).min(PAGE)).unwrap_or(u32::MAX);
        let page =
            sessions::transcript_before(&client, session, last, true, Some(before), detail).await?;
        let earlier = u64::from(page.earlier);
        let entries = unfold(page.entries);

        // It must end where asked and reach back: a session it numbers anew
        // or a node that cannot read back does not.
        if earlier >= before || earlier + entries.len() as u64 != before {
            return Ok(Vec::new());
        }

        before = earlier;
        pages.push(entries);
    }

    let extra = usize::try_from(at - before).unwrap_or(usize::MAX);
    Ok(pages.into_iter().rev().flatten().skip(extra).collect())
}
