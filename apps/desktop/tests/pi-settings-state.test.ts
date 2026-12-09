import test from "node:test";
import assert from "node:assert/strict";
import { EMPTY_PI, isPlain, modelPart, modelsOf, parsePi, piChanges, piDraft, piInput, piProblem, providersOf, type PiPackage, type PiSettings } from "../src/stores/settings/pi-settings-state.ts";

const plain: PiPackage = { source: "npm:pi-extra", autoload: null, extensions: null, skills: null, prompts: null, themes: null };
const filtered: PiPackage = { source: "git:github.com/a/b", autoload: false, extensions: [], skills: ["-x"], prompts: null, themes: null };
const saved: PiSettings = {
  default_provider: "openrouter", default_model: "vendor/model", default_thinking_level: "high", default_tools: ["read", "+grep"],
  theme: "dark", hide_thinking_block: true, packages: [plain, filtered],
};

test("a saved record round trips through the draft and changes no field", () => {
  const draft = piDraft(saved);
  assert.equal(draft.tools, "read +grep");
  assert.deepEqual(piInput(saved, draft), saved);
  assert.deepEqual(piChanges(saved, draft), []);
  assert.deepEqual(piChanges(EMPTY_PI, piDraft(EMPTY_PI)), []);
});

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

test("edits become fields and blanks become unset", () => {
  const input = piInput(saved, { ...piDraft(saved), thinking: "", theme: " light ", hide: false, added: "npm:new" });
  assert.equal(input.default_thinking_level, null);
  assert.equal(input.theme, "light");
  assert.equal(input.hide_thinking_block, false);
  assert.deepEqual(input.packages?.map(item => item.source), ["npm:pi-extra", "git:github.com/a/b", "npm:new"]);
});

test("an empty tool list stays distinct from unset", () => {
  const none = { ...saved, default_tools: [] };
  assert.deepEqual(piInput(none, piDraft(none)).default_tools, []);
  assert.deepEqual(piChanges(none, { tools: "" }), []);
  assert.deepEqual(piInput(saved, { ...piDraft(saved), tools: " " }).default_tools, null);
  assert.deepEqual(piInput(EMPTY_PI, piDraft(EMPTY_PI)).default_tools, null);
});

test("an unset switch stays unset until it is turned on", () => {
  assert.equal(piInput(EMPTY_PI, piDraft(EMPTY_PI)).hide_thinking_block, null);
  assert.equal(piInput(EMPTY_PI, { ...piDraft(EMPTY_PI), hide: true }).hide_thinking_block, true);
});

test("a model may be set without a provider, a theme has no spaces", () => {
  assert.equal(piProblem({ ...piDraft(EMPTY_PI), model: "x" }), "");
  assert.notEqual(piProblem({ ...piDraft(EMPTY_PI), theme: "two words" }), "");
});

test("the backend's settings are read leniently and keep empty filters", () => {
  assert.deepEqual(parsePi(null), EMPTY_PI);
  assert.deepEqual(parsePi({ ...saved, theme: 4, packages: [plain, 3, { source: 1 }] }).packages?.map(item => item.source), ["npm:pi-extra"]);
  assert.equal(parsePi({ ...saved, theme: 4 }).theme, null);
  assert.deepEqual(parsePi(saved).packages?.[1]?.extensions, []);
  assert.equal(parsePi(saved).packages?.[0]?.extensions, null);
});

test("a model's name drops its provider once", () => {
  assert.equal(modelPart({ id: "openrouter/openrouter/auto", provider: "openrouter" }), "openrouter/auto");
  assert.equal(modelPart({ id: "sonnet", provider: null }), "sonnet");
  const models = [{ id: "anthropic/sonnet", provider: "anthropic" }, { id: "openrouter/a/b", provider: "openrouter" }, { id: "x", provider: null }].map(m => ({ ...m, name: m.id, description: null }));
  assert.deepEqual(providersOf(models), ["anthropic", "openrouter"]);
  assert.deepEqual(modelsOf(models, "openrouter"), ["a/b"]);
});

test("a package with any filter list, even an empty one, is not plain", () => {
  assert.equal(isPlain(plain), true);
  assert.equal(isPlain(filtered), false);
  assert.equal(isPlain({ ...plain, themes: [] }), false);
});
