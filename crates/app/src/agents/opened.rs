//! A node sends a reader of `Detail::Turns` folds and calls without their
//! bodies. Here a fold becomes one entry a position, and what the user opened
//! is kept and put back over later pages.

use super::kept_transcripts::{MAX_SESSIONS, SessionKey};
use crate::{
    error::Result,
    fleet::{Fleet, asked::READ_LIMIT},
    store::lock,
};
use beep_mesh::{PeerClient, machine::sessions};
use beep_proto::{
    AgentEntry, Fold, FoldKind, SessionId,
    node::agent::{Detail, Entry, EntryKind},
};
use iroh::EndpointId;
use serde::Deserialize;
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

/// Whether the call of a tool entry is over: its status says so, or it has a
/// result, as in logs that mark only failures. A body from before that can be
/// part of one.
fn ended(entry: &Entry) -> bool {
    let status = entry.text.lines().find_map(|line| {
        let ends = |statuses: [&str; 2]| statuses.iter().any(|status| line.ends_with(status));

        if ends([" [pending]", " [in_progress]"]) {
            Some(false)
        } else {
            ends([" [completed]", " [failed]"]).then_some(true)
        }
    });

    status.unwrap_or_else(|| {
        entry
            .tool
            .as_ref()
            .is_some_and(|call| call.result.is_some())
    })
}

/// How much of a position an entry shows, the least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    /// Under a fold.
    Blank,
    Turn,
    Run,
    /// A call without its body.
    Slim,
    Whole,
}

impl Level {
    fn of(entry: &Entry) -> Self {
        match (&entry.fold, entry.kind) {
            (Some(fold), _) => Self::opening(Some(fold)),
            (None, EntryKind::Folded) => Self::Blank,
            (None, EntryKind::Tool) if entry.tool.as_ref().is_some_and(|call| call.omitted) => {
                Self::Slim
            }
            _ => Self::Whole,
        }
    }

    /// The level of what is opened: `fold`, else a slim call.
    fn opening(fold: Option<&Fold>) -> Self {
        match fold {
            Some(fold) if fold.kind == FoldKind::Turn => Self::Turn,
            Some(_) => Self::Run,
            None => Self::Slim,
        }
    }

    /// The detail that reads what stands behind it.
    fn behind(self) -> Detail {
        match self {
            Self::Turn => Detail::Runs,
            Self::Run => Detail::Slim,
            Self::Blank | Self::Slim | Self::Whole => Detail::Full,
        }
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

/// A row that can be opened, as the window says it shows it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[expect(
    clippy::large_enum_variant,
    reason = "one is held at a time, as a command's argument"
)]
pub enum Row {
    Fold {
        fold: Fold,
    },
    /// A call without its body, by its hash.
    Call {
        call: u32,
    },
}

impl Row {
    fn of(entry: &Entry) -> Option<Self> {
        if let Some(fold) = &entry.fold {
            return Some(Self::Fold { fold: fold.clone() });
        }

        let call = entry.tool.as_ref().filter(|call| call.omitted)?;
        (entry.kind == EntryKind::Tool).then_some(Self::Call { call: call.call })
    }

    pub(crate) fn fold(&self) -> Option<&Fold> {
        match self {
            Self::Fold { fold } => Some(fold),
            Self::Call { .. } => None,
        }
    }

    /// The hash of the call it is, or of its first one; 0 for none.
    fn call(&self) -> u32 {
        match self {
            Self::Fold { fold } => fold.first,
            Self::Call { call } => *call,
        }
    }

    /// The positions it stands for.
    fn len(&self) -> u64 {
        self.fold().map_or(1, |fold| u64::from(fold.len))
    }

    /// Whether `entries`, one a position, are what stands behind it.
    pub(crate) fn answered_by(&self, entries: &[Entry]) -> bool {
        if u64::try_from(entries.len()).ok() != Some(self.len()) {
            return false;
        }

        match self {
            Self::Call { call } => {
                *call != 0
                    && entries
                        .iter()
                        .all(|entry| entry.tool.as_ref().is_some_and(|got| got.call == *call))
            }
            Self::Fold { fold } => {
                let count = |kind| entries.iter().filter(|entry| entry.kind == kind).count() as u64;
                let inner = || entries.iter().filter_map(|entry| entry.fold.as_ref());
                let called = count(EntryKind::Tool) + inner().map(calls).sum::<u64>();
                let messages = count(EntryKind::Agent)
                    + inner().map(|fold| u64::from(fold.messages)).sum::<u64>();
                let thoughts = count(EntryKind::Thought)
                    + inner().map(|fold| u64::from(fold.thoughts)).sum::<u64>();
                let first = match fold.first {
                    0 => calls(fold) == 0,
                    first => first_call(entries) == first,
                };

                // Every position of a fold is one of these, so a whole fold
                // has exactly its counts. One cut short keeps them, so no
                // count may be over.
                first
                    && called + messages + thoughts == self.len()
                    && called <= calls(fold)
                    && messages <= u64::from(fold.messages)
                    && thoughts <= u64::from(fold.thoughts)
            }
        }
    }
}

/// One thing the user opened: the fold it was, `None` for a call, and the
/// entries it gave.
#[derive(Debug, PartialEq)]
struct Record {
    fold: Option<Fold>,
    entries: Vec<Entry>,
    /// Later records have a higher one.
    order: u64,
}

impl Record {
    fn answers(&self, row: &Row) -> bool {
        match (row, &self.fold) {
            (Row::Fold { fold }, Some(opened)) => same_fold(opened, fold),
            (Row::Call { call }, None) => {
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
    bytes: usize,
    /// The order of the next record.
    next: u64,
}

impl Session {
    fn keep(&mut self, fold: Option<Fold>, at: u64, entries: Vec<Entry>) {
        let key = (at, Level::opening(fold.as_ref()));
        let record = Record {
            fold,
            entries,
            order: self.next,
        };
        self.next += 1;
        self.bytes += record.bytes();

        if let Some(old) = self.records.insert(key, record) {
            self.bytes -= old.bytes();
        }
    }

    fn drop_record(&mut self, key: (u64, Level)) {
        if let Some(gone) = self.records.remove(&key) {
            self.bytes -= gone.bytes();
        }
    }

    /// Drops the oldest records until it holds no more than `bytes`.
    fn trim(&mut self, bytes: usize) {
        while self.bytes > bytes {
            let oldest = self.records.iter().min_by_key(|(_, record)| record.order);
            let Some(&key) = oldest.map(|(key, _)| key) else {
                break;
            };
            self.drop_record(key);
        }
    }

    /// Puts the records back over less detailed `entries`, the first of them
    /// at `earlier`.
    fn raise(&mut self, earlier: u64, entries: &mut [Entry]) {
        for index in 0..entries.len() {
            let at = earlier + index as u64;

            // A fold opened can hold a run or a call opened too.
            while let Some(entry) = entries.get(index) {
                let Some(row) = Row::of(entry) else {
                    break;
                };
                let before = Level::of(entry);
                let key = (at, before);
                let Some(record) = self.records.get(&key) else {
                    break;
                };

                if !record.answers(&row) {
                    self.drop_record(key);
                    break;
                }

                let span = entry.fold_len().unwrap_or(1);

                // One that grew since holds more than was opened.
                if record.entries.len() < span {
                    break;
                }

                for (offset, (held, opened)) in entries[index..]
                    .iter_mut()
                    .zip(&record.entries)
                    .take(span)
                    .enumerate()
                {
                    // A fold opened inside takes the place of an entry that
                    // changed under the outer one: it shows once that opens.
                    let covers = opened.fold.is_some() && held.fold.is_none();

                    if Level::of(opened) > Level::of(held) || covers {
                        *held = opened.clone();

                        if let Some(len) = held.fold_len() {
                            held.set_fold_len(len.min(span - offset));
                        }
                    }
                }

                if entries
                    .get(index)
                    .is_none_or(|now| Level::of(now) <= before)
                {
                    break;
                }
            }
        }
    }
}

/// Entries the user just opened, as the window holds them now.
#[derive(Debug)]
pub(crate) struct Taken {
    pub(crate) key: SessionKey,
    /// The window that asked, which has the answer.
    pub(crate) window: String,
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

    while sessions.len() > MAX_SESSIONS || (bytes > MAX_BYTES && sessions.len() > 1) {
        let Some((_, oldest)) = sessions.pop_front() else {
            break;
        };
        bytes -= oldest.bytes;
    }

    // The session in use alone is too much.
    if let Some((_, session)) = sessions.back_mut() {
        session.trim(MAX_BYTES);
    }
}

impl Opened {
    /// Keeps `entries`, one a position from `at`, as what opening `fold`, or
    /// the call there, gave. A call that is not over is not kept; says whether
    /// it did.
    pub(crate) fn take(
        &self,
        key: &SessionKey,
        fold: Option<Fold>,
        at: u64,
        entries: Vec<Entry>,
    ) -> bool {
        if fold.is_none() && !entries.iter().all(ended) {
            return false;
        }

        let mut sessions = lock(&self.sessions);

        if used(&mut sessions, key).is_none() {
            sessions.push_back((key.clone(), Session::default()));
        }

        if let Some((_, session)) = sessions.back_mut() {
            session.keep(fold, at, entries);
        }

        bound(&mut sessions);
        true
    }

    /// Keeps the body of the call at `at` that the stream brought.
    pub(crate) fn take_call(&self, key: &SessionKey, at: u64, entry: &Entry) {
        let kept = used(&mut lock(&self.sessions), key).is_some_and(|session| {
            session
                .records
                .get(&(at, Level::Slim))
                .is_some_and(|record| record.entries.first() == Some(entry))
        });

        if !kept {
            self.take(key, None, at, vec![entry.clone()]);
        }
    }

    /// The entries `row` at `at` gave when it was opened before.
    pub(crate) fn held(&self, key: &SessionKey, at: u64, row: &Row) -> Option<Vec<Entry>> {
        let mut sessions = lock(&self.sessions);
        let session = used(&mut sessions, key)?;
        let record = session.records.get(&(at, Level::opening(row.fold())))?;
        let len = usize::try_from(row.len()).ok()?;

        if !record.answers(row) {
            return None;
        }

        let mut entries = record.entries.get(..len)?.to_vec();

        for (offset, entry) in entries.iter_mut().enumerate() {
            if let Some(inner) = entry.fold_len() {
                entry.set_fold_len(inner.min(len - offset));
            }
        }

        Some(entries)
    }

    /// Puts what was opened back over less detailed entries of a page, the
    /// first of them at `earlier`.
    pub(crate) fn apply(&self, key: &SessionKey, earlier: u64, entries: &mut [Entry]) {
        let mut sessions = lock(&self.sessions);

        if let Some(session) = used(&mut sessions, key)
            && !session.records.is_empty()
        {
            session.raise(earlier, entries);
        }
    }

    /// A page as the node read it at `Detail::Turns`, one entry a position,
    /// with what was opened in place.
    pub(crate) fn page(&self, key: &SessionKey, earlier: u64, entries: Vec<Entry>) -> Vec<Entry> {
        let mut entries = unfold(entries);
        self.apply(key, earlier, &mut entries);
        entries
    }

    /// Tells the session's follows what was opened.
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

/// One page of a session before `before`, one entry a position, within its
/// own time; with the position of its first one.
async fn read_page(
    fleet: &Fleet,
    machine: EndpointId,
    client: &PeerClient,
    session: &SessionId,
    ask: (u32, u64, Detail, u32),
) -> Result<(u64, Vec<Entry>)> {
    let (last, before, detail, call) = ask;
    let asked = async {
        let page =
            sessions::transcript_before(client, session, last, true, Some(before), detail, call);
        Ok(page.await?)
    };
    let page = fleet
        .asked(machine, session, "opening the steps", READ_LIMIT, asked)
        .await?;

    Ok((u64::from(page.earlier), unfold(page.entries)))
}

/// Reads what `row` at `at` stands for, one entry a position. A node that
/// cannot answer for those positions gives none.
///
/// The row's hash goes with the read, so a node whose entries moved finds
/// them. It numbers what it found as asked, so only one page can be moved.
pub(crate) async fn read(
    fleet: &Fleet,
    machine: EndpointId,
    session: &SessionId,
    at: u64,
    row: &Row,
) -> Result<Vec<Entry>> {
    let connect = fleet.client(machine);
    let client: PeerClient = fleet
        .asked(machine, session, "opening the steps", READ_LIMIT, connect)
        .await?;
    let detail = Level::opening(row.fold()).behind();
    let call = row.call();
    let one = row.len() <= PAGE;
    let mut before = at.saturating_add(row.len());
    let mut pages: Vec<(u64, Vec<Entry>)> = Vec::new();

    while before > at {
        let last = u32::try_from((before - at).min(PAGE)).unwrap_or(u32::MAX);
        let ask = (last, before, detail, if one { call } else { 0 });
        let (earlier, entries) = read_page(fleet, machine, &client, session, ask).await?;

        // It must end where asked and reach back: a session it numbers anew
        // or a node that cannot read back does not. A page found by its hash
        // must be the whole range, as the rest of it did not move.
        if earlier >= before
            || earlier + entries.len() as u64 != before
            || (one && call != 0 && earlier > at)
        {
            return Ok(Vec::new());
        }

        before = earlier;
        pages.push((earlier, entries));
    }

    // Of several pages, the one with the first call is asked again by its
    // hash: another answer says that the range moved.
    if !one
        && call != 0
        && let Some((earlier, entries)) = pages
            .iter()
            .rev()
            .find(|(_, entries)| first_call(entries) != 0)
    {
        let last = u32::try_from(entries.len()).unwrap_or(u32::MAX);
        let ask = (last, earlier + u64::from(last), detail, call);
        let (found, again) = read_page(fleet, machine, &client, session, ask).await?;

        if found != *earlier || again != *entries {
            return Ok(Vec::new());
        }
    }

    let extra = usize::try_from(at - before).unwrap_or(usize::MAX);
    Ok(pages
        .into_iter()
        .rev()
        .flat_map(|(_, entries)| entries)
        .skip(extra)
        .collect())
}
