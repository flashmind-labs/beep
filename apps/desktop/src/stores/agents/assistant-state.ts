// Project manager sessions and shared composer wording.
import type { AgentHost, AgentSession } from "./agents-state.ts";

/// What a start composer says: its field to a screen reader, its heading (a new one drawn by
/// lot each time when null), the line under it and the field's placeholder.
export interface ComposerWords { label: string; title: string | null; line: string; placeholder: string }

/// A coding agent's start composer.
export const TASK_WORDS = { label: "Task for a coding agent", title: null, line: "A fresh idea. A tricky bug. A place to start.", placeholder: "Describe the task." } as const satisfies ComposerWords;

/// Whether a session is marked as a manager/assistant session. A reviewer never is.
export function isAssistant(session: Pick<AgentSession, "assistant" | "reviewer">): boolean {
  return session.assistant && !session.reviewer;
}

/// A machine and a folder on it.
export interface Place { machine: string; cwd: string }

/// Whether a session works in exactly one of `places`: a project's folder, not one inside it.
export function inPlaces(row: Pick<AgentSession, "machine_id" | "cwd">, places: readonly Place[]): boolean {
  const bare = (path: string) => path.replace(/(.)[\\/]+$/, "$1");
  return places.some(place => place.machine === row.machine_id && bare(place.cwd) === bare(row.cwd));
}

/// Whether a session is a project manager's chat: working in exactly a project's folder.
export function isManagerChat(session: { assistant?: boolean; reviewer?: boolean; machine_id: string; cwd: string }, projects: readonly { machine_id: string; folder: string }[]): boolean {
  return isAssistant({ assistant: !!session.assistant, reviewer: !!session.reviewer }) && inPlaces(session, projects.map(project => ({ machine: project.machine_id, cwd: project.folder })));
}

/// A project's manager: its newest running manager session working in one of its folders.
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

/// The machine to start `agent` on among those that support project managers: `own` when it offers
/// the harness, else the first that does.
export function assistantHost<H extends Pick<AgentHost, "machine_id" | "agents" | "assistant">>(hosts: readonly H[], own: string | null, agent: string): H | null {
  const offering = hosts.filter(host => host.assistant && host.agents.includes(agent));
  return offering.find(host => host.machine_id === own) ?? offering[0] ?? null;
}
