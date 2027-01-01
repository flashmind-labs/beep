// The family of the open session's page, asked when the page opens and again
// for a machine whose member rows change. One page is open, so one is kept.
import { createStore } from "zustand";
import { invoke } from "../../ui/tauri.ts";
import type { TimelineTurn } from "../timeline/timeline-state.ts";
import { AG, type AgentPage, type AgentSession, type OpenAgent } from "./agents-state.ts";
import { familyAnswer, familyOf, familyRoot, hasAgents, isRoot, memberChanged, mergeFamily, type FamilyMember, type FamilyRoot } from "./family-state.ts";
import { isNativeSession } from "./native-session-state.ts";
import { sessions, sessionsRead } from "./sessions.ts";

export interface Family {
  open: OpenAgent;
  root: FamilyRoot;
  agents: FamilyMember[];
  turns: TimelineTurn[];
  more: boolean;
  /// Unix seconds of the last answer: where a running turn's span ends.
  answeredAt: number;
  /// The live rows and kept members of this family.
  members: AgentSession[];
  /// What the page shows.
  view: "chat" | "agents";
}

export const familyStore = createStore<Family | null>(() => null);

/// The live rows last looked at.
let seen: AgentSession[] = [];

/// Called when an answer changed the kept members.
export const familyRead = new Set<() => void>();

/// Whether the page offers its Agents view: it has a member, and the lead's node
/// answered with the lead. A node too old to record turns does not, nor does
/// any node for the assistant and its threads.
export const showsAgents = (family: Family) => hasAgents(family.members, family.turns, family.root)
  && family.agents.some(row => isRoot(row, family.root));

/// Numbers the asks, and the newest one each machine's answer was taken from.
let asks = 0;
const taken = new Map<string, number>();

/// The live rows and the kept members of the open page's family.
export const familyRows = () => mergeFamily(sessions, familyStore.getState()?.agents ?? []);

/// The kept members of `page`'s family, asking for them when the page is new.
export function familyMembers(page: AgentPage): readonly FamilyMember[] {
  const open = AG.open;
  if (!open || isNativeSession(page.session.id)) return [];

  const family = familyStore.getState();
  if (family?.open === open) return family.agents;

  const root = familyRoot(familyRows(), page.session);
  // Another page of the same family keeps what it had until the answer.
  const had = family?.root.id === root.id && family.root.machine_id === root.machine_id ? family : null;
  const { agents, turns, more, answeredAt } = had ?? { agents: [], turns: [], more: false, answeredAt: 0 };
  seen = sessions;
  familyStore.setState({ open, root, agents, turns, more, answeredAt, members: familyOf(mergeFamily(sessions, agents), root), view: "chat" }, true);
  void ask(open, null);

  return agents;
}

/// Drops a deleted session from the kept members: no live row tells of an ended one.
export function forgetMember(machine: string, session: string) {
  const family = familyStore.getState();
  if (!family) return;
  const agents = family.agents.filter(row => row.machine_id !== machine || row.id !== session);
  if (agents.length === family.agents.length) return;

  familyStore.setState({ agents, members: familyOf(mergeFamily(sessions, agents), family.root) });
  for (const f of familyRead) f();
}

/// Asks `machine` for the open family again, after something was sent there.
export function refreshFamily(machine: string) {
  const family = familyStore.getState();
  if (family) void ask(family.open, machine);
}

/// Asks the machines, or the one `machine`, for the family of the page `open`.
async function ask(open: OpenAgent, machine: string | null) {
  const root = familyStore.getState()?.root;
  if (!root) return;
  const order = ++asks;
  let value: unknown;

  try { value = await invoke("agent_family", { machineId: machine, session: root.id }); }
  catch (e) { console.warn("family:", e); return; }

  const answer = familyAnswer(value), family = familyStore.getState();
  if (!answer || family?.open !== open) return;

  // A machine that answers with nothing may just be away: what it said stays.
  // An answer overtaken by a newer ask of its machine is dropped.
  const answered = new Set([...answer.agents, ...answer.turns].map(row => row.machine_id));
  for (const id of answered) if ((taken.get(id) ?? 0) > order) answered.delete(id);
  if (machine !== null && (taken.get(machine) ?? 0) > order) return;
  for (const id of machine === null ? answered : [...answered, machine]) taken.set(id, order);

  const agents = [...family.agents.filter(row => !answered.has(row.machine_id)), ...answer.agents.filter(row => answered.has(row.machine_id))];
  familyStore.setState({
    agents,
    turns: [...family.turns.filter(turn => !answered.has(turn.machine_id)), ...answer.turns.filter(turn => answered.has(turn.machine_id))],
    more: machine === null ? answer.more : family.more || answer.more,
    answeredAt: Math.floor(Date.now() / 1000),
    members: familyOf(mergeFamily(sessions, agents), root),
  });
  for (const f of familyRead) f();
}

sessionsRead.add(() => {
  const family = familyStore.getState();
  if (!family) return;
  // Another page is open now, or none: this one's family is dropped.
  if (family.open !== AG.open) { familyStore.setState(null, true); return; }

  const agents = hasAgents(family.members, family.turns, family.root);
  const changed = memberChanged(seen, sessions, family.root, agents);
  seen = sessions;
  const members = familyOf(mergeFamily(sessions, family.agents), family.root);
  if (JSON.stringify(members) !== JSON.stringify(family.members)) familyStore.setState({ members });
  for (const machine of changed) void ask(family.open, machine);
});
