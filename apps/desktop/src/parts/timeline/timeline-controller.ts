// Live controller and store for the Horizontal Session & Prompt Timeline (#781):
// restores from PageCache, fetches dated turns from online machines, refreshes
// affected machines on `agents` topic events (no polling), pages older turns on
// scroll, and opens/reveals the clicked turn in the live session pane below/beside it.

import { createStore } from "zustand";
import { AG, type AgentRow } from "../../stores/agents/agents-state.ts";
import { ensureSessions, sessions, sessionsRead } from "../../stores/agents/sessions.ts";
import { sessionBody } from "../../stores/agents/session-frame-state.ts";
import { windowRequests } from "../../stores/bar/core.ts";
import { homeDataChanged, keep, pages, state, type TimelineArg } from "../../stores/center/state.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import {
  findTurnEntryIndex,
  layoutHorizontalTimeline,
  machineRefreshSince,
  mergeTimelineTurns,
  oldestTurnAt,
  turnKey,
  type HorizontalTimelineLayout,
  type TimelineFilterMode,
  type TimelineOutdatedMachine,
  type TimelineProjectColor,
  type TimelineSplitMode,
  type TimelineTurn,
} from "../../stores/timeline/timeline-state.ts";
import { pageShown } from "../../ui/active.ts";
import { reason } from "../../ui/format.ts";
import { PROJECT_COLORS } from "../../ui/icons.tsx";
import { subscribeChanges, topic } from "../../ui/mesh-events.ts";
import { invoke } from "../../ui/tauri.ts";
import { currentLocation } from "../center/nav.ts";
import { shell } from "../center/window-shell.tsx";
import { onLogDrawn, revealLogUnit } from "../session/logwindow.tsx";
import { loadOlder } from "../session/older.ts";

interface TimelinePageResponse {
  turns: TimelineTurn[];
  more: boolean;
  needs_update: TimelineOutdatedMachine[];
}

export interface TimelineStoreState {
  turns: TimelineTurn[];
  more: boolean;
  needsUpdate: TimelineOutdatedMachine[];
  loading: boolean;
  loadingOlder: boolean;
  error: string | null;
  selectedTurnKey: string | null;
  openSessionId: string | null;
  filter: TimelineFilterMode;
  pxPerMin: number;
  split: TimelineSplitMode;
  /// Incremented when live projects or sessions change so project colors recompute.
  version: number;
}

const INITIAL_LIMIT = 200;
const PAGE_CACHE_KEY = "all";
const MAX_CACHED_TURNS = 400;

export const timelineStore = createStore<TimelineStoreState>(() => ({
  turns: [],
  more: false,
  needsUpdate: [],
  loading: false,
  loadingOlder: false,
  error: null,
  selectedTurnKey: null,
  openSessionId: null,
  filter: "all",
  pxPerMin: 11,
  split: "bottom",
  version: 0,
}));

let mounted = false;
let loadSeq = 0;
let stopReveal: (() => void) | null = null;
const inFlightMachine = new Set<string>();
const pendingMachine = new Set<string>();

function isTimelineActive(): boolean {
  return mounted && currentLocation()?.view === "timeline";
}

function projectColors(): TimelineProjectColor[] {
  const rows = projectRows() ?? [];
  return rows.map((p, index) => ({
    name: p.name,
    color: PROJECT_COLORS[index % PROJECT_COLORS.length],
    folders: p.machines.map(m => ({ machine_id: m.id, folder: m.folder })),
  }));
}

export function deriveTimelineLayout(store: TimelineStoreState, nowMs = Date.now()): HorizontalTimelineLayout {
  return layoutHorizontalTimeline({
    turns: store.turns,
    projects: projectColors(),
    selectedTurnKey: store.selectedTurnKey,
    openSessionId: store.openSessionId,
    filter: store.filter,
    pxPerMin: store.pxPerMin,
    nowMs,
  });
}

export function setTimelineFilter(filter: TimelineFilterMode) {
  timelineStore.setState({ filter });
}

export function setTimelineZoom(pxPerMin: number) {
  timelineStore.setState({ pxPerMin });
}

export function setTimelineSplit(split: TimelineSplitMode) {
  timelineStore.setState({ split });
  shell.setState({ timelineSplit: split });
}

function persistCache(turns: readonly TimelineTurn[]) {
  if (!turns.length) return;
  keep("timeline", PAGE_CACHE_KEY, turns.slice(0, MAX_CACHED_TURNS));
}

function mergeOutdated(
  existing: readonly TimelineOutdatedMachine[],
  incoming: readonly TimelineOutdatedMachine[],
  refreshedMachineId: string | null,
): TimelineOutdatedMachine[] {
  const map = new Map<string, TimelineOutdatedMachine>();
  for (const m of existing) {
    if (refreshedMachineId === null || m.machine_id !== refreshedMachineId) {
      map.set(m.machine_id, m);
    }
  }
  for (const m of incoming) map.set(m.machine_id, m);
  return [...map.values()].sort((a, b) => a.machine_name.localeCompare(b.machine_name));
}

function hydrateFromCache() {
  const cached = pages.get<TimelineTurn[]>("timeline", PAGE_CACHE_KEY);
  if (!Array.isArray(cached) || !cached.length) return;
  const current = timelineStore.getState();
  if (current.turns.length) return;
  timelineStore.setState({ turns: mergeTimelineTurns([], cached) });
}

/// Mounts the Timeline: restores cache immediately, fetches newest turns from online
/// machines, and opens the requested (or newest) turn in the live pane below/beside it.
export async function mountTimeline(arg: TimelineArg | null): Promise<void> {
  mounted = true;
  const seq = ++loadSeq;
  shell.setState({ timelineSplit: timelineStore.getState().split });
  hydrateFromCache();

  const wantedKey = arg?.selected ?? state.timelineSelected ?? timelineStore.getState().selectedTurnKey;
  if (wantedKey) {
    timelineStore.setState({ selectedTurnKey: wantedKey });
    state.timelineSelected = wantedKey;
  }

  const cachedTurns = timelineStore.getState().turns;
  if (cachedTurns.length) {
    const initial = (wantedKey ? cachedTurns.find(t => turnKey(t) === wantedKey) : null) ?? cachedTurns[0];
    if (initial) openTimelineTurn(initial);
  }

  timelineStore.setState(s => ({ loading: s.turns.length === 0, error: null }));

  try {
    const [, page] = await Promise.all([
      ensureSessions().catch(() => []),
      invoke<TimelinePageResponse>("agent_timeline", { limit: INITIAL_LIMIT }),
    ]);
    if (!mounted || seq !== loadSeq) return;

    const merged = mergeTimelineTurns(timelineStore.getState().turns, page.turns);
    const needsUpdate = mergeOutdated([], page.needs_update, null);
    timelineStore.setState({
      turns: merged,
      more: page.more,
      needsUpdate,
      loading: false,
      error: null,
    });
    persistCache(merged);

    if (!merged.length) {
      shell.setState({ timelineHasSession: false });
      return;
    }

    const activeKey = timelineStore.getState().selectedTurnKey;
    const target = (activeKey ? merged.find(t => turnKey(t) === activeKey) : null) ?? merged[0];
    if (target && (!shell.getState().timelineHasSession || activeKey !== turnKey(target))) {
      openTimelineTurn(target);
    }
  } catch (e) {
    if (!mounted || seq !== loadSeq) return;
    timelineStore.setState({ loading: false, error: reason(e) });
  }
}

/// Tears down Timeline subscriptions and active reveal listeners when navigating away.
export function unmountTimeline() {
  mounted = false;
  loadSeq += 1;
  cancelReveal();
  shell.setState({ timelineHasSession: false });
}

/// Refreshes one machine from the start of its oldest running turn (or its newest turn)
/// when its `agents` topic fires while the Timeline and window are visible.
async function refreshMachine(machineId: string): Promise<void> {
  if (!isTimelineActive() || !pageShown()) return;
  if (inFlightMachine.has(machineId)) {
    pendingMachine.add(machineId);
    return;
  }

  inFlightMachine.add(machineId);
  try {
    const since = machineRefreshSince(timelineStore.getState().turns, machineId);
    const page = await invoke<TimelinePageResponse>("agent_timeline", {
      machineId,
      since,
      limit: INITIAL_LIMIT,
    });
    if (!isTimelineActive()) return;

    const merged = mergeTimelineTurns(timelineStore.getState().turns, page.turns);
    const needsUpdate = mergeOutdated(timelineStore.getState().needsUpdate, page.needs_update, machineId);
    timelineStore.setState({ turns: merged, needsUpdate });
    persistCache(merged);
  } catch {
    // Offline or transient failure: keep already-held turns for this machine.
  } finally {
    inFlightMachine.delete(machineId);
    if (pendingMachine.delete(machineId) && isTimelineActive() && pageShown()) {
      void refreshMachine(machineId);
    }
  }
}

/// Loads the next 200 turns older than the oldest held turn when scrolling near the left edge.
export async function loadOlderTimeline(): Promise<void> {
  const cur = timelineStore.getState();
  if (!mounted || cur.loadingOlder || cur.loading || !cur.more) return;
  const before = oldestTurnAt(cur.turns);
  if (before === null) return;

  timelineStore.setState({ loadingOlder: true });
  try {
    const page = await invoke<TimelinePageResponse>("agent_timeline", {
      before,
      limit: INITIAL_LIMIT,
    });
    if (!mounted) return;

    const prevCount = timelineStore.getState().turns.length;
    const merged = mergeTimelineTurns(timelineStore.getState().turns, page.turns);
    timelineStore.setState({
      turns: merged,
      more: page.more && merged.length > prevCount,
      loadingOlder: false,
    });
  } catch {
    if (mounted) timelineStore.setState({ loadingOlder: false });
  }
}

function resolveSessionRow(turn: TimelineTurn, allTurns: readonly TimelineTurn[]): AgentRow {
  const live = sessions.find(s => s.id === turn.session);
  if (live) return live;

  let newest = turn;
  for (const t of allTurns) {
    if (t.session === turn.session && t.at > newest.at) newest = t;
  }

  return {
    machine_id: newest.machine_id,
    machine_name: newest.machine_name,
    id: turn.session,
    agent: newest.agent,
    title: newest.title,
    cwd: newest.cwd,
    status: newest.ended_at === null ? "working" : "ended",
    external: true,
  };
}

function cancelReveal() {
  stopReveal?.();
  stopReveal = null;
}

/// Selects `turn`, opens its session in the live pane below/beside the timeline, and reveals
/// the turn in the conversation (loading older transcript entries if needed, without polling).
export function openTimelineTurn(turn: TimelineTurn) {
  const key = turnKey(turn);
  state.timelineSelected = key;
  timelineStore.setState({ selectedTurnKey: key, openSessionId: turn.session });

  const row = resolveSessionRow(turn, timelineStore.getState().turns);
  const alreadyOpen =
    shell.getState().timelineHasSession
    && AG.open?.session === row.id
    && AG.open?.machine_id === row.machine_id;

  if (!shell.getState().timelineHasSession) {
    shell.setState({ timelineHasSession: true });
  }

  if (!alreadyOpen) {
    windowRequests.notify({ kind: "open-agent", agent: row });
  }

  scheduleTurnReveal(row, turn);
}

function scheduleTurnReveal(row: AgentRow, turn: TimelineTurn) {
  cancelReveal();
  let active = true;
  let running = false;
  let askedOlder = false;
  let unsubscribeLog: (() => void) | null = null;

  const stop = () => {
    active = false;
    unsubscribeLog?.();
    unsubscribeLog = null;
  };
  stopReveal = stop;

  const tryReveal = () => {
    if (!active || running || !isTimelineActive()) {
      if (!active || !isTimelineActive()) stop();
      return;
    }

    const body = sessionBody();
    const page = AG.page;
    const open = AG.open;
    if (!body || !page || !open || open.session !== row.id || open.machine_id !== row.machine_id) {
      return;
    }

    running = true;
    try {
      const index = findTurnEntryIndex(page.entries, page.earlier, turn);
      if (index !== null) {
        const el = revealLogUnit(body, `t${index}`);
        if (el) {
          stop();
          return;
        }
      }

      if (!unsubscribeLog) {
        unsubscribeLog = onLogDrawn(body, tryReveal);
      }

      if (page.earlier > 0 && !askedOlder) {
        askedOlder = true;
        void loadOlder(true).then(() => {
          if (active) tryReveal();
        });
        return;
      }

      if (page.earlier === 0 && page.entries.length > 0 && askedOlder) {
        stop();
      }
    } finally {
      running = false;
    }
  };

  tryReveal();
  const body = sessionBody();
  if (active && body && !unsubscribeLog) {
    unsubscribeLog = onLogDrawn(body, tryReveal);
  }
}

// Live updates driven strictly by `agents` topic events (zero polling).
subscribeChanges(
  topic("agents"),
  {
    deliver: "each",
    receive: event => {
      if (event.machine_id) void refreshMachine(event.machine_id);
    },
  },
  { when: isTimelineActive },
);

const bumpVersion = () => {
  if (!isTimelineActive()) return;
  timelineStore.setState(s => ({ version: s.version + 1 }));
};

homeDataChanged.follow(bumpVersion);
sessionsRead.add(bumpVersion);
