import test from "node:test";
import assert from "node:assert/strict";
import { sessionOffers } from "../src/stores/agents/sessionmenu-state.ts";

test("only an ended session of a file-based harness can be deleted", () => {
  for (const agent of ["claude", "codex", "pi", "omp"]) {
    assert.equal(sessionOffers({ status: "ended", external: false, agent }).delete, true);
  }

  for (const agent of ["flsh", "opencode", "agy"]) {
    assert.equal(sessionOffers({ status: "ended", external: false, agent }).delete, false);
  }
});
