import test from "node:test";
import assert from "node:assert/strict";
import { projectsByUse, sidebarProjects } from "../src/stores/center/sidebar-state.ts";
import type { RunningAgent } from "../src/stores/agents/running-state.ts";
import type { Project, ProjectRow } from "../src/stores/project/projects-state.ts";

const folder = (name: string, path = `/srv/${name}`): ProjectRow => ({ name, url: "", machine_id: "box", machine_name: "box", folder: path, cloned: true, display_name: null } as ProjectRow);
const project = (name: string, path = `/srv/${name}`): Project => ({ name, machines: [{ id: "box", name: "box", folder: path }] } as Project);
const chat = (id: string, cwd: string, status: string, used: number): RunningAgent => ({ kind: "agent", machine_id: "box", machine_name: "box", id, agent: "codex", title: id, cwd, status, doing: null, reply_html: null, started_at: used, last_activity: used, external: false, subagents: 0 } as RunningAgent);
const names = (rows: ReturnType<typeof sidebarProjects>) => rows.shown.map(row => [row.project.name, ...row.chats.map(c => c.id)]);

test("conversations sit under the deepest project that holds them, busy ones first, then by use", () => {
  const rows = [project("api"), project("web", "/srv/api/web")], folders = [folder("api"), folder("web", "/srv/api/web")];
  const running = [chat("old", "/srv/api", "idle", 1), chat("new", "/srv/api", "idle", 2), chat("asks", "/srv/api", "asking", 0), chat("deep", "/srv/api/web/src", "idle", 3), chat("nowhere", "/tmp", "idle", 4)];
  assert.deepEqual(names(sidebarProjects(rows, running, folders, [], null, null)), [["api", "asks", "new", "old"], ["web", "deep"]]);
});

test("idle conversations past the first four are counted, busy ones never", () => {
  const running = [...Array.from({ length: 6 }, (_, i) => chat(`idle${i}`, "/srv/api", "idle", i)), ...Array.from({ length: 6 }, (_, i) => chat(`asks${i}`, "/srv/api", "asking", i))];
  const [row] = sidebarProjects([project("api")], running, [folder("api")], [], null, "agent:box:idle0").shown;
  assert.equal(row.chats.length, 11);
  assert.equal(row.chats.at(-1)?.id, "idle0", "the open one is listed however old");
  assert.equal(row.more, 1);
});

test("many projects list only the pinned, the current and those with a conversation", () => {
  const all = Array.from({ length: 12 }, (_, i) => `p${i}`);
  const { shown, hidden } = sidebarProjects(all.map(name => project(name)), [chat("a", "/srv/p7", "idle", 1)], all.map(name => folder(name)), ["p9"], "p3", null);
  assert.deepEqual(shown.map(row => [row.project.name, row.pinned]), [["p9", true], ["p3", false], ["p7", false]]);
  assert.equal(hidden, 9);
});

test("projects by use: opened last, then with the latest conversation, then the rest", () => {
  const rows = ["a", "b", "c", "d"].map(name => project(name)), folders = ["a", "b", "c", "d"].map(name => folder(name));
  const running = [chat("x", "/srv/b", "idle", 1), chat("y", "/srv/c", "idle", 2)];
  assert.deepEqual(projectsByUse(rows, ["gone", "d"], running, folders).map(row => row.name), ["d", "c", "b", "a"]);
  assert.deepEqual(projectsByUse([], ["a"], running, folders), []);
});
