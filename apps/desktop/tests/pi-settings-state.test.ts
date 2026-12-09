import test from "node:test";
import assert from "node:assert/strict";
import { EMPTY_PI, isPlain, modelPart, modelsOf, parsePi, piChanged, piDraft, piInput, piProblem, providersOf, type PiSettings } from "../src/stores/settings/pi-settings-state.ts";

const saved: PiSettings = {
  default_provider: "openrouter", default_model: "vendor/model", default_thinking_level: "high", default_tools: ["read", "+grep"],
  theme: "dark", hide_thinking_block: true,
  packages: [{ source: "npm:pi-extra", autoload: null, extensions: [], skills: [], prompts: [], themes: [] }, { source: "git:github.com/a/b", autoload: false, extensions: [], skills: ["-x"], prompts: [], themes: [] }],
  revision: 7,
};

test("a saved record round trips through the draft and is not a change", () => {
  const draft = piDraft(saved);
  assert.equal(draft.tools, "read +grep");
  assert.deepEqual(piInput(saved, draft, 7), saved);
  assert.equal(piChanged(saved, draft), false);
  assert.equal(piChanged(EMPTY_PI, piDraft(EMPTY_PI)), false);
});

test("edits become fields, blanks become pi's default, and the base revision is sent", () => {
  const draft = { ...piDraft(saved), thinking: "", tools: "  ", theme: " light ", hide: false, added: "npm:new" };
  const input = piInput(saved, draft, 5);
  assert.equal(input.default_thinking_level, null);
  assert.equal(input.default_tools, null);
  assert.equal(input.theme, "light");
  assert.equal(input.hide_thinking_block, false);
  assert.deepEqual(input.packages?.map(item => item.source), ["npm:pi-extra", "git:github.com/a/b", "npm:new"]);
  assert.equal(input.revision, 5);
  assert.equal(piChanged(saved, draft), true);
});

test("an unset switch stays unset until it is turned on", () => {
  assert.equal(piInput(EMPTY_PI, piDraft(EMPTY_PI), 0).hide_thinking_block, null);
  assert.equal(piInput(EMPTY_PI, { ...piDraft(EMPTY_PI), hide: true }, 0).hide_thinking_block, true);
});

test("the provider and the model are set together", () => {
  assert.notEqual(piProblem({ ...piDraft(EMPTY_PI), provider: "openrouter" }), "");
  assert.notEqual(piProblem({ ...piDraft(EMPTY_PI), model: "x" }), "");
  assert.equal(piProblem({ ...piDraft(EMPTY_PI), provider: "p", model: "x" }), "");
  assert.notEqual(piProblem({ ...piDraft(EMPTY_PI), theme: "two words" }), "");
});

test("the backend's record is read leniently", () => {
  assert.deepEqual(parsePi(null), EMPTY_PI);
  assert.deepEqual(parsePi({ ...saved, theme: 4, packages: [saved.packages?.[0], 3, { source: 1 }] }).packages?.map(item => item.source), ["npm:pi-extra"]);
  assert.equal(parsePi({ ...saved, theme: 4 }).theme, null);
  assert.equal(parsePi(saved).revision, 7);
});

test("a model's name drops its provider once", () => {
  assert.equal(modelPart({ id: "openrouter/openrouter/auto", provider: "openrouter" }), "openrouter/auto");
  assert.equal(modelPart({ id: "sonnet", provider: null }), "sonnet");
  const models = [{ id: "anthropic/sonnet", provider: "anthropic" }, { id: "openrouter/a/b", provider: "openrouter" }, { id: "x", provider: null }].map(m => ({ ...m, name: m.id, description: null }));
  assert.deepEqual(providersOf(models), ["anthropic", "openrouter"]);
  assert.deepEqual(modelsOf(models, "openrouter"), ["a/b"]);
});

test("a package with a filter is not plain", () => {
  assert.equal(isPlain(saved.packages![0]!), true);
  assert.equal(isPlain(saved.packages![1]!), false);
});
