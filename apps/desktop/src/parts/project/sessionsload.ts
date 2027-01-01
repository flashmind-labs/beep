// Reading a project's sessions: kept per project, pushed by the machines, and listed for the rail.
import { retitled, type Retitled } from "../../stores/agents/conversation-state.ts";
import { moveStore } from "../../stores/agents/move-store.ts";
import { sessionVisible } from "../../stores/agents/closing.ts";
import { AG, type AgentRow } from "../../stores/agents/agents-state.ts";
import { familyStore } from "../../stores/agents/family.ts";
import { mergeFamily } from "../../stores/agents/family-state.ts";
import { isNativeSession } from "../../stores/agents/native-session-state.ts";
import { subitems } from "../../stores/agents/nesting-state.ts";
import { sessions } from "../../stores/agents/sessions.ts";
import { runningKey, sessionIdle } from "../../stores/agents/running-state.ts";
import { Changes } from "../../ui/pagecache.ts";
import { invoke, listen } from "../../ui/tauri.ts";
import { projectRunning, projectPastSessions, nextSessions, parseSessionsPage, type SessionList, type SessionRow } from "../../stores/project/projects-state.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import { state, pages, keep, sessionsOf, peekSessions, sessionsDue, sessionsChanged } from "../../stores/center/state.ts";
import { currentLocation } from "../center/nav.ts";
import { railProject, shell } from "../center/window-shell.tsx";

/// Whether the sessions of each project changed since they were read.
export const sessionChanges = new Changes();

/// Projects where at least one machine still has older past sessions to load.
const moreSessions = new Set<string>();
/// Projects currently loading an older page of past sessions.
const loadingMore = new Set<string>();

export const hasMoreSessions = (name: string) => moreSessions.has(name);
export const loadingMoreSessions = (name: string) => loadingMore.has(name);

/// The sidebar and keyboard navigation use the same order within each group.
export function railSessions(name: string, open: string | null) {
  const rows = projectRows();
  const index = rows?.findIndex(row => row.name === name) ?? -1;
  const p = rows?.[index];
  if (!p) return null;
  const sessions = sessionsOf(name);
  if ((sessions === undefined || sessionsDue.has(name)) && p.imported) loadSessions(name);
  const running = runningOf(p, sessions);
  const past = projectPastSessions(sessions, running, moved()).filter(sessionVisible);

  return {
    project: p,
    under: subitems([...running, ...past], startedSessions(), open),
    index,
    running,
    past,
    more: moreSessions.has(name),
    loadingMore: loadingMore.has(name),
    loadMore: () => void loadMoreSessions(name),
  };
}

/// The sessions that may list under a chat: the live ones, and the open chat's finished ones.
function startedSessions() {
  const family = familyStore.getState();
  return mergeFamily(sessions, family?.open === AG.open ? family.agents : [])
    .filter(s => !s.reviewer && !isNativeSession(s.id) && sessionVisible(s));
}

const moved = () => [...moveStore.getState().records.values()];

const runningOf = (p: Parameters<typeof projectRunning>[0], sessions: SessionRow[] | undefined) =>
  projectRunning(p, state.home?.running, sessions, moved()).filter(sessionVisible).toSorted(railOrder);

/// The sessions of project `name` that run now, in the rail's order. Its kept list counts only while
/// it is current: a hidden rail's still has those that ended since.
export function runningNow(name: string) {
  const p = projectRows()?.find(row => row.name === name);
  return p ? runningOf(p, current.has(name) ? sessionsOf(name) : undefined) : [];
}

type RailPlace = Pick<AgentRow, "machine_id" | "id" | "started_at" | "status" | "subagents">;

function railOrder(a: RailPlace, b: RailPlace) {
  return Number(sessionIdle(a)) - Number(sessionIdle(b)) || (b.started_at ?? 0) - (a.started_at ?? 0) || runningKey(a).localeCompare(runningKey(b));
}

/// The next running session in the rail's order, wrapping around after the last.
export function nextRunning(name: string, s: RailPlace) {
  const running = runningNow(name).filter(row => runningKey(row) !== runningKey(s));
  return running.find(row => railOrder(s, row) < 0) ?? running[0] ?? null;
}

/// The projects whose sessions are being read, and those to read again on the
/// next draw.
export const readingSessions = new Set<string>();
const sessionReads = new Map<string, Promise<void>>();
export async function loadSessions(name: string): Promise<void> {
  const pending = sessionReads.get(name);
  if (pending) { await pending; if (sessionsDue.has(name)) return loadSessions(name); return; }
  const read = readSessions(name).finally(() => sessionReads.delete(name));
  sessionReads.set(name, read);
  return read;
}
/// The `session-list` events seen for each project, so a read that was out when one came is dropped.
const sessionPushes = new Map<string, number>();

/// The projects whose list native holds and pushes for this window.
const held = new Set<string>();
/// Those whose list came since, by a read or a push, so it is as the machines have it.
const current = new Set<string>();
/// The forgets sent and not yet done, so a read after one cannot overtake it.
const forgetting = new Map<string, Promise<unknown>>();

// The lists themselves come as `session-list` events; a reconnect asks open lists again and
// marks the rest due when next shown.
listen("reconnected", () => {
  sessionChanges.changed();
  current.clear();
  for (const name of held) {
    sessionsDue.add(name);
    void loadSessions(name);
  }
});

let releaseQueued = false;

/// Lets native drop the list of every project that neither the page nor the rail shows. It sends
/// no more pushes for it, so the project reads again when shown. An open page is never let go,
/// however long it stays open. Checks run in a microtask so a page-to-session navigation finishes
/// setting the project rail before deciding whether the project left view. A project whose read is
/// out is let go when it ends: native takes the two calls on different threads, so a forget sent
/// now could be heard before the read.
export function releaseSessions(_page?: string | null) {
  if (releaseQueued) return;
  releaseQueued = true;
  queueMicrotask(() => {
    releaseQueued = false;
    const page = shownPage();
    const rail = railProject(shell.getState().side.rail);

    for (const name of [...held]) {
      if (name === page || name === rail || readingSessions.has(name)) continue;

      held.delete(name);
      current.delete(name);
      moreSessions.delete(name);
      sessionsDue.add(name);
      const sent = invoke("project_sessions_forget", { project: name }).catch(e => console.warn("project sessions forget:", e))
        .finally(() => { if (forgetting.get(name) === sent) forgetting.delete(name); });
      forgetting.set(name, sent);
    }
  });
}
const shownPage = () => currentLocation()?.view === "projects" ? state.picked : null;
shell.subscribe(() => releaseSessions());

function setMore(name: string, more: boolean) {
  if (more) moreSessions.add(name);
  else moreSessions.delete(name);
}

/// Loads the next page of older past sessions for project `name`.
export async function loadMoreSessions(name: string): Promise<void> {
  if (loadingMore.has(name) || !moreSessions.has(name)) return;
  const pushes = sessionPushes.get(name) ?? 0;
  loadingMore.add(name);
  drawSessions(name);

  try {
    const raw = await invoke<unknown>("project_sessions_more", { project: name });
    if ((sessionPushes.get(name) ?? 0) !== pushes) return;
    const page = parseSessionsPage(raw);
    if (!page) return;
    setMore(name, page.more);
    showSessions(name, nextSessions(sessionsOf(name), page.sessions).list, true);
  } catch (e) {
    console.warn("project sessions more:", e);
  } finally {
    loadingMore.delete(name);
    drawSessions(name);
  }
}

async function readSessions(name: string) {
  const pushes = sessionPushes.get(name) ?? 0;
  readingSessions.add(name);
  sessionsDue.delete(name);
  sessionChanges.read(name);
  let got: SessionRow[] | null = null, more = false, failed = false;

  try {
    await forgetting.get(name);
    held.add(name);
    // Null until every machine answered once: the list comes as a `session-list` event.
    const page = parseSessionsPage(await invoke<unknown>("project_sessions", { project: name }));
    if (page) { got = page.sessions; more = page.more; }
  } catch (e) {
    failed = true;
    console.warn("project sessions:", e);
    sessionChanges.changed();
  } finally {
    readingSessions.delete(name);
    releaseSessions(shownPage());
  }

  // A list pushed while the read was out is newer than its answer.
  if ((sessionPushes.get(name) ?? 0) !== pushes) return;

  if (got) {
    setMore(name, more);
    if (held.has(name)) current.add(name);
  }
  if (got || failed) showSessions(name, nextSessions(sessionsOf(name), got).list, got !== null);
  // The draw drops the Updating note. With no list yet it reads Reading sessions, and a draw
  // would ask again at once.
  else if (sessionsOf(name) !== undefined) drawSessions(name);
}

listen<SessionList>("session-list", ({ payload }) => {
  if (payload.list === "home") return;
  const name = payload.list.project;
  sessionPushes.set(name, (sessionPushes.get(name) ?? 0) + 1);
  setMore(name, Boolean(payload.more));
  if (held.has(name)) current.add(name);
  const next = nextSessions(peekSessions(name), payload.sessions, payload.unanswered);
  showSessions(name, next.list, !payload.unanswered?.length);
});

/// Project `name`'s sessions are `list` now; `read` when the machines gave it, so it is kept.
function showSessions(name: string, list: SessionRow[], read: boolean) {
  if (read) keep("sessions", name, list);
  else pages.hold("sessions", name, list);
  drawSessions(name);
}

function drawSessions(name: string) {
  sessionsChanged.notify(name);
}

// The lists themselves come as `session-list` events, also for agents and moves.
// A title comes with its value, a cleared one with the agent's own: every kept list takes it.
listen<Retitled>("agent-title-changed", ({ payload }) => {
  for (const name of pages.ids("sessions")) {
    const next = retitled(peekSessions(name) ?? [], payload);
    if (next) showSessions(name, next, true);
  }
});
