// Coding agents that other agents started: where a child sits under its parent
// in a list, and how its card in the parent's log finds its row. No DOM here.
import type { AgentSession } from "./agents-state.ts";
import { runningKey, sessionRuns } from "./running-state.ts";

/// A row of the list, and how deep it sits under the session that started it.
export interface Nested<Row = AgentSession> {
  row: Row;
  depth: number;
}

/// The deepest a chain of agents starting agents goes, as the node allows.
const MAX_DEPTH = 3;

const same = (a: Pick<AgentSession, "machine_id" | "id">, b: Pick<AgentSession, "machine_id" | "id">) => a.machine_id === b.machine_id && a.id === b.id;

/// The row of the session that started `s`, when the list has it. A parent is
/// listed under the agent's own id, or the id its node gave it before that.
export function parentRow(rows: readonly AgentSession[], s: Pick<AgentSession, "machine_id" | "id">): AgentSession | undefined {
  return startedBy(rows, rows.find(r => same(r, s)) ?? {});
}

/// What names who started a session: its parent link.
type Started = Partial<Pick<AgentSession, "parent" | "machine_id" | "cwd">>;

/// The row of the session that started `s`, when it names a parent.
export const startedBy = (rows: readonly AgentSession[], s: Started): AgentSession | undefined => starters(rows)(s);

/// `startedBy` for many sessions of the same `rows`, which are read once.
export function starters<Row extends Pick<AgentSession, "machine_id" | "id">>(rows: readonly Row[]): (s: Started) => Row | undefined {
  const byId = new Map<string, Row>();
  const keep = (machine: string, name: string, row: Row) => { if (!byId.has(`${machine}\n${name}`)) byId.set(`${machine}\n${name}`, row); };

  for (const row of rows) keep(row.machine_id, row.id, row);

  return s => {
    const p = s.parent;
    if (!p) return undefined;
    return byId.get(`${p.machine_id}\n${p.id}`) ?? (p.key !== "" ? byId.get(`${p.machine_id}\n${p.key}`) : undefined);
  };
}

/// An independent child's parent has ended, so the child is a chat of its own.
const released = (s: Started, parent: { status: string | null } | undefined) => !!s.parent?.independent && (!parent || parent.status === "ended");

/// Whether a session of `rows` shows only under the session that started it,
/// not as a chat of its own.
export function hides(rows: readonly { machine_id: string; id: string; status: string | null }[]): (s: Started) => boolean {
  const from = starters(rows);
  return s => !!s.parent && !released(s, from(s));
}

/// What `nest` reads of a row.
type Placeable = Pick<AgentSession, "machine_id" | "id" | "status" | "started_at"> & Started;

/// What the left panel lists under each of `chats`, by the chat's `runningKey`: the sessions of
/// `started` that it started, and those they started, that run or ask. While the session `open`
/// is the chat or one of these, all of them.
export function subitems(chats: readonly Placeable[], started: readonly AgentSession[], open: string | null): Map<string, Nested[]> {
  const isChat = new Set(chats.map(runningKey)), known = new Set(started.map(runningKey));
  // A chat the sessions do not list still heads what it started.
  const unlisted = chats.filter(chat => !known.has(runningKey(chat)))
    .map(({ machine_id, id, status, started_at }) => ({ machine_id, id, status, started_at }));
  const trees: Nested<Placeable | AgentSession>[][] = [];

  for (const n of nest<Placeable | AgentSession>([...started, ...unlisted])) {
    if (n.depth === 0) trees.push([n]);
    else trees.at(-1)?.push(n);
  }

  const under = new Map<string, Nested[]>();

  for (const [head, ...rest] of trees) {
    const key = runningKey(head.row);
    if (!isChat.has(key)) continue;
    const all = [head, ...rest].some(n => runningKey(n.row) === open);
    const shown = rest.filter((n): n is Nested => "agent" in n.row && !isChat.has(runningKey(n.row))
      && (all || n.row.status === "asking" || sessionRuns(n.row)));
    if (shown.length) under.set(key, shown);
  }

  return under;
}

/// The chat `session` lists under in `rows`; itself when it is a chat of its own.
export function chatOf<Row extends Pick<AgentSession, "machine_id" | "id" | "status"> & Started>(rows: readonly Row[], session: Row): Row {
  const from = starters(rows), hidden = hides(rows);
  let at = rows.find(row => same(row, session)) ?? session;

  for (let depth = 0; depth < MAX_DEPTH && hidden(at); depth++) {
    const parent = from(at);
    if (!parent) break;
    at = parent;
  }

  return at;
}

/// `rows` with each child right under its parent, in the order the list had
/// them: a child is not a top-level row. A child whose parent is not listed
/// (another machine is off, the parent was deleted) stays top-level.
export function nest<Row extends Placeable>(rows: Row[]): Nested<Row>[] {
  const kids = new Map<Row, Row[]>();
  const nested = new Set<Row>();

  const from = starters(rows);

  for (const row of rows) {
    const parent = from(row);
    if (!parent || parent === row || released(row, parent)) continue;
    kids.set(parent, [...(kids.get(parent) ?? []), row]);
    nested.add(row);
  }

  const out: Nested<Row>[] = [];
  const seen = new Set<Row>();
  const add = (row: Row, depth: number) => {
    if (seen.has(row)) return;
    seen.add(row);
    out.push({ row, depth });
    const under = [...(kids.get(row) ?? [])].sort((a, b) => a.started_at - b.started_at);
    for (const kid of under) add(kid, Math.min(depth + 1, MAX_DEPTH));
  };
  for (const row of rows) if (!nested.has(row)) add(row, 0);
  // A loop of parents (none is top-level) still lists every row once.
  for (const row of rows) add(row, 0);
  return out;
}

/// A machine as agents name it: lower case, one word, as `command_name` makes it.
export const machineName = (name: string) =>
  name.toLowerCase().replace(/['\u2019]/g, "").split(/[^\p{L}\p{N}]+/u).filter(part => part !== "").join("-");

/// A session named by a `beep://session/...` link or an inline session id.
export interface SessionLinkRef {
  id: string;
  machine: string | null;
}

/// Splits `<id>` or `<id>@<machine>` into its session id and optional machine qualifier.
export function parseSessionRef(text: string): SessionLinkRef | null {
  const trimmed = text.trim();
  if (!trimmed || /\s/.test(trimmed)) return null;
  const at = trimmed.lastIndexOf("@");

  if (at >= 0) {
    const id = trimmed.slice(0, at), machine = trimmed.slice(at + 1);
    return id && machine ? { id, machine } : null;
  }

  return { id: trimmed, machine: null };
}

/// The session a `beep://session/<id>` or `beep://session/<id>@<machine>` link points at, or null.
export function linkedSession(href: string): SessionLinkRef | null {
  const match = /^beep:\/\/session\/(.+)$/i.exec(href.trim());
  if (!match) return null;
  let raw = match[1].replace(/[?#].*$/, "").replace(/\/+$/, "");

  try { raw = decodeURI(raw); } catch {}
  return raw ? parseSessionRef(raw) : null;
}

/// The canonical `beep://session/...` URL for `session`.
export function sessionHref(session: Pick<AgentSession, "id" | "machine_name">): string {
  const host = session.machine_name ? machineName(session.machine_name) : "";
  return host ? `beep://session/${encodeURI(session.id)}@${encodeURI(host)}` : `beep://session/${encodeURI(session.id)}`;
}

/// A model and its harness named by a `beep://model/<harness>/<model>` link.
export interface ModelLinkRef {
  agent: string;
  model: string;
}

const encodeUrlToken = (text: string) =>
  encodeURIComponent(text).replace(/[()]/g, ch => ch === "(" ? "%28" : "%29");

/// The canonical `beep://model/<harness>/<model>` URL for `agent` and `model`.
export function modelHref(agent: string, model: string): string {
  return `beep://model/${encodeUrlToken(agent)}/${encodeUrlToken(model)}`;
}

/// The harness and model ID a `beep://model/<harness>/<model>` link points at, or null.
export function linkedModel(href: string): ModelLinkRef | null {
  const match = /^beep:\/\/model\/([^/?#]+)\/([^?#]+?)\/?(?:[?#].*)?$/i.exec(href.trim());
  if (!match) return null;

  try {
    const agent = decodeURIComponent(match[1]).trim();
    const model = decodeURIComponent(match[2]).trim();
    return agent && model ? { agent, model } : null;
  } catch {
    return null;
  }
}

/// The session in `rows` matching `ref`, preferring `preferMachineId` when `ref.machine` is unset.
export function findLinkedSession<T extends Pick<AgentSession, "id" | "machine_id" | "machine_name">>(
  rows: readonly T[],
  ref: SessionLinkRef,
  preferMachineId?: string | null,
): T | undefined {
  const wanted = ref.machine ? machineName(ref.machine) : "";
  const matches = rows.filter(r => r.id === ref.id && (!ref.machine || r.machine_id === ref.machine || (!!wanted && machineName(r.machine_name) === wanted)));
  if (!matches.length) return undefined;
  return (preferMachineId ? matches.find(r => r.machine_id === preferMachineId) : undefined) ?? matches[0];
}

/// The row a card in a parent's log opens: its `[child]` line gives the id
/// (`<id>@<machine>`) and the id the machine listed it under.
export function childRow(rows: AgentSession[], id: string, key = ""): AgentSession | undefined {
  const at = id.lastIndexOf("@");
  const session = at < 0 ? id : id.slice(0, at), machine = at < 0 ? "" : id.slice(at + 1);
  return rows.find(r => (r.id === session || (key !== "" && r.id === key)) && (!machine || machineName(r.machine_name) === machine));
}

/// `rows` as `nest` made them, split into the trees with a session still
/// going and the trees where every session `ended` says ended. A tree stays
/// whole, so a child never leaves the parent it sits under.
export function splitEnded(rows: Nested[], ended: (row: AgentSession) => boolean): { live: Nested[]; ended: Nested[] } {
  const trees: Nested[][] = [];

  for (const n of rows) {
    if (n.depth === 0 || !trees.length) trees.push([n]);
    else trees[trees.length - 1].push(n);
  }

  const done = (tree: Nested[]) => tree.every(n => ended(n.row));
  return { live: trees.filter(t => !done(t)).flat(), ended: trees.filter(done).flat() };
}
