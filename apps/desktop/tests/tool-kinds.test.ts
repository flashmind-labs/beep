import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { asksUser, toolKind } from "../src/parts/session/agentturns.ts";

// The node counts folded calls with the same rules, and reads this fixture too.
test("toolKind matches the node", () => {
  const cases: { text: string; kind: string }[] = JSON.parse(readFileSync(join(import.meta.dirname, "fixtures", "tool-kinds.json"), "utf8"));

  for (const { text, kind } of cases) assert.equal(toolKind(text), kind, text);
});

test("asksUser matches the node", () => {
  const cases: { text: string; name?: string; asks?: boolean }[] = JSON.parse(readFileSync(join(import.meta.dirname, "fixtures", "tool-kinds.json"), "utf8"));

  for (const { text, name, asks } of cases) {
    const tool = name === undefined ? null : { name, input: null, input_truncated: false, result: null, result_truncated: false, omitted: false, call: 0 };
    assert.equal(asksUser({ kind: "tool", text, tool }), !!asks, text);
  }
});
