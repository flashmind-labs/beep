import test from "node:test";
import assert from "node:assert/strict";
import { filterOverviewSince, lastUses, overviewByUse, overviewGroups, parseProjectFilter, parseProjectSort, projectActivity, projectSortTime, searchOverview, startOfToday } from "../src/stores/project/overview-state.ts";
import { busyFirst, chatsByProject } from "../src/stores/project/projects-state.ts";
import { runningActiveSince } from "../src/stores/agents/running-state.ts";

const row = (name: string, folder: string, url: string | null = null) => ({ name, url, machines: [{ id: "m", name: "build-box", folder }] });
const rows = [
  row("acme/alpha", "/srv/acme/alpha", "https://example.test/acme/alpha"),
  row("acme/beta", "/srv/acme/beta"),
  row("acme/gamma", "/srv/acme/gamma"),
  row("other/delta", "/srv/work/delta", "https://forge.test/team/delta-remote"),
];
const names = (groups: { cards: { name: string }[] }[]) => groups.map(g => g.cards.map(c => c.name));

test("cards are ordered pinned first, then by recent activity, then by name", () => {
  const activity = new Map([["acme/gamma", 300], ["acme/alpha", 100], ["other/delta", 50]]);
  assert.deepEqual(names(overviewGroups(rows, [], [], activity)), [["acme/gamma", "acme/alpha", "acme/beta"], ["other/delta"]]);
  assert.deepEqual(names(overviewGroups(rows, ["acme/beta"], [], activity)), [["acme/beta", "acme/gamma", "acme/alpha"], ["other/delta"]]);
});

test("equal activity keeps the name order and groups keep their place", () => {
  const groups = overviewGroups(rows, [], [{ id: "g", name: "Work", paths: ["/srv/work"] }], new Map([["acme/beta", 5], ["acme/alpha", 5]]));
  assert.deepEqual(groups.map(g => g.group?.name ?? g.org), ["Work", "acme"]);
  assert.deepEqual(names(groups), [["other/delta"], ["acme/alpha", "acme/beta", "acme/gamma"]]);
});

test("activity is the latest of agents, sessions and visits", () => {
  assert.equal(projectActivity({ last: null }, null, null), 0);
  assert.equal(projectActivity({ last: 10 }, [{ last_activity: 40 }, { last_activity: 20 }], 30), 40);
  assert.equal(projectActivity({ last: 10 }, [], 30), 30);
});

test("search matches name, folder and remote across groups, ignoring case", () => {
  const groups = overviewGroups(rows, [], []);
  assert.deepEqual(names(searchOverview(groups, "BETA")), [["acme/beta"]]);
  assert.deepEqual(names(searchOverview(groups, "/srv/work")), [["other/delta"]]);
  assert.deepEqual(names(searchOverview(groups, "delta-remote")), [["other/delta"]]);
  assert.deepEqual(names(searchOverview(groups, "a")).flat().length, 4);
  assert.deepEqual(searchOverview(groups, "nothing here"), []);
  assert.equal(searchOverview(groups, "  ").length, groups.length);
});

test("search hides a group with no match, including an empty one", () => {
  const groups = overviewGroups(rows, [], [{ id: "empty", name: "Empty", paths: ["/nowhere"] }]);
  assert.equal(groups[0].group?.name, "Empty");
  assert.deepEqual(searchOverview(groups, "alpha").map(g => g.org), ["acme"]);
});


test("sort choices separate visits from agent activity without changing pins or groups", () => {
  const data = [
    { ...row("acme/alpha", "/srv/a"), last: 300, visit: 0 },
    { ...row("acme/beta", "/srv/b"), last: 100, visit: 400 },
    { ...row("acme/gamma", "/srv/c"), last: null, visit: 0 },
  ];
  const ordered = (sort: "default" | "activity" | "opened", pins: string[] = []) => names(overviewGroups(data, pins, [], new Map(data.map(p => [p.name, projectSortTime(sort, p, null, p.visit)]))));
  assert.deepEqual(ordered("default"), [["acme/beta", "acme/alpha", "acme/gamma"]]);
  assert.deepEqual(ordered("activity"), [["acme/alpha", "acme/beta", "acme/gamma"]]);
  assert.deepEqual(ordered("opened"), [["acme/beta", "acme/alpha", "acme/gamma"]]);
  assert.deepEqual(ordered("opened", ["acme/gamma"]), [["acme/gamma", "acme/beta", "acme/alpha"]]);
  assert.equal(projectSortTime("activity", { last: 100 }, [{ last_activity: 500 }], 900), 500);
  assert.equal(projectSortTime("opened", { last: 100 }, [{ last_activity: 500 }], null), 0);
  assert.equal(parseProjectSort(null), "default");
  assert.equal(parseProjectSort("invalid"), "default");
  assert.equal(parseProjectSort("opened"), "opened");
});

test("today filter keeps projects active since local midnight and running sessions", () => {
  const now = new Date(2026, 4, 10, 14, 30, 0).getTime();
  const midnight = startOfToday(now);
  const yesterday = midnight - 60_000;
  const earlierToday = midnight + 60_000;

  assert.equal(parseProjectFilter(null), "all");
  assert.equal(parseProjectFilter("invalid"), "all");
  assert.equal(parseProjectFilter("today"), "today");

  const data = [
    { ...row("acme/today", "/srv/today"), last: earlierToday },
    { ...row("acme/yesterday", "/srv/yesterday"), last: yesterday },
    { ...row("acme/running", "/srv/running"), last: yesterday },
    { ...row("other/never", "/srv/never"), last: null },
  ];
  const groups = overviewGroups(data, [], [{ id: "empty", name: "Empty", paths: ["/nowhere"] }]);
  assert.equal(filterOverviewSince(groups, 0).length, groups.length);
  const kept = filterOverviewSince(groups, midnight, new Set(["acme/running"]));
  assert.deepEqual(kept.map(g => g.org), ["acme"]);
  assert.deepEqual(names(kept), [["acme/today", "acme/running"]]);

  assert.equal(runningActiveSince({ status: "idle", started_at: yesterday, last_activity: earlierToday }, midnight, now), true);
  assert.equal(runningActiveSince({ status: "idle", started_at: yesterday, last_activity: yesterday }, midnight, now), false);
  assert.equal(runningActiveSince({ status: "working", started_at: yesterday, last_activity: yesterday }, midnight, now), true);
  assert.equal(runningActiveSince({ status: "idle", subagents: 1, started_at: yesterday, last_activity: yesterday }, midnight, now), true);
  assert.equal(runningActiveSince({ status: "idle", started_at: yesterday, last_activity: yesterday }, 0, now), true);
});

test("the desktop lists projects by use: pinned, the user's groups, this week, earlier, then the others", () => {
  const now = 100 * 86_400_000, days = (n: number) => now - n * 86_400_000;
  const all = [...rows, row("acme/omega", "/srv/acme/omega"), row("lab", "/srv/lab")];
  const activity = new Map([["acme/alpha", days(9)], ["acme/beta", days(6)], ["lab", days(1)], ["other/delta", days(1)]]);
  const sections = overviewByUse(overviewGroups(all, ["acme/omega"], [{ id: "g", name: "Work", paths: ["/srv/work"] }, { id: "e", name: "Empty", paths: ["/none"] }], activity), activity, now);
  assert.deepEqual(sections.map(s => [s.label, s.cards.map(c => c.repo)]), [
    ["Pinned", ["acme/omega"]], ["Work", ["other/delta"]], ["Empty", []], ["This week", ["lab", "acme/beta"]], ["Earlier", ["acme/alpha"]], ["Other projects", ["acme/gamma"]],
  ]);
});

test("a project's conversations are its own and its worktrees', the busy first", () => {
  const chat = (id: string, cwd: string, status: string) => ({ kind: "agent" as const, machine_id: "m", machine_name: "m", id, agent: "codex", title: id, cwd, status, doing: null, started_at: 1, last_activity: 1, external: false, question: null });
  const folder = (name: string, path: string) => ({ name, display_name: null, url: "", machine_id: "m", machine_name: "m", folder: path, cloned: true });
  const folders = [folder("x", "/srv/x"), folder("z", "/srv/z")], places = [{ ...row("x", "/srv/x"), machines: [{ id: "m", name: "m", folder: "/srv/x" }] }];
  const chats = [chat("a", "/srv/x", "working"), chat("b", "/srv/x/.worktrees/y", "asking"), chat("c", "/srv/x", "idle"), { ...chat("c", "/srv/x", "idle"), external: true }, chat("d", "/elsewhere", "idle")];
  const placed = chatsByProject(places, chats, folders);
  assert.deepEqual([...placed].map(([name, open]) => [name, busyFirst(open).map(row => row.id)]), [["x", ["a", "b", "c"]]]);
});

test("a project was last used with its latest conversation, ended or not", () => {
  const folder = (name: string, path: string) => ({ name, display_name: null, url: "", machine_id: "m", machine_name: "m", folder: path, cloned: true });
  const session = (cwd: string, last_activity: number) => ({ machine_id: "m", cwd, last_activity });
  assert.deepEqual([...lastUses([session("/srv/x", 5), session("/srv/x/sub", 9), session("/other", 20)], [folder("x", "/srv/x"), folder("z", "/srv/z")])], [["x", 9]]);
});
