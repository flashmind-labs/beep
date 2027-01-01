// A session and everything its agents started: the kept members a node still
// knows beside the live rows. No DOM here.
import type { AgentSession } from "./agents-state.ts";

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

/// The members in an `agent_family` answer; null when it is none.
export function familyAgents(value: unknown): FamilyMember[] | null {
  if (typeof value !== "object" || value === null || !("agents" in value) || !Array.isArray(value.agents)) return null;
  return value.agents.filter(isMember);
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

/// The machines where a child under `root` left the list or changed its status
/// between `before` and `after`.
export function memberChanged(before: readonly AgentSession[], after: readonly AgentSession[], root: FamilyRoot): string[] {
  const now = new Map(after.map(row => [rowKey(row), row.status]));
  const changed = before.filter(row => !!row.parent && now.get(rowKey(row)) !== row.status
    && row.parent.root === root.id && row.parent.root_machine_id === root.machine_id);
  return [...new Set(changed.map(row => row.machine_id))];
}
