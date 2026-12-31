import test from "node:test";
import assert from "node:assert/strict";
import { flshDraft, flshPartInput, routingCatalog, type FlshSettings } from "../src/stores/settings/flsh-state.ts";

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

test("routingCatalog merges omp OpenRouter models and vendor wildcards", () => {
  const catalog = routingCatalog(
    [{ id: "openrouter:vendor/from-flsh", name: "From flsh", provider: "openrouter" }],
    [],
    [
      { id: "openrouter/acme/from-omp", name: "From omp", provider: "openrouter" },
      { id: "anthropic/claude-opus-5-5", name: "Direct Anthropic", provider: "anthropic" },
    ],
  );
  assert.deepEqual(
    catalog.models.map(m => m.id),
    ["openrouter:vendor/from-flsh", "openrouter:acme/from-omp"],
  );
  assert.ok(catalog.vendors.some(v => v.id === "openrouter:acme/*"));
});
