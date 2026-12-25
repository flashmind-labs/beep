// What the sidebar lists: the projects in use, a line each.
import { byUse, projectOf, sessionIdle, type RunningAgent } from "../agents/running-state.ts";
import { chatsByProject, splitOnTop, type Placed, type Project, type ProjectRow } from "../project/projects-state.ts";

/// Up to this many projects are all listed, in use or not.
const FEW_PROJECTS = 8;

export interface SidebarProject {
  project: Placed<Project>;
  /// How many conversations it has open, how many of them ask the user, and whether one works.
  open: number;
  asks: number;
  working: boolean;
}

/// The projects to list, the pinned ones first, and how many are left out: those that are not
/// pinned, `current` or running a conversation, once there are many. `folders` places each
/// conversation in the deepest project that holds it.
export function sidebarProjects(rows: readonly Project[], running: readonly RunningAgent[], folders: readonly ProjectRow[], pinned: readonly string[], current: string | null): { shown: SidebarProject[]; hidden: number } {
  const chatsOf = chatsByProject(rows, running, folders);
  const { onTop, rest } = splitOnTop(rows, pinned);
  const row = (project: Placed<Project>): SidebarProject => {
    const chats = chatsOf.get(project.name) ?? [], asks = chats.filter(chat => chat.status === "asking").length;

    return { project, open: chats.length, asks, working: chats.some(chat => chat.status !== "asking" && !sessionIdle(chat)) };
  };
  const all = [...onTop, ...rest].map(row);
  const shown = all.length <= FEW_PROJECTS ? all : all.filter(({ project, open }, i) => i < onTop.length || open > 0 || project.name === current);

  return { shown, hidden: all.length - shown.length };
}

/// `rows` by use: those opened last, then those of the latest conversations, then the rest. The
/// first is where a new conversation starts when no project is on screen.
export function projectsByUse<T extends Pick<Project, "name">>(rows: readonly T[], recent: readonly string[], running: readonly RunningAgent[], folders: readonly ProjectRow[]): T[] {
  const latest = running.toSorted(byUse).flatMap(row => projectOf(row, folders)?.name ?? []);
  const used = [...new Set([...recent, ...latest])].flatMap(name => rows.find(row => row.name === name) ?? []);

  return [...used, ...rows.filter(row => !used.includes(row))];
}
