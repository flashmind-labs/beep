import { projectName } from "./projects-state.ts";
// The Projects overview: every project as a card, grouped as the sidebar
// groups them, as pure functions so they can be tested without Tauri.
import { plural } from "../../ui/format.ts";
import { groupOf, type Groupable, type Placed, type Project, type ProjectGroup, type ProjectRow, type SessionRow } from "./projects-state.ts";
import { projectOf, sessionIdle, type RunningAgent } from "../agents/running-state.ts";

export const PROJECT_SORTS = [
  { id: "default", label: "Default" },
  { id: "activity", label: "Recent activity" },
  { id: "opened", label: "Last opened" },
] as const;
export type ProjectSort = typeof PROJECT_SORTS[number]["id"];

export function parseProjectSort(value: string | null): ProjectSort {
  return PROJECT_SORTS.find(sort => sort.id === value)?.id ?? "default";
}

export const PROJECT_FILTERS = [
  { id: "all", label: "All" },
  { id: "today", label: "Today" },
] as const;
export type ProjectFilter = typeof PROJECT_FILTERS[number]["id"];

export function parseProjectFilter(value: string | null): ProjectFilter {
  return PROJECT_FILTERS.find(filter => filter.id === value)?.id ?? "all";
}

/// Local midnight of `now`, in milliseconds.
export function startOfToday(now: number): number {
  return new Date(now).setHours(0, 0, 0, 0);
}

export function projectSortTime(sort: ProjectSort, project: Pick<Project, "last">, sessions: readonly Pick<SessionRow, "last_activity">[] | null, visited: number | null): number {
  switch (sort) {
    case "default": return projectActivity(project, sessions, visited);
    case "activity": return projectActivity(project, sessions, null);
    case "opened": return visited ?? 0;
  }
}

/// A card of the overview: the project row with `i` for its colour, its repo
/// name (the whole name under a group), and whether it is pinned.
export type OverviewCardRow<T> = Placed<T> & { repo: string; pinned: boolean };

/// A section of the overview: a group's, an org's, or (both null) the
/// projects in neither.
export interface OverviewGroup<T> {
  group: ProjectGroup | null;
  org: string | null;
  cards: OverviewCardRow<T>[];
}

/// The overview's cards grouped as the sidebar groups projects: every group
/// first, in order, even one with no projects yet, then by org, then projects
/// in neither under `org: null`. In each, pinned cards come first, then the
/// most recent by `activity` (milliseconds by name), then by name.
export function overviewGroups<T extends Groupable>(rows: readonly T[] | null | undefined, top: readonly string[] | null | undefined, groups: readonly ProjectGroup[] | null | undefined = [], activity: ReadonlyMap<string, number> = new Map()): OverviewGroup<T>[] {
  const pins = new Set(top || []);
  const byGroup = new Map<string, OverviewCardRow<T>[]>((groups || []).map(g => [g.id, []]));
  const byOrg = new Map<string | null, OverviewCardRow<T>[]>();
  (rows || []).forEach((p, i) => {
    const card = { ...p, i, pinned: pins.has(p.name) };
    const group = groupOf(p, groups);
    if (group) return byGroup.get(group.id)!.push({ ...card, repo: projectName(p) });
    const label = projectName(p);
    const cut = label.indexOf("/");
    const org = cut > 0 ? label.slice(0, cut) : null;
    if (!byOrg.has(org)) byOrg.set(org, []);
    byOrg.get(org)!.push({ ...card, repo: cut > 0 ? label.slice(cut + 1) : label });
  });
  const at = (card: OverviewCardRow<T>) => activity.get(card.name) ?? 0;
  const order = (cards: OverviewCardRow<T>[]) => cards.sort((a, b) => (Number(b.pinned) - Number(a.pinned)) || (at(b) - at(a)) || (a.i - b.i));
  const inGroups = (groups || []).map(group => ({ group, org: null, cards: order(byGroup.get(group.id)!) }));
  const inOrgs = [...byOrg].map(([org, cards]) => ({ group: null, org, cards: order(cards) }));
  return [...inGroups, ...inOrgs.filter(g => g.org), ...inOrgs.filter(g => !g.org)];
}

/// A section of the desktop's list: the projects pinned, in one of the user's groups, or by when
/// something last happened in them.
export interface UseSection<T> {
  key: string;
  label: string;
  group: ProjectGroup | null;
  cards: OverviewCardRow<T>[];
}

const WEEK_MS = 7 * 86_400_000;

/// `groups` as the desktop lists them, by use rather than by org: the pinned projects, the user's
/// groups (even one with no projects yet), then the rest by the week, earlier, and those whose last use is
/// not known, each the latest by `activity` first. Every row carries its whole name.
export function overviewByUse<T extends Groupable>(groups: readonly OverviewGroup<T>[], activity: ReadonlyMap<string, number>, now: number): UseSection<T>[] {
  const at = (card: OverviewCardRow<T>) => activity.get(card.name) ?? 0;
  const rest = groups.filter(section => !section.group).flatMap(section => section.cards)
    .map(card => ({ ...card, repo: projectName(card) }))
    .sort((a, b) => at(b) - at(a) || a.repo.localeCompare(b.repo));
  const part = (key: string, label: string, keep: (card: OverviewCardRow<T>) => boolean): UseSection<T> => ({ key, label, group: null, cards: rest.filter(keep) });
  const own = groups.flatMap(({ group, cards }): UseSection<T>[] => group ? [{ key: `group:${group.id}`, label: group.name, group, cards }] : []);

  return [
    part("use:pinned", "Pinned", card => card.pinned),
    ...own,
    part("use:week", "This week", card => !card.pinned && at(card) >= now - WEEK_MS),
    part("use:earlier", "Earlier", card => !card.pinned && at(card) > 0 && at(card) < now - WEEK_MS),
    part("use:other", "Other projects", card => !card.pinned && !at(card)),
  ].filter(section => section.group || section.cards.length);
}

/// What a project's open conversations are doing.
export interface OpenWork {
  asks: number;
  working: number;
  open: number;
}

/// What each project's `chats` are doing.
export function openWork(chats: ReadonlyMap<string, readonly RunningAgent[]>): Map<string, OpenWork> {
  return new Map([...chats].map(([name, open]) => {
    const asks = open.filter(chat => chat.status === "asking").length;
    return [name, { asks, working: open.filter(chat => !sessionIdle(chat)).length - asks, open: open.length }];
  }));
}

/// When a conversation of each project was last active, by name, ended ones included.
export function lastUses(sessions: readonly Pick<SessionRow, "machine_id" | "cwd" | "last_activity">[], folders: readonly ProjectRow[]): Map<string, number> {
  const last = new Map<string, number>();
  for (const session of sessions) {
    const name = projectOf(session, folders)?.name;
    if (name !== undefined && session.last_activity > (last.get(name) ?? 0)) last.set(name, session.last_activity);
  }

  return last;
}

/// When something last happened in a project, in milliseconds, 0 for never:
/// the latest of its agents' activity (running or in its session list) and
/// the user's last visit.
export function projectActivity(project: Pick<Project, "last">, sessions: readonly Pick<SessionRow, "last_activity">[] | null | undefined, visited: number | null | undefined) {
  let at = Math.max(project.last ?? 0, visited ?? 0);
  for (const s of sessions ?? []) if (s.last_activity > at) at = s.last_activity;
  return at;
}

/// `groups` with only the cards active since `since` (milliseconds) or in
/// `active` (projects with a session currently running); groups left without a
/// card go.
export function filterOverviewSince<T extends { name: string; last?: number | null }>(
  groups: readonly OverviewGroup<T>[],
  since: number,
  active: ReadonlySet<string> = new Set(),
): OverviewGroup<T>[] {
  if (since <= 0) return [...groups];
  const hit = (card: T) => (card.last ?? 0) >= since || active.has(card.name);
  return groups.map(g => ({ ...g, cards: g.cards.filter(hit) })).filter(g => g.cards.length);
}

/// `groups` with only the cards whose name, folder on any machine or remote
/// holds `query`, ignoring case; groups left without a card go. An empty
/// query keeps everything.
export function searchOverview<T extends { name: string; display_name?: string | null; url?: string | null; machines?: readonly { folder: string }[] | null }, G extends { cards: T[] }>(groups: readonly G[], query: string): G[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...groups];

  const hit = (card: T) => (projectName(card).toLowerCase().includes(q) || card.name.toLowerCase().includes(q)) || !!card.url?.toLowerCase().includes(q) || !!card.machines?.some(m => m.folder.toLowerCase().includes(q));
  return groups.map(g => ({ ...g, cards: g.cards.filter(hit) })).filter(g => g.cards.length);
}

/// Project totals include idle sessions as well as sessions still working.
export function overviewSub(groups: readonly { group?: unknown; org: string | null; cards: readonly { agents?: number }[] }[]) {
  const cards = groups.flatMap(g => g.cards);
  const orgs = groups.filter(g => g.org).length;
  const named = groups.filter(g => g.group).length;
  const agents = cards.reduce((n, c) => n + (c.agents ?? 0), 0);
  const projects = plural(cards.length, "project", "projects");
  const parts = [named && plural(named, "group", "groups"), orgs && plural(orgs, "org", "orgs")].filter(Boolean);
  const where = parts.length ? ` in ${parts.join(" and ")}` : "";
  return `${projects}${where}, ${agents ? plural(agents, "open session", "open sessions") : "no open sessions"}`;
}
