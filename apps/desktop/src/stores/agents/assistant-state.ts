// The Home assistant: which sessions are it, and which harness and machine it starts on.
import type { AgentHost, AgentSession } from "./agents-state.ts";
import { AGENT_ORDER, harnessFor, keepEffort } from "./agentpick.ts";
import type { AssistantPick } from "../settings/assistant.ts";

/// What a start composer says: its field to a screen reader, its heading (a new one drawn by
/// lot each time when null), the line under it and the field's placeholder.
export interface ComposerWords { label: string; title: string | null; line: string; placeholder: string }

/// A coding agent's start composer.
export const TASK_WORDS = { label: "Task for a coding agent", title: null, line: "A fresh idea. A tricky bug. A place to start.", placeholder: "Describe the task." } as const satisfies ComposerWords;
/// The assistant's start composer, on Home and from Cmd+N.
export const ASSISTANT_WORDS = { label: "Message for the assistant", title: "What can I help with?", line: "Ask about your machines and projects.", placeholder: "Ask the assistant." } as const satisfies ComposerWords;

/// A session is the assistant when started as one (Cmd+N on Home), as its node keeps it. A
/// reviewer never is.
export function isAssistant(session: Pick<AgentSession, "assistant" | "reviewer">): boolean {
  return session.assistant && !session.reviewer;
}

/// The assistant's open and ended chats, newest created first within each group.
export function assistantRows(sessions: readonly AgentSession[]): { running: AgentSession[]; ended: AgentSession[] } {
  const listed = sessions.filter(isAssistant).sort((a, b) =>
    b.started_at - a.started_at || a.id.localeCompare(b.id) || a.machine_id.localeCompare(b.machine_id));

  return { running: listed.filter(s => s.status !== "ended"), ended: listed.filter(s => s.status === "ended") };
}

/// A machine and a folder on it.
export interface Place { machine: string; cwd: string }

/// Whether a session works in exactly one of `places`: a project's folder, not one inside it.
export function inPlaces(row: Pick<AgentSession, "machine_id" | "cwd">, places: readonly Place[]): boolean {
  const bare = (path: string) => path.replace(/(.)[\\/]+$/, "$1");
  return places.some(place => place.machine === row.machine_id && bare(place.cwd) === bare(row.cwd));
}

/// Whether a session is a project manager's chat: the assistant, working in exactly a project's folder.
export function isManagerChat(session: { assistant?: boolean; reviewer?: boolean; machine_id: string; cwd: string }, projects: readonly { machine_id: string; folder: string }[]): boolean {
  return isAssistant({ assistant: !!session.assistant, reviewer: !!session.reviewer }) && inPlaces(session, projects.map(project => ({ machine: project.machine_id, cwd: project.folder })));
}

/// A project's manager: its newest running assistant session working in one of its folders.
/// A start its machine has not named is one only while it starts: a failed one lists as idle.
export function projectManager(rows: readonly AgentSession[], places: readonly Place[]): AgentSession | null {
  const live = (row: AgentSession) => row.status !== "ended" && (!row.id.startsWith("start:") || row.status === "starting");

  return rows.filter(row => isAssistant(row) && live(row) && inPlaces(row, places)).sort((a, b) => b.started_at - a.started_at)[0] ?? null;
}

/// Whether a manager's machine has not named its session yet, so it takes no message.
export const managerStarting = (manager: Pick<AgentSession, "id">) => manager.id.startsWith("start:");

/// The agents `manager` started, by their parent link, on any machine.
export function managerAgents(rows: readonly AgentSession[], manager: Pick<AgentSession, "machine_id" | "id">): AgentSession[] {
  return rows.filter(row => row.parent?.machine_id === manager.machine_id && (row.parent.id === manager.id || (!!row.parent.key && row.parent.key === manager.id)));
}

/// The harnesses the machines whose node runs the assistant offer.
export function assistantAgents(hosts: readonly Pick<AgentHost, "agents" | "assistant">[]): string[] {
  return [...new Set(hosts.filter(host => host.assistant).flatMap(host => host.agents))];
}

/// The assistant setting as a start uses it: its harness resolved to one a machine that runs
/// the assistant offers, else the first offered (null while none is), the model kept only with
/// the harness it was picked for, and a thinking level that harness takes.
export function resolveAssistant(pick: AssistantPick, hosts: readonly Pick<AgentHost, "agents" | "assistant">[]): AssistantPick {
  const agent = harnessFor(pick.agent, assistantAgents(hosts), AGENT_ORDER);
  return { agent, model: agent === pick.agent ? pick.model : null, effort: keepEffort(agent, pick.effort), fast: agent === "codex" ? pick.fast ?? null : null };
}

/// The machine to start `agent` on, or list its models from, among those that run the
/// assistant: `own` when it offers the harness, else the first that does.
export function assistantHost<H extends Pick<AgentHost, "machine_id" | "agents" | "assistant">>(hosts: readonly H[], own: string | null, agent: string): H | null {
  const offering = hosts.filter(host => host.assistant && host.agents.includes(agent));
  return offering.find(host => host.machine_id === own) ?? offering[0] ?? null;
}
