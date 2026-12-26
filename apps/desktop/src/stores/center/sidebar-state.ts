// Which project a new conversation starts in.
import { byUse, projectOf, type RunningAgent } from "../agents/running-state.ts";
import type { Project, ProjectRow } from "../project/projects-state.ts";

/// `rows` by use: those opened last, then those of the latest conversations, then the rest. The
/// first is where a new conversation starts when no project is on screen.
export function projectsByUse<T extends Pick<Project, "name">>(rows: readonly T[], recent: readonly string[], running: readonly RunningAgent[], folders: readonly ProjectRow[]): T[] {
  const latest = running.toSorted(byUse).flatMap(row => projectOf(row, folders)?.name ?? []);
  const used = [...new Set([...recent, ...latest])].flatMap(name => rows.find(row => row.name === name) ?? []);

  return [...used, ...rows.filter(row => !used.includes(row))];
}
