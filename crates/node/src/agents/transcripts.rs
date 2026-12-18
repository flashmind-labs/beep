//! A session's transcript as the apps and the search index read it.

use super::{
    Session, child_reach, family::Family, found_sessions::TranscriptPage, limits::MAX_TRANSCRIPT,
    listings::Listings, sessions::Sessions,
};
use anyhow::{Result, ensure};
use beep_proto::SessionId;
use beep_proto::node::agent::{Entry, EntryKind};
use beep_proto::watched;
use std::sync::Arc;

/// A session's transcript as the apps and the search index read it: the
/// live entries with their child cards while it runs here, else the file
/// an agent left.
pub(crate) struct Transcripts {
    sessions: Arc<Sessions>,
    listings: Arc<Listings>,
    family: Arc<Family>,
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

/// Where a page of `len` entries starting at `earlier` is numbered so that it
/// ends at `before`, when that was asked: a client takes a page that ends
/// elsewhere for no answer and asks no more. Lining the history up again can
/// move the numbering under a client that holds the old one.
fn ending_at(before: Option<u64>, earlier: u64, len: usize) -> u64 {
    match before {
        Some(at) if earlier.saturating_add(len as u64) != at => at.saturating_sub(len as u64),
        _ => earlier,
    }
}

#[cfg(test)]
#[path = "../tests/agents_transcripts.rs"]
mod tests;
