import { useEffect, useRef, useState } from "react";
import { Button as AriaButton } from "react-aria-components/Button";
import { Dialog, DialogTrigger } from "react-aria-components/Dialog";
import { Popover } from "react-aria-components/Popover";
import { useStore } from "zustand";
import { NEW_COMPACT_MODEL, NEW_ROUTING_MODEL, QUANTIZATIONS, SORTS, UNKNOWN_VENDORS, addProvider, addUnknownVendor, compactProblem, dropIndex, flshCatalogModels, flshChanged, flshDraft, isOpenRouterSingleModel, moved, openRouterVendorWildcard, routingProblem, toggleProvider, toggleQuantization, toggleUnknownVendor, type CatalogModelChoice, type CompactDraft, type CompactModelDraft, type ModelCompact, type OpenRouterEndpoint, type RoutingDraft, type RoutingModelDraft, type Sort } from "../../stores/settings/flsh-state.ts";
import type { FlshPanel } from "../../stores/settings/flsh.ts";
import type { ModelInfo } from "../../stores/agents/agentmodels.ts";
import { dragHandle, type Drag } from "../../ui/drag.ts";
import { cap, reason, spoken } from "../../ui/format.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button, IconButton, NO_AUTO, SettingField, Spinner, Switch } from "../../ui/kit.tsx";
import { useDialogRef } from "../../ui/parts.tsx";

const DEFAULT_TRIGGER = "Model's default trigger";
const MODEL_COMPACT: [string, ModelCompact][] = [["All models", "all"], ["On", "on"], ["Off", "off"]];
type QuantMode = "default" | "any" | "custom";
const QUANT_MODES: [string, QuantMode][] = [["All models", "default"], ["Any", "any"], ["Custom", "custom"]];

type Catalog = { models: CatalogModelChoice[]; vendors: CatalogModelChoice[] };

/// OpenRouter routing, shared by flsh, pi, omp and OpenCode on every machine.
export function RoutingView({ panel, catalog }: { panel: FlshPanel; catalog: Catalog }) {
  const state = useStore(panel.state);
  useEffect(() => { void panel.load(); }, [panel]);
  // Discard puts the cards back in their saved order, so they start over.
  const [discards, setDiscards] = useState(0);
  const title = <h4>OpenRouter routing</h4>;
  if (state.saved === null) return <section className="hv-scope hv-d">{title}<div className="hv-note">Loading the routing settings…</div></section>;
  const draft = state.draft.routing ?? flshDraft(state.saved).routing;
  const set = (change: Partial<RoutingDraft>) => panel.change("routing", change);
  const problem = routingProblem(draft);
  const changed = flshChanged(state.saved, "routing", draft);
  const sorts: [string, Sort | null][] = [["Default", null], ...SORTS.map((s): [string, Sort | null] => [cap(s), s])];
  const models = (models: RoutingModelDraft[]) => set({ models });
  const globalAllowsUnknown = draft.quantizations.length === 0 || draft.quantizations.includes("unknown");
  const showUnknownVendors = !globalAllowsUnknown || draft.unknown_vendors.length > 0;
  const vendorChips = [...UNKNOWN_VENDORS, ...draft.unknown_vendors.filter(v => !(UNKNOWN_VENDORS as readonly string[]).includes(v))];
  const summaryParts = [
    draft.models.length ? `${draft.models.length} model ${draft.models.length === 1 ? "override" : "overrides"}` : "",
    draft.unknown_vendors.length ? `${draft.unknown_vendors.length} vendor ${draft.unknown_vendors.length === 1 ? "rule" : "rules"} above` : "",
  ].filter(Boolean);
  return <section className="hv-scope hv-d">
    {title}<div className="hv-note">Applies to flsh, pi, omp and OpenCode on every machine.</div>
    <SettingField label="Zero data retention" help="Only endpoints that keep no prompts."><Chips label="Zero data retention" values={[["Account setting", null], ["Require", true], ["Off", false]]} selected={v => draft.zdr === v} onPick={v => set({ zdr: v })} /></SettingField>
    <SettingField label="Allowed quantizations" help={draft.quantizations.length ? "Weight precisions providers may serve." : "None picked: any precision."}><Chips label="Allowed quantizations" className="fl-chips" values={QUANTIZATIONS.map(q => [q, q])} selected={v => draft.quantizations.includes(v)} onPick={v => set({ quantizations: toggleQuantization(draft.quantizations, v) })} /></SettingField>
    {showUnknownVendors && <SettingField label="Allow unknown for vendors" help={globalAllowsUnknown ? "Already allowed for all models above." : "Closed-weight OpenRouter vendors that do not report quantization."}><span className="fl-vendors"><Chips label="Vendors allowed unknown quantization" className="fl-chips" values={vendorChips.map(v => [v, v])} selected={v => draft.unknown_vendors.includes(v)} onPick={v => set({ unknown_vendors: toggleUnknownVendor(draft.unknown_vendors, v) })} /><VendorAdd onAdd={v => set({ unknown_vendors: addUnknownVendor(draft.unknown_vendors, v) })} /></span></SettingField>}
    <SettingField label="Sort providers by" help="Default: OpenRouter balances price and uptime."><Chips label="Sort providers by" values={sorts} selected={v => draft.sort === v} onPick={v => set({ sort: v })} /></SettingField>
    <SettingField label="Allow fallbacks" help="Try other providers when the first ones fail."><Chips label="Allow fallbacks" values={[["On (OpenRouter default)", null], ["Off", false]]} selected={v => (draft.allow_fallbacks === true ? null : draft.allow_fallbacks) === v} onPick={v => set({ allow_fallbacks: v })} /></SettingField>
    <h4>Per model</h4><div className="hv-note">Overrides for one model, or an OpenRouter vendor (openrouter:vendor/*).</div>
    {draft.models.length > 0 && <RoutingList key={discards} models={draft.models} set={models} catalog={catalog} listProviders={panel.listProviders} />}
    <div className="fl-foot"><span className="hv-note">{summaryParts.length ? summaryParts.join(" · ") : "No model has its own settings."}</span><Button small onClick={() => models([...draft.models, NEW_ROUTING_MODEL])}>Add model</Button></div>
    <div className="hv-acts"><Button look="primary" disabled={state.saving || !changed || !!problem} onClick={() => void panel.save("routing")}>{state.saving ? "Saving…" : "Save"}</Button><Button look="quiet" hidden={!changed} onClick={() => { panel.discard("routing"); setDiscards(discards + 1); }}>Discard</Button><span className="derr">{problem || state.errors.routing}</span></div>
  </section>;
}

/// The per-model cards, moved by dragging a card's grip or with its arrow keys.
function RoutingList({ models, set, catalog, listProviders }: { models: RoutingModelDraft[]; set: (models: RoutingModelDraft[]) => void; catalog: Catalog; listProviders: FlshPanel["listProviders"] }) {
  // A key follows its card through a move, so a card's open state does not stay with the slot.
  const ids = useRef<number[]>([]);
  const nextId = useRef(0);
  while (ids.current.length < models.length) ids.current.push(nextId.current++);
  ids.current.length = models.length;

  const move = (from: number, to: number) => {
    if (from === to || to < 0 || to >= models.length) return;
    ids.current = moved(ids.current, from, to);
    set(moved(models, from, to));
  };

  return <div className="fl-list">{models.map((m, i) => <RoutingCard key={ids.current[i]} m={m} n={i + 1} catalog={catalog} listProviders={listProviders}
    move={models.length > 1 ? to => move(i, to) : null}
    change={value => set(models.map((model, index) => index === i ? { ...model, ...value } : model))}
    remove={() => { ids.current.splice(i, 1); set(models.filter((_, index) => index !== i)); }} />)}</div>;
}

/// Drags `card` among its list's cards. Cards follow by transform alone, and
/// `drop` gets the new place on release.
function dragCard(card: HTMLElement, e: PointerEvent, drop: (to: number) => void): Drag | void {
  const list = card.parentElement;
  if (!list) return;
  const cards = Array.from(list.querySelectorAll<HTMLElement>(":scope > .fl-card"));
  const from = cards.indexOf(card);
  const boxes = cards.map(c => ({ top: c.offsetTop, height: c.offsetHeight }));
  const shift = card.offsetHeight + (parseFloat(getComputedStyle(list).rowGap) || 0);
  // Measured from the list, so scrolling while dragging keeps the card under the pointer.
  const grab = e.clientY - list.getBoundingClientRect().top;
  let to = from, pointer = e.clientY;
  list.dataset.dragging = "";
  card.dataset.dragged = "";

  const place = () => {
    // Settings can close mid-drag, and then the drag has no end.
    if (!list.isConnected) return window.removeEventListener("scroll", place, true);
    const dy = pointer - list.getBoundingClientRect().top - grab;
    to = dropIndex(boxes, from, dy);
    cards.forEach((c, i) => {
      const y = c === card ? dy : i > from && i <= to ? -shift : i < from && i >= to ? shift : 0;
      c.style.transform = y ? `translateY(${y}px)` : "";
    });
  };
  // A wheel scroll moves the list under a still pointer.
  window.addEventListener("scroll", place, true);

  return {
    move: ev => {
      pointer = ev.clientY;
      place();
    },
    end: cancelled => {
      window.removeEventListener("scroll", place, true);
      delete list.dataset.dragging;
      delete card.dataset.dragged;
      for (const c of cards) c.style.transform = "";
      if (!cancelled) drop(to);
    },
  };
}

/// A card's handle: drag it, or press the up and down arrows on it.
function Grip({ n, move }: { n: number; move: (to: number) => void }) {
  const [grip, setGrip] = useState<HTMLButtonElement | null>(null);
  const latest = useRef(move);
  latest.current = move;

  useEffect(() => {
    if (!grip) return;
    dragHandle(grip, e => {
      const card = grip.closest<HTMLElement>(".fl-card");
      return card ? dragCard(card, e, to => latest.current(to)) : undefined;
    });
  }, [grip]);

  return <button type="button" ref={setGrip} className="fl-grip" aria-label={`Move model ${n}`} title="Drag to reorder"
    onKeyDown={e => {
      if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
      e.preventDefault();
      move(n - 1 + (e.key === "ArrowUp" ? -1 : 1));
    }}><Icon name="grip" /></button>;
}

/// flsh's stream idle timeout and auto-compact, for all models and per model.
export function FlshCompactView({ panel, catalogModels = [] }: { panel: FlshPanel; catalogModels?: readonly ModelInfo[] }) {
  const state = useStore(panel.state);
  useEffect(() => { void panel.load(); }, [panel]);
  if (state.saved === null) return <div className="hv-note">Loading flsh's settings…</div>;
  const draft = state.draft.compact ?? flshDraft(state.saved).compact;
  const set = (change: Partial<CompactDraft>) => panel.change("compact", change);
  const problem = compactProblem(draft);
  const changed = flshChanged(state.saved, "compact", draft);
  const catalog = { models: flshCatalogModels(catalogModels, "flsh").models, vendors: [] };
  const models = (models: CompactModelDraft[]) => set({ models });
  return <>
    <SettingField label="Stream idle timeout (seconds)" help="How long flsh waits between OpenRouter updates. Leave blank to use the host setting, or 300 seconds on a new host."><Input numeric label="Stream idle timeout (seconds)" placeholder="300" value={draft.idle_seconds} change={v => set({ idle_seconds: v })} /></SettingField>
    <h4>Auto-compact</h4>
    <SettingField label="All models" help="Compact once the prompt passes this many tokens."><span className="fl-row"><Switch on={draft.compact_on} label="Auto-compact for all models" flip={() => set({ compact_on: !draft.compact_on })} /><Input value={draft.compact_tokens} placeholder={draft.compact_on ? DEFAULT_TRIGGER : "Off: waits for the window to overflow"} label="Auto-compact threshold" change={v => set({ compact_tokens: v })} /></span></SettingField>
    <h4>Per model</h4><div className="hv-note">Auto-compact for one model instead of the setting above.</div>
    {draft.models.length > 0 && <div className="fl-list">{draft.models.map((m, i) => <CompactCard key={i} m={m} n={i + 1} catalog={catalog} change={value => models(draft.models.map((model, index) => index === i ? { ...model, ...value } : model))} remove={() => models(draft.models.filter((_, index) => index !== i))} />)}</div>}
    <div className="fl-foot"><span className="hv-note">{draft.models.length ? `${draft.models.length} model ${draft.models.length === 1 ? "override" : "overrides"}` : "No model has its own auto-compact."}</span><Button small onClick={() => models([...draft.models, NEW_COMPACT_MODEL])}>Add model</Button></div>
    <div className="hv-acts"><Button look="primary" disabled={state.saving || !changed || !!problem} onClick={() => void panel.save("compact")}>{state.saving ? "Saving…" : "Save"}</Button><Button look="quiet" hidden={!changed} onClick={() => panel.discard("compact")}>Discard</Button><span className="derr">{problem || state.errors.compact}</span></div>
  </>;
}

/// One model's auto-compact rule as a card: model id on top, the rule underneath.
function CompactCard({ m, n, catalog, change, remove }: { m: CompactModelDraft; n: number; catalog: Catalog; change: (value: Partial<CompactModelDraft>) => void; remove: () => void }) {
  return <div className="fl-card">
    <div className="fl-card-head">
      <ModelPicker value={m.model} label={`Model ${n}`} catalog={catalog} onChange={model => change({ model })} />
      <Button look="quiet" small aria-label={`Remove ${m.model || `model ${n}`}`} onClick={remove}>×</Button>
    </div>
    <div className="fl-opt">
      <span className="fl-lbl">Auto-compact</span>
      <span className="fl-val">
        <Chips label={`Auto-compact for model ${n}`} className="fl-seg fl-nowrap" values={MODEL_COMPACT} selected={v => m.compact === v} onPick={v => change(v === "on" ? { compact: v } : { compact: v, tokens: "" })} />
        {m.compact === "on" && <Input value={m.tokens} placeholder="Default trigger" label={`Threshold for model ${n}`} change={v => change({ tokens: v })} />}
      </span>
    </div>
  </div>;
}

/// One model's routing as a stacked card: model id on top, quantization and
/// provider rows underneath without squeezing controls onto wrapped lines.
function RoutingCard({ m, n, catalog, listProviders, move, change, remove }: { m: RoutingModelDraft; n: number; catalog: Catalog; listProviders: FlshPanel["listProviders"]; move: ((to: number) => void) | null; change: (value: Partial<RoutingModelDraft>) => void; remove: () => void }) {
  const [picking, setPicking] = useState(false);
  const trimmed = m.model.trim();
  const openRouter = !trimmed || /^openrouter:/i.test(trimmed) || m.quantizations !== null || (m.only !== null && m.only.length > 0);
  const custom = m.quantizations !== null && (picking || m.quantizations.length > 0);
  const quantMode: QuantMode = custom ? "custom" : m.quantizations === null ? "default" : "any";
  const pickQuantMode = (mode: QuantMode) => {
    if (mode === "custom") {
      setPicking(true);
      if (m.quantizations === null) change({ quantizations: [] });
      return;
    }
    setPicking(false);
    change({ quantizations: mode === "default" ? null : [] });
  };
  const onModelChange = (v: string) => {
    const nextOpenRouter = !v.trim() || /^openrouter:/i.test(v.trim());
    const patch: Partial<RoutingModelDraft> = { model: v };
    if (!nextOpenRouter && m.quantizations !== null) { setPicking(false); patch.quantizations = null; }
    if (!nextOpenRouter && m.only !== null) patch.only = null;
    change(patch);
  };
  return <div className="fl-card">
    <div className={move ? "fl-card-head sortable" : "fl-card-head"}>
      {move && <Grip n={n} move={move} />}
      <ModelPicker value={m.model} label={`Model ${n}`} catalog={catalog} onChange={onModelChange} />
      <Button look="quiet" small aria-label={`Remove ${m.model || `model ${n}`}`} onClick={remove}>×</Button>
    </div>
    {openRouter && <div className="fl-opt">
      <span className="fl-lbl">Quantizations</span>
      <span className="fl-val">
        <Chips label={`Quantizations for model ${n}`} className="fl-seg fl-nowrap" values={QUANT_MODES} selected={v => quantMode === v} onPick={pickQuantMode} />
      </span>
      {custom && <div className="fl-opt-chips">
        <Chips label={`Allowed quantizations for model ${n}`} className="fl-chips fl-nowrap" values={QUANTIZATIONS.map(q => [q, q])} selected={v => m.quantizations?.includes(v) ?? false} onPick={v => { setPicking(true); change({ quantizations: toggleQuantization(m.quantizations ?? [], v) }); }} />
      </div>}
    </div>}
    {openRouter && <div className="fl-opt">
      <span className="fl-lbl">Providers</span>
      <span className="fl-val fl-prov">
        <ProviderChecklistPicker
          model={trimmed}
          label={`Allowed providers for model ${n}`}
          selected={m.only ?? []}
          listProviders={listProviders}
          onToggle={tag => change({ only: toggleProvider(m.only, tag) })}
          onAdd={tag => change({ only: addProvider(m.only, tag) })}
          onClear={() => change({ only: null })}
        />
        {(m.only ?? []).length > 0 && <span className="fl-chips" role="group" aria-label={`Selected providers for model ${n}`}>
          {(m.only ?? []).map(tag => <Button className="dchip" key={tag} aria-pressed={true} title={`Remove ${tag}`} onClick={() => change({ only: toggleProvider(m.only, tag) })}>{tag} ×</Button>)}
        </span>}
      </span>
    </div>}
  </div>;
}

const MAX_VISIBLE_MODELS = 80;

/// Searchable dropdown for picking a model or OpenRouter vendor wildcard from
/// the harness catalog, with free-text fallback for unlisted model ids.
function ModelPicker({
  value,
  label,
  catalog,
  onChange,
}: {
  value: string;
  label: string;
  catalog: { models: CatalogModelChoice[]; vendors: CatalogModelChoice[] };
  onChange: (next: string) => void;
}) {
  const dialog = useDialogRef<HTMLDivElement>();
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const trimmed = value.trim();
  const currentLower = trimmed.toLowerCase();
  const matched = catalog.models.find(item => item.id.toLowerCase() === currentLower)
    ?? catalog.vendors.find(item => item.id.toLowerCase() === currentLower);

  const query = filter.trim();
  const qLower = query.toLowerCase();
  const match = (item: CatalogModelChoice) => !qLower || item.id.toLowerCase().includes(qLower) || item.name.toLowerCase().includes(qLower);
  const vendors = catalog.vendors.filter(match);
  const matchedModels = catalog.models.filter(match);
  const shownModels = matchedModels.slice(0, MAX_VISIBLE_MODELS);
  const exactInList = Boolean(qLower) && (
    catalog.models.some(item => item.id.toLowerCase() === qLower)
    || catalog.vendors.some(item => item.id.toLowerCase() === qLower)
  );
  const canUseCustom = Boolean(query) && query.includes(":") && !exactInList;

  const choose = (id: string) => {
    onChange(id);
    setOpen(false);
    setFilter("");
  };

  return <DialogTrigger isOpen={open} onOpenChange={next => { setOpen(next); if (next) setFilter(""); }}>
    <AriaButton className="fl-model-trigger" aria-label={spoken(label, trimmed || "Choose a model")}>
      <span className="fl-model-val">
        {trimmed ? (
          <>
            <span className="nm">{matched && matched.name !== trimmed ? matched.name : trimmed}</span>
            {matched && matched.name !== trimmed && <span className="meta">{trimmed}</span>}
          </>
        ) : <span className="ph">Choose a model or openrouter:vendor/*</span>}
      </span>
      <Icon name="caretDown" size={12} />
    </AriaButton>
    <Popover ref={dialog} className="fl-prov-pop fl-model-pop" placement="bottom start" offset={6}>
      <Dialog className="fl-prov-dlg" aria-label={label}>
        <div className="fl-prov-top">
          <input
            className="fl-prov-search"
            value={filter}
            placeholder="Search models or type openrouter:vendor/*…"
            aria-label={`Search ${label}`}
            autoFocus
            {...NO_AUTO}
            onChange={e => setFilter(e.currentTarget.value)}
            onKeyDown={e => {
              if (e.key === "Enter" && query) {
                e.preventDefault();
                if (shownModels[0]) choose(shownModels[0].id);
                else if (vendors[0]) choose(vendors[0].id);
                else if (canUseCustom) choose(query);
              }
            }}
          />
        </div>
        <div className="fl-prov-list" role="listbox" aria-label={label}>
          {shownModels.length > 0 && <>
            <div className="fl-sec-hd">Models{matchedModels.length > shownModels.length ? ` (first ${shownModels.length} of ${matchedModels.length})` : ""}</div>
            {shownModels.map(item => {
              const selected = item.id.toLowerCase() === currentLower;
              return <button type="button" role="option" aria-selected={selected} key={item.id} className="fl-prov-opt" data-selected={selected || undefined} onClick={() => choose(item.id)}>
                <span className="chk" aria-hidden="true"><Icon name="check" size={12} /></span>
                <span className="main">
                  <span className="nm">{item.name}</span>
                  {item.name !== item.id && <span className="meta">{item.id}</span>}
                </span>
              </button>;
            })}
          </>}
          {vendors.length > 0 && <>
            <div className="fl-sec-hd">OpenRouter vendors</div>
            {vendors.map(item => {
              const selected = item.id.toLowerCase() === currentLower;
              return <button type="button" role="option" aria-selected={selected} key={item.id} className="fl-prov-opt" data-selected={selected || undefined} onClick={() => choose(item.id)}>
                <span className="chk" aria-hidden="true"><Icon name="check" size={12} /></span>
                <span className="main">
                  <span className="nm">{item.id}</span>
                  <span className="meta">{item.name}</span>
                </span>
              </button>;
            })}
          </>}
          {canUseCustom && <button type="button" role="option" aria-selected={false} className="fl-prov-opt fl-prov-add" onClick={() => choose(query)}>
            <span className="chk" aria-hidden="true">+</span>
            <span className="main"><span className="nm">Use "{query}"</span></span>
          </button>}
          {shownModels.length === 0 && vendors.length === 0 && !canUseCustom && <div className="fl-prov-empty">Type a model id such as openrouter:vendor/model.</div>}
        </div>
      </Dialog>
    </Popover>
  </DialogTrigger>;
}

/// Multi-select searchable checklist popover for OpenRouter `provider.only`.
/// Auto-fetches model endpoints for concrete models, or the full OpenRouter
/// provider catalog for vendor wildcards and blank models.
function ProviderChecklistPicker({
  model,
  label,
  selected,
  listProviders,
  onToggle,
  onAdd,
  onClear,
}: {
  model: string;
  label: string;
  selected: readonly string[];
  listProviders: FlshPanel["listProviders"];
  onToggle: (tag: string) => void;
  onAdd: (tag: string) => void;
  onClear: () => void;
}) {
  const dialog = useDialogRef<HTMLDivElement>();
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const [cache, setCache] = useState<{ key: string; items: OpenRouterEndpoint[] } | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

  const vendor = openRouterVendorWildcard(model);
  const scoped = vendor !== null || isOpenRouterSingleModel(model);
  const queryKey = scoped ? model : "";

  const fetchList = async (force = false) => {
    if (loading) return;
    if (!force && cache && cache.key === queryKey) return;
    setLoading(true);
    setError("");
    try {
      const items = await listProviders(queryKey);
      setCache({ key: queryKey, items });
    } catch (e) {
      setError(reason(e));
    } finally {
      setLoading(false);
    }
  };

  const onOpenChange = (next: boolean) => {
    setOpen(next);
    if (next) {
      setFilter("");
      void fetchList(false);
    }
  };

  const loaded = cache && cache.key === queryKey ? cache.items : null;
  const rows: { tag: string; name: string; meta: string; pill: string }[] = [];
  const seen = new Set<string>();
  for (const ep of loaded ?? []) {
    const key = ep.tag.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    const name = ep.provider_name && ep.provider_name.toLowerCase() !== key ? ep.provider_name : ep.tag;
    const meta = name.toLowerCase() !== key ? ep.tag : "";
    rows.push({ tag: ep.tag, name, meta, pill: endpointPill(ep) });
  }
  for (const tag of selected) {
    const key = tag.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    rows.unshift({ tag, name: tag, meta: "custom", pill: "" });
  }

  const query = filter.trim();
  const qLower = query.toLowerCase();
  const visible = qLower
    ? rows.filter(r => r.tag.toLowerCase().includes(qLower) || r.name.toLowerCase().includes(qLower))
    : rows;
  const canAddCustom = Boolean(query) && !/[\s\x00-\x1f\x7f]/.test(query) && !seen.has(qLower);

  const summary = selected.length === 0
    ? "Any provider"
    : selected.length === 1
      ? selected[0]
      : `${selected.length} providers`;

  return <DialogTrigger isOpen={open} onOpenChange={onOpenChange}>
    <AriaButton className="fl-prov-trigger" aria-label={spoken(label, summary)}>
      <span>{summary}</span>
      <Icon name="caretDown" size={12} />
    </AriaButton>
    <Popover ref={dialog} className="fl-prov-pop" placement="bottom start" offset={6}>
      <Dialog className="fl-prov-dlg" aria-label={label}>
        <div className="fl-prov-top">
          <input
            className="fl-prov-search"
            value={filter}
            placeholder={scoped ? "Filter or add provider…" : "Search OpenRouter providers…"}
            aria-label={`Filter ${label}`}
            autoFocus
            {...NO_AUTO}
            onChange={e => setFilter(e.currentTarget.value)}
            onKeyDown={e => {
              if (e.key === "Enter" && canAddCustom) {
                e.preventDefault();
                onAdd(query);
                setFilter("");
              }
            }}
          />
        </div>
        <div className="fl-prov-list" role="group" aria-label={label}>
          {loading && !loaded && <div className="fl-prov-empty"><Spinner /> Loading providers…</div>}
          {error && <div className="fl-prov-empty"><span className="derr">{error}</span><Button small look="quiet" onClick={() => void fetchList(true)}>Retry</Button></div>}
          {!loading && !error && visible.length === 0 && !canAddCustom && <div className="fl-prov-empty">{loaded ? "No matching providers." : "OpenRouter returned no providers."}</div>}
          {visible.map(row => {
            const checked = selected.some(p => p.toLowerCase() === row.tag.toLowerCase());
            return <button
              type="button"
              role="checkbox"
              aria-checked={checked}
              key={row.tag}
              className="fl-prov-opt"
              data-selected={checked || undefined}
              onClick={() => onToggle(row.tag)}
            >
              <span className="chk" aria-hidden="true"><Icon name="check" size={12} /></span>
              <span className="main">
                <span className="nm">{row.name}</span>
                {row.meta && <span className="meta">{row.meta}</span>}
              </span>
              {row.pill && <span className="tag">{row.pill}</span>}
            </button>;
          })}
          {canAddCustom && <button
            type="button"
            className="fl-prov-opt fl-prov-add"
            onClick={() => { onAdd(query); setFilter(""); }}
          >
            <span className="chk" aria-hidden="true">+</span>
            <span className="main"><span className="nm">Add "{query}"</span></span>
          </button>}
        </div>
        <div className="fl-prov-foot">
          <span className="fl-prov-note">{vendor !== null ? `${vendor} endpoints` : scoped ? "Model endpoints" : "All OpenRouter providers"}</span>
          <span className="fl-prov-acts">
            {selected.length > 0 && <Button small look="quiet" onClick={onClear}>Clear</Button>}
            <IconButton icon="sync" label="Refresh" busy={loading} small look="quiet" disabled={loading} onClick={() => void fetchList(true)} />
          </span>
        </div>
      </Dialog>
    </Popover>
  </DialogTrigger>;
}

function endpointPill(ep: OpenRouterEndpoint): string {
  const parts: string[] = [];
  if (ep.quantization) parts.push(ep.quantization);
  if (ep.prompt_price && ep.completion_price) {
    const p = perMillion(ep.prompt_price);
    const c = perMillion(ep.completion_price);
    if (p && c) parts.push(`$${p}/$${c}`);
  }
  return parts.join(" · ");
}

function perMillion(raw: string): string | null {
  const n = Number(raw);
  if (!Number.isFinite(n)) return null;
  return (n * 1_000_000).toFixed(4).replace(/\.?0+$/, "");
}

function VendorAdd({ onAdd }: { onAdd: (vendor: string) => void }) {
  const [value, setValue] = useState("");
  const submit = () => {
    const trimmed = value.trim();
    if (!trimmed) return;
    onAdd(trimmed);
    setValue("");
  };
  return <input
    className="fl-vadd"
    value={value}
    placeholder="+ vendor"
    aria-label="Add vendor allowed unknown quantization"
    {...NO_AUTO}
    onChange={e => setValue(e.currentTarget.value)}
    onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); submit(); } }}
  />;
}

function Chips<T>({ label, values, selected, onPick, className = "fl-seg" }: { label: string; values: readonly (readonly [string, T])[]; selected: (value: T) => boolean; onPick: (value: T) => void; className?: string }) { return <span className={className} role="group" aria-label={label}>{values.map(([text, value]) => <Button className="dchip" key={text} aria-pressed={selected(value)} onClick={() => onPick(value)}>{text}</Button>)}</span>; }
function Input({ value, placeholder, label, change, numeric = false }: { value: string; placeholder: string; label: string; numeric?: boolean; change: (value: string) => void }) { return <input className="hv-in" inputMode={numeric ? "numeric" : "text"} value={value} placeholder={placeholder} aria-label={label} {...NO_AUTO} onChange={e => change(e.currentTarget.value)} />; }
