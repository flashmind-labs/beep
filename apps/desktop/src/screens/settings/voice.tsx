// Settings, Voice: dictation, and the provider and voices of the live voice mode.
import { useEffect, useRef, useState } from "react";
import { Button as AriaButton } from "react-aria-components/Button";
import { Header } from "react-aria-components/Header";
import { Menu, MenuItem, MenuSection, MenuTrigger } from "react-aria-components/Menu";
import { Popover } from "react-aria-components/Popover";
import { Separator } from "react-aria-components/Separator";
import { useStore } from "zustand";
import { openScreen } from "../../parts/center/nav.ts";
import { Button, GitChip, Group, IconButton, Picker, Spinner, Switch } from "../../ui/kit.tsx";
import { Icon } from "../../ui/icons.tsx";
import { bytes, spoken } from "../../ui/format.ts";
import { APPLE } from "../../ui/platform.ts";
import { hostName } from "../../ui/tauri.ts";
import { useDialogRef } from "../../ui/parts.tsx";
import { SettingRow } from "./overview-view.tsx";
import { dictationSettings, ensureMicWatch } from "../../parts/session/dictation.tsx";
import {
  activeModel,
  DICTATION_MODELS,
  dictationLanguageNote,
  dictationLanguages,
  dictationNote,
  localModelStatus,
  PROVIDER_NAMES,
  providerOf,
  type DictationKeys,
  type LocalModels,
} from "../../stores/chat/dictation-state.ts";
import {
  createVoiceAgent, effectiveProvider, GEMINI_VOICES, loadElevenLabsVoices, loadGeminiModels, loadVoice, loadVoiceKeys, OPENAI_VOICES, saveVoice, VOICE_PROVIDERS,
  type ElevenLabsVoice, type VoiceModel, type VoiceSettings,
} from "../../stores/settings/voice-settings.ts";
import type { VoiceProvider } from "../../stores/voice/voice-state.ts";

const LOCAL_MODELS = DICTATION_MODELS.filter(model => model.provider === "local");
const CLOUD_MODELS = DICTATION_MODELS.filter(model => model.provider !== "local");

function downloadPct(downloadedBytes: number, totalBytes: number): number {
  return totalBytes > 0 ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100)) : 0;
}

function DictationModelPicker({ model, keys, localModels, disabled, onChange }: {
  model: string | null;
  keys: DictationKeys;
  localModels: LocalModels;
  disabled: boolean;
  onChange(next: string | null): void;
}) {
  const dialog = useDialogRef<HTMLDivElement>();
  const ready = activeModel(null, keys, localModels);
  const picked = model === null ? null : DICTATION_MODELS.find(item => item.id === model) ?? null;
  const pickedProvider = model === null ? null : providerOf(model);
  const badge = model === null ? "Auto" : pickedProvider ? PROVIDER_NAMES[pickedProvider] : "Model";
  const label = model === null ? (ready?.name ?? "Automatic") : (picked?.name ?? model);
  const currentKey = model ?? "auto";

  return <MenuTrigger>
    <AriaButton id="dictationModel" className="dict-trigger" isDisabled={disabled} aria-label={spoken("Dictation model", badge, label)}>
      <span className={pickedProvider === "local" ? "src local" : "src"}>{badge}</span>
      <span>{label}</span>
      <Icon name="caretDown" size={12} />
    </AriaButton>
    <Popover ref={dialog} className="dict-popover" placement="bottom start" offset={6}>
      <Menu className="dict-menu" aria-label="Dictation model" selectionMode="single" disallowEmptySelection selectedKeys={[currentKey]}
        onAction={key => onChange(key === "auto" ? null : String(key))}>
        <MenuItem id="auto" className="dict-opt" textValue="Automatic First ready live model">
          <span className="chk" aria-hidden="true"><Icon name="check" size={12} /></span>
          <span className="main"><span className="nm">Automatic</span><span className="meta">First ready live model</span></span>
          <span className="tag dim">Auto</span>
        </MenuItem>
        <Separator className="dict-sep" />
        <MenuSection className="dict-sec">
          <Header className="dict-sec-hd">On {hostName()}</Header>
          {LOCAL_MODELS.map(item => {
            const status = localModelStatus(item.id, localModels);
            const total = status?.bytes ?? item.bytes ?? 0;
            const pct = status ? downloadPct(status.downloadedBytes, total) : 0;
            return <MenuItem id={item.id} key={item.id} className="dict-opt" textValue={`${item.name} ${item.meta}`}>
              <span className="chk" aria-hidden="true"><Icon name="check" size={12} /></span>
              <span className="main"><span className="nm">{item.name}</span><span className="meta">{item.meta}</span></span>
              {status?.installed
                ? <span className="tag ready">On device</span>
                : status?.downloading
                  ? <span className="tag">{pct}%</span>
                  : <span className="tag">{bytes(total)}</span>}
            </MenuItem>;
          })}
        </MenuSection>
        <Separator className="dict-sep" />
        <MenuSection className="dict-sec">
          <Header className="dict-sec-hd">Cloud live API</Header>
          {CLOUD_MODELS.map(item => {
            const key = item.provider === "local" ? undefined : keys[item.provider];
            return <MenuItem id={item.id} key={item.id} className="dict-opt" textValue={`${item.name} ${item.meta}`}>
              <span className="chk" aria-hidden="true"><Icon name="check" size={12} /></span>
              <span className="main"><span className="nm">{item.name}</span><span className="meta">{item.meta}</span></span>
              {key !== undefined
                ? <span className="tag">{key ? `…${key}` : "Saved"}</span>
                : <span className="tag dim">No key</span>}
            </MenuItem>;
          })}
        </MenuSection>
      </Menu>
    </Popover>
  </MenuTrigger>;
}

/// Voice dictation for every desktop: the switch, the live model menu, and local download or cloud API key status.
function DictationPreference({ credentials }: { credentials(): void }) {
  const state = useStore(dictationSettings.state);
  useEffect(() => {
    ensureMicWatch();
    void dictationSettings.load();
  }, []);
  const saved = state.saved;
  const title = "Voice dictation";
  if (saved === null) return <SettingRow id="dictationSetting" title={title} note={state.error ? "" : "Loading dictation setting..."} extra={state.error && <span className="derr" role="alert">{state.error} <Button look="quiet" onClick={() => void dictationSettings.load()}>Retry</Button></span>}><Switch label={title} on={false} disabled flip={() => {}} /></SettingRow>;

  const pickedProvider = saved.model === null ? null : providerOf(saved.model);
  const ready = activeModel(saved.model, state.keys, state.localModels);
  const renderActions = () => {
    if (saved.model !== null && pickedProvider === "local") {
      const modelId = saved.model;
      const status = localModelStatus(modelId, state.localModels);
      const total = status?.bytes ?? 0;
      if (status?.downloading) {
        const pct = downloadPct(status.downloadedBytes, total);
        return <>
          <span className="fs-pct" aria-label={`Download progress ${pct}%`}><span className="fs-bar"><i style={{ width: `${pct}%` }} /></span>{pct}%</span>
          <Button look="quiet" small onClick={() => void dictationSettings.cancelDownload(modelId)}>Cancel</Button>
        </>;
      }
      if (status?.installed) return <GitChip kind="ready">On device · {bytes(total)}</GitChip>;
      return <Button look="primary" small onClick={() => void dictationSettings.downloadModel(modelId)}>Download ({bytes(total)})</Button>;
    }

    if (saved.model === null && ready?.provider === "local") {
      const status = localModelStatus(ready.id, state.localModels);
      return <GitChip kind="ready">On device · {bytes(status?.bytes ?? ready.bytes ?? 0)}</GitChip>;
    }

    const cloud = pickedProvider && pickedProvider !== "local"
      ? pickedProvider
      : ready && ready.provider !== "local"
        ? ready.provider
        : null;
    const key = cloud ? state.keys[cloud] : undefined;
    return <>
      {cloud && key !== undefined ? <GitChip>{PROVIDER_NAMES[cloud]} key{key ? ` …${key}` : ""}</GitChip> : null}
      <Button look={cloud && key !== undefined ? "quiet" : "secondary"} small onClick={credentials}>{cloud && key !== undefined ? "Credentials…" : "Add API key…"}</Button>
    </>;
  };

  const holdKey = APPLE ? "Option" : "Alt";
  const shortcutTitle = `Hold ${holdKey} to dictate`;
  const shortcutNote = saved.shortcut
    ? `Hold ${holdKey} in a composer to dictate while held, or click the mic button`
    : "Only the mic button in composers starts dictation";
  const langSupport = dictationLanguages(saved.model, state.keys, state.localModels);
  const langSupported = saved.language === null || langSupport.options.some(option => option.code === saved.language);
  const langOptions = langSupport.fixed
    ? [{ id: langSupport.fixed.code, label: langSupport.fixed.name, tag: langSupport.fixed.code }]
    : [
        { id: "auto", label: "Automatic", tag: "Auto" },
        ...langSupport.options.map(option => ({ id: option.code, label: option.name, tag: option.code })),
      ];
  const langValue = langSupport.fixed
    ? langSupport.fixed.code
    : saved.language !== null && langSupported
      ? saved.language
      : "auto";
  const controls = saved.enabled && <span className="dict-sub">
    <DictationModelPicker model={saved.model} keys={state.keys} localModels={state.localModels} disabled={state.busy} onChange={next => dictationSettings.setModel(next)} />
    {renderActions()}
  </span>;
  return <>
    <SettingRow id="dictationSetting" title={title} note={dictationNote(saved, state.keys, state.localModels, state.micStatus, hostName())} extra={<>{controls}{state.error && <span className="derr" role="alert">{state.error}</span>}</>}><Switch label={title} on={saved.enabled} disabled={state.busy} flip={() => dictationSettings.setEnabled(!saved.enabled)} /></SettingRow>
    {saved.enabled && <SettingRow id="dictationLanguageSetting" title="Language" note={dictationLanguageNote(saved.language, langSupport)}>
      <Picker label="Dictation language" field placement="bottom end" disabled={state.busy || langSupport.fixed !== null} value={langValue} options={langOptions}
        onChange={id => dictationSettings.setLanguage(id === "auto" ? null : id)} />
    </SettingRow>}
    {saved.enabled && <SettingRow id="dictationShortcutSetting" title={shortcutTitle} note={shortcutNote}><Switch id="dictationShortcut" label={shortcutTitle} on={saved.shortcut} disabled={state.busy} flip={() => dictationSettings.setShortcut(!saved.shortcut)} /></SettingRow>}
  </>;
}

const voiceMode = <>Voice mode <span className="dtag">Beta</span></>;

const named = (names: readonly string[]) => names.map(name => ({ id: name, label: name }));

export function VoiceView({ phone, credentials }: { phone: boolean; credentials(): void }) {
  const [settings, setSettings] = useState<VoiceSettings | null>(null);
  const [keys, setKeys] = useState<ReadonlySet<VoiceProvider> | null>(null);
  const [models, setModels] = useState<VoiceModel[]>([]);
  const [voices, setVoices] = useState<ElevenLabsVoice[]>([]);
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState("");
  const preview = useRef<HTMLAudioElement | null>(null);
  const [playing, setPlaying] = useState(false);
  const saves = useRef<Promise<void>>(Promise.resolve());

  const alive = useRef(true);
  const fail = (e: unknown) => { if (alive.current) setError(String(e)); };

  useEffect(() => {
    alive.current = true;
    loadVoice().then(setSettings, fail);
    loadVoiceKeys().then(setKeys, fail);
    return () => { alive.current = false; preview.current?.pause(); preview.current = null; };
  }, []);

  const active = settings && keys ? effectiveProvider(settings, keys) : null;
  const keyed = active !== null && keys?.has(active) === true;

  useEffect(() => {
    if (!keyed) return;
    let cancelled = false;
    if (active === "gemini") loadGeminiModels().then(list => { if (!cancelled) setModels(list); }, e => { if (!cancelled) fail(e); });
    if (active === "elevenlabs") loadElevenLabsVoices().then(list => { if (!cancelled) setVoices(list); }, e => { if (!cancelled) fail(e); });
    return () => { cancelled = true; };
  }, [active, keyed]);

  if (!settings || !keys) return <>
    {!phone && <Group title="Dictation"><DictationPreference credentials={credentials} /></Group>}
    <Group title={voiceMode}><SettingRow title="Voice" note={error || "Loading voice settings..."}><span /></SettingRow></Group>
  </>;

  const change = (next: VoiceSettings) => {
    setSettings(next); setError("");
    // One save at a time, in order, so a slow earlier save cannot land last.
    saves.current = saves.current.then(() => saveVoice(next)).catch(fail);
  };
  const stopPreview = () => { preview.current?.pause(); preview.current = null; setPlaying(false); };
  const play = (url: string) => {
    stopPreview();
    const audio = new Audio(url);
    audio.onended = () => { if (preview.current === audio) stopPreview(); };
    preview.current = audio;
    setPlaying(true);
    audio.play().catch(e => { if (!alive.current) return; stopPreview(); fail(e); });
  };
  const create = async () => {
    setCreating(true); setError("");
    try {
      const id = await createVoiceAgent();
      if (!alive.current) return;
      // The app saved the id itself; keep it here so the next save does not wipe it, then read the rest back.
      setSettings(current => (current ? { ...current, elevenlabs_agent: id } : current));
      const saved = await loadVoice().catch(() => null);
      if (saved && alive.current) setSettings({ ...saved, elevenlabs_agent: saved.elevenlabs_agent ?? id });
    } catch (e) { fail(e); }
    if (alive.current) setCreating(false);
  };

  const label = (id: VoiceProvider) => VOICE_PROVIDERS.find(p => p.id === id)?.name ?? id;
  const failure = error ? <span className="derr" role="alert">{error}</span> : null;
  const voice = voices.find(v => v.id === settings.elevenlabs_voice) ?? null;

  return <>
    {!phone && <Group title="Dictation"><DictationPreference credentials={credentials} /></Group>}
    <Group title={voiceMode}>
    <SettingRow title="Provider" note="Who speaks and listens in voice mode" extra={failure}>
      <Picker disabled={creating} label="Provider" value={settings.provider} placeholder={active ? `${label(active)} (first with a key)` : "None"} field
        options={VOICE_PROVIDERS.map(p => ({ id: p.id, label: p.name, tag: keys.has(p.id) ? undefined : "No key" }))}
        onChange={id => change({ ...settings, provider: VOICE_PROVIDERS.find(p => p.id === id)?.id ?? null })} />
    </SettingRow>
    {active && !keyed && <SettingRow title={`No key for ${label(active)}`} note="Voice mode needs an API key for this provider">
      <Button onClick={() => openScreen({ screen: "settings", section: "creds" })}>Open Keys</Button>
    </SettingRow>}
    {active === "openai" && keyed && <SettingRow title="OpenAI voice" note="The voice that answers">
      <Picker disabled={creating} label="OpenAI voice" field value={settings.openai_voice} placeholder="Default" options={named(OPENAI_VOICES)} onChange={id => change({ ...settings, openai_voice: id })} />
    </SettingRow>}
    {active === "gemini" && keyed && <>
      <SettingRow title="Gemini model" note="A model that speaks live">
        <Picker disabled={creating} label="Gemini model" field value={settings.gemini_model} placeholder="Default" options={models.map(m => ({ id: m.id, label: m.name }))} onChange={id => change({ ...settings, gemini_model: id })} />
      </SettingRow>
      <SettingRow title="Gemini voice" note="The voice that answers">
        <Picker disabled={creating} label="Gemini voice" field value={settings.gemini_voice} placeholder="Default" options={named(GEMINI_VOICES)} onChange={id => change({ ...settings, gemini_voice: id })} />
      </SettingRow>
    </>}
    {active === "elevenlabs" && keyed && <>
      <SettingRow title="ElevenLabs voice" note="The voice that answers">
        <Picker disabled={creating} label="ElevenLabs voice" field value={settings.elevenlabs_voice} placeholder="Default" options={voices.map(v => ({ id: v.id, label: v.name }))} onChange={id => { stopPreview(); change({ ...settings, elevenlabs_voice: id }); }} />
        {voice?.previewUrl && <IconButton icon={playing ? "stop" : "play"} label={playing ? "Stop preview" : "Play preview"} small look="quiet" onClick={() => (playing ? stopPreview() : play(voice.previewUrl ?? ""))} />}
      </SettingRow>
      <SettingRow title="Agent" note={settings.elevenlabs_agent ? "Beep voice" : 'Creates a "Beep voice" agent in your ElevenLabs account.'}>
        {creating ? <Spinner label="Creating agent" />
          : settings.elevenlabs_agent ? <span className="dmono" title={settings.elevenlabs_agent}>{settings.elevenlabs_agent}</span>
          : <Button onClick={() => void create()}>Create agent</Button>}
      </SettingRow>
    </>}
    </Group>
  </>;
}
