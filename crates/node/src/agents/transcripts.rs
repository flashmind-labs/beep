//! A session's transcript as the apps and the search index read it.

use super::{
    Session, child_reach,
    detail::{End, project, stretch, turn_runs},
    family::Family,
    found_sessions::TranscriptPage,
    limits::MAX_TRANSCRIPT,
    listings::Listings,
    sessions::Sessions,
};
use crate::logs::found::wal_path;
use anyhow::{Result, ensure};
use beep_proto::SessionId;
use beep_proto::node::agent::{Detail, Entry, EntryKind};
use beep_proto::watched;
use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, Mutex},
    time::SystemTime,
};
use tokio::task::spawn_blocking;

/// The entries one step of a search for a call reads.
const SEARCH_PAGE: usize = 2000;
/// The most calls not found that are remembered.
const MISSES_KEPT: usize = 256;

/// What a session had when a call was looked for in it: what the live tail
/// had dropped, and its file and the file's journal, by time and length.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Version {
    dropped: u64,
    files: [Option<(SystemTime, u64)>; 2],
}

/// A session's transcript as the apps and the search index read it: the
/// live entries with their child cards while it runs here, else the file
/// an agent left.
pub(crate) struct Transcripts {
    sessions: Arc<Sessions>,
    listings: Arc<Listings>,
    family: Arc<Family>,
    /// Calls a search did not find, the newest last: not looked for again
    /// while the session's version stands.
    misses: Mutex<VecDeque<(SessionId, u32, Version)>>,
    /// The searches made.
    #[cfg(test)]
    pub(crate) searches: std::sync::atomic::AtomicUsize,
}

impl Transcripts {
    pub(crate) fn new(
        sessions: Arc<Sessions>,
        listings: Arc<Listings>,
        family: Arc<Family>,
    ) -> Self {
        Self {
            sessions,
            listings,
            family,
            misses: Mutex::default(),
            #[cfg(test)]
            searches: Default::default(),
        }
    }

    /// The last `last` entries of a session this node runs and how many
    /// came before them, each Codex subagent among them with the steps
    /// its rollout holds: codex-acp sends none of them.
    pub(super) async fn live_transcript(
        &self,
        session: &Session,
        last: usize,
        before: Option<u64>,
    ) -> TranscriptPage {
        let history = self.listings.history(session, last, before).await;
        let (native, dropped) = history.as_ref().map_or((0, 0), |h| (h.native, h.dropped));
        let live_before = before.map(|end| end.saturating_sub(native).saturating_add(dropped));
        let (mut entries, earlier, first) = self
            .listings
            .codex_transcript(session, last, live_before)
            .await;

        if session.agent == "claude" {
            let (id, calls) = {
                watched::read(&session.live, |live| {
                    (
                        live.agent_session.clone(),
                        live.claude_children(earlier, entries.len()),
                    )
                })
            };

            if let Some(id) = id
                && !calls.is_empty()
            {
                match self
                    .listings
                    .external()
                    .attach_children(&id, calls, entries.clone())
                    .await
                {
                    Ok(linked) => entries = linked,
                    Err(e) => log::debug!("native child conversations not linked: {e}"),
                }
            }
        }

        if session.agent == "agy" {
            let (parent, calls) = watched::read(&session.live, |live| {
                (
                    live.agent_session.clone(),
                    live.agy_calls(earlier, entries.len()),
                )
            });
            if let Some(parent) = parent
                && !calls.is_empty()
            {
                let stores = self.listings.stores().clone();
                let len = entries.len();
                match tokio::task::spawn_blocking(move || {
                    stores.agy_child_cards(&parent, &calls, len)
                })
                .await
                {
                    Ok(Ok(cards)) => {
                        for (index, text) in cards {
                            entries[index].text = text;
                        }
                    }
                    Ok(Err(error)) => {
                        log::debug!("Antigravity child conversations not linked: {error}")
                    }
                    Err(error) => log::debug!("Antigravity child reader failed: {error}"),
                }
            }
        }

        child_reach::show_children(&self.family, session, &mut entries);
        let start = native + earlier.saturating_sub(dropped);
        if let Some(history) = history
            && earlier == first
            && entries.len() < last
        {
            // Where the live tail begins among the history's entries.
            let boundary = start;
            let end = before.map_or(boundary, |at| at.min(boundary));
            if end > 0 {
                match self
                    .listings
                    .history_page(history, last - entries.len(), end)
                    .await
                {
                    Ok(mut page) => {
                        if session.agent == "flsh" {
                            watched::read(&session.live, |live| {
                                live.overlay_flsh_cards(&mut page.entries);
                            });
                        }
                        child_reach::show_children(&self.family, session, &mut page.entries);
                        page.entries.extend(entries);
                        let earlier = ending_at(before, page.earlier, page.entries.len());
                        return TranscriptPage {
                            entries: page.entries,
                            earlier,
                            at_start: page.at_start,
                        };
                    }
                    Err(error) => log::warn!("native history page not recovered: {error:#}"),
                }
            } else if entries.is_empty() {
                return TranscriptPage {
                    entries,
                    earlier: 0,
                    at_start: true,
                };
            }
        }

        TranscriptPage {
            entries,
            earlier: start,
            at_start: start == 0,
        }
    }

    pub(crate) async fn transcript_window(
        &self,
        session: &SessionId,
        last: usize,
        before: Option<u64>,
        followed: Option<(&crate::logs::claude::Followed, Option<u64>)>,
        _keep_pictures: bool,
    ) -> Result<Option<TranscriptPage>> {
        if let Some(found) = self.sessions.get(session) {
            return Ok(Some(self.live_transcript(&found, last, before).await));
        }

        self.listings
            .found_transcript(session, last, before, followed, false)
            .await
    }

    /// `entries`, a page from position `earlier`, at `detail`, projected with
    /// what comes after it in its last turn.
    pub(super) async fn projected(
        &self,
        session: &SessionId,
        entries: Vec<Entry>,
        earlier: u64,
        detail: Detail,
    ) -> Vec<Entry> {
        // Only folds depend on what follows.
        if detail < Detail::Runs {
            return project(&entries, End::Done, detail);
        }

        let running = self
            .sessions
            .get(session)
            .is_some_and(|found| watched::read(&found.live, |live| turn_runs(&live.info.state)));
        let at = earlier.saturating_add(entries.len() as u64);
        let rest = self.following(session, at).await;
        let turn = rest
            .iter()
            .position(|entry| entry.kind == EntryKind::User)
            .unwrap_or(rest.len());
        let ends = turn < rest.len();
        let (end, newest) = if turn == 0 {
            // Nothing follows, or the next turn does.
            let newest = running && rest.is_empty();
            (if newest { End::Running } else { End::Done }, newest)
        } else {
            let turn = &rest[..turn];
            let cut = End::Cut {
                call: turn.iter().any(|entry| entry.kind == EntryKind::Tool),
                message: turn.iter().any(|entry| entry.kind == EntryKind::Agent),
            };
            (cut, running && !ends)
        };

        match end {
            // The running turn keeps its messages, so it folds on its own.
            End::Cut { .. } if newest => {
                let last = entries
                    .iter()
                    .rposition(|entry| entry.kind == EntryKind::User)
                    .unwrap_or(0);
                let (before, turn) = entries.split_at(last);
                let mut shown = project(before, End::Done, detail);
                shown.extend(project(turn, end, detail.min(Detail::Runs)));
                shown
            }
            _ => project(&entries, end, detail),
        }
    }

    /// The entries from position `at` on, at most a page of them.
    async fn following(&self, session: &SessionId, at: u64) -> Vec<Entry> {
        let page = u64::from(MAX_TRANSCRIPT);
        let mut read = self.read_transcript(session, MAX_TRANSCRIPT, None).await;

        // The tail starts past `at`, so a page from `at` ends within it.
        if matches!(&read, Ok(Some(tail)) if tail.earlier > at) {
            read = self
                .read_transcript(session, MAX_TRANSCRIPT, Some(at + page))
                .await;
        }

        let Ok(Some(mut read)) = read else {
            return Vec::new();
        };
        let skip = usize::try_from(at.saturating_sub(read.earlier)).unwrap_or(usize::MAX);
        read.entries.drain(..skip.min(read.entries.len()));
        read.entries
    }

    /// The visible conversation in chronological order for a different agent.
    pub(super) async fn conversation(&self, source: &SessionId) -> Result<Vec<Entry>> {
        let mut before = None;
        let mut entries = Vec::new();
        let mut bytes = 0usize;

        loop {
            let Some(page) = self.read_transcript(source, MAX_TRANSCRIPT, before).await? else {
                ensure!(
                    before.is_none(),
                    "the earlier session disappeared during conversion"
                );
                break;
            };
            for mut entry in page.entries.into_iter().rev() {
                match entry.kind {
                    EntryKind::User => {
                        // Only the user's own words can become a user message. Other
                        // sessions and child agents also arrive in User entries.
                        entry.text = crate::tags::own_words(&crate::tags::untagged(&entry.text))
                            .lines()
                            .filter(|line| !line.trim().starts_with("[image: image-"))
                            .collect::<Vec<_>>()
                            .join("\n");
                    }
                    EntryKind::Agent => (),
                    _ => continue,
                }
                if entry.text.trim().is_empty() {
                    continue;
                }
                // Refuse an oversized import rather than silently dropping the oldest turns.
                bytes = bytes.saturating_add(entry.text.len() + size_of::<Entry>());
                ensure!(
                    bytes <= 32 * 1024 * 1024,
                    "the conversation is too large to convert"
                );
                entries.push(entry);
            }
            if page.at_start {
                break;
            }
            ensure!(
                page.earlier > 0 && before.is_none_or(|n| page.earlier < n),
                "could not read the entire conversation"
            );
            before = Some(page.earlier);
        }

        entries.reverse();
        Ok(entries)
    }

    /// The page that answers for `call` when `read`, the one asked for, does
    /// not: positions move when a file reading puts a late call where it
    /// started. At `Full` it is the call's entry. Below, a reader opens a fold
    /// by its `last` entries and first call, so it is the `last` entries from
    /// the call on, or from where its fold starts. Entries are numbered where
    /// they are now. `None` keeps `read`: it answers already, or the session
    /// has no such call.
    pub(super) async fn page_of_call(
        &self,
        session: &SessionId,
        read: &TranscriptPage,
        call: u32,
        last: u32,
        before: Option<u64>,
        detail: Detail,
    ) -> Option<TranscriptPage> {
        // The page's first call, when it is the one asked for.
        let first = (read.earlier..)
            .zip(&read.entries)
            .find(|(_, entry)| entry.kind == EntryKind::Tool)
            .filter(|(_, entry)| holds(entry, call))
            .map(|(at, _)| at);
        if detail == Detail::Full && read.entries.iter().any(|entry| holds(entry, call)) {
            return None;
        }

        let (at, end) = match first {
            Some(at) if detail != Detail::Full => {
                let tail = self.page(session, 1, None).await?;
                (at, tail.earlier + tail.entries.len() as u64)
            }
            _ => self.search(session, call, before).await?,
        };
        let (start, last) = if detail == Detail::Full {
            (at, 1)
        } else {
            let last = u64::from(last.clamp(1, MAX_TRANSCRIPT));
            let fold = self.fold_of(session, call, at, end, detail).await?;
            let read_end = read.earlier + read.entries.len() as u64;
            // A page that starts at the call or before it, within the fold, is
            // the fold's, cut where a page ended.
            if first == Some(at) && read.earlier >= fold.start && read_end <= fold.end {
                return None;
            }

            // A reader that asks for as many entries as the fold has from
            // the call on shows the fold that starts there.
            let start = if fold.end - fold.start != last && fold.end - at == last {
                at
            } else {
                fold.start.max((at + 1).saturating_sub(last))
            };

            (start, last)
        };
        let len = usize::try_from(last).ok()?;
        let mut page = self
            .page(session, len, Some(start.saturating_add(last).min(end)))
            .await?;
        let skip = usize::try_from(start.saturating_sub(page.earlier))
            .unwrap_or(usize::MAX)
            .min(page.entries.len());
        page.entries.drain(..skip);
        page.earlier += skip as u64;
        page.at_start &= skip == 0;

        page.entries
            .iter()
            .any(|entry| holds(entry, call))
            .then_some(page)
    }

    async fn page(
        &self,
        session: &SessionId,
        last: usize,
        before: Option<u64>,
    ) -> Option<TranscriptPage> {
        self.transcript_window(session, last, before, None, false)
            .await
            .inspect_err(|e| log::debug!("a call was not looked for: {e:#}"))
            .ok()?
    }

    /// `find_call`, but not again for a call it did not find in the session
    /// as it is.
    async fn search(
        &self,
        session: &SessionId,
        call: u32,
        before: Option<u64>,
    ) -> Option<(u64, u64)> {
        // Read ahead of the search: a change during it asks for another.
        let version = self.version(session).await;
        let missed = |(id, hash, seen): &(SessionId, u32, Version)| {
            id == session && *hash == call && *seen == version
        };
        if crate::lock(&self.misses).iter().any(missed) {
            return None;
        }

        let found = self.find_call(session, call, before).await?;
        if found.is_none() {
            let mut misses = crate::lock(&self.misses);
            misses.retain(|(id, hash, _)| id != session || *hash != call);
            misses.push_back((session.clone(), call, version));
            if misses.len() > MISSES_KEPT {
                misses.pop_front();
            }
        }

        found
    }

    async fn version(&self, session: &SessionId) -> Version {
        let live = self.sessions.get(session).map(|found| {
            watched::read(&found.live, |live| {
                (live.retained_range().0, live.agent_session.clone())
            })
        });
        let (dropped, agent_session) = live.unwrap_or_default();
        let id = agent_session.unwrap_or_else(|| session.clone());
        let claude = self.listings.external().file(&id).await.ok().flatten();
        let stores = self.listings.stores().clone();
        let files = spawn_blocking(move || {
            let Some(file) = claude.or_else(|| stores.session_file(&id)) else {
                return [None; 2];
            };
            [wal_path(&file), file].map(|file| {
                let meta = std::fs::metadata(file).ok()?;
                Some((meta.modified().ok()?, meta.len()))
            })
        })
        .await
        .unwrap_or_default();

        Version { dropped, files }
    }

    /// Where `call` is, the nearest to `before` when it is there more than
    /// once, and where the session ends: the live entries first, then the
    /// agent's file, a page at a time from the end. `None` when a read
    /// failed, `Some(None)` when the call is not there.
    async fn find_call(
        &self,
        session: &SessionId,
        call: u32,
        before: Option<u64>,
    ) -> Option<Option<(u64, u64)>> {
        #[cfg(test)]
        self.searches
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let asked = before.unwrap_or(u64::MAX);
        let mut cursor = None;
        let mut found: Option<u64> = None;
        let mut end = 0;

        loop {
            let page = self.page(session, SEARCH_PAGE, cursor).await?;
            end = end.max(page.earlier + page.entries.len() as u64);

            for (at, entry) in (page.earlier..).zip(&page.entries) {
                if holds(entry, call)
                    && found.is_none_or(|best| at.abs_diff(asked) < best.abs_diff(asked))
                {
                    found = Some(at);
                }
            }

            // Every entry still to read is farther than this one.
            let near =
                found.is_some_and(|at| at.abs_diff(asked) <= asked.saturating_sub(page.earlier));
            let done = page.at_start
                || page.earlier == 0
                || page.entries.is_empty()
                || cursor.is_some_and(|cursor| page.earlier >= cursor);

            if near || done {
                return Some(found.map(|at| (at, end)));
            }

            cursor = Some(page.earlier);
        }
    }

    /// The positions of the fold that holds the call at `at` and starts no
    /// earlier than any call before it, in a session that ends at `end`: a
    /// turn's fold for `Runs`, a run's for `Slim`.
    async fn fold_of(
        &self,
        session: &SessionId,
        asked: u32,
        at: u64,
        end: u64,
        detail: Detail,
    ) -> Option<Range<u64>> {
        let around = at.saturating_add(SEARCH_PAGE as u64 / 2).min(end);
        let page = self.page(session, SEARCH_PAGE, Some(around)).await?;
        let index = usize::try_from(at.checked_sub(page.earlier)?).ok()?;
        // Lined up again since the call was found: `at` is an old number.
        let call = page.entries.get(index)?.tool.as_ref()?.call;
        if call != asked {
            return None;
        }
        let user = |entry: &Entry| entry.kind == EntryKind::User;
        let from = page
            .entries
            .get(..=index)?
            .iter()
            .rposition(user)
            .unwrap_or(0);
        let next = page.entries[index + 1..].iter().position(user);
        let to = next.map_or(page.entries.len(), |next| index + 1 + next);
        let running = next.is_none()
            && self.sessions.get(session).is_some_and(|found| {
                watched::read(&found.live, |live| turn_runs(&live.info.state))
            });
        let turn_end = if running { End::Running } else { End::Done };
        let level = if detail == Detail::Slim {
            Detail::Runs
        } else {
            Detail::Turns
        };
        let index = index - from;
        let turn = &page.entries[from..to];
        let fold = stretch(turn, index, level, turn_end);
        // A reader names a fold by its first call.
        let call = turn[..index]
            .iter()
            .rposition(|entry| entry.kind == EntryKind::Tool);
        let start = call.map_or(fold.start, |call| fold.start.max(call + 1));
        let base = page.earlier + from as u64;

        Some(base + start as u64..base + fold.end as u64)
    }

    /// The last `last` entries of a session before entry `before`, with how
    /// many come earlier: `None` for a session this node does not have.
    pub(crate) async fn read_transcript(
        &self,
        session: &SessionId,
        last: u32,
        before: Option<u64>,
    ) -> Result<Option<TranscriptPage>> {
        let last = usize::try_from(last.min(MAX_TRANSCRIPT)).unwrap_or(usize::MAX);
        self.transcript_window(session, last, before, None, false)
            .await
    }
}

/// Whether `read` is by itself the fold that starts with `call`, `previous`
/// being the entry ahead of it: then nothing moved and nothing more is read.
/// A fold holds calls and thoughts, a turn's also messages.
pub(super) fn opens_fold(
    read: &TranscriptPage,
    previous: Option<&Entry>,
    call: u32,
    detail: Detail,
) -> bool {
    let aside = |entry: &Entry| {
        entry.kind == EntryKind::Thought
            || (detail != Detail::Slim && entry.kind == EntryKind::Agent)
    };
    let starts = previous.map_or(read.earlier == 0, |previous| !aside(previous));
    let first = read.entries.iter().find(|entry| !aside(entry));

    starts
        && first.is_some_and(|first| holds(first, call))
        && read
            .entries
            .iter()
            .all(|entry| entry.kind == EntryKind::Tool || aside(entry))
}

/// Whether `entry` is the call `call` names.
fn holds(entry: &Entry, call: u32) -> bool {
    entry.kind == EntryKind::Tool && entry.tool.as_ref().is_some_and(|tool| tool.call == call)
}

/// Where a page of `len` entries starting at `earlier` is numbered so that it
/// ends at `before`, when that was asked: a client takes a page that ends
/// elsewhere for no answer and asks no more. Lining the history up again can
/// move the numbering under a client that holds the old one.
pub(super) fn ending_at(before: Option<u64>, earlier: u64, len: usize) -> u64 {
    match before {
        Some(at) if earlier.saturating_add(len as u64) != at => at.saturating_sub(len as u64),
        _ => earlier,
    }
}
