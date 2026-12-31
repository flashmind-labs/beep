// flsh's settings, the same on every machine. OpenRouter routing (which pi
// takes too) is edited on the Agents page's Configuration tab; the stream idle
// timeout and auto-compact, for all models and per model, on flsh's own page.
// Each part keeps its own draft and saves alone. They share one stored list
// of per-model rules, split into two lists here and merged by model name.

export const QUANTIZATIONS = ["int4", "int8", "fp4", "fp6", "fp8", "fp16", "bf16", "fp32", "unknown"] as const;
export const UNKNOWN_VENDORS = ["openai", "anthropic", "google", "x-ai"] as const;
export const SORTS = ["price", "throughput", "latency"] as const;
export type Sort = (typeof SORTS)[number];

/// The bounds Beep holds a compaction threshold to.
const MIN_TOKENS = 1_000;
const MAX_TOKENS = 10_000_000;
const MAX_PROVIDERS_PER_RULE = 32;
const MAX_PROVIDER_LEN = 100;

export interface OpenRouterEndpoint {
  tag: string;
  provider_name: string;
  quantization: string | null;
  prompt_price: string | null;
  completion_price: string | null;
  cache_read_price: string | null;
  status: number | null;
}

interface AutoCompact { enabled: boolean; tokens: number | null }
/// `enabled` and `tokens` are unused while the rule inherits compaction.
/// `quantizations` null keeps the list for all models; empty allows any.
/// `only` null or empty allows any OpenRouter upstream provider.
interface ModelRule { model: string; inherits_compaction: boolean; enabled: boolean; tokens: number | null; quantizations: string[] | null; only?: string[] | null }
/// How one model compacts: as all models do, or by its own rule.
export type ModelCompact = "all" | "on" | "off";
export interface RoutingModelDraft { model: string; quantizations: string[] | null; only: string[] | null }
export interface CompactModelDraft { model: string; compact: ModelCompact; tokens: string }

/// What `flsh_settings_get` gives and `flsh_settings_save` takes. Null or
/// empty is flsh's own default.
export interface FlshSettings {
  zdr: boolean | null;
  quantizations: string[];
  sort: Sort | null;
  allow_fallbacks: boolean | null;
  autocompact: AutoCompact | null;
  models: ModelRule[];
  stream_idle_timeout_secs: number | null;
}

/// The routing part of the page's edit, shared with pi.
export interface RoutingDraft {
  zdr: boolean | null;
  quantizations: string[];
  unknown_vendors: string[];
  sort: Sort | null;
  allow_fallbacks: boolean | null;
  models: RoutingModelDraft[];
}

/// The flsh part of the page's edit: thresholds as typed, so a half-typed number stays.
export interface CompactDraft {
  idle_seconds: string;
  compact_on: boolean;
  compact_tokens: string;
  models: CompactModelDraft[];
}

export interface FlshDraft { routing: RoutingDraft; compact: CompactDraft }
export type FlshPart = keyof FlshDraft;

export const NEW_ROUTING_MODEL: RoutingModelDraft = { model: "", quantizations: null, only: null };
export const NEW_COMPACT_MODEL: CompactModelDraft = { model: "", compact: "all", tokens: "" };

export const EMPTY: FlshSettings = { zdr: null, quantizations: [], sort: null, allow_fallbacks: null, autocompact: null, models: [], stream_idle_timeout_secs: null };

export function flshDraft(s: FlshSettings): FlshDraft {
  const unknown_vendors: string[] = [];
  const routing: RoutingModelDraft[] = [];
  const compact: CompactModelDraft[] = [];

  for (const m of s.models) {
    const vendor = openRouterVendorWildcard(m.model);
    const only = m.only && m.only.length > 0 ? [...m.only] : null;
    const unknownVendor = vendor !== null
      && m.inherits_compaction
      && m.quantizations !== null
      && m.quantizations.length === 1
      && m.quantizations[0] === "unknown";
    if (unknownVendor) {
      // The chip holds the quantization; a provider list keeps its card too.
      unknown_vendors.push(vendor.toLowerCase());
      if (only !== null) routing.push({ model: m.model, quantizations: null, only });
      continue;
    }

    const ownsCompaction = !m.inherits_compaction;
    if (m.quantizations !== null || only !== null || !ownsCompaction) {
      routing.push({ model: m.model, quantizations: m.quantizations && ordered(m.quantizations), only });
    }
    if (ownsCompaction) {
      compact.push({ model: m.model, compact: m.enabled ? "on" : "off", tokens: m.tokens != null ? String(m.tokens) : "" });
    }
  }

  return {
    routing: {
      zdr: s.zdr,
      quantizations: ordered(s.quantizations),
      unknown_vendors: orderedVendors(unknown_vendors),
      sort: s.sort,
      allow_fallbacks: s.allow_fallbacks,
      models: routing,
    },
    compact: {
      idle_seconds: s.stream_idle_timeout_secs?.toString() ?? "",
      compact_on: s.autocompact?.enabled ?? true,
      compact_tokens: s.autocompact?.tokens != null ? String(s.autocompact.tokens) : "",
      models: compact,
    },
  };
}

/// "300000", "300k" or "300,000" as a number; null when empty, NaN when
/// it is not a count.
function parseTokens(text: string): number | null {
  const t = text.trim().toLowerCase().replace(/[_,\s]/g, "");
  if (!t) return null;
  const m = /^(\d+)(k?)$/.exec(t);
  if (!m) return NaN;
  return Number(m[1]) * (m[2] ? 1000 : 1);
}

const tokensOk = (n: number | null) => n === null || (Number.isInteger(n) && n >= MIN_TOKENS && n <= MAX_TOKENS);

/// The OpenRouter vendor prefix when `model` is a vendor wildcard (`openrouter:<vendor>/*`).
export function openRouterVendorWildcard(model: string): string | null {
  const match = /^openrouter:([^/*\s]+)\/\*$/i.exec(model.trim());
  return match ? match[1] : null;
}

/// Whether `model` is an OpenRouter vendor wildcard (`openrouter:<vendor>/*`).
export function isOpenRouterVendorWildcard(model: string): boolean {
  return openRouterVendorWildcard(model) !== null;
}

/// Normalizes a vendor name typed into "Allow unknown for vendors" (`openai`, `openai/*`,
/// or `openrouter:openai/*`) to its lowercase slug, or `null` when invalid.
export function parseVendorSlug(raw: string): string | null {
  let slug = raw.trim().toLowerCase();
  if (slug.startsWith("openrouter:")) slug = slug.slice("openrouter:".length);
  if (slug.endsWith("/*")) slug = slug.slice(0, -2);
  return /^[^/*:\s]+$/.test(slug) ? slug : null;
}

export function toggleUnknownVendor(list: string[], vendor: string): string[] {
  const slug = vendor.toLowerCase();
  return list.includes(slug) ? list.filter(v => v !== slug) : orderedVendors([...list, slug]);
}

export function addUnknownVendor(list: string[], raw: string): string[] {
  const slug = parseVendorSlug(raw);
  if (!slug || list.includes(slug)) return list;
  return orderedVendors([...list, slug]);
}

/// Whether `model` is a single OpenRouter model id (`openrouter:vendor/model`, not a wildcard).
export function isOpenRouterSingleModel(model: string): boolean {
  const trimmed = model.trim();
  if (!/^openrouter:/i.test(trimmed)) return false;
  const slug = trimmed.slice("openrouter:".length).replace(/^~+/, "").split(":")[0] ?? "";
  const parts = slug.split("/");
  return parts.length === 2 && parts.every(p => p.length > 0 && !/[*?\#\s]/.test(p) && p !== "." && p !== "..");
}

export function toggleProvider(list: string[] | null, tag: string): string[] | null {
  const current = list ?? [];
  const lower = tag.toLowerCase();
  const next = current.some(p => p.toLowerCase() === lower)
    ? current.filter(p => p.toLowerCase() !== lower)
    : [...current, tag];
  return next.length > 0 ? next : null;
}

export function addProvider(list: string[] | null, raw: string): string[] | null {
  const tag = raw.trim();
  if (!tag || /[\s\x00-\x1f\x7f]/.test(tag) || tag.length > MAX_PROVIDER_LEN) return list;
  const current = list ?? [];
  if (current.some(p => p.toLowerCase() === tag.toLowerCase())) return current;
  return [...current, tag];
}

/// Why a model name cannot be saved; "" when it can. `seen` holds the names before it.
function nameProblem(name: string, seen: Set<string>): string {
  if (!/^[^:\s,]+:\S/.test(name)) return `Name each model provider:model, such as openrouter:vendor/model.`;
  if (seen.has(name.toLowerCase())) return `${name} is listed twice.`;
  seen.add(name.toLowerCase());
  if (name.includes("*") && !isOpenRouterVendorWildcard(name)) return `${name} is not a valid vendor wildcard; use openrouter:vendor/* to match all models from a vendor.`;
  return "";
}

/// Why the routing draft cannot be saved; "" when it can.
export function routingProblem(d: RoutingDraft): string {
  const seen = new Set<string>();

  for (const m of d.models) {
    const name = m.model.trim();
    const problem = nameProblem(name, seen);
    if (problem) return problem;
    const wildcardVendor = openRouterVendorWildcard(name);
    if (wildcardVendor !== null && d.unknown_vendors.includes(wildcardVendor.toLowerCase()) && m.quantizations !== null) return `Set Quantizations for ${name} to All models, or turn off ${wildcardVendor} under Allow unknown for vendors.`;
    if ((m.quantizations !== null || (m.only !== null && m.only.length > 0)) && !/^openrouter:/i.test(name)) return `${name} is not an OpenRouter model, so it has no OpenRouter routing options.`;
    if (m.only !== null) {
      if (m.only.length > MAX_PROVIDERS_PER_RULE) return `At most ${MAX_PROVIDERS_PER_RULE} providers can be whitelisted for ${name}.`;
      const seenProviders = new Set<string>();
      for (const raw of m.only) {
        const tag = raw.trim();
        if (!tag || tag.length > MAX_PROVIDER_LEN || /[\s\x00-\x1f\x7f]/.test(tag)) return `Invalid provider tag for ${name}.`;
        if (seenProviders.has(tag.toLowerCase())) return `${tag} is listed twice for ${name}.`;
        seenProviders.add(tag.toLowerCase());
      }
    }
  }

  return "";
}

/// Why the flsh draft cannot be saved; "" when it can.
export function compactProblem(d: CompactDraft): string {
  const seconds = d.idle_seconds.trim();
  if (seconds && (!/^\d+$/.test(seconds) || Number(seconds) < 1 || Number(seconds) > 0xffff_ffff)) return "Enter a positive whole number of seconds for the stream idle timeout (at most 4,294,967,295).";
  if (!tokensOk(parseTokens(d.compact_tokens))) return `A threshold is a token count from ${MIN_TOKENS.toLocaleString("en")} to ${MAX_TOKENS.toLocaleString("en")}.`;
  const seen = new Set<string>();

  for (const m of d.models) {
    const name = m.model.trim();
    const problem = nameProblem(name, seen);
    if (problem) return problem;
    if (isOpenRouterVendorWildcard(name)) return `${name} matches a whole vendor, so it has no auto-compact setting.`;
    if (m.compact !== "all" && !tokensOk(parseTokens(m.tokens))) return `The threshold for ${name} is a token count from ${MIN_TOKENS.toLocaleString("en")} to ${MAX_TOKENS.toLocaleString("en")}.`;
  }

  return "";
}

/// What the draft saves. The global rule is left to flsh while it is on
/// with no threshold, which is flsh's default. The two model lists merge by
/// lowercase model name into one rule each.
export function flshInput(d: FlshDraft): FlshSettings {
  const tokens = parseTokens(d.compact.compact_tokens);
  const rules = new Map<string, ModelRule>();

  for (const m of d.routing.models) {
    const model = m.model.trim();
    rules.set(model.toLowerCase(), {
      model,
      inherits_compaction: true,
      enabled: true,
      tokens: null,
      quantizations: m.quantizations && ordered(m.quantizations),
      only: m.only && m.only.length > 0 ? m.only.map(p => p.trim()) : null,
    });
  }

  for (const m of d.compact.models) {
    const model = m.model.trim();
    const rule = rules.get(model.toLowerCase()) ?? { model, inherits_compaction: true, enabled: true, tokens: null, quantizations: null, only: null };
    const compact = isOpenRouterVendorWildcard(model) ? "all" : m.compact;
    // "All models" with no routing rule is no rule: it inherits.
    if (compact === "all" && !rules.has(model.toLowerCase())) continue;
    rules.set(model.toLowerCase(), {
      ...rule,
      inherits_compaction: compact === "all",
      enabled: compact !== "off",
      tokens: compact === "all" ? null : parseTokens(m.tokens),
    });
  }

  // A vendor's chip and its card are one rule.
  for (const vendor of orderedVendors(d.routing.unknown_vendors)) {
    const model = `openrouter:${vendor}/*`;
    const rule = rules.get(model) ?? { model, inherits_compaction: true, enabled: true, tokens: null, quantizations: null, only: null };
    rules.set(model, { ...rule, quantizations: ["unknown"] });
  }

  return {
    zdr: d.routing.zdr,
    quantizations: ordered(d.routing.quantizations),
    sort: d.routing.sort,
    stream_idle_timeout_secs: d.compact.idle_seconds.trim() ? Number(d.compact.idle_seconds) : null,
    allow_fallbacks: d.routing.allow_fallbacks,
    autocompact: d.compact.compact_on && tokens === null ? null : { enabled: d.compact.compact_on, tokens },
    models: [...rules.values()],
  };
}

/// What saving `part` sends: `d`'s part over the saved settings, so the other part keeps its saved values.
export function flshPartInput(saved: FlshSettings, part: FlshPart, d: FlshDraft[FlshPart]): FlshSettings {
  return flshInput({ ...flshDraft(saved), [part]: d });
}

/// Whether `part` of the draft differs from what is saved.
export function flshChanged(saved: FlshSettings, part: FlshPart, d: FlshDraft[FlshPart]) {
  return JSON.stringify(flshPartInput(saved, part, d)) !== JSON.stringify(flshInput(flshDraft(saved)));
}

/// `list` with the item at `from` taken to `to`.
export function moved<T>(list: readonly T[], from: number, to: number): T[] {
  const next = [...list];
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
}

/// Where the card at `from`, dragged down by `dy`, lands: past each card
/// whose middle its leading edge has crossed.
export function dropIndex(boxes: readonly { top: number; height: number }[], from: number, dy: number): number {
  const dragged = boxes[from];
  if (!dragged) return from;
  const top = dragged.top + dy, bottom = top + dragged.height;
  let to = from;
  boxes.forEach((box, i) => {
    const middle = box.top + box.height / 2;
    if (i > from && bottom > middle) to = Math.max(to, i);
    if (i < from && top < middle) to = Math.min(to, i);
  });
  return to;
}

export function toggleQuantization(list: string[], q: string): string[] {
  return list.includes(q) ? list.filter(x => x !== q) : ordered([...list, q]);
}

/// `list` in the page's order.
function ordered(list: string[]) { return QUANTIZATIONS.filter(q => list.includes(q)); }

export interface CatalogModelChoice {
  id: string;
  name: string;
  provider: string | null;
}

/// Normalizes a harness model catalog (`flsh`, `pi` or `omp`) into selectable `provider:model`
/// options and derived OpenRouter vendor wildcards (`openrouter:<vendor>/*`).
export function flshCatalogModels(
  catalog: readonly { id: string; name: string; provider: string | null }[],
  agent: "flsh" | "pi" | "omp",
): { models: CatalogModelChoice[]; vendors: CatalogModelChoice[] } {
  const models: CatalogModelChoice[] = [];
  const seenModels = new Set<string>();
  const vendorSet = new Set<string>();

  for (const item of catalog) {
    const rawId = item.id.trim();
    if (!rawId || rawId.toLowerCase() === "default") continue;
    let id = rawId;
    if (agent === "pi" || agent === "omp") {
      if (rawId.toLowerCase().startsWith("openrouter/")) {
        id = `openrouter:${rawId.slice("openrouter/".length)}`;
      } else if (!/^openrouter:/i.test(rawId)) {
        continue;
      }
    } else if (!/^[^:\s,]+:\S/.test(rawId)) {
      continue;
    }

    const key = id.toLowerCase();
    if (seenModels.has(key)) continue;
    seenModels.add(key);
    models.push({ id, name: item.name || id, provider: item.provider });

    if (key.startsWith("openrouter:")) {
      const slug = id.slice("openrouter:".length).replace(/^~+/, "");
      const slash = slug.indexOf("/");
      if (slash > 0) {
        const vendor = slug.slice(0, slash).toLowerCase();
        if (vendor && !vendor.includes("*")) vendorSet.add(vendor);
      }
    }
  }

  const vendorNames = vendorSet.size > 0 ? orderedVendors([...vendorSet]) : [...UNKNOWN_VENDORS];
  const vendors: CatalogModelChoice[] = vendorNames.map(vendor => ({
    id: `openrouter:${vendor}/*`,
    name: `${vendor} (all models)`,
    provider: "openrouter",
  }));

  return { models, vendors };
}

/// The routing picker's catalog: flsh's, pi's and omp's models together, each id once.
export function routingCatalog(
  flsh: readonly { id: string; name: string; provider: string | null }[],
  pi: readonly { id: string; name: string; provider: string | null }[],
  omp: readonly { id: string; name: string; provider: string | null }[] = [],
): { models: CatalogModelChoice[]; vendors: CatalogModelChoice[] } {
  const a = flshCatalogModels(flsh, "flsh"), b = flshCatalogModels(pi, "pi"), c = flshCatalogModels(omp, "omp");
  const models = new Map<string, CatalogModelChoice>();
  for (const item of [...a.models, ...b.models, ...c.models]) if (!models.has(item.id.toLowerCase())) models.set(item.id.toLowerCase(), item);
  const vendors = new Map<string, CatalogModelChoice>();
  for (const item of [...a.vendors, ...b.vendors, ...c.vendors]) vendors.set(item.id, item);
  const names = orderedVendors([...vendors.keys()].map(id => id.slice("openrouter:".length, -2)));

  return { models: [...models.values()], vendors: names.map(name => vendors.get(`openrouter:${name}/*`)).filter((v): v is CatalogModelChoice => v !== undefined) };
}

/// Known vendors in preset order, followed by custom vendors sorted alphabetically.
function orderedVendors(list: string[]) {
  const unique = new Set(list.map(v => v.toLowerCase()));
  const preset = UNKNOWN_VENDORS.filter(v => unique.has(v));
  const custom = [...unique].filter(v => !(UNKNOWN_VENDORS as readonly string[]).includes(v)).sort();
  return [...preset, ...custom];
}
