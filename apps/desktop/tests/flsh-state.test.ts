import test from "node:test";
import assert from "node:assert/strict";
import { EMPTY, NEW_MODEL, addProvider, addUnknownVendor, flshCatalogModels, flshChanged, flshDraft, flshInput, flshProblem, toggleProvider, toggleQuantization, toggleUnknownVendor, type FlshSettings } from "../src/stores/settings/flsh-state.ts";

const saved: FlshSettings = {
  zdr: true,
  stream_idle_timeout_secs: 120,
  quantizations: ["bf16", "fp8"],
  sort: "throughput",
  allow_fallbacks: false,
  autocompact: { enabled: true, tokens: 300_000 },
  models: [
    { model: "openrouter:vendor/model", inherits_compaction: false, enabled: false, tokens: null, quantizations: null, only: ["google-vertex/global"] },
    { model: "openrouter:vendor/fp4-only", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["fp4"], only: null },
  ],
};

test("saved settings round trip through the draft", () => {
  const d = flshDraft(saved);
  // Shown and saved in the page's order.
  assert.deepEqual(d.quantizations, ["fp8", "bf16"]);
  assert.deepEqual(flshInput(d), { ...saved, quantizations: ["fp8", "bf16"] });
  assert.equal(flshChanged(saved, d), false);
  assert.equal(flshChanged(saved, { ...d, sort: null }), true);
});

test("nothing set stays nothing set", () => {
  const d = flshDraft(EMPTY);
  assert.equal(d.compact_on, true);
  assert.equal(d.compact_tokens, "");
  // On at the model's trigger is flsh's default: left unset.
  assert.deepEqual(flshInput(d), EMPTY);
  assert.deepEqual(flshInput({ ...d, compact_on: false }).autocompact, { enabled: false, tokens: null });
});

test("bad values are named before saving", () => {
  const d = flshDraft(saved);
  assert.equal(flshProblem(d), "");
  for (const idle_seconds of ["0", "-1", "2.5", "5m", "4294967296"]) {
    assert.match(flshProblem({ ...d, idle_seconds }), /stream idle timeout/);
  }
  assert.match(flshProblem({ ...d, compact_tokens: "10" }), /token count/);
  assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "vendor/model" }] }), /provider:model/);
  assert.match(flshProblem({ ...d, models: [...d.models, { ...NEW_MODEL, model: "openrouter:vendor/model" }] }), /twice/);
  assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "openrouter:x", compact: "on", tokens: "abc" }] }), /openrouter:x/);
  // A threshold left from an own rule does not count once it inherits.
  assert.equal(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "openrouter:x", tokens: "abc" }] }), "");
  assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "anthropic:x", quantizations: [] }] }), /not an OpenRouter model/);
  for (const bad of ["openrouter:*", "openrouter:*/m", "openrouter:*/*", "openrouter:vendor/foo*", "openrouter:vendor/sub/*", "anthropic:claude-*"]) {
    assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: bad, quantizations: ["unknown"] }] }), /valid vendor wildcard/);
  }
  assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "openrouter:openai/*", compact: "on", quantizations: ["unknown"] }] }), /only set OpenRouter routing/);
  assert.equal(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "openrouter:openai/*", quantizations: ["unknown"] }] }), "");
  assert.match(flshProblem({ ...d, unknown_vendors: ["openai"], models: [{ ...NEW_MODEL, model: "openrouter:openai/*", quantizations: ["fp8"] }] }), /Allow unknown for vendors/);
  assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "anthropic:x", only: ["google-vertex/global"] }] }), /not an OpenRouter model/);
  assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "openrouter:anthropic/x", only: ["google vertex"] }] }), /Invalid provider tag/);
  assert.match(flshProblem({ ...d, models: [{ ...NEW_MODEL, model: "openrouter:anthropic/x", only: ["google-vertex/global", "Google-Vertex/Global"] }] }), /listed twice/);
});

test("unknown vendor shortcuts map to openrouter:vendor/* rules", () => {
  const withVendors: FlshSettings = {
    ...EMPTY,
    quantizations: ["fp8", "fp16"],
    models: [
      { model: "openrouter:google/*", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["unknown"] },
      { model: "openrouter:openai/*", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["unknown"] },
      { model: "openrouter:deepseek/*", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["fp8"] },
    ],
  };
  const d = flshDraft(withVendors);
  assert.deepEqual(d.unknown_vendors, ["openai", "google"]);
  assert.deepEqual(d.models.map(m => m.model), ["openrouter:deepseek/*"]);
  assert.equal(flshChanged(withVendors, d), false);

  const toggled = toggleUnknownVendor(addUnknownVendor(d.unknown_vendors, "openrouter:Anthropic/*"), "google");
  assert.deepEqual(toggled, ["openai", "anthropic"]);
  const next = flshInput({ ...d, unknown_vendors: addUnknownVendor(toggled, "cohere") });
  assert.deepEqual(next.models.map(m => [m.model, m.quantizations]), [
    ["openrouter:deepseek/*", ["fp8"]],
    ["openrouter:openai/*", ["unknown"]],
    ["openrouter:anthropic/*", ["unknown"]],
    ["openrouter:cohere/*", ["unknown"]],
  ]);
});

test("a model's own settings save as it set them", () => {
  const d = flshDraft(EMPTY);
  const input = flshInput({ ...d, models: [
    { ...NEW_MODEL, model: " openrouter:vendor/a ", tokens: "90k", quantizations: [] },
    { ...NEW_MODEL, model: "openrouter:vendor/b", compact: "on", tokens: "90k", quantizations: toggleQuantization(["fp8"], "fp4") },
    { ...NEW_MODEL, model: "openrouter:vendor/c", compact: "off" },
  ] });
  assert.deepEqual(input.models, [
    { model: "openrouter:vendor/a", inherits_compaction: true, enabled: true, tokens: null, quantizations: [], only: null },
    { model: "openrouter:vendor/b", inherits_compaction: false, enabled: true, tokens: 90_000, quantizations: ["fp4", "fp8"], only: null },
    { model: "openrouter:vendor/c", inherits_compaction: false, enabled: false, tokens: null, quantizations: null, only: null },
  ]);
  const added = addProvider(null, "google-vertex/global");
  assert.deepEqual(added, ["google-vertex/global"]);
  assert.equal(toggleProvider(added, "google-vertex/global"), null);
});

test("flshCatalogModels normalizes flsh and pi catalogs and derives OpenRouter vendors", () => {
  const flsh = flshCatalogModels([
    { id: "default", name: "Default", provider: null },
    { id: "openrouter:anthropic/claude-opus-5.5", name: "Claude Opus 5.5", provider: "openrouter" },
    { id: "openrouter:~google/gemini-4-carbon", name: "Gemini 4 Carbon", provider: "openrouter" },
    { id: "anthropic:claude-opus-5.5", name: "Claude Opus 5.5", provider: "anthropic" },
  ], "flsh");
  assert.deepEqual(flsh.models.map(m => m.id), [
    "openrouter:anthropic/claude-opus-5.5",
    "openrouter:~google/gemini-4-carbon",
    "anthropic:claude-opus-5.5",
  ]);
  assert.deepEqual(flsh.vendors.map(v => v.id), [
    "openrouter:anthropic/*",
    "openrouter:google/*",
  ]);

  const pi = flshCatalogModels([
    { id: "openrouter/anthropic/claude-opus-5.5", name: "Claude Opus 5.5", provider: "openrouter" },
    { id: "anthropic/claude-opus-5.5", name: "Claude Opus 5.5", provider: "anthropic" },
  ], "pi");
  assert.deepEqual(pi.models.map(m => m.id), ["openrouter:anthropic/claude-opus-5.5"]);
  assert.deepEqual(pi.vendors.map(v => v.id), ["openrouter:anthropic/*"]);
});
