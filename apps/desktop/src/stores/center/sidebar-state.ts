// What the sidebar lists: the projects in use, each with its open conversations.
import { projectOf, runningAt, sessionIdle, type RunningAgent } from "../agents/running-state.ts";
import { projectRunning, splitOnTop, type Placed, type Project, type ProjectRow } from "../project/projects-state.ts";

/// Up to this many projects are all listed, in use or not.
const FEW_PROJECTS = 8;
/// The idle conversations listed under a project; its page has the rest.
const IDLE_SHOWN = 4;

export interface SidebarProject {
  project: Placed<Project>;
  pinned: boolean;
  chats: RunningAgent[];
  /// Its idle conversations left out.
  more: number;
}

/// The projects to list, the pinned ones first, and how many are left out: those that are not
/// pinned, `current` or running a conversation, once there are many. `folders` places each
/// conversation in the deepest project that holds it.
export function sidebarProjects(rows: readonly Project[], running: readonly RunningAgent[], folders: readonly ProjectRow[], pinned: readonly string[], current: string | null): { shown: SidebarProject[]; hidden: number } {
  const chatsOf = new Map<string, RunningAgent[]>();

  for (const row of running) {
    const name = projectOf(row, folders)?.name;
    if (name === undefined) continue;
    const chats = chatsOf.get(name);
    if (chats) chats.push(row); else chatsOf.set(name, [row]);
  }

  const { onTop, rest } = splitOnTop(rows, pinned);
  const listed = (project: Placed<Project>, pinned: boolean): SidebarProject => {
    const chats = projectRunning(project, chatsOf.get(project.name), null).toSorted(byUse);
    const busy = chats.filter(chat => !sessionIdle(chat)), idle = chats.filter(sessionIdle);

    return { project, pinned, chats: [...busy, ...idle.slice(0, IDLE_SHOWN)], more: Math.max(0, idle.length - IDLE_SHOWN) };
  };
  const all = [...onTop.map(project => listed(project, true)), ...rest.map(project => listed(project, false))];
  const shown = all.length <= FEW_PROJECTS ? all : all.filter(row => row.pinned || row.chats.length > 0 || row.project.name === current);

  return { shown, hidden: all.length - shown.length };
}

/// The conversation used last first.
const byUse = (a: RunningAgent, b: RunningAgent) => runningAt(b) - runningAt(a) || a.id.localeCompare(b.id);

/// The project a new conversation starts in when none is on screen: the one used last that is
/// still there, else that of the latest conversation, else the first.
export function startProject(rows: readonly Pick<Project, "name">[], recent: readonly string[], running: readonly RunningAgent[], folders: readonly ProjectRow[]): string | null {
  const latest = running.toSorted(byUse).map(row => projectOf(row, folders)?.name);

  return [...recent, ...latest].find(name => rows.some(row => row.name === name)) ?? rows[0]?.name ?? null;
}
