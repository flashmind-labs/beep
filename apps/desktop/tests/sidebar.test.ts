import test from "node:test";
import assert from "node:assert/strict";
import { projectsByUse, sidebarProjects } from "../src/stores/center/sidebar-state.ts";
import type { RunningAgent } from "../src/stores/agents/running-state.ts";
import type { Project, ProjectRow } from "../src/stores/project/projects-state.ts";

const folder = (name: string, path = `/srv/${name}`): ProjectRow => ({ name, url: "", machine_id: "box", machine_name: "box", folder: path, cloned: true, display_name: null } as ProjectRow);
const project = (name: string, path = `/srv/${name}`): Project => ({ name, machines: [{ id: "box", name: "box", folder: path }] } as Project);
const chat = (id: string, cwd: string, status: string, used: number): RunningAgent => ({ kind: "agent", machine_id: "box", machine_name: "box", id, agent: "codex", title: id, cwd, status, doing: null, reply_html: null, started_at: used, last_activity: used, external: false, subagents: 0 } as RunningAgent);

test("a project counts its open conversations, those that ask and whether one works", () => {
  const rows = [project("api"), project("web", "/srv/api/web"), project("docs")], folders = [folder("api"), folder("web", "/srv/api/web"), folder("docs")];
  const running = [chat("old", "/srv/api", "idle", 1), chat("asks", "/srv/api", "asking", 0), chat("deep", "/srv/api/web/src", "working", 3), chat("nowhere", "/tmp", "idle", 4)];
  const { shown } = sidebarProjects(rows, running, folders, [], null);
  assert.deepEqual(shown.map(row => [row.project.name, row.open, row.asks, row.working]), [["api", 2, 1, false], ["web", 1, 0, true], ["docs", 0, 0, false]]);
});

test("many projects list only the pinned, the current and those with a conversation", () => {
  const all = Array.from({ length: 12 }, (_, i) => `p${i}`);
  const { shown, hidden } = sidebarProjects(all.map(name => project(name)), [chat("a", "/srv/p7", "idle", 1)], all.map(name => folder(name)), ["p9"], "p3");
  assert.deepEqual(shown.map(row => row.project.name), ["p9", "p3", "p7"]);
  assert.equal(hidden, 9);
});

test("projects by use: opened last, then with the latest conversation, then the rest", () => {
  const rows = ["a", "b", "c", "d"].map(name => project(name)), folders = ["a", "b", "c", "d"].map(name => folder(name));
  const running = [chat("x", "/srv/b", "idle", 1), chat("y", "/srv/c", "idle", 2)];
  assert.deepEqual(projectsByUse(rows, ["gone", "d"], running, folders).map(row => row.name), ["d", "c", "b", "a"]);
  assert.deepEqual(projectsByUse([], ["a"], running, folders), []);
});
