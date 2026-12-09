// A project manager's turn as an activity log: one line per outcome instead of one row per tool
// call, with a lane for each agent, background command or review it runs beside its own.
// Built from plain steps, so the rules are testable without the log's rows.
import { exitCode } from "./agentlog.ts";
import { plural } from "../../ui/format.ts";

/// What the log needs of an entry of the manager's turn, read once by the caller.
export interface Step {
  at: number;
  /// "say" for the manager's own words, else the kind of tool.
  kind: "say" | "command" | "edit" | "read" | "search" | "web" | "beep" | "mcp" | "other";
  /// The words of a "say", or a tool's one-line label ("Read src/x.rs").
  text: string;
  /// A command's text, or the path a read or edit names.
  target: string;
  /// completed, failed, in_progress, pending, or "" when the entry does not say.
  status: string;
  output: string;
  /// The `description` a harness sends with a command.
  description: string | null;
  diffs: { path: string; added: number; removed: number }[];
  /// The agent a `start_agent` call started: its session, its key, what it is called, and its
  /// state (working, idle, ended). `prompt` is the brief it was given.
  child: { id: string; key: string; name: string; state: string; prompt: string } | null;
  background: boolean;
  review: boolean;
  /// When the entry was sent, in seconds.
  time: number | null;
}

/// What a chip or badge on a line shows; the first four open something.
export type Bit =
  | { kind: "file"; path: string; name: string }
  | { kind: "commit"; hash: string }
  | { kind: "pr" | "issue"; number: number; url: string }
  | { kind: "child"; id: string; key: string; name: string }
  | { kind: "add"; n: number }
  | { kind: "del"; n: number }
  | { kind: "badge"; tone: "ok" | "err" | "mute"; text: string };

/// One lane's mark in the margin of a line: its column and color, whether it runs above and
/// below the line, whether the line's dot sits on it, and a curve to or from the manager's lane.
export interface Slot { col: number; color: number; top: boolean; bot: boolean; dot: boolean; curve: "fork" | "join" | null }

interface Marked { slots: Slot[] }

export interface Line extends Marked {
  kind: "line";
  /// The first call or message the line stands for, which keys it.
  at: number;
  /// The calls behind the line, in order; none for a line made of a message.
  ats: number[];
  /// The lane it sits on: 0 is the manager's, any other a child, background command or review.
  lane: number;
  /// A child lane's name and color; null on the manager's own lane.
  who: string | null;
  color: number;
  text: string;
  bits: Bit[];
  /// A red dot: the call failed.
  failed: boolean;
  time: number | null;
}

export interface Phase extends Marked { kind: "phase"; at: number; text: string }

export interface ActivityLog {
  items: (Line | Phase)[];
  /// The columns the margin needs.
  cols: number;
  steps: number;
  agents: number;
  added: number;
  removed: number;
}

/// A manager's words this short, between two calls, head the work after them.
const PHASE_MAX = 80;

const TEST = /\b(?:cargo\s+(?:test|nextest)|npm\s+(?:run\s+)?test|npx\s+(?:playwright|vitest|jest)|vitest|jest|pytest|go\s+test|node\s+--(?:import\s+\S+\s+)?test|just\s+(?:test|desktop-check))\b/;
const LINT = /\b(?:cargo\s+clippy|eslint|npm\s+run\s+(?:check|lint)|tsc\b|just\s+deps)/;

/// Builds the log of a turn's steps: its lines, in order, and what they add up to.
export function activityLog(steps: readonly Step[]): ActivityLog {
  const items: (Line | Phase)[] = [];
  /// Lanes by id: where each forks and joins, as the index of the item.
  const lanes = new Map<number, { color: number; fork: number; join: number | null; joinAt: number | null; ended: boolean }>();
  const failedCommand = new Map<string, Line>();
  let group: Step[] = [];
  let pending: Step | null = null;
  let nextLane = 1;

  const make = (first: Step, ats: number[], text: string, bits: Bit[] = [], lane = 0, failed = false): Line => ({
    kind: "line", at: first.at, ats, lane, who: null, color: 0, text, bits, failed, time: first.time, slots: [],
  });
  const push = (line: Line) => { items.push(line); return line; };
  const say = (step: Step) => push(make(step, [], step.text.trim()));

  const flush = () => {
    if (!group.length) return;
    const first = group[0], tools = group;
    group = [];
    const ats = tools.map(s => s.at);

    if (first.kind === "edit") {
      const files = new Map<string, { added: number; removed: number }>();
      for (const s of tools) {
        const found = s.diffs.length ? s.diffs : [{ path: s.target, added: 0, removed: 0 }];
        for (const d of found) {
          const cur = files.get(d.path) ?? { added: 0, removed: 0 };
          files.set(d.path, { added: cur.added + d.added, removed: cur.removed + d.removed });
        }
      }
      const bits = [...files].flatMap(([path, n]): Bit[] => [
        { kind: "file", path, name: baseName(path) },
        ...(n.added ? [{ kind: "add", n: n.added } as const] : []), ...(n.removed ? [{ kind: "del", n: n.removed } as const] : []),
      ]);
      push(make(first, ats, files.size > 1 ? `Edited ${files.size} files` : "Edited", bits));
      return;
    }

    const reads = new Set(tools.filter(s => s.kind === "read").map(s => s.target)), searches = tools.filter(s => s.kind === "search").length;
    const dir = commonDir([...reads]);
    const words = [reads.size && `read ${plural(reads.size, "file", "files")}${dir ? ` in ${dir}` : ""}`, searches && `searched ${searches === 1 ? "once" : `${searches} times`}`].filter(Boolean).join(", ");
    push(make(first, ats, capital(words)));
  };

  // Where each child's report lands: the first later call that names its session.
  const reported = (from: number, id: string) => {
    const session = id.split("@")[0];
    return steps.findIndex((s, i) => i > from && !!session && (s.text.includes(session) || s.output.includes(session) || s.target.includes(session)));
  };
  const joins = new Map<number, number[]>();
  const fork = (line: Line, lane: number, color: number, joinStep: number | null, ended: boolean) => {
    lanes.set(lane, { color, fork: items.indexOf(line), join: null, joinAt: joinStep, ended });
    if (joinStep != null) joins.set(joinStep, [...(joins.get(joinStep) ?? []), lane]);
  };

  steps.forEach((step, index) => {
    if (step.kind === "say") {
      flush();
      if (pending) say(pending);
      pending = isPhase(step.text) ? step : null;
      if (!pending) say(step);
      return;
    }

    if (pending) { items.push({ kind: "phase", at: pending.at, text: pending.text.trim().replace(/[.:]$/, ""), slots: [] }); pending = null; }

    if (step.child) {
      flush();
      const kid = step.child, lane = nextLane++, line = push(make(step, [step.at], `Started ${kid.name}`, [{ kind: "child", id: kid.id, key: kid.key, name: kid.name }]));
      const at = reported(index, kid.id);
      const row = { ...make(step, [], firstLine(kid.prompt) || kid.name, [], lane), who: kid.name, color: lane };
      fork(line, lane, lane, at < 0 ? null : at, kid.state !== "working");
      if (kid.prompt.trim()) push(row);
      return;
    }

    if (step.review || (step.background && step.kind === "command")) {
      flush();
      const lane = nextLane++, name = step.review ? "Review" : "Background", line = push(make(step, [step.at], capital(step.description?.trim() || (step.review ? "Asked for a review" : `Started ${firstLine(step.target)} in the background`)), failBits(step), 0, step.status === "failed"));
      const row = { ...make(step, [], step.review ? firstLine(step.output) || "Reviewing" : firstLine(step.target), [], lane), who: name, color: lane, failed: step.status === "failed" };
      fork(line, lane, lane, null, step.status === "completed" || step.status === "failed");
      push(row);
      return;
    }

    const grouped = (step.kind === "read" || step.kind === "search") && step.status === "completed";
    if (grouped && group.length && group[0].kind !== "edit") { group.push(step); return; }
    if (step.kind === "edit" && step.status !== "failed" && group[0]?.kind === "edit") { group.push(step); return; }
    flush();
    if (grouped || (step.kind === "edit" && step.status !== "failed")) { group = [step]; return; }
    push(command(step, failedCommand));
  });

  flush();
  if (pending) say(pending);

  // Each lane's join goes on the line that holds the call that reports it; a lane whose agent is
  // done and was never named runs to the last line. One still working stays open.
  for (const [lane, info] of lanes) {
    const at = [...joins].find(([, ids]) => ids.includes(lane))?.[0];
    const found = at == null ? -1 : items.findIndex(it => it.kind === "line" && it.ats.includes(steps[at].at));
    info.join = found > info.fork ? found : info.ended ? items.length - 1 : null;
  }

  const cols = mark(items, lanes);
  const all = steps.filter(s => s.kind !== "say");
  const lines = items.filter((it): it is Line => it.kind === "line");
  const bits = lines.flatMap(l => l.bits);
  return {
    items, cols, steps: all.length, agents: steps.filter(s => s.child).length,
    added: bits.reduce((n, b) => n + (b.kind === "add" ? b.n : 0), 0), removed: bits.reduce((n, b) => n + (b.kind === "del" ? b.n : 0), 0),
  };
}

/// A call that is none of the grouped kinds, as its own line: the command's rule, the bits its
/// output earns, and "fixed" when it passes after the same command failed.
function command(step: Step, failedCommand: Map<string, Line>): Line {
  const cmd = step.target.replace(/\s+/g, " ").trim(), failed = step.status === "failed";
  const bits: Bit[] = [];
  let text = step.kind === "command" ? `Ran ${clip(firstLine(cmd), 60)}` : step.text;

  if (step.kind === "command") {
    let m: RegExpExecArray | null;
    if (/\bgit\s+commit\b/.test(cmd)) {
      text = "Committed";
      const hash = /^\[[^\]\n]*?\b([0-9a-f]{7,40})\]/m.exec(step.output)?.[1];
      if (hash) bits.push({ kind: "commit", hash });
    } else if (/\bgh\s+pr\s+create\b/.test(cmd)) {
      text = "Opened a pull request";
      if ((m = /(https?:\/\/\S+\/pull\/(\d+))/.exec(step.output))) bits.push({ kind: "pr", number: Number(m[2]), url: m[1] });
    } else if (/\bgh\s+issue\s+create\b/.test(cmd)) {
      text = "Opened an issue";
      if ((m = /(https?:\/\/\S+\/issues\/(\d+))/.exec(step.output))) bits.push({ kind: "issue", number: Number(m[2]), url: m[1] });
    } else if (/\bgit\s+push\b/.test(cmd)) text = "Pushed";
    else if (TEST.test(cmd)) { text = "Ran tests"; bits.push(...testBadge(step)); }
    else if (LINT.test(cmd)) { text = "Ran checks"; bits.push(...lintBadge(step)); }
    else if (failed) bits.push(...failBits(step));
    if (step.description?.trim()) text = step.description.trim();
  } else if (failed) bits.push(...failBits(step));

  const line: Line = { kind: "line", at: step.at, ats: [step.at], lane: 0, who: null, color: 0, text: capital(text), bits, failed, time: step.time, slots: [] };
  const before = failedCommand.get(cmd);

  if (failed) failedCommand.set(cmd, line);
  else if (before && step.status === "completed") { line.bits.unshift({ kind: "badge", tone: "ok", text: "fixed" }); failedCommand.delete(cmd); }

  return line;
}

const sum = (output: string, re: RegExp) => [...output.matchAll(re)].reduce((n, m) => n + Number(m[1]), 0);

function testBadge(step: Step): Bit[] {
  const passed = sum(step.output, /(\d+) passed\b/g) + sum(step.output, /# pass (\d+)/g);
  const failed = sum(step.output, /(\d+) failed\b/g) + sum(step.output, /# fail (\d+)/g);
  if (failed) return [{ kind: "badge", tone: "err", text: `${failed} failed` }];
  if (step.status === "failed") return failBits(step);
  if (step.status !== "completed") return [];
  return [{ kind: "badge", tone: "ok", text: passed ? `${passed} passed` : "passed" }];
}

function lintBadge(step: Step): Bit[] {
  if (step.status === "failed") return failBits(step);
  return step.status === "completed" ? [{ kind: "badge", tone: "ok", text: "clean" }] : [];
}

function failBits(step: Step): Bit[] {
  if (step.status !== "failed") return [];
  const exit = exitCode(step.output, true);
  return [{ kind: "badge", tone: "err", text: exit !== null ? `exit ${exit}` : "failed" }];
}

/// Puts each item's lanes in the margin. A lane takes the lowest column free over its span, so
/// agents that ran one after another share a column. Returns the columns used.
function mark(items: (Line | Phase)[], lanes: Map<number, { color: number; fork: number; join: number | null }>): number {
  const last = items.length - 1;
  const span = [...lanes].map(([id, l]) => ({ id, color: l.color, from: l.fork, to: l.join ?? last, col: 0, open: l.join === null }));
  span.forEach((s, i) => {
    let col = 1;
    while (span.slice(0, i).some(o => o.col === col && o.from <= s.to && s.from <= o.to)) col++;
    s.col = col;
  });

  items.forEach((item, i) => {
    const slots: Slot[] = [];
    if (last >= 0) slots.push({ col: 0, color: 0, top: i > 0, bot: i < last, dot: item.kind === "line" && item.lane === 0, curve: null });

    for (const s of span) {
      if (i < s.from || i > s.to) continue;
      const own = item.kind === "line" && item.lane === s.id;
      slots.push({ col: s.col, color: s.color, top: i > s.from, bot: s.open || i < s.to, dot: own, curve: i === s.from ? "fork" : i === s.to && !s.open && item.kind === "line" && item.lane === 0 ? "join" : null });
    }

    item.slots = slots;
  });

  return Math.max(1, ...span.map(s => s.col + 1));
}

function isPhase(text: string) {
  const t = text.trim();
  return t.length > 0 && t.length <= PHASE_MAX && !t.includes("\n");
}

const firstLine = (text: string) => text.trim().split("\n")[0];
const clip = (text: string, n: number) => text.length > n ? `${text.slice(0, n - 1)}...` : text;
const capital = (text: string) => text ? text[0].toUpperCase() + text.slice(1) : text;
const baseName = (path: string) => path.slice(path.lastIndexOf("/") + 1) || path;

/// The last two folders every path shares ("agents/live"), or "" when they share none.
function commonDir(paths: string[]) {
  const dirs = paths.map(p => p.split("/").slice(0, -1));
  if (!dirs.length) return "";
  let n = dirs[0].length;
  for (const d of dirs) { let i = 0; while (i < n && i < d.length && d[i] === dirs[0][i]) i++; n = i; }
  return dirs[0].slice(0, n).filter(Boolean).slice(-2).join("/");
}
