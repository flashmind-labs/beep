import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// The bar loads overview-view.tsx eagerly: it must not pull in the lazy settings views.
test("the settings overview does not import the flsh view or model stores", () => {
  const source = readFileSync(new URL("../src/screens/settings/overview-view.tsx", import.meta.url), "utf8");
  for (const lazy of ["flsh-view", "model-store", "machine-store"]) assert.ok(!source.includes(lazy), lazy);
});
