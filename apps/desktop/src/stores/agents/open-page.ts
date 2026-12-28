import type { AgentPage, AgentRow } from "./agents-state.ts";
import { joinRuns, type Run } from "./older-state.ts";
import { endedPage } from "./reconnect-state.ts";
import { sessionKey } from "./conversation-state.ts";

// The open session's page, with the one place that changes it. `AG.page` reads it. A page is
// replaced, never changed in place, as `transcripts` may hold the same object. This module
// imports no views, so the modules that write the page can import it without a cycle.

let page: AgentPage | null = null;

/// The open session's page, null when none is open.
export const currentPage = () => page;

/// The message each session was started with, by session, until its machine logs one.
const firstMessages = new Map<string, string>();

export function setFirstMessage(s: { machine_id: string; id: string }, text: string) {
  firstMessages.set(sessionKey(s), text);
}

/// `page` with the message its session was started with, while its machine has logged nothing.
function withFirstMessage(page: AgentPage): AgentPage {
  const key = sessionKey(page.session), first = firstMessages.get(key);
  if (!first) return page;

  if (page.entries.length || page.earlier) {
    firstMessages.delete(key);
    return page;
  }

  return { ...page, entries: [{ kind: "user", text: first }] };
}

/// The page to hold once `fresh` came: joined on `held`, or alone when it replaces it, with the
/// message its session was started with while its machine has logged nothing.
function heldPage(held: AgentPage | null, fresh: AgentPage, replace: boolean): AgentPage {
  const page = withFirstMessage(fresh);
  return replace ? page : joinRuns(held, page);
}

/// Merging a session row onto a kept page that is no longer followed: whichever has newer
/// `last_activity` gives the status, title and question, a minimal notice row keeps the kept
/// folder and title, reviving an ended session clears its ending error, and steers held before it
/// stopped following are gone.
function unfollowedPage(s: AgentRow, kept: AgentPage): AgentPage {
  const newerKept = !!s.last_activity && (kept.session.last_activity ?? 0) > s.last_activity;
  const session = newerKept
    ? { ...s, ...kept.session, cwd: kept.session.cwd || s.cwd }
    : {
      ...kept.session, ...s,
      cwd: s.cwd || kept.session.cwd,
      title: s.title === undefined ? kept.session.title : s.title,
      question: s.question === undefined ? (s.status === "asking" ? kept.session.question : null) : s.question,
    };
  const revived = kept.session.status === "ended" && session.status !== "ended";

  return { ...kept, session, ...(revived ? { error: null } : {}), queued: 0, queued_messages: [] };
}

/// The page a session opens with: the one held in `transcripts`, or the kept log's when it has
/// entries and reaches further back, with the newest held joined on. An empty kept log has nothing
/// drawn to reuse, and an unfollowed page takes the opening row's current status.
export function openingPage(s: AgentRow, log: AgentPage | null, cached: AgentPage | null, followed: boolean): { held: AgentPage | null; live: boolean } {
  const live = !!cached && followed;
  const hasLog = !!log?.entries.length;
  const joined = !hasLog || (cached && cached.earlier <= log.earlier)
    ? cached
    : cached ? joinRuns(log, cached) : log;
  const held = joined && !live ? unfollowedPage(s, joined) : joined;

  return { held, live };
}

/// Opens `s` on `held`, or on an empty page.
export function openPage(s: AgentRow, held: AgentPage | null) {
  page = withFirstMessage(held ?? { session: s, plan: [], entries: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 0, usage: null });
}

/// No session is open.
export function clearPage() { page = null; }

/// Puts `next` in place, for `AG.page = ...` where a test sets the scene.
export function setPage(next: AgentPage | null) { page = next; }

/// Takes the update `fresh` into the page.
export function mergePage(fresh: AgentPage, replace: boolean): AgentPage {
  return page = heldPage(page, fresh, replace);
}

/// The page kept on disk replaces the empty or stale one, under the session row it opened with,
/// keeping any contiguous earlier entries already shown, and the steers it held went long ago.
export function adoptKeptPage(kept: AgentPage) {
  if (!page) return;
  const joined = page.entries.length && page.earlier < kept.earlier ? joinRuns(page, kept) : kept;
  page = unfollowedPage(page.session, joined);
}

/// Refreshes an unfollowed open page from a newer session row, clearing stale steers and ending errors.
export function refreshUnfollowedPage(s: AgentRow) {
  if (page) page = unfollowedPage(s, page);
}

/// Changes the open page in place of what it shows, as when a row's body came.
export function changePage(change: (page: AgentPage) => AgentPage) {
  if (page) page = change(page);
}

/// The older entries `run` read join the page.
export function takeEarlier(run: Run) {
  if (page) page = { ...page, ...run };
}

/// The session row the page shows; reviving an ended session clears its ending error.
export function setPageSession(s: AgentRow) {
  if (page) page = { ...page, session: s, ...(page.session.status === "ended" && s.status !== "ended" ? { error: null } : {}) };
}

/// The session ended with its machine: no turn runs on.
export function endPage() {
  if (page) page = endedPage(page);
}

/// Replaces the open page's queued messages before the next push confirms them.
export function setPageQueued(queued_messages: string[]) {
  if (page) page = { ...page, queued: queued_messages.length, queued_messages };
}

/// The open question was answered.
export function clearQuestion() {
  if (page) page = { ...page, session: { ...page.session, question: null, status: "working" } };
}

/// A message just sent shows in the log before its machine logs it.
export function appendEntry(entry: AgentPage["entries"][number]) {
  if (page) page = { ...page, entries: [...page.entries, entry] };
}

/// Takes out `entry`, not the last, as a read may have drawn more since.
export function removeEntry(entry: AgentPage["entries"][number]) {
  if (page?.entries.includes(entry)) page = { ...page, entries: page.entries.filter(en => en !== entry) };
}
