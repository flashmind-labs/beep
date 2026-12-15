import assert from "node:assert/strict";
import test from "node:test";
import { parseRoutines, subagentLabel } from "../src/stores/agentpane/routines-state.ts";

test("parseRoutines defaults missing fields from older nodes and preserves harness and model", () => {
  const pushed = {
    Sessions: {
      Routines: {
        routines: [
          { id: "a1b2c3", session: "s1", prompt: "check", schedule: "every 1h", next: 10, created_at: 1 },
          {
            id: "d4e5f6",
            session: "s1",
            prompt: "brief",
            schedule: "every 1d",
            next: 20,
            created_at: 2,
            agent: "codex",
            cwd: "/srv/project",
            subagent: true,
            model: "model-fast",
            harness: "claude",
          },
          {
            id: "789abc",
            session: "s1",
            prompt: "nulls",
            schedule: "every 2h",
            next: 30,
            created_at: 3,
            agent: "codex",
            cwd: "/srv/project",
            subagent: true,
            model: null,
            harness: null,
          },
        ],
      },
    },
  };

  const rows = parseRoutines(pushed);
  assert.ok(rows);
  assert.equal(rows.length, 3);
  assert.deepEqual(rows[0], {
    id: "a1b2c3",
    session: "s1",
    prompt: "check",
    schedule: "every 1h",
    next: 10,
    created_at: 1,
    agent: "",
    cwd: "",
    subagent: false,
    model: null,
    harness: null,
  });
  assert.equal(rows[1].model, "model-fast");
  assert.equal(rows[1].harness, "claude");
  assert.equal(rows[2].model, null);
  assert.equal(rows[2].harness, null);

  assert.equal(
    parseRoutines({
      Sessions: {
        Routines: {
          routines: [{ id: "bad", session: "s1", prompt: "x", schedule: "every 1h", next: 1, created_at: 1, model: 42 }],
        },
      },
    }),
    null,
  );
});

test("subagentLabel formats in-chat, default subagent, and harness/model overrides", () => {
  assert.equal(subagentLabel({ subagent: false, harness: null, model: null }), "");
  assert.equal(subagentLabel({ subagent: true, harness: null, model: null }), " · subagent");
  assert.equal(subagentLabel({ subagent: true, harness: null, model: "model-fast" }), " · subagent (model-fast)");
  assert.equal(subagentLabel({ subagent: true, harness: "claude", model: null }), " · subagent (claude)");
  assert.equal(subagentLabel({ subagent: true, harness: "claude", model: "model-fast" }), " · subagent (claude / model-fast)");
});
