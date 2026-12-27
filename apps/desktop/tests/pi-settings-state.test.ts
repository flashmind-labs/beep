import test from "node:test";
import assert from "node:assert/strict";
import { piChanges, type PiPackage, type PiSettings } from "../src/stores/settings/pi-settings-state.ts";

const plain: PiPackage = { source: "npm:pi-extra", autoload: null, extensions: null, skills: null, prompts: null, themes: null };
const filtered: PiPackage = { source: "git:github.com/a/b", autoload: false, extensions: [], skills: ["-x"], prompts: null, themes: null };
const saved: PiSettings = {
  default_provider: "openrouter", default_model: "vendor/model", default_thinking_level: "high", default_tools: ["read", "+grep"],
  theme: "dark", hide_thinking_block: true, packages: [plain, filtered],
};

test("only the fields the user edited and changed are sent", () => {
  assert.deepEqual(piChanges(saved, { theme: " light " }), ["theme"]);
  // Typing the saved value back is no change.
  assert.deepEqual(piChanges(saved, { theme: "dark" }), []);
  // A field another machine changed since is not sent unless it was edited here.
  const moved = { ...saved, default_model: "other" };
  assert.deepEqual(piChanges(moved, { hide: false }), ["hide_thinking_block"]);
  assert.deepEqual(piChanges(saved, { provider: "p", model: "m" }).sort(), ["default_model", "default_provider"]);
  assert.deepEqual(piChanges(saved, { added: "npm:new" }), ["packages"]);
});
