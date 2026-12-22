import test from "node:test";
import assert from "node:assert/strict";
import { EMPTY, NEW_COMPACT_MODEL, NEW_ROUTING_MODEL, addProvider, addUnknownVendor, compactProblem, flshCatalogModels, flshChanged, flshDraft, flshInput, flshPartInput, routingCatalog, routingProblem, toggleProvider, toggleQuantization, toggleUnknownVendor, type FlshSettings, dropIndex, moved } from "../src/stores/settings/flsh-state.ts";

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
  assert.deepEqual(d.routing.quantizations, ["fp8", "bf16"]);
  assert.deepEqual(flshInput(d), { ...saved, quantizations: ["fp8", "bf16"] });
  assert.equal(flshChanged(saved, "routing", d.routing), false);
  assert.equal(flshChanged(saved, "compact", d.compact), false);
  assert.equal(flshChanged(saved, "routing", { ...d.routing, sort: null }), true);
});

test("a rule splits into routing and compaction halves, and merges back by name", () => {
  const d = flshDraft(saved);
  assert.deepEqual(d.routing.models, [
    { model: "openrouter:vendor/model", quantizations: null, only: ["google-vertex/global"] },
    { model: "openrouter:vendor/fp4-only", quantizations: ["fp4"], only: null },
  ]);
  assert.deepEqual(d.compact.models, [{ model: "openrouter:vendor/model", compact: "off", tokens: "" }]);
  // The same model in both lists, in any case, is one rule.
  const merged = flshInput({ ...d, compact: { ...d.compact, models: [{ model: "OpenRouter:vendor/FP4-only", compact: "on", tokens: "90k" }] } });
  assert.deepEqual(merged.models.find(m => m.model === "openrouter:vendor/fp4-only"), { model: "openrouter:vendor/fp4-only", inherits_compaction: false, enabled: true, tokens: 90_000, quantizations: ["fp4"], only: null });
  assert.equal(merged.models.length, 2);
});

test("saving one part keeps the other part's saved values", () => {
  const d = flshDraft(saved);
  const routing = { ...d.routing, sort: null, zdr: false };
  const sent = flshPartInput(saved, "routing", routing);
  assert.equal(sent.sort, null);
  assert.equal(sent.zdr, false);
  assert.equal(sent.stream_idle_timeout_secs, 120);
  assert.deepEqual(sent.autocompact, saved.autocompact);
  assert.equal(sent.models[0].enabled, false);

  const compact = { ...d.compact, idle_seconds: "60", models: [] };
  const other = flshPartInput(saved, "compact", compact);
  assert.equal(other.stream_idle_timeout_secs, 60);
  assert.equal(other.sort, "throughput");
  assert.deepEqual(other.models.map(m => [m.model, m.inherits_compaction, m.only]), [["openrouter:vendor/model", true, ["google-vertex/global"]], ["openrouter:vendor/fp4-only", true, null]]);
});

test("nothing set stays nothing set", () => {
  const d = flshDraft(EMPTY);
  assert.equal(d.compact.compact_on, true);
  assert.equal(d.compact.compact_tokens, "");
  // On at the model's trigger is flsh's default: left unset.
  assert.deepEqual(flshInput(d), EMPTY);
  assert.deepEqual(flshInput({ ...d, compact: { ...d.compact, compact_on: false } }).autocompact, { enabled: false, tokens: null });
});

test("bad values are named before saving", () => {
  const d = flshDraft(saved);
  assert.equal(routingProblem(d.routing), "");
  assert.equal(compactProblem(d.compact), "");
  for (const idle_seconds of ["0", "-1", "2.5", "5m", "4294967296"]) {
    assert.match(compactProblem({ ...d.compact, idle_seconds }), /stream idle timeout/);
  }
  assert.match(compactProblem({ ...d.compact, compact_tokens: "10" }), /token count/);
  const compact = (...models: { model: string; compact?: "all" | "on" | "off"; tokens?: string }[]) => compactProblem({ ...d.compact, models: models.map(m => ({ ...NEW_COMPACT_MODEL, ...m })) });
  const routing = (...models: { model: string; quantizations?: string[] | null; only?: string[] | null }[]) => routingProblem({ ...d.routing, models: models.map(m => ({ ...NEW_ROUTING_MODEL, ...m })) });
  assert.match(routing({ model: "vendor/model" }), /provider:model/);
  assert.match(compact({ model: "vendor/model" }), /provider:model/);
  assert.match(routing(...d.routing.models, { model: "openrouter:vendor/model" }), /twice/);
  assert.match(compact({ model: "openrouter:x", compact: "on", tokens: "abc" }), /openrouter:x/);
  // A threshold left from an own rule does not count once it inherits.
  assert.equal(compact({ model: "openrouter:x", tokens: "abc" }), "");
  assert.match(routing({ model: "anthropic:x", quantizations: [] }), /not an OpenRouter model/);
  for (const bad of ["openrouter:*", "openrouter:*/m", "openrouter:*/*", "openrouter:vendor/foo*", "openrouter:vendor/sub/*", "anthropic:claude-*"]) {
    assert.match(routing({ model: bad, quantizations: ["unknown"] }), /valid vendor wildcard/);
  }
  // Compaction takes no vendor wildcard; routing does.
  assert.match(compact({ model: "openrouter:openai/*" }), /whole vendor/);
  assert.equal(routing({ model: "openrouter:openai/*", quantizations: ["unknown"] }), "");
  assert.match(routingProblem({ ...d.routing, unknown_vendors: ["openai"], models: [{ ...NEW_ROUTING_MODEL, model: "openrouter:openai/*", quantizations: ["fp8"] }] }), /Allow unknown for vendors/);
  assert.match(routingProblem({ ...d.routing, unknown_vendors: ["openai"], models: [{ ...NEW_ROUTING_MODEL, model: "openrouter:openai/*", quantizations: [] }] }), /Allow unknown for vendors/);
  assert.match(routing({ model: "anthropic:x", only: ["google-vertex/global"] }), /not an OpenRouter model/);
  assert.match(routing({ model: "openrouter:anthropic/x", only: ["google vertex"] }), /Invalid provider tag/);
  assert.match(routing({ model: "openrouter:anthropic/x", only: ["google-vertex/global", "Google-Vertex/Global"] }), /listed twice/);
  // A problem in one part does not touch the other.
  assert.equal(compactProblem({ ...d.compact, models: [] }), "");
  assert.match(routing({ model: "vendor/model" }), /provider:model/);
});

test("a vendor's unknown chip and its provider card save as one rule", () => {
  const d = flshDraft(EMPTY);
  const card = { ...NEW_ROUTING_MODEL, model: "openrouter:anthropic/*", only: ["google-vertex/global"] };
  const routing = { ...d.routing, unknown_vendors: ["anthropic"], models: [card] };
  assert.equal(routingProblem(routing), "");

  const saved = flshInput({ ...d, routing });
  assert.deepEqual(saved.models.map(m => [m.model, m.quantizations, m.only]), [["openrouter:anthropic/*", ["unknown"], ["google-vertex/global"]]]);
  assert.deepEqual(flshDraft(saved).routing.unknown_vendors, ["anthropic"]);
  assert.deepEqual(flshDraft(saved).routing.models, [card]);
});

test("a dragged card lands past the middles it crosses, and its new order saves", () => {
  const boxes = [{ top: 0, height: 100 }, { top: 110, height: 200 }, { top: 320, height: 100 }];
  assert.equal(dropIndex(boxes, 0, 100), 0);
  assert.equal(dropIndex(boxes, 0, 120), 1);
  assert.equal(dropIndex(boxes, 0, 400), 2);
  assert.equal(dropIndex(boxes, 2, -120), 1);
  assert.equal(dropIndex(boxes, 2, -400), 0);

  const d = flshDraft(EMPTY);
  const models = ["a", "b", "c"].map(name => ({ ...NEW_ROUTING_MODEL, model: `openrouter:v/${name}`, quantizations: [] }));
  const saved = flshInput({ ...d, routing: { ...d.routing, models: moved(models, 2, 0) } });
  assert.deepEqual(saved.models.map(m => m.model), ["openrouter:v/c", "openrouter:v/a", "openrouter:v/b"]);
  assert.equal(flshChanged(flshInput({ ...d, routing: { ...d.routing, models } }), "routing", flshDraft(saved).routing), true);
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
  assert.deepEqual(d.routing.unknown_vendors, ["openai", "google"]);
  assert.deepEqual(d.routing.models.map(m => m.model), ["openrouter:deepseek/*"]);
  assert.equal(flshChanged(withVendors, "routing", d.routing), false);

  const toggled = toggleUnknownVendor(addUnknownVendor(d.routing.unknown_vendors, "openrouter:Anthropic/*"), "google");
  assert.deepEqual(toggled, ["openai", "anthropic"]);
  const next = flshInput({ ...d, routing: { ...d.routing, unknown_vendors: addUnknownVendor(toggled, "cohere") } });
  assert.deepEqual(next.models.map(m => [m.model, m.quantizations]), [
    ["openrouter:deepseek/*", ["fp8"]],
    ["openrouter:openai/*", ["unknown"]],
    ["openrouter:anthropic/*", ["unknown"]],
    ["openrouter:cohere/*", ["unknown"]],
  ]);
});

test("a model's own settings save as it set them", () => {
  const d = flshDraft(EMPTY);
  const input = flshInput({
    routing: { ...d.routing, models: [
      { ...NEW_ROUTING_MODEL, model: " openrouter:vendor/a ", quantizations: [] },
      { ...NEW_ROUTING_MODEL, model: "openrouter:vendor/b", quantizations: toggleQuantization(["fp8"], "fp4") },
    ] },
    compact: { ...d.compact, models: [
      { ...NEW_COMPACT_MODEL, model: "openrouter:vendor/b", compact: "on", tokens: "90k" },
      { ...NEW_COMPACT_MODEL, model: "openrouter:vendor/c", compact: "off" },
    ] },
  });
  assert.deepEqual(input.models, [
    { model: "openrouter:vendor/a", inherits_compaction: true, enabled: true, tokens: null, quantizations: [], only: null },
    { model: "openrouter:vendor/b", inherits_compaction: false, enabled: true, tokens: 90_000, quantizations: ["fp4", "fp8"], only: null },
    { model: "openrouter:vendor/c", inherits_compaction: false, enabled: false, tokens: null, quantizations: null, only: null },
  ]);
  const added = addProvider(null, "google-vertex/global");
  assert.deepEqual(added, ["google-vertex/global"]);
  assert.equal(toggleProvider(added, "google-vertex/global"), null);
});

test("routingCatalog joins flsh and pi models once each", () => {
  const joined = routingCatalog(
    [{ id: "openrouter:vendor/a", name: "A", provider: "openrouter" }, { id: "anthropic:claude", name: "Claude", provider: "anthropic" }],
    [{ id: "openrouter/vendor/a", name: "A pi", provider: "openrouter" }, { id: "openrouter/other/b", name: "B", provider: "openrouter" }],
  );
  assert.deepEqual(joined.models.map(m => m.id), ["openrouter:vendor/a", "anthropic:claude", "openrouter:other/b"]);
  assert.ok(joined.vendors.some(v => v.id === "openrouter:other/*"));
  assert.ok(joined.vendors.some(v => v.id === "openrouter:vendor/*"));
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

test("a compact card left at All models with no routing rule saves no rule", () => {
  const d = flshDraft(EMPTY);
  const lone = flshInput({ ...d, compact: { ...d.compact, models: [{ ...NEW_COMPACT_MODEL, model: "openrouter:vendor/a" }] } });
  assert.deepEqual(lone.models, []);
  // With a routing rule of that name the entry still merges into it.
  const both = flshInput({ routing: { ...d.routing, models: [{ ...NEW_ROUTING_MODEL, model: "openrouter:vendor/a", quantizations: ["fp8"] }] }, compact: { ...d.compact, models: [{ ...NEW_COMPACT_MODEL, model: "OpenRouter:vendor/A" }] } });
  assert.deepEqual(both.models.map(m => [m.model, m.inherits_compaction, m.quantizations]), [["openrouter:vendor/a", true, ["fp8"]]]);
});
