import test from "node:test";
import assert from "node:assert/strict";
import { assistantHost, isAssistant } from "../src/stores/agents/assistant-state.ts";

test("a session is a manager only by its flag, never as a reviewer", () => {
  assert.equal(isAssistant({ assistant: true }), true);
  assert.equal(isAssistant({ assistant: false }), false);
  assert.equal(isAssistant({ assistant: true, reviewer: true }), false);
});

test("manager host picks the preferred machine when it supports managers, else the first that does", () => {
  const hosts = [
    { machine_id: "old-box", agents: ["codex"], assistant: false },
    { machine_id: "build-box", agents: ["flsh", "codex"], assistant: true },
    { machine_id: "mac", agents: ["pi"], assistant: true },
  ];
  assert.equal(assistantHost(hosts, "mac", "pi")?.machine_id, "mac");
  assert.equal(assistantHost(hosts, "mac", "codex")?.machine_id, "build-box");
  assert.equal(assistantHost(hosts, "old-box", "codex")?.machine_id, "build-box");
  assert.equal(assistantHost(hosts, null, "agy"), null);
});
