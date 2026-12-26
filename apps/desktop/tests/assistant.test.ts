import test from "node:test";
import assert from "node:assert/strict";
import { isAssistant } from "../src/stores/agents/assistant-state.ts";

test("a session is a manager only by its flag, never as a reviewer", () => {
  assert.equal(isAssistant({ assistant: true }), true);
  assert.equal(isAssistant({ assistant: false }), false);
  assert.equal(isAssistant({ assistant: true, reviewer: true }), false);
});
