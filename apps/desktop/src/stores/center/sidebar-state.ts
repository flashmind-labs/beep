// What the sidebar lists: the projects in use, each with its open conversations.
import { WEEK_MS } from "../project/overview-state.ts";
import { byUse, projectOf, runningKey, sessionIdle, type RunningAgent } from "../agents/running-state.ts";
import { busyFirst, chatsByProject, splitOnTop, type Placed, type Project, type ProjectRow } from "../project/projects-state.ts";

/// Up to this many projects are all listed, in use or not.
const FEW_PROJECTS = 8;
/// The idle conversations listed under a project: its latest, and others used this week. Its page has the rest.
const IDLE_SHOWN = 3;

export interface SidebarProject {
  project: Placed<Project>;
  pinned: boolean;
  chats: RunningAgent[];
  /// How many conversations it has open, listed or not.
  open: number;
}

/// The projects to list, the pinned ones first, and how many are left out: those that are not
/// pinned, `current` or running a conversation, once there are many. `folders` places each
/// conversation in the deepest project that holds it. The conversation `open` (its running key) is
/// always listed.
export function sidebarProjects(rows: readonly Project[], running: readonly RunningAgent[], folders: readonly ProjectRow[], pinned: readonly string[], current: string | null, open: string | null, now: number): { shown: SidebarProject[]; hidden: number } {
  const chatsOf = chatsByProject(rows, running, folders);
  const { onTop, rest } = splitOnTop(rows, pinned);
  const row = (project: Placed<Project>, pinned: boolean): SidebarProject => {
    const chats = busyFirst(chatsOf.get(project.name) ?? []), busy = chats.filter(chat => !sessionIdle(chat)).length;
    const listed = chats.filter((chat, i) => i <= busy || (i < busy + IDLE_SHOWN && now - (chat.last_activity || chat.started_at) < WEEK_MS) || runningKey(chat) === open);

    return { project, pinned, chats: listed, open: chats.length };
  };
  const all = [...onTop.map(project => row(project, true)), ...rest.map(project => row(project, false))];
  const shown = all.length <= FEW_PROJECTS ? all : all.filter(row => row.pinned || row.chats.length > 0 || row.project.name === current);

  return { shown, hidden: all.length - shown.length };
}

/// `rows` by use: those opened last, then those of the latest conversations, then the rest. The
/// first is where a new conversation starts when no project is on screen.
export function projectsByUse<T extends Pick<Project, "name">>(rows: readonly T[], recent: readonly string[], running: readonly RunningAgent[], folders: readonly ProjectRow[]): T[] {
  const latest = running.toSorted(byUse).flatMap(row => projectOf(row, folders)?.name ?? []);
  const used = [...new Set([...recent, ...latest])].flatMap(name => rows.find(row => row.name === name) ?? []);

  return [...used, ...rows.filter(row => !used.includes(row))];
}
