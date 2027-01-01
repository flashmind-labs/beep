// What Home and the Projects page say about coding agents running or waiting:
// their rows, lines and keys, apart from the DOM so it can be tested.
import { base, formatAgo } from "../../ui/format.ts";
import { agentKind } from "./agent-kind.ts";
import type { AgentSession, OpenAgent, Persona } from "./agents-state.ts";
import type { ProjectRow } from "../project/projects-state.ts";

/// A coding agent's session running now: a Running now row (RunningAgent).
export type RunningAgent = Pick<AgentSession, "machine_id" | "machine_name" | "id" | "agent" | "title" | "cwd" | "status" | "doing" | "reply_html" | "started_at" | "last_activity" | "external" | "subagents"> & {
  kind: "agent";
  /// The lines changed in its checkout when its last turn ended.
  changes?: { additions: number; deletions: number } | null;
  /// The named account it runs as; null for the agent's default one.
  account?: string | null;
  /// The custom agent it runs as.
  persona?: Persona | null;
};

/// A question a session waits on, such as whether to run a command.
export interface AgentQuestion {
  id: number;
  text: string;
  /// The command, path or other input it would act on, cut short.
  detail: string | null;
  options: { id: string; name: string; allow: boolean }[];
}

export function agentName(name: string | null | undefined) {
  return agentKind(name ?? "").name;
}

/// A Running now row: a title and one muted line.
export function runningLine(
  r: Pick<RunningAgent, "agent" | "title" | "cwd" | "machine_id" | "machine_name" | "account">,
  projects: readonly ProjectFolder[] = [],
) {
  const project = repoOf(r, projects);
  return { title: r.title || project || agentName(r.agent), sub: [project, r.machine_name, r.account].filter(Boolean).join(" · ") };
}

const activelyWorking = (r: { status?: string; subagents?: number }) =>
  r.status === "working" || (r.status === "idle" && (r.subagents ?? 0) > 0);

/// When a Running now row last moved: now for an agent in a turn or waiting on
/// subagents, else its last step or reply (its end, once it stopped).
export const runningAt = (r: Pick<RunningAgent, "started_at" | "last_activity"> & { status?: string; subagents?: number }) =>
  activelyWorking(r) ? Date.now() : r.last_activity || r.started_at;

/// Whether a running session has been active since `since` (milliseconds):
/// a session currently running or waiting on subagents counts as active now.
export function runningActiveSince(
  r: Pick<RunningAgent, "started_at" | "last_activity"> & { status?: string; subagents?: number },
  since: number,
  now = Date.now(),
): boolean {
  if (since <= 0) return true;
  const at = activelyWorking(r) || r.status === "running" || r.status === "starting" ? now : (r.last_activity || r.started_at);
  return at >= since;
}

/// Whether a session shows as running: a turn runs, or its turn ended while
/// its subagents or background commands still run.
export const sessionRuns = (s: { status: string; subagents?: number }) =>
  s.status === "working" || s.status === "running" || s.status === "starting" || (s.status === "idle" && (s.subagents ?? 0) > 0);

/// An idle parent stays with the working sessions until its subagents finish.
export const sessionIdle = (row: Pick<RunningAgent, "status" | "subagents">) => row.status === "idle" && !sessionRuns(row);

/// Idle sessions show how long ago they were last active.
export function runningWhen(r: Parameters<typeof runningAt>[0]) {
  const at = runningAt(r);
  // A kept member of a finished family may carry no time.
  if (!at) return "";
  const time = formatAgo(at, "short");
  if (r.status !== "idle" || activelyWorking(r) || time === "now") return time;
  return `${tight(time)} ago`;
}
const tight = (time: string) => time.replace(" min", "m").replace(" h", "h").replace(" d", "d");
/// The age a card's head ends with, such as "10m".
export const shortAge = (at: number) => tight(formatAgo(at, "short"));

/// Running now rows, the one that moved last first.
export function byRecent<T extends Parameters<typeof runningAt>[0]>(rows: readonly T[]) {
  return [...rows].sort((a, b) => runningAt(b) - runningAt(a));
}

/// The conversation used last first. Those at work are all used now, so they keep an order of their own.
export function byUse(a: RunningAgent, b: RunningAgent) {
  const used = activelyWorking(a) && activelyWorking(b) ? 0 : runningAt(b) - runningAt(a);

  return used || a.id.localeCompare(b.id);
}

/// What names a Running now row across redraws.
export const runningKey = (r: Pick<RunningAgent, "machine_id" | "id">) => `agent:${r.machine_id}:${r.id}`;

/// An imported project's folder on one machine.
type ProjectFolder = Pick<ProjectRow, "name" | "machine_id" | "folder"> & { url?: ProjectRow["url"]; display_name?: string | null };

/// The repo's path on its host from a remote, groups and all, without `.git`:
/// `org/repo`, or `group/sub/repo` on GitLab.
export function remotePath(url: string | null | undefined) {
  const u = String(url || "").trim();
  const m = /^[a-z][a-z0-9+.-]*:\/\/[^/]+\/(.+)$/i.exec(u) ?? /^[^/\s:@]+@[^/\s:]+:(.+)$/.exec(u);
  const path = m?.[1].replace(/\/+$/, "").replace(/\.git$/i, "").replace(/^\/+/, "");
  return path && path.includes("/") ? path : null;
}

/// The repo a session runs in: the imported project whose folder on its
/// machine holds it, by its remote's full path ("group/sub/repo"), else by
/// its short name ("repo" of "org/repo"); else its folder's name.
export function repoOf(r: Pick<RunningAgent, "machine_id" | "cwd">, projects: readonly ProjectFolder[] = []) {
  const p = projectOf(r, projects);
  if (!p) return base(r.cwd);
  return p.display_name ?? remotePath(p.url) ?? base(p.name);
}

/// `path` without trailing slashes: a moved session's folder can end in one.
const trimSlash = (path: string) => path.replace(/[\\/]+$/, "");

/// Whether `path` is `folder` or inside it, on any system: Windows machines send backslashes.
export function inFolder(path: string, folder: string) {
  const at = trimSlash(path), base = trimSlash(folder);
  return folder !== "" && path === folder || (base !== "" && (at === base || at.startsWith(`${base}/`) || at.startsWith(`${base}\\`)));
}

/// The project whose folder holds a session's folder: the deepest one. `main` is the main
/// checkout of the repository it works in now, which may be a linked worktree outside the
/// project's folder or another repository; it counts only when the folder is in no project.
export function projectOf(r: Pick<RunningAgent, "machine_id" | "cwd"> & { main?: string | null }, projects: readonly ProjectFolder[] = []) {
  const holding = (path: string | null | undefined) => {
    if (!path) return undefined;
    const holds = (p: ProjectFolder) => p.machine_id === r.machine_id && inFolder(path, p.folder);
    return projects.filter(holds).sort((a, b) => b.folder.length - a.folder.length)[0];
  };
  return holding(r.cwd) ?? holding(r.main);
}

/// Whether `open` is session `s`, on the same machine and agent.
export function sameSession(
  open: OpenAgent | null,
  s: { machine_id: string; agent: string; id: string },
) {
  return !!open && open.machine_id === s.machine_id && open.agent === s.agent && open.session === s.id;
}
