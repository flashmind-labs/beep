//! A session's transcript as the apps and the search index read it.

use super::{
    Session, child_reach,
    detail::{End, project, source_runs, turn_runs},
    family::Family,
    found_sessions::TranscriptPage,
    limits::MAX_TRANSCRIPT,
    listings::Listings,
    sessions::Sessions,
};
use crate::logs::found::wal_path;
use anyhow::{Result, ensure};
use beep_proto::SessionId;
use beep_proto::node::agent::{Detail, Entry, EntryKind, SessionSource, Status};
use beep_proto::watched;
use std::{
    collections::VecDeque,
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
        if let Some(page) = self.loading_page(session, last, before).await {
            return page;
        }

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

    /// A page of a session its agent still loads, from the agent's file: the
    /// live tail holds only what was replayed so far, and drops the oldest of
    /// a long chat before it can be lined up with the file. `None` once the
    /// session has loaded, and for one with nothing in a file.
    async fn loading_page(
        &self,
        session: &Session,
        last: usize,
        before: Option<u64>,
    ) -> Option<TranscriptPage> {
        // An agent without a readable file has only the live tail.
        session.history.as_ref()?;
        let id = watched::read(&session.live, |live| {
            live.agent_session
                .clone()
                .filter(|_| live.status() == Status::Starting)
        })?;
        let mut page = self
            .listings
            .found_transcript(&id, last, before, None, false)
            .await
            .inspect_err(|error| log::warn!("the file of a loading session not read: {error:#}"))
            .ok()
            .flatten()
            .filter(|page| !page.entries.is_empty())?;
        child_reach::show_children(&self.family, session, &mut page.entries);

        Some(page)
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

        let running = match self.sessions.get(session) {
            Some(found) => watched::read(&found.live, |live| turn_runs(&live.info.state)),
            None => self
                .listings
                .outside(session)
                .await
                .is_some_and(|found| source_runs(&SessionSource::External(Box::new(found)))),
        };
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
    /// not hold it: positions move when a file reading puts a late call where
    /// it started. It is the call's entry, numbered where it is now. `None`
    /// keeps `read`: it holds the call, or the session has no such call.
    pub(super) async fn page_of_call(
        &self,
        session: &SessionId,
        read: &TranscriptPage,
        call: u32,
        before: Option<u64>,
    ) -> Option<TranscriptPage> {
        if read.entries.iter().any(|entry| holds(entry, call)) {
            return None;
        }

        let at = self.search(session, call, before).await?;
        let mut page = self.page(session, 1, Some(at.saturating_add(1))).await?;
        let skip = usize::try_from(at.saturating_sub(page.earlier))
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
    async fn search(&self, session: &SessionId, call: u32, before: Option<u64>) -> Option<u64> {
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
    /// once: the live entries first, then the agent's file, a page at a time
    /// from the end. `None` when a read failed, `Some(None)` when the call is
    /// not there.
    async fn find_call(
        &self,
        session: &SessionId,
        call: u32,
        before: Option<u64>,
    ) -> Option<Option<u64>> {
        let asked = before.unwrap_or(u64::MAX);
        let mut cursor = None;
        let mut found: Option<u64> = None;

        loop {
            let page = self.page(session, SEARCH_PAGE, cursor).await?;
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
                return Some(found);
            }

            cursor = Some(page.earlier);
        }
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
