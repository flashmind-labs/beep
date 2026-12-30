// A coding agent's log in turns: each message from the user and what the agent
// did after it, up to the next message.

import { exitCode, imageLines, parseTool, subagent, type Answered } from "../../stores/agents/agentlog.ts";
import { BEEP_MARK } from "../../ui/icons.tsx";
import { deviceCall, type DeviceVerb } from "../../stores/agentpane/device-state.ts";
import { duration, plural } from "../../ui/format.ts";
import type { AgentToolCall, Fold } from "../../stores/agents/agents-state.ts";
import { promptParts } from "../../stores/agents/promptparts-state.ts";
import { beepToolCall, resultText } from "../../stores/agents/tool-details-state.ts";

/// The parts of an entry a turn needs.
export interface LogEntry {
  kind: string;
  text: string;
  /// How long a thought took, once it ended.
  ms?: number | null;
  /// What a folded entry stands for.
  fold?: Fold | null;
  /// When it was sent, in seconds.
  sent_at?: number | null;
  /// The call of a tool entry.
  tool?: AgentToolCall | null;
}

/// One turn, by the entries' places in the session.
export interface Turn {
  /// The place of the message that opened it, or of its first entry when
  /// the log shown starts in the middle of a turn. Turns are kept by it.
  key: number;
  /// The user's message, or null when the log starts mid-turn or the next
  /// turn ran it again on another model.
  user: number | null;
  /// Everything the agent did before its answer: tools, interim text,
  /// questions.
  steps: number[];
  /// The agent's text at the end of the turn, after its last step.
  answer: number[];
}

/// Splits entries into turns. `offset` is the place of the first entry in
/// the session.
export function splitTurns(entries: LogEntry[], offset = 0): Turn[] {
  const turns: Turn[] = [];
  entries.forEach((en, i) => {
    const at = offset + i;

    if (en.kind === "user") turns.push({ key: at, user: at, steps: [], answer: [] });
    else {
      if (!turns.length) turns.push({ key: at, user: null, steps: [], answer: [] });
      turns[turns.length - 1].steps.push(at);
    }
  });
  // The answer is the run of agent text the turn ends with, and what
  // follows it that is neither a tool nor a thought (the files it made).
  const kind = (at: number) => entries[at - offset].kind;

  for (const t of turns) {
    let end = t.steps.length;
    while (end && kind(t.steps[end - 1]) === "other") end--;
    let start = end;
    while (start && kind(t.steps[start - 1]) === "agent") start--;
    if (start < end) t.answer = t.steps.splice(start);
  }

  // A prompt run again on another model after its turn failed shows once, where it ran.
  turns.forEach((t, i) => {
    const next = turns[i + 1]?.user;
    if (t.user == null || next == null || t.answer.length || !t.steps.length) return;
    if (!t.steps.every(at => kind(at) === "other" && SWITCHED.test(entries[at - offset].text))) return;
    if (retryWords(entries[t.user - offset].text) === entries[next - offset].text.trim()) t.user = null;
  });

  return turns;
}

/// The node's note of a model switch (`Reply::Reconfigured`).
const SWITCHED = /^Switched to .+ from the next turn$/;

/// What a retry sends of a prompt: the user's words, without Beep's context.
/// Null when it also brought what another session or a child sent.
function retryWords(text: string) {
  const parts = promptParts(text).filter(part => part.kind !== "context");
  return parts.length && parts.every(part => part.kind === "user") ? parts.map(part => part.text).join("\n") : null;
}

/// The newest turn the agent worked in. A message it has not taken up yet
/// opens a turn without work.
export function workingTurn(entries: LogEntry[], turns: Turn[], offset = 0) {
  return turns.findLast(t => t.answer.length > 0 || t.steps.some(at => entries[at - offset].kind !== "other"));
}

/// A place of its own: the blank ones under a fold hold nothing.
const holds = (en: LogEntry) => en.kind !== "folded" || !!en.fold;

/// Consecutive thoughts, tools and folded runs share a progress fold. Agent
/// output and notes stay outside it and start a new group for subsequent
/// activity, and so do a turn's folded steps, which hold messages.
export function turnSections(entries: LogEntry[], t: Turn, offset = 0): { progress: boolean; ats: number[] }[] {
  const sections: { progress: boolean; ats: number[] }[] = [];

  for (const at of [...t.steps, ...t.answer]) {
    const en = entries[at - offset];
    if (!holds(en)) continue;
    const progress = en.kind === "tool" || en.kind === "thought" || en.fold?.kind === "Run";
    const last = sections.at(-1);
    if (last && last.progress === progress) last.ats.push(at);
    else sections.push({ progress, ats: [at] });
  }

  return sections;
}

export type ToolKind = "command" | "edit" | "read" | "search" | "web" | "beep" | "mcp" | "other";

/// An icon for each kind of call, in the row before its verb.
export const KIND_ICONS: Record<ToolKind, string> = {
  read: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M14 3H6v18h12V7z"/><path d="M14 3v4h4M9 13h6M9 17h4"/></svg>',
  edit: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20h4L19 9l-4-4L4 16z"/><path d="M13.5 6.5l4 4"/></svg>',
  command: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 7l5 5-5 5M12 17h7"/></svg>',
  search: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/></svg>',
  web: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c3 3.5 3 14.5 0 18M12 3c-3 3.5-3 14.5 0 18"/></svg>',
  mcp: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 3v4M15 3v4M7 7h10v4a5 5 0 0 1-10 0zM12 16v5"/></svg>',
  beep: BEEP_MARK,
  other: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.5 2.5-2.4-.6-.6-2.4z"/></svg>',
};


/// A call to the session's own Beep tools, read from the title the node
/// words it in (`Beep: Run on build-box: cargo test`): what it did, done
/// and while it runs, the machine, the command, prompt, project, job or
/// question, and how many files it sends. Fields it has none of are "".
interface BeepCall {
  done: string;
  doing: string;
  machine: string;
  detail: string;
  files: string;
}

const BEEP_PREFIX = "Beep: ";

/// The Beep call a tool title names, or null for any other tool.
export function beepCall(title: string): BeepCall | null {
  const t = title.trim();
  if (!t.startsWith(BEEP_PREFIX)) return null;
  const rest = t.slice(BEEP_PREFIX.length);
  const call = (done: string, doing: string, o: Partial<BeepCall> = {}): BeepCall => {
    const machine = o.machine === "a machine" ? "" : o.machine ?? "";
    // Before its arguments come there is no machine, so no "on" to end on.
    const bare = (verb: string) => machine ? verb : verb.replace(/ (?:on|to|of)$/, "");
    return { done: bare(done), doing: bare(doing), machine, detail: o.detail ?? "", files: o.files ?? "" };
  };
  let m: RegExpExecArray | null;
  if (rest === "List machines") return call("Listed machines", "Listing machines");
  if ((m = /^Run on (.+?)(?:: ([\s\S]*))?$/.exec(rest))) return call("Ran on", "Running on", { machine: m[1], detail: m[2] });

  if ((m = /^Start (\S+ agent|an agent|\S+)(?: on (.+?))?(?:: ([\s\S]*))?$/.exec(rest))) {
    const on = m[2] ? " on" : "";
    return call(`Started ${m[1]}${on}`, `Starting ${m[1]}${on}`, { machine: m[2], detail: m[3] });
  }

  if ((m = /^Sync (.+?)(?: to (.+))?$/.exec(rest))) return call("Synced", "Syncing", { detail: m[1], machine: m[2] });
  if ((m = /^Send (\d+) (files?) to (.+)$/.exec(rest))) return call("Sent files to", "Sending files to", { machine: m[3], files: `${m[1]} ${m[2]}` });
  if ((m = /^Check job ?(.*)$/.exec(rest))) return call("Checked job", "Checking job", { detail: m[1] });
  if ((m = /^Cancel job ?(.*)$/.exec(rest))) return call("Cancelled job", "Cancelling job", { detail: m[1] });
  if ((m = /^Read log of (.+)$/.exec(rest))) return call("Read log of", "Reading log of", { machine: m[1] });
  if ((m = /^Ask(?:: ([\s\S]*))?$/.exec(rest))) return call("Asked you", "Asking you", { detail: m[1] });
  if (rest === "List devices") return call("Listed devices", "Listing devices");
  const device = deviceCall(t);

  if (device) {
    const [done, doing] = DEVICE_VERBS[device.verb];
    const key = device.verb === "Press" ? ` ${device.detail} on` : "";
    return call(`${done}${key} ${device.device} on`, `${doing}${key} ${device.device} on`, { machine: device.machine, detail: device.verb === "Press" ? "" : device.detail });
  }

  return call(rest, rest);
}

const DEVICE_VERBS: Record<DeviceVerb, [string, string]> = {
  Boot: ["Booted", "Booting"], "Shut down": ["Shut down", "Shutting down"], Show: ["Showed", "Showing"], Capture: ["Captured", "Capturing"],
  Tap: ["Tapped", "Tapping"], Swipe: ["Swiped", "Swiping"], "Type into": ["Typed into", "Typing into"], Press: ["Pressed", "Pressing"],
};

const BEEP_VERBS: Record<string, [string, string]> = {
  List: ["Listed", "Listing"], Run: ["Ran", "Running"], Start: ["Started", "Starting"], Sync: ["Synced", "Syncing"],
  Send: ["Sent", "Sending"], Check: ["Checked", "Checking"], Cancel: ["Cancelled", "Cancelling"], Ask: ["Asked", "Asking"], Read: ["Read", "Reading"],
  Change: ["Changed", "Changing"], See: ["Saw", "Seeing"],
  Boot: ["Booted", "Booting"], Shut: ["Shut", "Shutting"], Show: ["Showed", "Showing"], Capture: ["Captured", "Capturing"],
  Tap: ["Tapped", "Tapping"], Swipe: ["Swiped", "Swiping"], Type: ["Typed", "Typing"], Press: ["Pressed", "Pressing"],
};

/// A Beep call's title as one line in the past tense, or while it runs in
/// the present: "Ran on build-box: cargo test". Null for any other tool.
export function beepLine(title: string, running = false) {
  const t = title.trim();
  if (!t.startsWith(BEEP_PREFIX)) return null;
  const rest = t.slice(BEEP_PREFIX.length);
  const first = /^[A-Za-z]+/.exec(rest)?.[0] ?? "";
  const verb = BEEP_VERBS[first];
  return verb ? verb[running ? 1 : 0] + rest.slice(first.length) : rest;
}

const NAMED: Record<string, ToolKind> = {
  beep: "beep",
  bash: "command", shell: "command", exec: "command", run: "command", terminal: "command", execute: "command",
  run_command: "command", execute_command: "command", command_status: "command", send_command_input: "command",
  bash_command: "command", shell_command: "command", run_shell: "command",
  edit: "edit", multiedit: "edit", write: "edit", notebookedit: "edit", delete: "edit", move: "edit", create: "edit", patch: "edit",
  edit_file: "edit", write_file: "edit", write_to_file: "edit", create_file: "edit", delete_file: "edit", move_file: "edit",
  replace_file_content: "edit", multi_replace_file_content: "edit", apply_patch: "edit", notebook_edit: "edit", patch_file: "edit",
  read: "read", view: "read", cat: "read", open: "read",
  read_file: "read", view_file: "read", view_file_outline: "read", view_code_item: "read", cat_file: "read", open_file: "read", read_terminal: "read",
  grep: "search", glob: "search", search: "search", find: "search", ls: "search", list: "search", rg: "search",
  grep_search: "search", find_by_name: "search", list_dir: "search", list_files: "search", glob_files: "search",
  search_files: "search", file_search: "search", code_search: "search", ripgrep: "search",
  webfetch: "web", websearch: "web", fetch: "web",
  web_fetch: "web", web_search: "web", read_url_content: "web", search_web: "web", fetch_url: "web",
};

/// What kind of tool an entry's text names.
export function toolKind(text: string): ToolKind {
  const title = parseTool(text).title.trim();
  if (mcpCall(title)) return "mcp";
  const named = /^([A-Za-z][A-Za-z_]*): /.exec(title);
  if (named) {
    const known = NAMED[named[1].toLowerCase()];
    if (known) return known;
    if (!named[1].includes("_")) return "other";
  }
  if (/^web search\b/i.test(title)) return "web";
  return NAMED[title.split(/\s/)[0].toLowerCase()] ?? "command";
}

/// An MCP server's tool: Claude/node `mcp__linear__get_issue`, Codex
/// `mcp.linear.get_issue`, or Antigravity's `MCP Tool get_issue`.
const MCP = /^mcp(?:__([A-Za-z0-9_-]+?)__|\.([A-Za-z0-9_-]+)\.)([A-Za-z0-9_-]+)(.*)$/s;
const AGY_MCP = /^MCP Tool (\S+)(.*)$/s;

function mcpCall(title: string): { verb: string; target: string } | null {
  const m = MCP.exec(title);
  if (m) return { verb: m[1] ?? m[2], target: (m[3] + m[4]).trim() };
  const agy = AGY_MCP.exec(title);
  if (agy) return { verb: "MCP", target: (agy[1] + agy[2]).trim() };
  return null;
}

/// A tool row's parts: its kind, the verb that leads it, what it acts on
/// and what the right side says (an edit's +2 -1, a read's line range,
/// a failure's exit code). `bad` marks the detail of a failure.
export interface RowParts {
  kind: ToolKind;
  verb: string;
  target: string;
  detail: string;
  bad: boolean;
}

/// Verbs a live title may start with, done and while it runs.
const VERBS: Record<string, [string, string]> = {
  run: ["Ran", "Running"], ran: ["Ran", "Running"], running: ["Ran", "Running"],
  read: ["Read", "Reading"], reading: ["Read", "Reading"],
  edit: ["Edited", "Editing"], edited: ["Edited", "Editing"], editing: ["Edited", "Editing"],
  write: ["Wrote", "Writing"], wrote: ["Wrote", "Writing"],
  search: ["Searched", "Searching"], searched: ["Searched", "Searching"], searching: ["Searched", "Searching"],
  fetch: ["Fetched", "Fetching"], fetched: ["Fetched", "Fetching"], fetching: ["Fetched", "Fetching"],
  list: ["Listed", "Listing"], find: ["Found", "Finding"], create: ["Created", "Creating"],
  delete: ["Deleted", "Deleting"], move: ["Moved", "Moving"],
};

const RANGE = /\s*(?:\((\d+)\s*-\s*(\d+)\)|:(\d+)(?:-(\d+))?)$/;

/// Strips the session working directory prefix from a file target.
function stripCwd(value: string, cwd?: string | null) {
  if (!cwd) return value;
  const base = cwd.replace(/\/+$/, "");
  if (!base) return value;
  const prefix = `${base}/`;
  if (value === base) return ".";
  if (value.startsWith(prefix)) return value.slice(prefix.length);
  if (value.startsWith("`") && value.endsWith("`") && value.length > 2) {
    const inner = value.slice(1, -1);
    if (inner === base) return "`.`";
    if (inner.startsWith(prefix)) return `\`${inner.slice(prefix.length)}\``;
  }
  return value;
}

/// A tool entry as the parts of its row. `output` is what it showed;
/// `whole` keeps every line of the target.
export function rowParts(text: string, running = false, whole = false, cwd?: string | null): RowParts {
  const { title, status, output } = parseTool(imageLines(text).text);
  const kind = toolKind(text), failed = status === "failed";
  const exit = failed ? exitCode(output, true) : null;
  let detail = failed ? (exit !== null ? `exit ${exit}` : "failed") : "";
  const mcp = mcpCall(title.trim());
  if (mcp) return { kind, verb: mcp.verb, target: mcp.target, detail: detail || "MCP", bad: failed };
  const label = stepLabel(text, running, whole).replace(/ …$/, "");
  const first = /^(\S+)\s+([\s\S]*)$/.exec(label);
  const known = first ? VERBS[first[1].toLowerCase()] : undefined;
  let verb = known ? known[running ? 1 : 0] : kind === "command" ? (running ? "Running" : "Ran") : "Used";
  let target = known ? first![2] : label;

  if (!known && kind === "other") {
    const named = /^([A-Za-z]+): ([\s\S]*)$/.exec(label);
    verb = named ? named[1] : label;
    target = named ? named[2] : "";
  }

  if (kind === "edit" && !failed) {
    const d = diffBlocks(output);
    if (d.length) detail = `+${d.reduce((n, b) => n + b.added, 0)} -${d.reduce((n, b) => n + b.removed, 0)}`;
  }

  if (kind === "read") {
    const r = RANGE.exec(target);
    if (r) { detail = detail || `L${r[1] ?? r[3]}${(r[2] ?? r[4]) ? `-${r[2] ?? r[4]}` : ""}`; target = target.slice(0, r.index); }
  }

  let clean = target.trim();
  if (kind === "read" || kind === "edit" || kind === "search") clean = stripCwd(clean, cwd);
  return { kind, verb, target: clean, detail, bad: failed };
}

/// One file's change as the node words it under an edit: `[diff] path +2
/// -1`, then lines marked " ", "-" or "+", and `… N more lines` when cut.
interface DiffBlock {
  path: string;
  added: number;
  removed: number;
  lines: { mark: " " | "-" | "+"; text: string }[];
  more: number;
}

/// The diffs in a tool's output; none when it shows none.
export function diffBlocks(output: string): DiffBlock[] {
  const out: DiffBlock[] = [];

  for (const line of output.split("\n")) {
    const head = /^\[diff\] (.+) \+(\d+) -(\d+)$/.exec(line);
    if (head) { out.push({ path: head[1], added: Number(head[2]), removed: Number(head[3]), lines: [], more: 0 }); continue; }
    const cur = out.at(-1);
    if (!cur) continue;
    const more = /^… (\d+) more lines$/.exec(line);
    if (more) cur.more = Number(more[1]);
    else if (line[0] === "+" || line[0] === "-" || line[0] === " ") cur.lines.push({ mark: line[0], text: line.slice(1) });
  }

  return out;
}

/// What an output shows besides its diffs.
export function withoutDiffs(output: string) {
  const keep: string[] = [];
  let inDiff = false;

  for (const line of output.split("\n")) {
    if (/^\[diff\] /.test(line)) { inDiff = true; continue; }
    if (inDiff && (/^[ +-]/.test(line) || /^… \d+ more lines$/.test(line))) continue;
    inDiff = false;
    keep.push(line);
  }

  return keep.join("\n").trim();
}

/// Steps in order, a run of two or more finished calls of one kind as one
/// group. A `pinned` call, one the reader opened, stays a row of its own.
export function toolRuns(entries: LogEntry[], ats: number[], offset = 0, pinned?: ReadonlySet<number>): number[][] {
  const out: number[][] = [];
  const kindOf = (at: number): ToolKind | null => {
    const en = entries[at - offset];
    if (en.kind !== "tool" || pinned?.has(at) || asksUser(en)) return null;
    const { text, names } = imageLines(en.text);
    const { status, output } = parseTool(text);
    if (status !== "completed" || names.length || subagent(output)) return null;
    const k = toolKind(en.text);
    return k === "beep" ? null : k;
  };
  let run: number[] = [], runKind: ToolKind | null = null;
  const flush = () => { if (run.length) out.push(run); run = []; runKind = null; };

  for (const at of ats) {
    const k = kindOf(at);
    if (k && k === runKind) { run.push(at); continue; }
    flush();
    if (k) { run = [at]; runKind = k; } else out.push([at]);
  }

  flush();
  return out;
}

/// A run's line: "Read 6 files", "Ran 3 commands".
export function runLabel(kind: ToolKind, n: number) {
  switch (kind) {
    case "read": return `Read ${plural(n, "file", "files")}`;
    case "edit": return `Edited ${plural(n, "file", "files")}`;
    case "search": return `Searched ${n} times`;
    case "command": return `Ran ${plural(n, "command", "commands")}`;
    case "web": return `Fetched ${plural(n, "page", "pages")}`;
    default: return `Used ${plural(n, "tool", "tools")}`;
  }
}

/// What the tool acts on, so editing one file twice counts it once.
function target(text: string) {
  return parseTool(text).title.trim().replace(/^[A-Za-z][A-Za-z_]*:? /, "");
}

interface Count { calls: number; files: number; failed: number }

const FOLD_CALLS: Record<ToolKind, "commands" | "edits" | "reads" | "searches" | "web" | "beep" | "mcp" | "other"> = {
  command: "commands", edit: "edits", read: "reads", search: "searches", web: "web", beep: "beep", mcp: "mcp", other: "other",
};
const KINDS: ToolKind[] = ["command", "edit", "read", "search", "web", "beep", "mcp", "other"];

/// The calls of `ats` by kind: the entries held and what folds stand for.
function tally(entries: LogEntry[], ats: number[], offset: number) {
  const counts: Record<ToolKind, Count> = {
    command: { calls: 0, files: 0, failed: 0 }, edit: { calls: 0, files: 0, failed: 0 }, read: { calls: 0, files: 0, failed: 0 },
    search: { calls: 0, files: 0, failed: 0 }, web: { calls: 0, files: 0, failed: 0 }, beep: { calls: 0, files: 0, failed: 0 },
    mcp: { calls: 0, files: 0, failed: 0 }, other: { calls: 0, files: 0, failed: 0 },
  };
  const targets = new Set<string>();

  for (const at of ats) {
    const en = entries[at - offset];

    if (en.fold) {
      for (const kind of KINDS) {
        const calls = en.fold[FOLD_CALLS[kind]];
        counts[kind].calls += calls.calls;
        counts[kind].files += calls.files;
        counts[kind].failed += calls.failed;
      }
    } else if (en.kind === "tool") {
      const kind = toolKind(en.text), file = `${kind}\n${target(en.text)}`;
      counts[kind].calls++;
      if (!targets.has(file)) counts[kind].files++;
      if (parseTool(imageLines(en.text).text).status === "failed") counts[kind].failed++;
      targets.add(file);
    }
  }

  return counts;
}

const callsIn = (counts: Record<ToolKind, Count>) => KINDS.reduce((n, kind) => n + counts[kind].calls, 0);

const withFailed = (text: string, failed: number) => failed ? `${text} (${failed} failed)` : text;

/// The kinds a steps line names, at most two, each with its words: commands and
/// edits first, or edits first where the line names the files edited.
function stepKinds(counts: Record<ToolKind, Count>, editsFirst: boolean) {
  const { command, edit, read, search, web, beep, other } = counts;
  const kinds: { kind: ToolKind; text: string | 0 }[] = [
    { kind: "command", text: command.calls && `ran ${plural(command.calls, "command", "commands")}` },
    { kind: "edit", text: edit.files && `edited ${plural(edit.files, "file", "files")}` },
    { kind: "read", text: read.files && `read ${plural(read.files, "file", "files")}` },
    { kind: "search", text: search.calls && `searched ${search.calls === 1 ? "once" : `${search.calls} times`}` },
    { kind: "web", text: web.calls && `made ${plural(web.calls, "web request", "web requests")}` },
    { kind: "beep", text: beep.calls && `used Beep ${beep.calls === 1 ? "once" : `${beep.calls} times`}` },
    { kind: "other", text: other.calls && `used ${plural(other.calls, "other tool", "other tools")}` },
  ];
  if (editsFirst) kinds.sort((a, b) => Number(b.kind === "edit") - Number(a.kind === "edit"));
  return kinds.filter(k => k.text).slice(0, 2);
}

/// The words for the named kinds, the pictures looked at and the other calls.
function stepWords(entries: LogEntry[], offset: number, steps: number[], counts: Record<ToolKind, Count>, named: { kind: ToolKind; text: string | 0 }[]) {
  const rest = KINDS.filter(kind => !named.some(k => k.kind === kind));
  const restCalls = rest.reduce((n, kind) => n + counts[kind].calls, 0);
  // Pictures the agent looked at fold away with the steps, counted.
  const images = steps.reduce((n, at) => n + (entries[at - offset].kind === "tool" ? imageLines(entries[at - offset].text).names.length : 0), 0);
  return [...named.map(k => withFailed(String(k.text), counts[k.kind].failed)), images && `viewed ${plural(images, "image", "images")}`,
    restCalls && withFailed(`performed ${plural(restCalls, "other action", "other actions")}`, rest.reduce((n, kind) => n + counts[kind].failed, 0))].filter(Boolean);
}

const capital = (line: string) => line.slice(0, 1).toUpperCase() + line.slice(1);

/// A turn's steps as one line, naming at most two kinds, commands and edits
/// first, and counting the rest: "Ran 3 commands (1 failed), edited 2 files,
/// performed 4 other actions".
export function summary(entries: LogEntry[], t: Turn, offset = 0, steps = t.steps) {
  const counts = tally(entries, steps, offset);
  return capital(stepWords(entries, offset, steps, counts, stepKinds(counts, false)).join(", ") || plural(steps.length, "step", "steps"));
}

/// The files a group edited: the one file's path, or null for several and for
/// folded edits, which only count. The lines added and removed are null unless
/// every edit that ran shows its diff.
export interface Edits {
  path: string | null;
  files: number;
  lines: { added: number; removed: number } | null;
  failed: number;
}

function editsOf(entries: LogEntry[], offset: number, steps: number[], count: Count): Edits | null {
  if (!count.calls) return null;
  const held = steps.map(at => entries[at - offset]).filter(en => en.kind === "tool" && toolKind(en.text) === "edit");
  if (held.length < count.calls) return { path: null, files: count.files, lines: null, failed: count.failed };

  const calls = held.map(en => {
    const { status, output } = parseTool(imageLines(en.text).text);
    return { text: en.text, failed: status === "failed", diffs: diffBlocks(output) };
  });
  // A diff names its file from the session's folder; a call without one may
  // name the same file by its whole path.
  const paths = new Set(calls.flatMap(call => call.diffs.map(diff => diff.path)));
  for (const call of calls) {
    if (call.diffs.length) continue;
    const named = target(call.text);
    if (![...paths].some(path => named === path || named.endsWith(`/${path}`))) paths.add(named);
  }
  const ran = calls.filter(call => !call.failed);
  const diffs = ran.flatMap(call => call.diffs);
  const lines = ran.length && ran.every(call => call.diffs.length)
    ? { added: diffs.reduce((n, diff) => n + diff.added, 0), removed: diffs.reduce((n, diff) => n + diff.removed, 0) } : null;
  return { path: paths.size === 1 ? [...paths][0] : null, files: paths.size, lines, failed: count.failed };
}

const TURN_WORDS: [ToolKind, string, string][] = [
  ["command", "command", "commands"], ["edit", "edit", "edits"], ["read", "read", "reads"], ["search", "search", "searches"],
  ["web", "web request", "web requests"], ["beep", "Beep call", "Beep calls"],
];

/// A finished turn's heading counts its calls, at most two kinds named: "12
/// commands (1 failed), 3 edits, 4 other". Calls and not files, so that they add up the
/// same folded and read.
export function turnCounts(entries: LogEntry[], t: Turn, offset = 0) {
  const counts = tally(entries, [...t.steps, ...t.answer], offset);
  const named = TURN_WORDS.filter(([kind]) => counts[kind].calls).slice(0, 2);
  const others = KINDS.filter(kind => !named.some(([name]) => name === kind));
  const rest = others.reduce((n, kind) => n + counts[kind].calls, 0);
  return [...named.map(([kind, one, many]) => withFailed(plural(counts[kind].calls, one, many), counts[kind].failed)),
    rest ? withFailed(`${rest} other`, others.reduce((n, kind) => n + counts[kind].failed, 0)) : ""].filter(Boolean).join(", ");
}

/// The activity group's thought time and tool summary, using only known durations.
export function progressSummary(entries: LogEntry[], t: Turn, offset = 0, steps = t.steps) {
  const called = steps.some(at => entries[at - offset].kind === "tool") || callsIn(tally(entries, steps, offset)) > 0;
  return [thoughtTime(entries, offset, steps), called ? summary(entries, t, offset, steps) : ""].filter(Boolean).join(" · ");
}

/// The thought time a group of steps starts with; empty without a thought.
function thoughtTime(entries: LogEntry[], offset: number, steps: number[]) {
  let thoughts = 0, ms = 0;

  for (const at of steps) {
    const en = entries[at - offset];
    thoughts += en.fold?.thoughts ?? (en.kind === "thought" ? 1 : 0);
    ms += en.fold?.thought_ms ?? (en.kind === "thought" ? en.ms ?? 0 : 0);
  }

  return thoughts ? thoughtLabel(ms > 0 ? ms : null) : "";
}

/// A desktop's steps line: the same as `progressSummary`, with an icon, and with
/// the edits apart and first. `rest` is what follows them, or the whole line.
export interface StepsLine {
  icon: ToolKind | null;
  thought: string;
  edits: Edits | null;
  rest: string;
}

export function stepsLine(entries: LogEntry[], offset: number, steps: number[]): StepsLine {
  const counts = tally(entries, steps, offset), edits = editsOf(entries, offset, steps, counts.edit);
  const named = stepKinds(counts, true);
  const words = stepWords(entries, offset, steps, counts, named);
  // The edits are written from `edits`, so their words leave the list.
  const rest = (edits ? words.slice(1) : words).join(", ");
  return { icon: edits ? "edit" : named[0]?.kind ?? (callsIn(counts) ? "other" : null), thought: thoughtTime(entries, offset, steps), edits, rest: edits ? rest : capital(rest) };
}

/// A step as one short line: "Ran cargo test", "Read src/x.rs", "Running cargo
/// test" while it runs.
export function stepLabel(text: string, running = false, whole = false) {
  const { title } = parseTool(text);
  const beep = beepLine(title, running);

  if (beep != null) {
    const lines = beep.split("\n");
    return whole || lines.length === 1 ? beep : `${lines[0]} …`;
  }

  const lines = title.trim().split("\n");
  const line = whole ? title.trim() : lines.length > 1 ? `${lines[0]} …` : lines[0];
  const named = /^([A-Za-z][A-Za-z_]*): ([\s\S]*)$/.exec(line);
  const matched = named && (!named[1].includes("_") || NAMED[named[1].toLowerCase()] !== undefined) ? named : null;
  const bare = !matched ? /^([A-Za-z]+_[A-Za-z_]*)\s+([\s\S]*)$/.exec(line) : null;
  const bareKnown = bare && NAMED[bare[1].toLowerCase()] !== undefined ? bare : null;
  const kind = toolKind(text), what = matched ? matched[2] : bareKnown ? bareKnown[2] : line;
  const verb: Partial<Record<ToolKind, [string, string]>> = {
    command: ["Ran", "Running"], edit: ["Edited", "Editing"], read: ["Read", "Reading"], search: ["Searched", "Searching"], web: ["Fetched", "Fetching"],
  };
  const v = verb[kind];
  // A live title already starts with its verb ("Read src/x.rs"), except a
  // command, which is the command itself.
  if (!v || (!matched && !bareKnown && kind !== "command")) return line;
  return `${v[running ? 1 : 0]} ${what}`;
}

/// A tool's title without the harness's name for the tool (`exec: `,
/// `Bash: `).
export function commandOf(title: string) {
  return title.trim().replace(/^[A-Za-z][A-Za-z_]*: /, "");
}

/// Whether a step's row is open. The reader's choice (`chosen`) stands for as
/// long as the row is drawn; with none, a failed step starts open while it is
/// the newest of a running turn, so earlier failures stay one line.
export function stepOpen(failed: boolean, newest: boolean, chosen?: boolean) {
  return chosen ?? (failed && newest);
}

/// An agent's own warning or error among its words.
const WARNING = /^\s*(?:Warning: |API Error: |\u26a0\ufe0f?\s)/m;

/// The tools that ask the user something, by their bare names.
const ASKING = new Set(["AskUserQuestion", "request_user_input", "request_user_input_async", "ask_user", "ask_question", "question"]);

/// The call asks the user something: by its tool's name, else by its title or
/// by an input that wraps Beep's `ask_user`. The node's `asks_user` says the same.
export function asksUser(en: LogEntry) {
  if (en.kind !== "tool") return false;
  const title = parseTool(imageLines(en.text).text).title.trim(), name = en.tool?.name;
  if (name && ASKING.has(name)) return true;
  if (/^Beep: Ask(?::|$)/.test(title) || beepToolCall(en.tool)?.tool === "ask_user") return true;
  const head = title.split(":")[0].trim();
  if (/^(?:Run )?mcp(?:__beep__|_beep_)ask_user$/.test(head)) return true;
  if (/^beep[/.]ask_user$/.test(title.replace(/^Tool: /, "").split(":")[0].trim())) return true;
  // A title names the tool only when the call has no name of its own.
  return !name && ASKING.has(head);
}

/// The questions the input of an asking call holds, as the node's `asked_questions` reads them.
function askedQuestions(en: LogEntry) {
  let input: unknown = null;
  try { input = JSON.parse(en.tool?.input ?? "null"); } catch { /* cut or plain text */ }
  const args = record(input) ? input.arguments ?? input.Arguments ?? input : null;
  const asked = record(args) && Array.isArray(args.questions) ? args.questions : [args];

  return asked.flatMap(q => record(q) && typeof q.question === "string" ? [q.question.trim()] : []);
}

/// The session's own question entry follows the call at `at` before anything
/// else the agent did: the question shows there, so the call folds like any.
/// A call whose input holds its questions needs those, not a permission prompt.
export function askedShown(entries: LogEntry[], at: number, offset = 0) {
  const call = entries[at - offset];
  let missing = askedQuestions(call);
  const named = missing.length > 0;

  for (let i = at - offset + 1; i < entries.length; i++) {
    const en = entries[i];
    if (en.kind === "tool" || en.kind === "agent" || en.kind === "user") return false;
    if (en.fold && (en.fold.messages || callsIn(tally(entries, [i + offset], offset)))) return false;
    if (en.kind !== "question") continue;
    if (!named && /^(?:Asked|Answered): /.test(en.text)) return true;
    if (named && en.text.startsWith("Asked: ")) missing = missing.filter(q => !en.text.includes(q));
    if (named && !missing.length) return true;
  }

  return false;
}

/// The call at `at` asked the user and nothing else shows it.
export function stillAsks(entries: LogEntry[], at: number, offset = 0) {
  return asksUser(entries[at - offset]) && !askedShown(entries, at, offset);
}

function record(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

/// The questions of a finished call that asked and what was answered, or null
/// when the call does not hold both.
export function askedAnswers(en: LogEntry): Answered[] | null {
  const { status, output, title } = parseTool(imageLines(en.text).text);
  if (status !== "completed" || !asksUser(en)) return null;
  const named = /^Beep: Ask: ([\s\S]+)$/.exec(title.trim())?.[1];
  const questions = askedQuestions(en);
  if (!questions.length && named) questions.push(named);
  const said = (resultText(en.tool) || output).trim();
  if (!questions.length || !said) return null;

  // Claude words its answers as "question"="answer", Beep's tool as one line.
  const pairs = new Map([...said.matchAll(/"([^"]*)"="([^"]*)"/g)].map(m => [m[1], m[2]]));
  if (questions.every(q => pairs.has(q))) return questions.map(question => ({ question, answer: pairs.get(question) ?? "" }));
  return [{ question: questions.join(" "), answer: said.replace(/^The user (?:picked|answered): /, "") }];
}

/// A call, words or a thought, or a fold of them: a step of a turn's work.
export const isStep = (en: LogEntry) => !!en.fold || en.kind === "agent" || en.kind === "thought" || en.kind === "tool";

/// The steps of a turn that stay in view when it folds: notes (a model switch,
/// a compaction), subagents and the agent's own words that showed pictures or
/// a warning, and calls that asked the user.
export function keptSteps(entries: LogEntry[], t: Turn, offset = 0, pinned?: ReadonlySet<number>) {
  return t.steps.filter(at => {
    const en = entries[at - offset];
    if ((pinned?.has(at) && en.kind === "tool") || stillAsks(entries, at, offset)) return true;
    if (en.kind === "other") return true;
    if (en.kind !== "tool") return imageLines(en.text).names.length > 0 || (en.kind === "agent" && WARNING.test(en.text));
    return subagent(parseTool(imageLines(en.text).text).output) != null;
  });
}

/// A finished turn's steps: those that show under its heading, and those it
/// folds. Shown are what `keptSteps` keeps, a failed last call, the last
/// message of a turn without an answer, and what `stays` names.
export function foldTurn(entries: LogEntry[], t: Turn, offset: number, pinned: ReadonlySet<number>, stays: (at: number) => boolean) {
  const steps = t.steps.filter(at => holds(entries[at - offset]));
  const kept = new Set(keptSteps(entries, t, offset, pinned));
  const message = t.answer.length ? undefined : steps.findLast(at => entries[at - offset].kind === "agent");
  const called = steps.findLast(at => entries[at - offset].kind === "tool" || (!!entries[at - offset].fold && callsIn(tally(entries, [at], offset)) > 0));
  const failed = called != null && entries[called - offset].kind === "tool" && parseTool(imageLines(entries[called - offset].text).text).status === "failed";
  // Only words, thoughts, calls and folds of them fold, as on the node.
  const shows = (at: number) => !isStep(entries[at - offset]) || kept.has(at) || at === message || (failed && at === called) || stays(at);

  return { shown: steps.filter(shows), hidden: steps.filter(at => !shows(at)) };
}

/// The place of a turn's last entry but for notes, which older entries do not move.
export function turnEnd(entries: LogEntry[], t: Turn, offset = 0) {
  return [...t.steps, ...t.answer].findLast(at => entries[at - offset].kind !== "other") ?? t.key;
}

/// What a finished turn's open or folded state is kept by, beside the steps'
/// own places.
export function turnMark(entries: LogEntry[], t: Turn, offset = 0) {
  return -1 - turnEnd(entries, t, offset);
}

/// When a turn's first and last dated entries were sent, in milliseconds: what
/// its folds name and the entries held.
export function entryTimes(entries: LogEntry[], t: Turn, offset = 0): { start?: number; end?: number } {
  const times = [...(t.user == null ? [] : [t.user]), ...t.steps, ...t.answer].flatMap(at => {
    const en = entries[at - offset];
    return [en.sent_at, en.fold?.started_at, en.fold?.ended_at].filter(time => time != null);
  });
  return times.length > 1 ? { start: Math.min(...times) * 1000, end: Math.max(...times) * 1000 } : {};
}

/// Whether a turn with no message of its own is only notes, which show as
/// they are, without a heading.
export function onlyNotes(entries: LogEntry[], t: Turn, offset = 0) {
  return t.user == null && !t.answer.length && t.steps.every(at => entries[at - offset].kind === "other");
}

/// A thought's line once it ended: "Thought for 12s", or "Thought" when
/// its length is not known (a replayed session, an older node).
export function thoughtLabel(ms?: number | null) {
  return ms == null ? "Thought" : `Thought for ${duration(Math.max(ms, 1000))}`;
}

/// The place of the thought still arriving: the running turn's last entry,
/// a thought without a length. Null when there is none.
export function liveThought(entries: LogEntry[], t: Turn, running: boolean, offset = 0) {
  if (!running || t.answer.length) return null;
  const at = t.steps.at(-1);
  if (at == null) return null;
  const en = entries[at - offset];
  return en.kind === "thought" && en.ms == null ? at : null;
}

/// How a turn stands: finished, the agent working, or waiting on an answer.
export type TurnState = "done" | "working" | "waiting";

/// The turn's heading, with its length when it is known.
export function heading(state: TurnState, ms: number | null) {
  const d = ms == null ? "" : duration(ms);
  if (state === "waiting") return d ? `Waiting for you · ${d}` : "Waiting for you";
  if (state === "working") return d ? `Working for ${d}` : "Working";
  return d ? `Worked for ${d}` : "Worked";
}

/// What is known of when a session's turns ran.
interface TurnTimes {
  /// The turn opens the session.
  first: boolean;
  /// The turn is the newest.
  last: boolean;
  running: boolean;
  /// When this window saw it start and end, if it did.
  seenStart?: number;
  seenEnd?: number;
  sessionStart?: number;
  lastActivity?: number;
}

/// When a turn started and ended, as far as the session says.
export function span(t: TurnTimes): { start?: number; end?: number } {
  const start = t.first && t.sessionStart ? t.sessionStart : t.seenStart;
  const end = t.running ? undefined : t.seenEnd ?? (t.last && t.lastActivity ? t.lastActivity : undefined);
  return { start, end: start != null && end != null && end < start ? undefined : end };
}
