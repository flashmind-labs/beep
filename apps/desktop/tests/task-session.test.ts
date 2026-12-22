import test from "node:test";
import assert from "node:assert/strict";
import type { TaskSession } from "../src/stores/project/projectbar.ts";

Object.assign(globalThis, {
  window: {
    addEventListener: () => {},
    __TAURI__: {
      core: { invoke: async () => null, Channel: class {} },
      event: { listen: async () => () => {} },
      webviewWindow: { getCurrentWebviewWindow: () => ({ listen: async () => () => {} }) },
    },
  },
  document: { addEventListener: () => {}, visibilityState: "visible" },
});

const { createTaskSessionLookup } = await import("../src/stores/project/task-session.ts");

const task = (id: string): TaskSession => ({
  machine_id: "build-box",
  machine_name: "build-box",
  agent: "agy",
  id,
  cwd: "/srv/project",
  status: "ended",
  external: false,
});

const flush = () => new Promise<void>(resolve => setTimeout(resolve, 0));

test("taskSessions caches hits, coalesces redraws, and retries misses after retry window", async () => {
  let clock = 1_000;
  let calls = 0;
  let answer: TaskSession | null = null;
  const store = createTaskSessionLookup(async () => { calls++; return answer; }, () => clock);

  let draws = 0;
  const redraw = () => { draws++; };

  assert.equal(store.lookup("org/repo", "Review #307", redraw), null);
  await flush();
  assert.equal(calls, 1);
  assert.equal(draws, 0, "a miss triggers no unnecessary redraw");
  assert.equal(store.lookup("org/repo", "Review #307", redraw), null);
  assert.equal(calls, 1, "miss stays cached inside retry window");

  clock += 60_000;
  answer = task("s-307");
  assert.equal(store.lookup("org/repo", "Review #307", redraw), null);
  await flush();
  assert.equal(calls, 2);
  assert.equal(draws, 1);
  assert.equal(store.lookup("org/repo", "Review #307", redraw)?.id, "s-307");

  store.forgetTitle("Review #307");
  answer = task("s-307-new");
  const resolved = await store.resolve("org/repo", "Review #307");
  assert.equal(resolved?.id, "s-307-new");
});
