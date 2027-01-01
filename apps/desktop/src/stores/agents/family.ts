// The family of the open session's page, asked when the page opens and again
// for a machine whose member rows change. One page is open, so one is kept.
import { invoke } from "../../ui/tauri.ts";
import { AG, type AgentPage, type AgentSession, type OpenAgent } from "./agents-state.ts";
import { familyAgents, familyRoot, memberChanged, mergeFamily, type FamilyMember, type FamilyRoot } from "./family-state.ts";
import { isNativeSession } from "./native-session-state.ts";
import { sessions, sessionsRead } from "./sessions.ts";

interface Family {
  open: OpenAgent;
  root: FamilyRoot;
  agents: FamilyMember[];
  /// The live rows last looked at.
  seen: AgentSession[];
}

let family: Family | null = null;

/// Called when an answer changed the kept members.
export const familyRead = new Set<() => void>();

/// The live rows and the kept members of the open page's family.
export const familyRows = () => mergeFamily(sessions, family?.agents ?? []);

/// The kept members of `page`'s family, asking for them when the page is new.
export function familyMembers(page: AgentPage): readonly FamilyMember[] {
  const open = AG.open;
  if (!open || page.session.external || isNativeSession(page.session.id)) return [];

  if (family?.open !== open) {
    family = { open, root: familyRoot(familyRows(), page.session), agents: [], seen: sessions };
    void ask(family, null);
  }

  return family.agents;
}

/// Asks the machines, or the one `machine`, for the family's members.
async function ask(asked: Family, machine: string | null) {
  let answer: unknown;

  try { answer = await invoke("agent_family", { machineId: machine, session: asked.root.id }); }
  catch (e) { console.warn("family:", e); return; }

  const agents = familyAgents(answer);
  if (!agents || family !== asked) return;

  // A machine that answers with nothing may just be away: what it said stays.
  const answered = new Set(agents.map(row => row.machine_id));
  asked.agents = [...asked.agents.filter(row => !answered.has(row.machine_id)), ...agents];
  for (const f of familyRead) f();
}

sessionsRead.add(() => {
  // Another page is open now, or none: this one's family is dropped.
  if (family && family.open !== AG.open) family = null;
  if (!family) return;
  const changed = memberChanged(family.seen, sessions, family.root, family.agents);
  family.seen = sessions;
  for (const machine of changed) void ask(family, machine);
});
