// A session and everything its agents started: the kept members a node still
// knows beside the live rows, and what their turns draw. No DOM here.
import type { TimelineTurn } from "../timeline/timeline-state.ts";
import type { AgentSession } from "./agents-state.ts";
import { isNativeSession } from "./native-session-state.ts";

/// A member as `agent_family` returns it: its row, and what it used.
export type FamilyMember = AgentSession & { tokens: number; turns: number };

export interface FamilyRoot {
  machine_id: string;
  id: string;
}

type Member = Pick<AgentSession, "machine_id" | "id" | "parent">;

const rowKey = (row: Pick<AgentSession, "machine_id" | "id">) => `${row.machine_id}\n${row.id}`;

function isMember(value: unknown): value is FamilyMember {
  return typeof value === "object" && value !== null
    && "id" in value && typeof value.id === "string"
    && "machine_id" in value && typeof value.machine_id === "string"
    && "status" in value && typeof value.status === "string"
    && "tokens" in value && typeof value.tokens === "number";
}

function isTurn(value: unknown): value is TimelineTurn {
  return typeof value === "object" && value !== null
    && "session" in value && typeof value.session === "string"
    && "machine_id" in value && typeof value.machine_id === "string"
    && "at" in value && typeof value.at === "number"
    && "tools" in value && Array.isArray(value.tools)
    && "tool_works" in value && Array.isArray(value.tool_works)
    && "steers" in value && Array.isArray(value.steers)
    && "messages" in value && Array.isArray(value.messages);
}

export interface FamilyAnswer {
  agents: FamilyMember[];
  turns: TimelineTurn[];
  /// The node cut members or turns.
  more: boolean;
}

/// An `agent_family` answer; null when it is none.
export function familyAnswer(value: unknown): FamilyAnswer | null {
  if (typeof value !== "object" || value === null || !("agents" in value) || !Array.isArray(value.agents)) return null;
  const turns = "turns" in value && Array.isArray(value.turns) ? value.turns.filter(isTurn) : [];

  return { agents: value.agents.filter(isMember), turns, more: "more" in value && value.more === true };
}

/// The top of a session's chain, as the link on it or on its row names it;
/// a session with no link is its own.
export function familyRoot(rows: readonly AgentSession[], session: Member): FamilyRoot {
  const link = session.parent ?? rows.find(row => rowKey(row) === rowKey(session))?.parent;
  return link ? { machine_id: link.root_machine_id, id: link.root } : { machine_id: session.machine_id, id: session.id };
}

/// The live rows and the kept members that have none.
export function mergeFamily(live: readonly AgentSession[], kept: readonly FamilyMember[]): AgentSession[] {
  const known = new Set(live.map(rowKey));
  return [...live, ...kept.filter(row => !known.has(rowKey(row)))];
}

/// A session Beep runs under `root`: a harness's own subagent and a reviewer
/// are not members.
const isChildOf = (row: Member & Pick<AgentSession, "reviewer">, root: FamilyRoot) =>
  !row.reviewer && !isNativeSession(row.id) && !!row.parent && row.parent.root === root.id && row.parent.root_machine_id === root.machine_id;

export const isRoot = (row: Member, root: FamilyRoot) => row.machine_id === root.machine_id && row.id === root.id;

/// The rows of `rows` that are `root` or under it.
export const familyOf = (rows: readonly AgentSession[], root: FamilyRoot) =>
  rows.filter(row => isRoot(row, root) || isChildOf(row, root));

/// The machines where a child under `root` came, left the list or changed its
/// status between `before` and `after`. With `lead`, the root counts too.
export function memberChanged(before: readonly AgentSession[], after: readonly AgentSession[], root: FamilyRoot, lead = false): string[] {
  const states = (rows: readonly AgentSession[]) => new Map(rows
    .filter(row => isChildOf(row, root) || (lead && isRoot(row, root)))
    .map(row => [rowKey(row), row]));
  const was = states(before), now = states(after);
  const changed = [...was, ...now].filter(([key]) => was.get(key)?.status !== now.get(key)?.status);

  return [...new Set(changed.map(([, row]) => row.machine_id))];
}

/// Whether `root` has a member to show beside itself.
export const hasAgents = (members: readonly AgentSession[], turns: readonly TimelineTurn[], root: FamilyRoot) =>
  members.some(row => !isRoot(row, root)) || turns.some(turn => turn.root !== null);

export type ToolWork = TimelineTurn["tool_works"][number];

export interface AgentSpan {
  from: number;
  to: number;
  ticks: { at: number; work: ToolWork }[];
}

export interface AgentLane {
  /// The session's id.
  id: string;
  name: string;
  agent: string;
  /// The live or kept row; null for a deleted member.
  row: AgentSession | null;
  tokens: number | null;
  turns: number;
  spans: AgentSpan[];
}

export interface AgentMessage {
  key: string;
  at: number;
  /// Lane numbers; `from` is null for the user and for a sender with no lane.
  from: number | null;
  to: number;
  user: boolean;
  text: string;
}

export interface AgentsLayout {
  lanes: AgentLane[];
  /// Oldest first.
  messages: AgentMessage[];
  start: number;
  end: number;
}

/// `id` without the machine a message may name its sender with.
const bare = (id: string) => id.split("@")[0];

/// The lanes and messages of `root`'s family. A running turn ends at `answeredAt`.
export function agentsLayout(root: FamilyRoot, members: readonly AgentSession[], kept: readonly FamilyMember[], turns: readonly TimelineTurn[], answeredAt: number): AgentsLayout {
  const sorted = [...turns].sort((a, b) => a.at - b.at || a.session.localeCompare(b.session));
  const first = new Map<string, number>();
  for (const turn of sorted) if (!first.has(turn.session)) first.set(turn.session, turn.at);

  const rows = new Map(members.map(row => [row.id, row]));
  const ids = [...new Set([...rows.keys(), ...first.keys()])].filter(id => id !== root.id)
    .sort((a, b) => (first.get(a) ?? Infinity) - (first.get(b) ?? Infinity) || a.localeCompare(b));

  const lanes: AgentLane[] = [root.id, ...ids].map(id => {
    const row = rows.get(id) ?? null;
    const own = sorted.filter(turn => turn.session === id);
    const used = kept.find(member => member.id === id);
    const agent = row?.agent ?? own[0]?.agent ?? "";
    const spans = own.map(turn => {
      const to = Math.max(turn.at, turn.ended_at ?? answeredAt);
      return { from: turn.at, to, ticks: turn.tools.map((offset, i) => ({ at: Math.min(to, turn.at + offset), work: turn.tool_works[i] ?? "other" })) };
    });

    return { id, name: id === root.id ? "lead" : row?.title || own.at(-1)?.title || agent, agent, row, tokens: used?.tokens || null, turns: used?.turns ?? own.length, spans };
  });

  const laneOf = new Map(lanes.map((lane, i) => [lane.id, i]));
  const messages: AgentMessage[] = [];

  for (const turn of sorted) {
    const to = laneOf.get(turn.session);
    if (to === undefined) continue;
    const key = `${turn.session}\n${turn.at}`;

    if (turn.from === "user" && turn.text) messages.push({ key: `${key}\nprompt`, at: turn.at, from: null, to, user: true, text: turn.text });
    turn.steers.forEach((steer, i) => messages.push({ key: `${key}\nsteer${i}`, at: turn.at + steer.at, from: null, to, user: true, text: steer.text }));

    // Between agents, only a member's turns tell: what came in, and its reply.
    if (to === 0) continue;
    turn.messages.forEach((message, i) => messages.push({ key: `${key}\nsent${i}`, at: turn.at + message.at, from: laneOf.get(bare(message.from)) ?? null, to, user: false, text: message.text }));

    if (turn.from !== "agent" || turn.stop !== "end_turn" || turn.ended_at === null) continue;
    const parent = lanes[to].row?.parent?.id ?? turn.messages[0]?.from ?? root.id;
    messages.push({ key: `${key}\nreply`, at: turn.ended_at, from: to, to: laneOf.get(bare(parent)) ?? 0, user: false, text: turn.reply });
  }

  messages.sort((a, b) => a.at - b.at || a.key.localeCompare(b.key));
  const start = sorted[0]?.at ?? answeredAt;
  const end = Math.max(start + 1, ...lanes.flatMap(lane => lane.spans.map(span => span.to)), ...messages.map(message => message.at));

  return { lanes, messages, start, end };
}

export type AgentsRow = { kind: "lane"; lane: number } | { kind: "fold"; count: number };

/// The timeline's rows: the lead and every lane with turns, then the others
/// folded into one row, listed after it when `open`.
export function agentRows(lanes: readonly AgentLane[], open: boolean): AgentsRow[] {
  const empty = lanes.flatMap((lane, i) => i > 0 && lane.spans.length === 0 ? [i] : []);
  const folds = empty.length > 1;
  const shown: AgentsRow[] = lanes.flatMap((_, i) => folds && empty.includes(i) ? [] : [{ kind: "lane", lane: i }]);
  if (!folds) return shown;

  return [...shown, { kind: "fold", count: empty.length }, ...(open ? empty.map(lane => ({ kind: "lane" as const, lane })) : [])];
}
