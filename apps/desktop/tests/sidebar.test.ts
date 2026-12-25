import test from "node:test";
import assert from "node:assert/strict";
import { projectsByUse } from "../src/stores/center/sidebar-state.ts";
import type { RunningAgent } from "../src/stores/agents/running-state.ts";
import type { Project, ProjectRow } from "../src/stores/project/projects-state.ts";

const folder = (name: string, path = `/srv/${name}`): ProjectRow => ({ name, url: "", machine_id: "box", machine_name: "box", folder: path, cloned: true, display_name: null } as ProjectRow);
const project = (name: string, path = `/srv/${name}`): Project => ({ name, machines: [{ id: "box", name: "box", folder: path }] } as Project);
const chat = (id: string, cwd: string, status: string, used: number): RunningAgent => ({ kind: "agent", machine_id: "box", machine_name: "box", id, agent: "codex", title: id, cwd, status, doing: null, reply_html: null, started_at: used, last_activity: used, external: false, subagents: 0 } as RunningAgent);

test("projects by use: opened last, then with the latest conversation, then the rest", () => {
  const rows = ["a", "b", "c", "d"].map(name => project(name)), folders = ["a", "b", "c", "d"].map(name => folder(name));
  const running = [chat("x", "/srv/b", "idle", 1), chat("y", "/srv/c", "idle", 2)];
  assert.deepEqual(projectsByUse(rows, ["gone", "d"], running, folders).map(row => row.name), ["d", "c", "b", "a"]);
  assert.deepEqual(projectsByUse([], ["a"], running, folders), []);
});
