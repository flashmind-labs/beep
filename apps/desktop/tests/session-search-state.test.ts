import test from "node:test";
import assert from "node:assert/strict";
import type { SessionRow } from "../src/stores/project/projects-state.ts";
import { filterLoadedSessions, mergeSearchSessions } from "../src/stores/project/session-search-state.ts";

const row = (id: string, overrides: Partial<SessionRow> = {}): SessionRow => ({
  machine_id: "build-box",
  machine_name: "build-box",
  id,
  agent: "codex",
  title: `Session ${id}`,
  cwd: "/srv/project",
  status: "ended",
  doing: null,
  started_at: 1,
  last_activity: 100,
  external: false,
  question: null,
  assistant: false,
  persona: null,
  ...overrides,
});

test("filterLoadedSessions matches every query word across title, machine, harness, and cwd", () => {
  const rows = [
    row("1", { title: "Review #307", machine_name: "gpu-box", agent: "agy" }),
    row("2", { title: "Fix login", machine_name: "build-box", agent: "claude" }),
  ];
  assert.deepEqual(filterLoadedSessions(rows, "review gpu").map(r => r.id), ["1"]);
  assert.deepEqual(filterLoadedSessions(rows, "claude login").map(r => r.id), ["2"]);
  assert.deepEqual(filterLoadedSessions(rows, "nonexistent"), []);
});

test("mergeSearchSessions deduplicates by machine and id, keeps live row with remote snippet, and sorts newest first", () => {
  const live = row("s1", { status: "idle", last_activity: 500, title: "Live title" });
  const archivedDup = row("s1", { status: "ended", last_activity: 400, title: "Older title" });
  const remoteOld = row("s2", { machine_id: "gpu-box", machine_name: "gpu-box", last_activity: 900, title: "Review #307" });

  const merged = mergeSearchSessions([live], [
    { session: archivedDup, snippet: "…setMetered(false)…" },
    { session: remoteOld, snippet: "…Android VPN…" },
  ]);

  assert.deepEqual(merged.map(item => item.row.id), ["s2", "s1"]);
  assert.equal(merged[0].snippet, "…Android VPN…");
  assert.equal(merged[1].row.status, "idle", "live local row metadata wins over archived duplicate");
  assert.equal(merged[1].snippet, "…setMetered(false)…", "remote snippet is preserved on live match");
});
