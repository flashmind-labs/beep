// Pure data merging, piecewise time axis (with collapsed quiet stretches),
// horizontal session rows, and vertical row windowing for the Timeline (#781).

import { base, plural } from "../../ui/format.ts";

export type TurnFrom = "user" | "agent" | "node";

export type TurnStopReason =
  | "end_turn"
  | "max_tokens"
  | "max_turn_requests"
  | "refusal"
  | "cancelled"
  | "failed"
  | "other";

export interface TimelineQuestion {
  /// Seconds after `turn.at` when the question was asked.
  asked: number;
  /// Seconds after `turn.at` when answered; null while still waiting.
  answered: number | null;
}

export interface TimelineSteer {
  /// Seconds after `turn.at` when the steer joined the running turn.
  at: number;
  text: string;
}

export interface TimelineTurn {
  machine_id: string;
  machine_name: string;
  session: string;
  agent: string;
  cwd: string;
  title: string | null;
  /// Unix seconds when the prompt was sent.
  at: number;
  from: TurnFrom;
  text: string;
  /// Unix seconds when the turn ended; null while running.
  ended_at: number | null;
  stop: TurnStopReason | null;
  /// Seconds after `at` when each tool call started.
  tools: number[];
  questions: TimelineQuestion[];
  steers: TimelineSteer[];
  reply: string;
  /// The root of the family, for a turn of an agent-started session.
  root: string | null;
  /// What each call in `tools` did, in the same order.
  tool_works: readonly ("edit" | "run" | "read" | "other")[];
  /// What other sessions sent into this turn, seconds after `at`.
  messages: readonly { at: number; from: string; text: string }[];
}

export interface TimelineOutdatedMachine {
  machine_id: string;
  machine_name: string;
}

export interface TimelineProjectColor {
  name: string;
  color: string;
  folders: readonly { machine_id: string; folder: string }[];
}

export type TimelineFilterMode = "all" | "active" | "attention";
export type TimelineSplitMode = "bottom" | "right";
export type TimelineZoom = 6 | 11 | 18;

export type SessionRowState = "asking" | "working" | "failed" | "stopped" | "idle";

export interface TimelineLayoutInput {
  turns: readonly TimelineTurn[];
  projects: readonly TimelineProjectColor[];
  selectedTurnKey: string | null;
  openSessionId: string | null;
  filter: TimelineFilterMode;
  pxPerMin: number;
  nowMs?: number;
}

export interface AxisBand {
  startSec: number;
  endSec: number;
  x: number;
  width: number;
}

export interface AxisGap {
  key: string;
  x: number;
  width: number;
  label: string;
}

export interface AxisTick {
  key: string;
  x: number;
  label: string;
  day: string | null;
}

export interface TimelineBarWait {
  leftPct: number;
  widthPct: number;
}

export interface TimelineBar {
  key: string;
  turn: TimelineTurn;
  x: number;
  width: number;
  label: string;
  detail: string;
  running: boolean;
  asking: boolean;
  failed: boolean;
  stopped: boolean;
  nonUser: boolean;
  selected: boolean;
  toolPcts: number[];
  waits: TimelineBarWait[];
  steerPcts: number[];
}

export interface TimelineSessionRow {
  session: string;
  title: string;
  projectName: string | null;
  agent: string;
  machineName: string;
  color: string;
  state: SessionRowState;
  stateLabel: string;
  open: boolean;
  faint: boolean;
  latestAt: number;
  baselineLeft: number | null;
  baselineWidth: number;
  bars: TimelineBar[];
  newestTurn: TimelineTurn;
}

export interface TimelineCounts {
  all: number;
  active: number;
  attention: number;
}

export interface HorizontalTimelineLayout {
  totalWidth: number;
  nowX: number;
  rowHeight: number;
  totalHeight: number;
  bands: AxisBand[];
  gaps: AxisGap[];
  ticks: AxisTick[];
  rows: TimelineSessionRow[];
  counts: TimelineCounts;
}

export interface VisibleRowsSlice<Row> {
  startIndex: number;
  offsetTop: number;
  rows: Row[];
}

/// How the time axis is cut and labeled; the defaults are the Timeline's.
export interface AxisShape {
  /// Seconds of room before and after each turn.
  padSec: number;
  minBandWidth: number;
  gapWidth: number;
  /// Pixels after the last band.
  trailing: number;
  minWidth: number;
  /// Ticks fall at whole steps after this second; earlier ones are left out.
  origin: number;
  /// A tick's label; null shows the clock and the day.
  tickLabel: ((sec: number) => string) | null;
  /// A tick closer than this to the one before it is left out.
  minTickSpacing: number;
}

const AXIS_SHAPE: AxisShape = {
  padSec: 120, minBandWidth: 96, gapWidth: 84, trailing: 168, minWidth: 600, origin: 0, tickLabel: null, minTickSpacing: 0,
};
const AXIS_LEAD = 24;
/// Seconds between ticks; the first that is at least `TICK_SPACING` pixels wide is used.
const TICK_STEPS = [1, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600];
const TICK_SPACING = 85;
/// The ruler's text, as the styles set it: about this wide per character, and a pill's padding.
const TICK_CHAR_PX = 6, PILL_PADDING_PX = 14;

const textWidth = (text: string) => text.length * TICK_CHAR_PX;

export const ROW_HEIGHT = 44;
const QUIET_SEC = 45 * 60;
const MIN_BAR_WIDTH = 124;
const HARD_MIN_BAR_WIDTH = 28;
const MAX_HELD_TURNS = 2500;
const UNPROJECTED_COLOR = "var(--muted)";

/// Stable key identifying one turn across refreshes and cache restores.
export function turnKey(turn: Pick<TimelineTurn, "machine_id" | "session" | "at">): string {
  return `${turn.machine_id}\n${turn.session}\n${turn.at}`;
}

/// Merges `incoming` turns into `existing`, newest first, deduplicated by `(machine_id, session, at)`.
export function mergeTimelineTurns(
  existing: readonly TimelineTurn[],
  incoming: readonly TimelineTurn[],
): TimelineTurn[] {
  const byKey = new Map<string, TimelineTurn>();
  for (const turn of existing) byKey.set(turnKey(turn), turn);
  for (const turn of incoming) byKey.set(turnKey(turn), turn);

  const merged = [...byKey.values()].sort(
    (a, b) =>
      b.at - a.at
      || a.session.localeCompare(b.session)
      || a.machine_id.localeCompare(b.machine_id),
  );
  return merged.length > MAX_HELD_TURNS ? merged.slice(0, MAX_HELD_TURNS) : merged;
}

/// Returns the unix-second cursor to query `machineId` from on a live `agents` event:
/// the oldest running turn on that machine, else its newest turn, else `null`.
export function machineRefreshSince(turns: readonly TimelineTurn[], machineId: string): number | null {
  let oldestRunning: number | null = null;
  let newestAny: number | null = null;

  for (const turn of turns) {
    if (turn.machine_id !== machineId) continue;
    if (newestAny === null || turn.at > newestAny) newestAny = turn.at;
    if (turn.ended_at === null && (oldestRunning === null || turn.at < oldestRunning)) {
      oldestRunning = turn.at;
    }
  }

  return oldestRunning ?? newestAny;
}

/// Returns the oldest `at` timestamp held, for paging older turns via `before`.
export function oldestTurnAt(turns: readonly TimelineTurn[]): number | null {
  if (!turns.length) return null;
  let oldest = turns[0].at;
  for (const turn of turns) {
    if (turn.at < oldest) oldest = turn.at;
  }
  return oldest;
}

function normalizePath(path: string): string {
  const clean = path.replace(/\\/g, "/").replace(/\/+$/, "");
  return clean || "/";
}

function pathInside(cwd: string, folder: string): boolean {
  const a = normalizePath(cwd);
  const b = normalizePath(folder);
  return a === b || a.startsWith(`${b}/`);
}

function projectFor(
  turn: Pick<TimelineTurn, "machine_id" | "cwd">,
  projects: readonly TimelineProjectColor[],
): { name: string | null; color: string } {
  if (!turn.cwd) return { name: null, color: UNPROJECTED_COLOR };
  let bestLen = -1;
  let best: TimelineProjectColor | null = null;

  for (const project of projects) {
    for (const loc of project.folders) {
      if (loc.machine_id === turn.machine_id && pathInside(turn.cwd, loc.folder)) {
        const len = normalizePath(loc.folder).length;
        if (len > bestLen) {
          bestLen = len;
          best = project;
        }
      }
    }
  }
  if (best) return { name: best.name, color: best.color };

  for (const project of projects) {
    for (const loc of project.folders) {
      if (pathInside(turn.cwd, loc.folder)) {
        const len = normalizePath(loc.folder).length;
        if (len > bestLen) {
          bestLen = len;
          best = project;
        }
      }
    }
  }

  return best ? { name: best.name, color: best.color } : { name: null, color: UNPROJECTED_COLOR };
}

export function formatTurnDuration(durationSec: number): string | null {
  if (!Number.isFinite(durationSec) || durationSec < 1) return null;
  const secs = Math.round(durationSec);
  if (secs < 60) return `${secs} s`;
  const mins = Math.round(secs / 60);
  if (mins < 60) return `${mins} min`;
  const hours = Math.floor(mins / 60);
  const rem = mins % 60;
  return rem > 0 ? `${hours} h ${rem} m` : `${hours} h`;
}

function nonUserPromptLabel(from: TurnFrom): string {
  if (from === "node") return "Continued after restart";
  return "Subagent reported";
}

function formatQuietGap(gapSec: number): string {
  const mins = Math.round(gapSec / 60);
  if (mins < 60) return `${mins} m quiet`;
  const hours = Math.round(gapSec / 3600);
  if (hours < 24) return `${hours} h quiet`;
  const days = Math.round(hours / 24);
  return `${days} d quiet`;
}

function formatClock(sec: number, seconds = false): string {
  return new Date(sec * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: seconds ? "2-digit" : undefined,
    hour12: false,
  });
}

function dayHeading(sec: number, nowMs: number): string {
  const date = new Date(sec * 1000);
  const today = new Date(nowMs);
  const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
  if (date.toDateString() === today.toDateString()) return "Today";
  if (date.toDateString() === yesterday.toDateString()) return "Yesterday";
  return date.toLocaleDateString([], { month: "short", day: "numeric" });
}

function classifySessionState(newest: TimelineTurn): { state: SessionRowState; label: string } {
  if (newest.ended_at === null) {
    const asking = newest.questions.some(q => q.answered === null);
    return asking ? { state: "asking", label: "Asks you" } : { state: "working", label: "Working" };
  }
  if (newest.stop === "failed" || newest.stop === "refusal") {
    return { state: "failed", label: newest.stop === "refusal" ? "Refused" : "Failed" };
  }
  if (newest.stop === "cancelled" || newest.stop === "max_tokens" || newest.stop === "max_turn_requests") {
    return { state: "stopped", label: "Stopped" };
  }
  return { state: "idle", label: "" };
}

function statePriority(state: SessionRowState): number {
  switch (state) {
    case "asking": return 0;
    case "working": return 1;
    case "failed": return 2;
    case "stopped": return 3;
    case "idle": return 4;
  }
}

/// The stretches with turns; quiet ones of `QUIET_SEC` or more part them.
function clusterTurns(turns: readonly TimelineTurn[], nowSec: number, padSec: number) {
  const intervals = turns
    .map(t => {
      const end = t.ended_at === null ? Math.max(nowSec, t.at) : Math.max(t.ended_at, t.at);
      return [t.at - padSec, end + padSec] as const;
    })
    .sort((a, b) => a[0] - b[0]);

  const clusters: { startSec: number; endSec: number }[] = [];
  for (const [startSec, endSec] of intervals) {
    const last = clusters[clusters.length - 1];
    if (!last || startSec - last.endSec >= QUIET_SEC) {
      clusters.push({ startSec, endSec });
    } else {
      last.endSec = Math.max(last.endSec, endSec);
    }
  }

  // Ensure `nowSec` is included in the rightmost band if recent, else keep it as the right anchor.
  if (clusters.length) {
    const rightmost = clusters[clusters.length - 1];
    if (nowSec > rightmost.endSec && nowSec - rightmost.endSec < QUIET_SEC) {
      rightmost.endSec = nowSec + Math.min(60, padSec);
    }
  }

  return clusters;
}

const bandMinutes = (cluster: { startSec: number; endSec: number }) => Math.max(1, (cluster.endSec - cluster.startSec) / 60);

/// The axis that shows all of `turns` in `width` pixels: its scale and its
/// shape, with breaks and short bands narrowed when there are many.
export function fitAxis(turns: readonly TimelineTurn[], nowSec: number, width: number, shape: Pick<AxisShape, "padSec" | "trailing">) {
  const clusters = clusterTurns(turns, nowSec, shape.padSec);
  const gaps = Math.max(0, clusters.length - 1);
  const gapWidth = Math.min(AXIS_SHAPE.gapWidth, Math.floor(width * 0.4 / Math.max(1, gaps)));
  const minBandWidth = Math.min(24, Math.floor(width * 0.4 / Math.max(1, clusters.length)));
  // A pixel per band is room for rounding.
  const room = width - AXIS_LEAD - shape.trailing - gaps * gapWidth - clusters.length;
  let low = 0, high = Math.max(1, room);

  for (let step = 0; step < 40; step++) {
    const pxPerMin = (low + high) / 2;
    const used = clusters.reduce((sum, cluster) => sum + Math.max(minBandWidth, bandMinutes(cluster) * pxPerMin), 0);
    if (used > room) high = pxPerMin;
    else low = pxPerMin;
  }

  return { pxPerMin: low, gapWidth, minBandWidth };
}

/// Builds a piecewise horizontal time axis where active clusters scale at `pxPerMin`
/// and quiet stretches >= 45 min collapse into compact break bands.
export function buildAxis(turns: readonly TimelineTurn[], pxPerMin: number, nowSec: number, nowMs: number, changed: Partial<AxisShape> = {}) {
  const shape = { ...AXIS_SHAPE, ...changed };
  const clusters = clusterTurns(turns, nowSec, shape.padSec);

  let x = AXIS_LEAD;
  const bands: AxisBand[] = [];
  const gaps: AxisGap[] = [];

  clusters.forEach((c, idx) => {
    if (idx > 0) {
      const prev = clusters[idx - 1];
      const gapSec = Math.max(QUIET_SEC, c.startSec - prev.endSec);
      gaps.push({
        key: `gap:${idx}`,
        x,
        width: shape.gapWidth,
        // Empty when its pill would not fit the break.
        label: textWidth(formatQuietGap(gapSec)) + PILL_PADDING_PX > shape.gapWidth ? "" : formatQuietGap(gapSec),
      });
      x += shape.gapWidth;
    }
    const width = Math.max(shape.minBandWidth, Math.round(bandMinutes(c) * pxPerMin));
    bands.push({ startSec: c.startSec, endSec: c.endSec, x, width });
    x += width;
  });

  const totalWidth = Math.max(shape.minWidth, Math.round(x + shape.trailing));

  const xAt = (sec: number): number => {
    for (const b of bands) {
      if (sec <= b.endSec) {
        const clamped = Math.max(b.startSec, sec);
        return b.x + ((clamped - b.startSec) / Math.max(1, b.endSec - b.startSec)) * b.width;
      }
    }
    const last = bands[bands.length - 1];
    return last ? last.x + last.width : AXIS_LEAD;
  };

  const stepSec = TICK_STEPS.find(step => step / 60 * pxPerMin >= TICK_SPACING) ?? TICK_STEPS[TICK_STEPS.length - 1];
  const ticks: AxisTick[] = [];
  let prevDay = "";
  let prevX = -Infinity;

  for (const b of bands) {
    const first = shape.origin + Math.ceil((Math.max(b.startSec, shape.origin) - shape.origin) / stepSec) * stepSec;
    for (let ts = first; ts <= b.endSec; ts += stepSec) {
      const tx = xAt(ts);
      if (tx - prevX < shape.minTickSpacing) continue;
      const day = shape.tickLabel ? "" : dayHeading(ts, nowMs);
      const showDay = day !== prevDay;
      const label = shape.tickLabel ? shape.tickLabel(ts) : formatClock(ts, stepSec < 60);
      // Both are centered on their place: a tick whose text reaches a pill is left out.
      const half = textWidth(showDay && day ? `${day} ${label}` : label) / 2;
      const covered = gaps.some(gap => gap.label
        && Math.abs(tx - gap.x - gap.width / 2) < half + (textWidth(gap.label) + PILL_PADDING_PX) / 2);
      if (covered) continue;
      prevX = tx;
      prevDay = day;
      ticks.push({ key: `tick:${ts}`, x: tx, label, day: showDay ? day : null });
    }
  }

  const nowX = xAt(nowSec);
  return { bands, gaps, ticks, totalWidth, nowX, xAt };
}

/// Lays out sessions as horizontal rows with turn bars along a piecewise time axis.
export function layoutHorizontalTimeline(input: TimelineLayoutInput): HorizontalTimelineLayout {
  const nowMs = input.nowMs ?? Date.now();
  const nowSec = Math.floor(nowMs / 1000);
  const { turns, projects, selectedTurnKey, openSessionId, filter, pxPerMin } = input;

  if (!turns.length) {
    return {
      totalWidth: 640,
      nowX: 560,
      rowHeight: ROW_HEIGHT,
      totalHeight: 0,
      bands: [],
      gaps: [],
      ticks: [],
      rows: [],
      counts: { all: 0, active: 0, attention: 0 },
    };
  }

  // Group turns by session id (a session moved across machines stays one row).
  const bySession = new Map<string, TimelineTurn[]>();
  for (const turn of turns) {
    const list = bySession.get(turn.session);
    if (list) list.push(turn);
    else bySession.set(turn.session, [turn]);
  }

  interface GroupedSession {
    session: string;
    turns: TimelineTurn[];
    newest: TimelineTurn;
    state: SessionRowState;
    stateLabel: string;
    latestAt: number;
    projectName: string | null;
    color: string;
  }

  const grouped: GroupedSession[] = [];
  let activeCount = 0;
  let attentionCount = 0;

  for (const [session, list] of bySession) {
    list.sort((a, b) => a.at - b.at);
    const newest = list[list.length - 1];
    const { state, label } = classifySessionState(newest);
    if (state === "asking" || state === "working") activeCount += 1;
    if (state === "asking" || state === "failed") attentionCount += 1;
    const proj = projectFor(newest, projects);
    const latestAt = newest.ended_at === null ? nowSec : Math.max(newest.ended_at, newest.at);

    grouped.push({
      session,
      turns: list,
      newest,
      state,
      stateLabel: label,
      latestAt,
      projectName: proj.name,
      color: proj.color,
    });
  }

  const counts: TimelineCounts = {
    all: grouped.length,
    active: activeCount,
    attention: attentionCount,
  };

  const filtered = grouped.filter(g => {
    if (filter === "active") return g.state === "asking" || g.state === "working";
    if (filter === "attention") return g.state === "asking" || g.state === "failed";
    return true;
  });

  filtered.sort(
    (a, b) =>
      statePriority(a.state) - statePriority(b.state)
      || b.latestAt - a.latestAt
      || a.session.localeCompare(b.session),
  );

  const visibleTurns = filtered.flatMap(g => g.turns);
  const axis = buildAxis(visibleTurns.length ? visibleTurns : turns, pxPerMin, nowSec, nowMs);

  const rows: TimelineSessionRow[] = filtered.map(g => {
    const open = openSessionId === g.session;
    const faint = openSessionId !== null && !open;
    const title = g.newest.title?.trim() || base(g.newest.cwd) || g.session.slice(0, 8);

    const bars: TimelineBar[] = g.turns.map((t, idx) => {
      const running = t.ended_at === null;
      const endSec = running ? Math.max(nowSec, t.at) : Math.max(t.ended_at!, t.at);
      const dur = Math.max(1, endSec - t.at);
      const x1 = axis.xAt(t.at);
      const x2 = axis.xAt(endSec);
      const desiredWidth = Math.max(MIN_BAR_WIDTH, x2 - x1);
      const nextTurn = g.turns[idx + 1];
      const maxBeforeNext = nextTurn ? axis.xAt(nextTurn.at) - x1 - 4 : Infinity;
      const width = Math.max(HARD_MIN_BAR_WIDTH, Math.min(desiredWidth, maxBeforeNext));
      const tKey = turnKey(t);
      const isUser = t.from === "user";
      const durText = formatTurnDuration(dur);
      const detail = [
        t.tools.length ? plural(t.tools.length, "tool", "tools") : null,
        durText,
      ].filter(Boolean).join(" · ");

      const toolPcts = t.tools.map(sec => Math.min(98, Math.max(2, (sec / dur) * 100)));
      const steerPcts = t.steers.map(s => Math.min(96, Math.max(6, (s.at / dur) * 100)));
      const waits: TimelineBarWait[] = t.questions.map(q => {
        const qs = Math.min(dur, Math.max(0, q.asked));
        const qe = Math.min(dur, Math.max(qs, q.answered ?? dur));
        const leftPct = (qs / dur) * 100;
        const widthPct = Math.max(4, ((qe - qs) / dur) * 100);
        return { leftPct, widthPct: Math.min(100 - leftPct, widthPct) };
      });

      return {
        key: tKey,
        turn: t,
        x: x1,
        width,
        label: isUser ? (t.text.trim() || "Prompt") : nonUserPromptLabel(t.from),
        detail,
        running,
        asking: running && t.questions.some(q => q.answered === null),
        failed: t.stop === "failed" || t.stop === "refusal",
        stopped: t.stop === "cancelled" || t.stop === "max_tokens" || t.stop === "max_turn_requests",
        nonUser: !isUser,
        selected: selectedTurnKey === tKey,
        toolPcts,
        waits,
        steerPcts,
      };
    });

    const baselineLeft = bars.length > 1 ? bars[0].x : null;
    const lastBar = bars[bars.length - 1];
    const baselineWidth = baselineLeft !== null && lastBar
      ? Math.max(0, lastBar.x + lastBar.width - baselineLeft)
      : 0;

    return {
      session: g.session,
      title,
      projectName: g.projectName,
      agent: g.newest.agent,
      machineName: g.newest.machine_name,
      color: g.color,
      state: g.state,
      stateLabel: g.stateLabel,
      open,
      faint,
      latestAt: g.latestAt,
      baselineLeft,
      baselineWidth,
      bars,
      newestTurn: g.newest,
    };
  });

  return {
    totalWidth: axis.totalWidth,
    nowX: axis.nowX,
    rowHeight: ROW_HEIGHT,
    totalHeight: rows.length * ROW_HEIGHT,
    bands: axis.bands,
    gaps: axis.gaps,
    ticks: axis.ticks,
    rows,
    counts,
  };
}

/// A place on an axis that holds at any scale: how far into which band, and
/// the pixels past it (a break does not scale).
export interface AxisAnchor {
  band: number;
  fraction: number;
  extra: number;
}

export function anchorAt(bands: readonly AxisBand[], x: number): AxisAnchor {
  const band = Math.max(0, bands.findLastIndex(b => b.x <= x));
  const { x: left, width } = bands[band] ?? { x: 0, width: 1 };
  const fraction = Math.min(1, Math.max(0, (x - left) / width));

  return { band, fraction, extra: x - left - fraction * width };
}

export function anchorX(bands: readonly AxisBand[], anchor: AxisAnchor): number {
  const band = bands[Math.min(anchor.band, bands.length - 1)];
  return band ? band.x + anchor.fraction * band.width + anchor.extra : 0;
}

/// Slices only the rows near the vertical viewport so hundreds of sessions stay smooth.
export function visibleRows<Row>(
  rows: readonly Row[],
  rowHeight: number,
  scrollTop: number,
  viewportHeight: number,
  overscanRows = 6,
): VisibleRowsSlice<Row> {
  const startIndex = Math.max(0, Math.floor(scrollTop / rowHeight) - overscanRows);
  const endIndex = Math.min(
    rows.length,
    Math.ceil((scrollTop + Math.max(viewportHeight, rowHeight * 8)) / rowHeight) + overscanRows,
  );
  return {
    startIndex,
    offsetTop: startIndex * rowHeight,
    rows: rows.slice(startIndex, endIndex),
  };
}

/// Matches a Timeline turn to an entry index inside a loaded transcript (`page.entries`, offset `page.earlier`).
/// Prefers exact `sent_at === turn.at`; falls back to normalized prompt text when entries are undated.
export function findTurnEntryIndex(
  entries: readonly { kind: string; text: string; sent_at?: number | null }[],
  earlier: number,
  turn: Pick<TimelineTurn, "at" | "text" | "from">,
): number | null {
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    if (entry.kind === "user" && entry.sent_at === turn.at) {
      return earlier + i;
    }
  }

  // Fallback for undated external/saved sessions when we know the user's prompt text.
  const needle = normalizeWords(turn.text);
  if (turn.from !== "user" || !needle) return null;

  const hasDated = entries.some(e => e.kind === "user" && typeof e.sent_at === "number" && e.sent_at > 0);
  if (hasDated) return null;

  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i];
    if (entry.kind !== "user") continue;
    const hay = normalizeWords(entry.text);
    if (hay === needle || hay.includes(needle) || (hay.length >= 16 && needle.startsWith(hay))) {
      return earlier + i;
    }
  }

  return null;
}

function normalizeWords(text: string): string {
  return text.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim().toLowerCase();
}
