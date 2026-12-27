import test from "node:test";
import assert from "node:assert/strict";
import { draftChanged, draftOf, envProblem, settingsInput, toggledInput, type HarnessView } from "../src/stores/settings/providers-state.ts";

const settings = { enabled: true, program: "", home: "", args: [], env: [] };
const harness = (agent: string, more: Partial<HarnessView> = {}): HarnessView => ({
  agent, installed: true, runnable: true, version: "1.0.0", latest: "1.0.0", program: `/usr/bin/${agent}`,
  home_var: null, home_default: null, sign_in: { state: "unknown", account: null, plan: null, last4: null },
  install: `npm install -g ${agent}@latest`, settings, ...more,
});

test("saving sends typed values only, and the switch keeps the saved ones", () => {
  const saved = harness("codex", { settings: { enabled: true, program: "", home: "~/.codex", args: ["-v"], env: ["HTTPS_PROXY"] } });
  const draft = draftOf(saved);
  assert.equal(draftChanged(saved, draft), false);
  draft.env.push({ name: "NEW_VAR", value: "x", saved: false });
  draft.args = "-v --fast";
  assert.equal(draftChanged(saved, draft), true);
  assert.deepEqual(settingsInput(true, draft), {
    enabled: true, program: "", home: "~/.codex", args: ["-v", "--fast"],
    env: [{ name: "HTTPS_PROXY", value: null }, { name: "NEW_VAR", value: "x" }],
  });
  assert.deepEqual(toggledInput(saved, false).env, [{ name: "HTTPS_PROXY", value: null }]);
  assert.equal(toggledInput(saved, false).enabled, false);
  assert.equal(envProblem([{ name: "1X", value: "", saved: false }]), "1X is not a variable name.");
  assert.equal(envProblem([{ name: "A", value: "", saved: false }, { name: "A", value: "", saved: true }]), "A is set twice.");
  assert.equal(envProblem([{ name: "", value: "", saved: false }]), "");
});
