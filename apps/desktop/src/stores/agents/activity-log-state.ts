// A project manager's work as an activity log: one line per outcome instead of one row per tool
// call, with the lines of each agent, background command or review it starts named after them.
// Built from plain steps, so the rules are testable without rows.
import { exitCode } from "./agentlog.ts";
import { plural } from "../../ui/format.ts";

/// What the log needs of an entry of the session, read once by the caller.
export interface Step {
  at: number;
  /// The place of the turn the entry is in.
  turn: number;
  /// "say" for the manager's own words, "note" for a note of the session, "report" for a child's
  /// report that opens a turn, "adopt" for the note that a session was given to the manager, else
  /// the kind of tool.
  kind: "say" | "note" | "report" | "adopt" | "command" | "edit" | "read" | "search" | "web" | "beep" | "mcp" | "other";
  /// The words of a "say", or a tool's one-line label ("Read src/x.rs").
  text: string;
  /// A command's text, or the path a read or edit names.
  target: string;
  /// completed, failed, in_progress, pending, or "" when the entry does not say.
  status: string;
  output: string;
  /// The `description` a harness sends with a command.
  description: string | null;
  diffs: readonly { path: string; added: number; removed: number }[];
  /// The agent a `start_agent` call started (or a report came from): its session, its key, what
  /// it is called, and its state (working, idle, ended). `prompt` is the brief it was given.
  child: { id: string; key: string; name: string; state: string; prompt: string } | null;
  background: boolean;
  review: boolean;
  /// A call to one of Beep's own tools (`mcp__beep__send_to_agent` or just `send_to_agent`): the
  /// tool's name, the agent it names (with a name to show) and the machine it names.
  beep: { tool: string; agent: { id: string; key: string; name: string } | null; machine: string } | null;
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

interface Marked { turn: number }

export interface Line extends Marked {
  kind: "line";
  /// Keys the row: the line's first call or message, or its own for a lane's row.
  id: string;
  /// The first call or message the line stands for.
  at: number;
  /// The calls behind the line, in order; none for a message or a lane's row.
  ats: number[];
  /// The lane it sits on: 0 is the manager's, any other a child, background command or review.
  lane: number;
  /// A child lane's name and color; null on the manager's own lane.
  who: string | null;
  color: number;
  text: string;
  /// The manager's own words, which show as written.
  say: boolean;
  /// The line starts an agent.
  agent: boolean;
  bits: Bit[];
  /// The call failed: the line's text shows red.
  failed: boolean;
  time: number | null;
}

export interface Phase extends Marked { kind: "phase"; at: number; text: string }

/// A note of the session, which keeps its place among the lines.
export interface Note extends Marked { kind: "note"; at: number }

export interface ActivityLog {
  items: (Line | Phase | Note)[];
  /// Each turn's first and last item.
  turns: Map<number, { first: number; last: number }>;
}

/// A manager's words this short, between two calls, head the work after them.
const PHASE_MAX = 80;
/// The colors a lane takes, never the manager's own (0).
const LANE_COLORS = 5;

/// Calls that only prepare the work: they get no line, and show among the next line's calls.
const PLUMBING = new Set(["ToolSearch", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet", "harness_info"]);
/// Calls that look at the state of agents, machines and projects, which a row of them sums up.
const LOOKUPS = new Set(["list_agents", "agent_status", "read_session_transcript", "list_machines", "list_projects", "beep_status", "beep_logs"]);

type Rule = "commit" | "pr" | "issue" | "push" | "test" | "lint";

/// Builds the log of a session's steps: its lines, in order.
export function activityLog(steps: readonly Step[]): ActivityLog {
  const items: (Line | Phase | Note)[] = [];
  const failedCommand = new Map<string, Line>();
  let group: Step[] = [];
  let pending: Step | null = null;
  let turn: number | null = null;
  let nextLane = 1;
  // Plumbing calls waiting for the line they show under.
  let carried: Step[] = [];

  const make = (first: Step, ats: number[], text: string, bits: Bit[] = [], lane = 0, failed = false, id = String(first.at)): Line => ({
    kind: "line", id, at: first.at, ats, lane, who: null, color: 0, text, say: false, agent: false, bits, failed, time: first.time, turn: first.turn
  });
  const push = (line: Line) => {
    if (carried.length && line.kind === "line" && !line.say && line.lane === 0 && line.ats.length) {
      line.ats = [...carried.map(c => c.at), ...line.ats].sort((a, b) => a - b);
      line.at = line.ats[0];
      carried = [];
    }
    items.push(line);
    return line;
  };
  const say = (step: Step) => push({ ...make(step, [], step.text.trim()), say: true });

  // Plumbing left at the end of a turn goes under the line before it, or on a line of its own
  // when the turn has none, so its calls never drop out of the log.
  const settle = (aloneOnly = false) => {
    if (!carried.length) return;
    const line = items.findLast((item): item is Line => item.kind === "line" && !item.say && item.lane === 0 && item.ats.length > 0 && item.turn === turn);
    // Ahead of a reply, only a turn with no line yet takes the plumbing as its own.
    if (line && aloneOnly) return;
    const own = carried;
    carried = [];

    if (line) {
      line.ats = [...line.ats, ...own.map(c => c.at)].sort((a, b) => a - b);
      line.at = line.ats[0];
      return;
    }

    const line2 = beepLine(own[0]);
    line2.ats = own.map(c => c.at);
    push(line2);
  };

  const flush = () => {
    if (!group.length) return;
    const first = group[0], tools = group;
    group = [];
    const ats = tools.map(s => s.at);

    if (family(first) === "lookup") {
      const text = lookupText(tools), bits = lookupBits(tools);
      push(make(first, ats, text, bits));
      return;
    }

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

  const endPhase = () => {
    if (!pending) return;
    items.push({ kind: "phase", at: pending.at, text: pending.text.trim().replace(/[.:]$/, ""), turn: pending.turn });
    pending = null;
  };

  steps.forEach(step => {
    if (turn !== step.turn) {
      flush();
      settle();
      if (pending) say(pending);
      pending = null;
      turn = step.turn;
    }

    if (step.kind === "say") {
      flush();
      if (pending) say(pending);
      pending = isPhase(step.text) ? step : null;
      if (!pending) { settle(true); say(step); }
      return;
    }

    if (step.kind === "note") {
      flush();
      endPhase();
      items.push({ kind: "note", at: step.at, turn: step.turn });
      return;
    }

    if (step.kind === "report") {
      flush();
      endPhase();
      const kid = step.child;
      push(make(step, [], `${kid?.name ?? "An agent"} reported`, kid ? [{ kind: "child", id: kid.id, key: kid.key, name: kid.name }] : [], 0, false, `report:${step.at}`));
      return;
    }

    endPhase();

    if (step.child) {
      flush();
      const kid = step.child, lane = nextLane++, adopted = step.kind === "adopt";
      const bits: Bit[] = [{ kind: "child", id: kid.id, key: kid.key, name: kid.name }];
      const line = { ...make(step, adopted ? [] : [step.at], `${adopted ? "Took on" : "Started"} ${kid.name}`, bits, 0, false, adopted ? `adopt:${step.at}` : undefined), agent: true };
      push(line);
      const row = { ...make(step, [], firstLine(kid.prompt) || kid.name, [], lane, false, `${step.at}:lane`), who: kid.name, color: laneColor(lane) };
      if (kid.prompt.trim()) push(row);
      return;
    }

    if (step.review || (step.background && step.kind === "command")) {
      flush();
      const lane = nextLane++, name = step.review ? "Review" : "Background";
      push(make(step, [step.at], capital(step.description?.trim() || (step.review ? "Asked for a review" : `Started ${firstLine(step.target)} in the background`)), failBits(step), 0, step.status === "failed"));
      const row = { ...make(step, [], step.review ? firstLine(step.output) || "Reviewing" : firstLine(step.target), [], lane, step.status === "failed", `${step.at}:lane`), who: name, color: laneColor(lane) };
      push(row);
      return;
    }

    if (step.beep && PLUMBING.has(step.beep.tool)) { carried.push(step); return; }

    const kind = family(step);
    if (kind && group.length && family(group[0]) === kind) { group.push(step); return; }
    flush();
    if (kind) { group = [step]; return; }
    if (step.beep) { push(beepLine(step)); return; }
    push(command(step, failedCommand));
  });

  flush();
  settle();
  if (pending) say(pending);

  return finish(items);
}

/// Which calls in a row make one line: edits, reads and searches, or lookups.
function family(step: Step): "edit" | "read" | "lookup" | null {
  if (step.kind === "edit" && step.status !== "failed") return "edit";
  if ((step.kind === "read" || step.kind === "search") && step.status === "completed") return "read";
  if (step.beep && LOOKUPS.has(step.beep.tool) && step.status === "completed") return "lookup";
  return null;
}

/// A line's chips, at most `max` of them with the counts that follow each, and a "+N" badge for the rest.
export function capBits(bits: readonly Bit[], max = 3): Bit[] {
  const out: Bit[] = [];
  let chips = 0;
  for (const bit of bits) {
    const chip = bit.kind === "file" || bit.kind === "child" || bit.kind === "commit" || bit.kind === "pr" || bit.kind === "issue";
    if (chip) chips++;
    if (chip ? chips <= max : bit.kind === "badge" || chips <= max) out.push(bit);
  }
  if (chips > max) out.push({ kind: "badge", tone: "mute", text: `+${chips - max}` });
  return out;
}

/// The agents a row of lookups names, once each.
function lookedAt(tools: Step[]) {
  const seen = new Map<string, NonNullable<NonNullable<Step["beep"]>["agent"]>>();
  for (const s of tools) { const a = s.beep?.agent; if (a && !seen.has(sessionOf(a.id) ?? a.id)) seen.set(sessionOf(a.id) ?? a.id, a); }
  return [...seen.values()];
}

function lookupText(tools: Step[]) {
  const agents = lookedAt(tools), names = new Set(tools.map(s => s.beep?.tool));
  if (agents.length) return `Checked on ${plural(agents.length, "agent", "agents")}`;
  if (names.has("list_agents") || names.has("agent_status")) return "Checked agents";
  if (names.has("list_machines")) return "Checked machines";
  if (names.has("list_projects")) return "Checked projects";
  return "Checked Beep";
}

const lookupBits = (tools: Step[]): Bit[] => lookedAt(tools).map(a => ({ kind: "child", id: a.id, key: a.key, name: a.name }));

const PAST: Record<string, string> = { generate: "Generated", start: "Started", ask: "Asked", list: "Listed", read: "Read", stop: "Stopped", send: "Sent", create: "Created", run: "Ran", animate: "Animated", convert: "Converted", rig: "Rigged", split: "Split", retexture: "Retextured", remesh: "Remeshed", resize: "Resized", transcribe: "Transcribed", join: "Joined" };

/// A call to one of Beep's tools as a line: a short phrase for what it did, never its arguments.
function beepLine(step: Step): Line {
  const beep = step.beep!, agent = beep.agent, bits: Bit[] = agent ? [{ kind: "child", id: agent.id, key: agent.key, name: agent.name }] : [];
  const on = beep.machine;
  let text: string;

  switch (beep.tool) {
    case "ToolSearch": text = "Looked up tools"; break;
    case "TaskCreate": case "TaskUpdate": case "TaskList": case "TaskGet": text = "Updated tasks"; break;
    case "harness_info": text = "Checked harnesses"; break;
    case "send_to_agent": text = "Messaged"; break;
    case "stop_agent": text = "Stopped"; break;
    case "remote_run": text = step.description?.trim() || (on ? `Ran on ${on}` : "Ran remotely"); break;
    case "sync_project": text = on ? `Synced to ${on}` : "Synced project"; break;
    case "send_files": text = on ? `Sent files to ${on}` : "Sent files"; break;
    default: {
      const [verb, ...rest] = beep.tool.split("_").filter(Boolean);
      text = [PAST[verb] ?? verb, ...rest].join(" ");
    }
  }

  bits.push(...failBits(step));
  return { kind: "line", id: String(step.at), at: step.at, ats: [step.at], lane: 0, who: null, color: 0, text: capital(text), say: false, agent: false, bits, failed: step.status === "failed", time: step.time, turn: step.turn };
}

function finish(items: (Line | Phase | Note)[]): ActivityLog {
  const turns = new Map<number, { first: number; last: number }>();
  items.forEach((item, i) => {
    const t = turns.get(item.turn);
    if (t) t.last = i;
    else turns.set(item.turn, { first: i, last: i });
  });

  return { items, turns };
}

/// What a turn did, for its fold line.
export function turnStats(log: ActivityLog, turn: number) {
  const own = log.turns.get(turn);
  const lines = own ? log.items.slice(own.first, own.last + 1).filter((it): it is Line => it.kind === "line") : [];
  const bits = lines.flatMap(l => l.bits);
  const sum = (kind: "add" | "del") => bits.reduce((n, b) => n + (b.kind === kind ? b.n : 0), 0);
  return { steps: lines.reduce((n, l) => n + l.ats.length, 0), agents: lines.filter(l => l.agent).length, added: sum("add"), removed: sum("del") };
}

/// A call that is none of the grouped kinds, as its own line: the command's rule, the bits its
/// output earns, and "fixed" when it passes after the same call failed.
function command(step: Step, failedCommand: Map<string, Line>): Line {
  const cmd = step.target.replace(/\s+/g, " ").trim(), failed = step.status === "failed", done = step.status === "completed";
  const bits: Bit[] = [];
  let text = step.kind === "command" ? `Ran ${clip(firstLine(cmd), 60)}` : step.text;

  if (step.kind === "command") {
    const rule = classify(step.target);
    let m: RegExpExecArray | null;
    if (rule === "commit" && done) {
      text = "Committed";
      const hash = /^\[[^\]\n]*?\b([0-9a-f]{7,40})\]/m.exec(step.output)?.[1];
      if (hash) bits.push({ kind: "commit", hash });
    } else if (rule === "pr" && done) {
      text = "Opened a pull request";
      if ((m = /(https?:\/\/\S+\/pull\/(\d+))/.exec(step.output))) bits.push({ kind: "pr", number: Number(m[2]), url: m[1] });
    } else if (rule === "issue" && done) {
      text = "Opened an issue";
      if ((m = /(https?:\/\/\S+\/issues\/(\d+))/.exec(step.output))) bits.push({ kind: "issue", number: Number(m[2]), url: m[1] });
    } else if (rule === "push" && done) text = "Pushed";
    else if (rule === "test") { text = "Ran tests"; bits.push(...testBadge(step)); }
    else if (rule === "lint") { text = "Ran checks"; bits.push(...lintBadge(step)); }
    else bits.push(...failBits(step));
    if (step.description?.trim()) text = step.description.trim();
  } else bits.push(...failBits(step));

  const line: Line = { kind: "line", id: String(step.at), at: step.at, ats: [step.at], lane: 0, who: null, color: 0, text: capital(text), say: false, agent: false, bits, failed, time: step.time, turn: step.turn };
  const key = cmd ? `${step.kind}\0${cmd}` : "";

  if (key && failed) failedCommand.set(key, line);
  else if (key && done && failedCommand.has(key)) { line.bits.unshift({ kind: "badge", tone: "ok", text: "fixed" }); failedCommand.delete(key); }

  return line;
}

/// What a shell command is for: the rule of the first of its segments (split on `&&`, `;`, `|`)
/// that has one, by the segment's own first words, so a search for a command is not that command.
function classify(command: string): Rule | null {
  const order: Rule[] = ["commit", "pr", "issue", "push", "test", "lint"];
  const found = command.split(/&&|\|\||;|\||\n/).map(segment => ruleOf(segment.trim().split(/\s+/).filter(Boolean))).filter((r): r is Rule => r !== null);
  return found.sort((a, b) => order.indexOf(a) - order.indexOf(b))[0] ?? null;
}

/// The words after a program's name, less its flags (and the arguments those in `withArg` take).
function after(words: string[], withArg: string[] = []) {
  let i = 1;
  while (i < words.length && (words[i].startsWith("-") || words[i].startsWith("+"))) i += withArg.includes(words[i]) ? 2 : 1;
  return words.slice(i);
}

function ruleOf(raw: string[]): Rule | null {
  const words = raw.slice(raw.findIndex(w => !/^[A-Za-z_][A-Za-z0-9_]*=/.test(w)) >>> 0);
  const [program] = words;
  if (!program) return null;
  const rest = after(words, program === "gh" ? ["-R", "--repo"] : program === "git" ? ["-C", "-c", "--git-dir", "--work-tree"] : ["--prefix", "-C", "--workspace", "-w"]);

  switch (program) {
    case "git": return rest[0] === "commit" ? "commit" : rest[0] === "push" ? "push" : null;
    case "gh": return rest[0] === "pr" && rest[1] === "create" ? "pr" : rest[0] === "issue" && rest[1] === "create" ? "issue" : null;
    case "cargo": return rest[0] === "test" || rest[0] === "nextest" ? "test" : rest[0] === "clippy" ? "lint" : null;
    case "npm": case "pnpm": case "yarn": {
      const name = rest[0] === "run" || rest[0] === "run-script" ? rest[1] : rest[0];
      return /^test(:|$)/.test(name ?? "") ? "test" : /^(check|lint)(:|$)/.test(name ?? "") ? "lint" : null;
    }
    case "npx": return ["playwright", "vitest", "jest"].includes(rest[0]) ? "test" : ["eslint", "tsc"].includes(rest[0]) ? "lint" : null;
    case "pytest": case "vitest": case "jest": return "test";
    case "go": return rest[0] === "test" ? "test" : null;
    case "node": return words.includes("--test") ? "test" : null;
    case "just": return rest[0] === "test" || rest[0] === "desktop-check" ? "test" : rest[0] === "deps" ? "lint" : null;
    case "eslint": case "tsc": return "lint";
    default: return null;
  }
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

function isPhase(text: string) {
  const t = text.trim();
  return t.length > 0 && t.length <= PHASE_MAX && !t.includes("\n");
}

const sessionOf = (id: string) => { const session = id.split("@")[0]; return session.length >= 4 ? session : undefined; };

const laneColor = (lane: number) => 1 + ((lane - 1) % LANE_COLORS);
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

const HELD = 12;
const held = new Map<string, { steps: readonly Step[]; log: ActivityLog }>();

/// A session's log, the same object again while the steps are the same ones.
export function sessionLog(session: string, steps: readonly Step[]): ActivityLog {
  const was = held.get(session);
  if (was && was.steps.length === steps.length && was.steps.every((step, i) => step === steps[i])) return was.log;
  const log = activityLog(steps);
  held.delete(session);
  held.set(session, { steps, log });
  for (const old of held.keys()) { if (held.size <= HELD) break; held.delete(old); }
  return log;
}
