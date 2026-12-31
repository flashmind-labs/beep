// The `/` and `@` menus of a session's composer and of the start fields: the
// agent's commands and skills while the message starts with `/`, and models,
// files and other chats after an `@`. The commands and models are asked of the
// machine when a menu opens; the files are read once and kept until their
// folder says it changed. What opens a menu, what it lists and what its keys
// do is in mention-state.ts.
import { type Tree, isTree, mergeTree, unreadFolders, type Listing } from "../../stores/agentpane/files-state.ts";
import { onLeaveWorktrees, paneRoot, watchRoot } from "../../stores/agentpane/worktree.ts";
import { mentioned } from "../../stores/agentpane/worktree-state.ts";
import { showAgentMenu } from "./composer-ui.tsx";
import { S } from "../../stores/bar/core.ts";
import { paneShown } from "../../ui/active.ts";
import { pushedEach } from "../../ui/snapshot-state.ts";
import { getItem, setItem } from "../../ui/storage.ts";
import { invoke } from "../../ui/tauri.ts";
import { AG, ensureAgentHosts, type AgentSession } from "../../stores/agents/agents-state.ts";
import { allowedOf, harnessesOn } from "../../stores/agents/agentpick.ts";
import { modelsOn } from "../../stores/agents/model-store.ts";
import { placeOf } from "../../stores/agents/place.ts";
import { projectOf } from "../../stores/agents/running-state.ts";
import { ensureSessions, sessions } from "../../stores/agents/sessions.ts";
import { state } from "../../stores/center/state.ts";
import { projectHarnesses, projectHarnessesKnown, readProjectHarnesses } from "../project/project-harnesses.tsx";
import {
  type AgentCommand, type FileIndex, type Row, type Trigger,
  filePaths, filterCommands, filterMentions, indexFiles, menuKey, parseRemembered, picked, triggerAt,
} from "../../stores/agents/mention-state.ts";

/// A list of commands this old is asked for again when a menu opens.
const COMMANDS_FRESH_MS = 5000;
/// Trees read at once, and the files the walk stops at.
const WALK_AT_ONCE = 8;
const WALK_FILES = 50_000;

interface Cached<T> {
  key: string;
  at: number;
  value: T;
}

let commands: Cached<AgentCommand[]> | null = null;
let askedCommands = "";
/// The files read of a folder, and whether it said it changed in a way its pushed listings did not
/// cover: the next menu reads it again.
let files: (Cached<FileIndex> & { stale: boolean }) | null = null;
/// The folder listings behind `files`, kept for the updates that push them.
let walked: { key: string; listings: Map<string, Listing> } | null = null;
/// The watch of the folder `files` is of, and whether it belongs to the session pane.
let watched: { key: string; session: boolean; stop: () => void } | null = null;

onLeaveWorktrees(() => {
  if (!watched?.session) return;
  watched.stop();
  watched = null;
  walking = "";
  if (files) files.stale = true;
});
/// Where the last commands each harness reported are kept between launches.
const REMEMBERED_KEY = "beep.agentCommands";
let remembered: Map<string, AgentCommand[]> | null = null;

/// The last commands `agent` reported, on any machine.
function rememberedOf(agent: string): AgentCommand[] {
  if (!remembered) {
    try { remembered = parseRemembered(getItem(REMEMBERED_KEY)); } catch { remembered = new Map(); }
  }
  return remembered.get(agent) ?? [];
}

function remember(agent: string, value: AgentCommand[]) {
  rememberedOf(agent);
  remembered?.set(agent, value);
  setItem(REMEMBERED_KEY, JSON.stringify(Object.fromEntries(remembered ?? [])));
}
let walking = "";

/// Asks the session's machine for its commands, then `again`. A machine
/// that cannot say (an older node, a failed read) offers none.
async function readCommands(key: string, from: MenuCommands & { session: string }, again: () => void) {
  if (askedCommands === key) return;
  askedCommands = key;
  let value: AgentCommand[] = [];

  try {
    value = await invoke<AgentCommand[]>("agent_commands", { machineId: from.machine, session: from.session });
    if (value.length) remember(from.agent, value);
  } catch {
    // No commands: the menu does not open.
  }

  askedCommands = "";
  commands = { key, at: Date.now(), value };
  again();
}

/// Reads the session's tree to its files, showing what is read so far through `again`.
async function readFiles(key: string, machine: string, root: string, session: boolean, again: () => void) {
  if (walking === key) return;
  walking = key;
  const listings = new Map<string, Listing>();
  walked = { key, listings };
  watchFiles(key, machine, root, session, again);
  let next = [""];

  try {
    while (next.length && walking === key) {
      const got = await Promise.all(next.map(path => invoke<Tree>("agent_tree", { machineId: machine, root, path, ignored: false, deep: true })));
      for (const tree of got) mergeTree(listings, tree);
      const paths = filePaths(listings);
      files = { key, at: Date.now(), value: indexFiles(paths), stale: false };
      again();
      if (paths.length >= WALK_FILES) break;
      next = unreadFolders(listings).slice(0, WALK_AT_ONCE);
    }
  } catch {
    // Keeps the files read so far.
  }

  if (walking === key) walking = "";
}

/// Follows the folder `files` is of: an update that pushes its listings is merged into the index,
/// any other marks it for a read at the next menu.
function watchFiles(key: string, machine: string, root: string, session: boolean, again: () => void) {
  if (watched?.key === key) { watched.session = session; return; }
  watched?.stop();
  watched = { key, session, stop: watchRoot(machine, root, data => {
    if (walked?.key !== key || !files || files.key !== key) return;
    let merged = false;

    for (const { args, pushed } of pushedEach<unknown>(data, "agent_tree")) {
      if (args.machineId !== machine || args.root !== root || args.deep !== true || args.ignored !== false || !("value" in pushed) || !isTree(pushed.value)) continue;
      mergeTree(walked.listings, pushed.value);
      merged = true;
    }

    if (!merged) { files.stale = true; return; }
    files = { key, at: Date.now(), value: indexFiles(filePaths(walked.listings)), stale: false };
    again();
  }) };
}

/// Where a field's menus look: the folder on `machine` whose files are
/// offered, under `cwd`, and the running session whose commands are, on its
/// own machine (null offers no commands).
export interface MenuPlace {
  machine: string;
  root: string;
  cwd: string;
  /// The imported project whose checkout holds `cwd`, for its allowed harnesses.
  project: string | null;
  commands: MenuCommands | null;
  /// The open session the field belongs to, which `@` leaves out; null in a start field.
  session: { machine: string; id: string } | null;
}

/// Whose commands a menu offers: the running session `session` of harness
/// `agent`, or, while it is null or not read yet, what `agent` last reported.
interface MenuCommands {
  agent: string;
  machine: string;
  session: string | null;
}

/// The open session page's place, while its pane shows.
function sessionPlace(): MenuPlace | null {
  if (S.view !== "agent" || !paneShown()) return null;
  const s = AG.page?.session;
  if (!s || s.external) return null;
  const main = s.place?.main ?? placeOf(s)?.main;
  const project = projectOf({ machine_id: s.machine_id, cwd: s.cwd, main }, state.home?.projects ?? [])?.name ?? null;
  return { machine: s.machine_id, root: paneRoot() || s.cwd, cwd: s.cwd, project, commands: { agent: s.agent, machine: s.machine_id, session: s.id }, session: { machine: s.machine_id, id: s.id } };
}

/// The menus for an agent `agent` about to start in `cwd` on `machine`. A
/// harness reports its commands only while a session runs, and a node
/// answers only for the sessions it runs, so the commands are those of the
/// latest running Beep session of that harness: in `cwd`, else on `machine`,
/// else on any machine, else the last ones it reported. Another machine's
/// list is a best effort: the built-in commands match, its skills may not.
export function menuPlaceFor(machine: string, agent: string | null, cwd: string, project?: string | null): MenuPlace {
  const resolvedProject = project !== undefined ? project : projectOf({ machine_id: machine, cwd }, state.home?.projects ?? [])?.name ?? null;
  if (!agent) return { machine, root: cwd, cwd, project: resolvedProject, commands: null, session: null };
  const latest = (rows: AgentSession[]) => rows.reduce<AgentSession | null>((best, s) => !best || s.last_activity > best.last_activity ? s : best, null);
  const running = sessions.filter(s => s.agent === agent && !s.external && s.status !== "ended" && s.status !== "closing");
  const here = running.filter(s => s.machine_id === machine);
  const session = latest(here.filter(s => s.cwd === cwd)) ?? latest(here) ?? latest(running);
  return { machine, root: cwd, cwd, project: resolvedProject, commands: { agent, machine: session?.machine_id ?? machine, session: session?.id ?? null }, session: null };
}

/// Makes `field` offer commands and files as it is typed in, for the place
/// `place` gives (null while it offers none; a session's page by default).
/// Call it once for each field drawn.
const boundMenus = new WeakMap<HTMLTextAreaElement, () => void>();

export function bindMentionMenu(field: HTMLTextAreaElement, place: () => MenuPlace | null = sessionPlace) {
  const existing = boundMenus.get(field);
  if (existing) { existing(); return; }
  let open = false;
  let rows: Row[] = [];
  let trigger: Trigger | null = null;
  let index = 0;
  let composing = false;
  // Set once the user closed the menu, by trigger offset, or left the field:
  // late async reads must not reopen a dismissed trigger by themselves.
  let blurred = false;
  let dismissedAt: number | null = null;

  const refresh = () => { open = rows.length > 0; showAgentMenu(rows, index, pick); };
  const close = () => {
    if (!open) return;
    rows = []; trigger = null; refresh();
  };
  boundMenus.set(field, close);
  const light = (to: number) => { index = to; refresh(); };
  const draw = (found: Row[], t: Trigger) => {
    const same = trigger?.kind === t.kind && trigger.start === t.start;
    rows = found; trigger = t;
    light(same ? Math.min(index, found.length - 1) : 0);
  };

  const dismiss = () => { dismissedAt = trigger?.start ?? null; close(); };
  const leave = () => { blurred = true; close(); };
  const again = () => { if (!blurred) update(); };
  const typed = () => { blurred = false; update(); };

  const update = () => {
    if (!field.isConnected) return;
    const at = place();
    const t = composing || !at ? null : triggerAt(field.value, field.selectionStart);
    if (!t || !at) { dismissedAt = null; return close(); }
    if (dismissedAt !== null) {
      if (t.start === dismissedAt) return close();
      dismissedAt = null;
    }
    const opening = !open || trigger?.kind !== t.kind || trigger?.start !== t.start;

    if (t.kind === "command") {
      const from = at.commands;
      if (!from) return close();
      const { session } = from;
      const key = `${from.machine}\n${session}`;
      if (session && opening && (commands?.key !== key || Date.now() - commands.at > COMMANDS_FRESH_MS)) void readCommands(key, { ...from, session }, again);
      const read = session && commands?.key === key ? commands.value : [];
      const list = read.length ? read : rememberedOf(from.agent);
      const found = filterCommands(list, t.query);
      return found.length ? draw(found, t) : close();
    }

    const { machine, root, cwd, project } = at;
    const key = root ? `${machine}\n${root}` : "";
    if (opening && key && (files?.key !== key || files.stale)) void readFiles(key, machine, root, place === sessionPlace, again);
    if (opening && !AG.hosts) void ensureAgentHosts().then(again);
    if (opening && !sessions.length) void ensureSessions().then(again);
    const harnessesKnown = projectHarnessesKnown(project);
    if (project && (opening || !harnessesKnown)) {
      const before = harnessesKnown ? JSON.stringify(projectHarnesses(project)) : null;
      void readProjectHarnesses(project).then(next => {
        if (before === null || JSON.stringify(next) !== before) again();
      });
    }
    const raw = harnessesKnown ? harnessesOn(AG.hosts, machine || null, null) : [];
    const agents = harnessesKnown
      ? allowedOf(raw.length ? raw : at.commands?.agent ? [at.commands.agent] : [], projectHarnesses(project))
      : [];
    const models = machine
      ? agents.map(agent => ({ agent, list: modelsOn(machine, agent, again) }))
      : [];
    const own = { machine_id: at.session?.machine ?? machine, id: at.session?.id ?? "", cwd };
    const found = filterMentions({
      models,
      files: key && files?.key === key ? files.value : null,
      shownPath: path => mentioned(root, cwd, path),
      chats: sessions,
      currentChat: own,
      projects: state.home?.projects ?? [],
    }, t.query);
    return found.length ? draw(found, t) : close();
  };

  const pick = (i: number) => {
    const row = rows[i], t = trigger;
    if (!row || !t) return;
    const done = picked(field.value, field.selectionStart, t, row);
    dismissedAt = null;
    close();
    field.value = done.text;
    field.setSelectionRange(done.caret, done.caret);
    field.focus();
  };

  field.addEventListener("input", typed);
  field.addEventListener("click", typed);
  field.addEventListener("compositionstart", () => { composing = true; });
  field.addEventListener("compositionend", () => { composing = false; typed(); });
  field.addEventListener("blur", leave);
  field.addEventListener("keydown", e => {
    if (!open) return;
    const act = menuKey(rows.length, index, e.key, { shift: e.shiftKey, alt: e.altKey, ctrl: e.ctrlKey, meta: e.metaKey, composing: composing || e.isComposing || e.keyCode === 229 });
    if (act.type === "none") return;
    // The window's keys (Enter sends, Esc goes back) are not for the menu's.
    e.preventDefault();
    e.stopPropagation();
    if (act.type === "move") light(act.index);
    else if (act.type === "close") dismiss();
    else pick(index);
  });
}
