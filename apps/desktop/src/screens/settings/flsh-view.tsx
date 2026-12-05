import { useEffect, useState } from "react";
import { useStore } from "zustand";
import { NEW_MODEL, QUANTIZATIONS, SORTS, UNKNOWN_VENDORS, addUnknownVendor, flshChanged, flshDraft, flshProblem, isOpenRouterVendorWildcard, toggleQuantization, toggleUnknownVendor, type FlshDraft, type ModelCompact, type ModelDraft, type RoutingAgent, type Sort } from "../../stores/settings/flsh-state.ts";
import type { FlshPanel } from "../../stores/settings/flsh.ts";
import { cap } from "../../ui/format.ts";
import { Button, NO_AUTO, SettingField, Switch } from "../../ui/kit.tsx";

const DEFAULT_TRIGGER = "Model's default trigger";
const MODEL_COMPACT: [string, ModelCompact][] = [["All models", "all"], ["On", "on"], ["Off", "off"]];
type QuantMode = "default" | "any" | "custom";
const QUANT_MODES: [string, QuantMode][] = [["All models", "default"], ["Any", "any"], ["Custom", "custom"]];

export function FlshView({ panel, agent }: { panel: FlshPanel; agent: RoutingAgent }) {
  const state = useStore(panel.state);
  useEffect(() => { void panel.load(); }, [panel]);
  if (state.saved === null) return <><h4>OpenRouter routing</h4><div className="hv-note">Loading flsh's settings…</div></>;
  const draft = state.draft ?? flshDraft(state.saved);
  const set = (change: Partial<FlshDraft>) => panel.change(change);
  const problem = flshProblem(draft);
  const changed = flshChanged(state.saved, draft);
  const sorts: [string, Sort | null][] = [["Default", null], ...SORTS.map((s): [string, Sort | null] => [cap(s), s])];
  const flsh = agent === "flsh";
  const models = (models: ModelDraft[]) => set({ models });
  const globalAllowsUnknown = draft.quantizations.length === 0 || draft.quantizations.includes("unknown");
  const showUnknownVendors = !globalAllowsUnknown || draft.unknown_vendors.length > 0;
  const vendorChips = [...UNKNOWN_VENDORS, ...draft.unknown_vendors.filter(v => !(UNKNOWN_VENDORS as readonly string[]).includes(v))];
  const summaryParts = [
    draft.models.length ? `${draft.models.length} model ${draft.models.length === 1 ? "override" : "overrides"}` : "",
    draft.unknown_vendors.length ? `${draft.unknown_vendors.length} vendor ${draft.unknown_vendors.length === 1 ? "rule" : "rules"} above` : "",
  ].filter(Boolean);
  return <>
    <h4>OpenRouter routing</h4><div className="hv-note">Applies to flsh and pi on every machine.</div>
    <SettingField label="Zero data retention" help="Only endpoints that keep no prompts."><Chips label="Zero data retention" values={[["Account setting", null], ["Require", true], ["Off", false]]} selected={v => draft.zdr === v} onPick={v => set({ zdr: v })} /></SettingField>
    <SettingField label="Allowed quantizations" help={draft.quantizations.length ? "Weight precisions providers may serve." : "None picked: any precision."}><Chips label="Allowed quantizations" className="fl-chips" values={QUANTIZATIONS.map(q => [q, q])} selected={v => draft.quantizations.includes(v)} onPick={v => set({ quantizations: toggleQuantization(draft.quantizations, v) })} /></SettingField>
    {showUnknownVendors && <SettingField label="Allow unknown for vendors" help={globalAllowsUnknown ? "Already allowed for all models above." : flsh ? "Closed-weight OpenRouter vendors that do not report quantization." : "Closed-weight OpenRouter vendors; expands to matching models in pi's models.json."}><span className="fl-vendors"><Chips label="Vendors allowed unknown quantization" className="fl-chips" values={vendorChips.map(v => [v, v])} selected={v => draft.unknown_vendors.includes(v)} onPick={v => set({ unknown_vendors: toggleUnknownVendor(draft.unknown_vendors, v) })} /><VendorAdd onAdd={v => set({ unknown_vendors: addUnknownVendor(draft.unknown_vendors, v) })} /></span></SettingField>}
    <SettingField label="Sort providers by" help="Default: OpenRouter balances price and uptime."><Chips label="Sort providers by" values={sorts} selected={v => draft.sort === v} onPick={v => set({ sort: v })} /></SettingField>
    <SettingField label="Allow fallbacks" help="Try other providers when the first ones fail."><Chips label="Allow fallbacks" values={[["On (OpenRouter default)", null], ["Off", false]]} selected={v => (draft.allow_fallbacks === true ? null : draft.allow_fallbacks) === v} onPick={v => set({ allow_fallbacks: v })} /></SettingField>
    {flsh && <SettingField label="Stream idle timeout (seconds)" help="How long flsh waits between OpenRouter updates. Leave blank to use the host setting, or 300 seconds on a new host."><Input numeric label="Stream idle timeout (seconds)" placeholder="300" value={draft.idle_seconds} change={v => set({ idle_seconds: v })} /></SettingField>}
    {flsh && <><h4>Auto-compact</h4><SettingField label="All models" help="Compact once the prompt passes this many tokens. flsh only."><span className="fl-row"><Switch on={draft.compact_on} label="Auto-compact for all models" flip={() => set({ compact_on: !draft.compact_on })} /><Input value={draft.compact_tokens} placeholder={draft.compact_on ? DEFAULT_TRIGGER : "Off: waits for the window to overflow"} label="Auto-compact threshold" change={v => set({ compact_tokens: v })} /></span></SettingField></>}
    <h4>Per model</h4><div className="hv-note">Overrides for one model, or an OpenRouter vendor (openrouter:vendor/*).</div>
    {draft.models.length > 0 && <div className="fl-list">{draft.models.map((m, i) => <ModelCard key={i} m={m} n={i + 1} flsh={flsh} change={value => models(draft.models.map((model, index) => index === i ? { ...model, ...value } : model))} remove={() => models(draft.models.filter((_, index) => index !== i))} />)}</div>}
    <div className="fl-foot"><span className="hv-note">{summaryParts.length ? summaryParts.join(" · ") : "No model has its own settings."}</span><Button small onClick={() => models([...draft.models, NEW_MODEL])}>Add model</Button></div>
    <div className="hv-acts"><Button look="primary" disabled={state.saving || !changed || !!problem} onClick={() => void panel.save()}>{state.saving ? "Saving…" : "Save"}</Button><Button look="quiet" hidden={!changed} onClick={panel.discard}>Discard</Button><span className="derr">{problem || state.error}</span></div>
  </>;
}

/// One model's overrides as a stacked card: model id on top, compact and
/// quantization rows underneath without squeezing controls onto wrapped lines.
function ModelCard({ m, n, flsh, change, remove }: { m: ModelDraft; n: number; flsh: boolean; change: (value: Partial<ModelDraft>) => void; remove: () => void }) {
  const [picking, setPicking] = useState(false);
  const trimmed = m.model.trim();
  const wildcard = isOpenRouterVendorWildcard(trimmed);
  const openRouter = !trimmed || /^openrouter:/i.test(trimmed) || m.quantizations !== null;
  const custom = picking || (m.quantizations !== null && m.quantizations.length > 0);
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
    const nextTrimmed = v.trim();
    const nextWildcard = isOpenRouterVendorWildcard(nextTrimmed);
    const nextOpenRouter = !nextTrimmed || /^openrouter:/i.test(nextTrimmed);
    const patch: Partial<ModelDraft> = { model: v };
    if (nextWildcard) { patch.compact = "all"; patch.tokens = ""; }
    if (!nextOpenRouter && m.quantizations !== null) { setPicking(false); patch.quantizations = null; }
    change(patch);
  };
  return <div className="fl-card">
    <div className="fl-card-head">
      <Input value={m.model} placeholder="openrouter:vendor/model or openrouter:vendor/*" label={`Model ${n}`} change={onModelChange} />
      <Button look="quiet" small aria-label={`Remove ${m.model || `model ${n}`}`} onClick={remove}>×</Button>
    </div>
    {flsh && !wildcard && <div className="fl-opt">
      <span className="fl-lbl">Auto-compact</span>
      <span className="fl-val">
        <Chips label={`Auto-compact for model ${n}`} className="fl-seg fl-nowrap" values={MODEL_COMPACT} selected={v => m.compact === v} onPick={v => change(v === "on" ? { compact: v } : { compact: v, tokens: "" })} />
        {m.compact === "on" && <Input value={m.tokens} placeholder="Default trigger" label={`Threshold for model ${n}`} change={v => change({ tokens: v })} />}
      </span>
    </div>}
    {!flsh && !openRouter && <div className="fl-opt"><span className="fl-lbl">Note</span><span className="hv-note">Not an OpenRouter model (kept for flsh).</span></div>}
    {openRouter && <div className="fl-opt">
      <span className="fl-lbl">Quantizations</span>
      <span className="fl-val">
        <Chips label={`Quantizations for model ${n}`} className="fl-seg fl-nowrap" values={QUANT_MODES} selected={v => quantMode === v} onPick={pickQuantMode} />
      </span>
      {custom && <div className="fl-opt-chips">
        <Chips label={`Allowed quantizations for model ${n}`} className="fl-chips fl-nowrap" values={QUANTIZATIONS.map(q => [q, q])} selected={v => m.quantizations?.includes(v) ?? false} onPick={v => { setPicking(true); change({ quantizations: toggleQuantization(m.quantizations ?? [], v) }); }} />
      </div>}
    </div>}
  </div>;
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
