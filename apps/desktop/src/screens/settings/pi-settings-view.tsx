import { useEffect } from "react";
import { useStore } from "zustand";
import type { PiPanel } from "../../stores/settings/pi-settings.ts";
import { THEMES, THINKING_LEVELS, isPlain, modelsOf, piChanges, piDraft, piProblem, providersOf, type PiDraft } from "../../stores/settings/pi-settings-state.ts";
import type { ModelInfo } from "../../stores/agents/agentmodels.ts";
import { subscribeEach, topic } from "../../ui/mesh-events.ts";
import { Button, Chip, NO_AUTO, Picker, SettingField, Switch } from "../../ui/kit.tsx";

const HELP = "pi's own default, used in a terminal and when Beep names no model.";

/// pi's own settings, the same on every machine: what pi starts with in a terminal.
export function PiSettingsView({ panel, catalogModels = [] }: { panel: PiPanel; catalogModels?: readonly ModelInfo[] }) {
  const state = useStore(panel.state);
  useEffect(() => {
    void panel.load();
    // A node pushes a change when pi's file was edited on it.
    return subscribeEach([topic("accounts")], () => void panel.load());
  }, [panel]);
  if (state.saved === null) return <div className="hv-note">Loading pi's settings…</div>;
  const draft = { ...piDraft(state.saved), ...state.edits };
  const set = (change: Partial<PiDraft>) => panel.change(change);
  const problem = piProblem(draft);
  const changed = state.edits !== null && piChanges(state.saved, state.edits).length > 0;
  const providers = providersOf(catalogModels);
  const named = [...new Set([draft.provider, ...providers].filter(Boolean))];
  return <>
    <h4>pi defaults</h4>
    <SettingField label="Provider" help={HELP}><Picker field label="pi provider" value={draft.provider} placeholder="pi default" options={[{ id: "", label: "pi default" }, ...named.map(id => ({ id, label: id }))]} onChange={provider => set({ provider, model: provider === draft.provider ? draft.model : "" })} /></SettingField>
    <SettingField label="Model" help="The model's name under its provider.">
      <span className="fl-row"><input className="hv-in" aria-label="pi model" list="pi-default-models" placeholder="pi default" {...NO_AUTO} value={draft.model} onChange={event => set({ model: event.currentTarget.value })} /></span>
      <datalist id="pi-default-models">{modelsOf(catalogModels, draft.provider).map(model => <option key={model} value={model} />)}</datalist>
    </SettingField>
    <SettingField label="Thinking level" help={HELP}><Picker field label="pi thinking level" value={draft.thinking} placeholder="pi default" options={[{ id: "", label: "pi default" }, ...THINKING_LEVELS.map(id => ({ id: id as string, label: id }))]} onChange={thinking => set({ thinking })} /></SettingField>
    <SettingField label="Tools" help="Names pi starts with, separated by spaces. +name adds one, -name removes one."><input className="hv-in" aria-label="pi tools" placeholder="pi default" {...NO_AUTO} value={draft.tools} onChange={event => set({ tools: event.currentTarget.value })} /></SettingField>
    <SettingField label="Theme" help="The name of a built-in or custom theme.">
      <input className="hv-in" aria-label="pi theme" list="pi-themes" placeholder="pi default" {...NO_AUTO} value={draft.theme} onChange={event => set({ theme: event.currentTarget.value })} />
      <datalist id="pi-themes">{THEMES.map(theme => <option key={theme} value={theme} />)}</datalist>
    </SettingField>
    <SettingField label="Hide thinking" help="Collapse the thinking blocks pi prints."><Switch label="Hide thinking blocks in pi" on={draft.hide} flip={() => set({ hide: !draft.hide })} /></SettingField>
    <h4>Packages</h4>
    <div className="hv-note">pi installs a missing package itself the next time it starts.</div>
    {draft.packages.length > 0 && <div className="fl-list">{draft.packages.map(item => <div className="fl-card" key={item.source}>
      <div className="fl-card-head"><span className="hv-name"><b>{item.source}</b></span>{!isPlain(item) && <Chip kind="" text="filtered" title="Resource filters set in pi's file are kept; edit them there." />}
        <Button look="quiet" small aria-label={`Remove ${item.source}`} onClick={() => set({ packages: draft.packages.filter(other => other !== item) })}>×</Button></div>
    </div>)}</div>}
    <SettingField label="Add package" help="An npm: or git: source, such as npm:pi-extension."><input className="hv-in" aria-label="Add pi package" placeholder="npm:name" {...NO_AUTO} value={draft.added} onChange={event => set({ added: event.currentTarget.value })} /></SettingField>
    <div className="hv-acts"><Button look="primary" disabled={state.saving || !changed || !!problem} onClick={() => void panel.save()}>{state.saving ? "Saving…" : "Save"}</Button><Button look="quiet" hidden={!changed} onClick={panel.discard}>Discard</Button><span className="derr">{problem || state.error}</span></div>
  </>;
}
