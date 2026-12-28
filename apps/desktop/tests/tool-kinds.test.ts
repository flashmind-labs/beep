import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { toolKind } from "../src/parts/session/agentturns.ts";

// The node counts folded calls with the same rules, and reads this fixture too.
test("toolKind matches the node", () => {
  const cases: { text: string; kind: string }[] = JSON.parse(readFileSync(join(import.meta.dirname, "fixtures", "tool-kinds.json"), "utf8"));

  for (const { text, kind } of cases) assert.equal(toolKind(text), kind, text);
});
