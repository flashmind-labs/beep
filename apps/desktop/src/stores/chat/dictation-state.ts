// Voice dictation in the prompt composers: the shared setting, the live models
// it can use (on-device GGUF models or cloud realtime streams), how a
// transcript lands in the field.
import { createStore } from "zustand/vanilla";
import { bytes, reason } from "../../ui/format.ts";

/// `settings/dictation` (DictationSettings): `model` null picks the first ready live model;
/// `language` null detects automatically, or pins one ISO 639 code (e.g. `"en"`).
export interface DictationSettings { enabled: boolean; model: string | null; shortcut: boolean; language: string | null }

export interface DictationLanguage { code: string; name: string }

export interface DictationLanguageSupport {
  /// Non-null when the model only transcribes a single fixed language.
  fixed: DictationLanguage | null;
  options: readonly DictationLanguage[];
  modelName: string | null;
}

const LANGUAGE_NAMES: Record<string, string> = {
  af: "Afrikaans",
  am: "Amharic",
  ar: "Arabic",
  as: "Assamese",
  ast: "Asturian",
  az: "Azerbaijani",
  ba: "Bashkir",
  be: "Belarusian",
  bg: "Bulgarian",
  bn: "Bengali",
  bo: "Tibetan",
  bs: "Bosnian",
  ca: "Catalan",
  ceb: "Cebuano",
  ckb: "Sorani Kurdish",
  cs: "Czech",
  cy: "Welsh",
  da: "Danish",
  de: "German",
  el: "Greek",
  en: "English",
  es: "Spanish",
  et: "Estonian",
  eu: "Basque",
  fa: "Persian",
  ff: "Fula",
  fi: "Finnish",
  fil: "Filipino",
  fr: "French",
  ga: "Irish",
  gl: "Galician",
  gu: "Gujarati",
  ha: "Hausa",
  he: "Hebrew",
  hi: "Hindi",
  hr: "Croatian",
  hu: "Hungarian",
  hy: "Armenian",
  id: "Indonesian",
  is: "Icelandic",
  it: "Italian",
  ja: "Japanese",
  jv: "Javanese",
  ka: "Georgian",
  kk: "Kazakh",
  km: "Khmer",
  kn: "Kannada",
  ko: "Korean",
  ky: "Kyrgyz",
  lb: "Luxembourgish",
  lg: "Luganda",
  ln: "Lingala",
  lo: "Lao",
  lt: "Lithuanian",
  lv: "Latvian",
  mg: "Malagasy",
  mi: "Maori",
  mk: "Macedonian",
  ml: "Malayalam",
  mn: "Mongolian",
  mr: "Marathi",
  ms: "Malay",
  mt: "Maltese",
  my: "Burmese",
  ne: "Nepali",
  nl: "Dutch",
  no: "Norwegian",
  oc: "Occitan",
  or: "Odia",
  pa: "Punjabi",
  pl: "Polish",
  ps: "Pashto",
  pt: "Portuguese",
  ro: "Romanian",
  ru: "Russian",
  rw: "Kinyarwanda",
  sd: "Sindhi",
  si: "Sinhala",
  sk: "Slovak",
  sl: "Slovenian",
  sn: "Shona",
  so: "Somali",
  sr: "Serbian",
  su: "Sundanese",
  sv: "Swedish",
  sw: "Swahili",
  ta: "Tamil",
  te: "Telugu",
  tg: "Tajik",
  th: "Thai",
  ti: "Tigrinya",
  tn: "Tswana",
  tr: "Turkish",
  tt: "Tatar",
  ug: "Uyghur",
  uk: "Ukrainian",
  ur: "Urdu",
  uz: "Uzbek",
  vi: "Vietnamese",
  wo: "Wolof",
  yo: "Yoruba",
  yue: "Cantonese",
  zh: "Chinese",
  zu: "Zulu",
};

function languagesFor(codes: readonly string[]): readonly DictationLanguage[] {
  return codes
    .map(code => ({ code, name: LANGUAGE_NAMES[code] ?? code }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

const ENGLISH_ONLY: DictationLanguage = { code: "en", name: "English" };

/// Base languages advertised in `nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf` (`general.languages`).
const NEMOTRON_LANGUAGES = languagesFor([
  "ar", "bg", "cs", "da", "de", "en", "es", "et", "fi", "fr", "hi", "hr", "hu", "it",
  "ja", "ko", "nl", "no", "pl", "pt", "ro", "ru", "sk", "sv", "tr", "uk", "vi", "zh",
]);

/// ISO 639-1 languages supported by Mistral Voxtral Mini Transcribe Realtime.
const MISTRAL_LANGUAGES = languagesFor([
  "af", "ar", "bg", "bn", "ca", "cs", "da", "de", "el", "en", "es", "et", "fa", "fi",
  "fr", "gu", "he", "hi", "hr", "hu", "id", "it", "ja", "kn", "ko", "lt", "lv", "ml",
  "mr", "ms", "nl", "no", "pa", "pl", "pt", "ro", "ru", "sk", "sl", "sr", "sv", "sw",
  "ta", "te", "th", "tr", "uk", "ur", "vi", "zh",
]);

/// ISO 639-1 and ISO 639-3 languages supported by ElevenLabs Scribe realtime models.
const ELEVENLABS_LANGUAGES = languagesFor(Object.keys(LANGUAGE_NAMES));

export function languageName(code: string): string {
  const normalized = code.trim().toLowerCase();
  const base = normalized.split("-", 1)[0] ?? normalized;
  return LANGUAGE_NAMES[base === "nb" || base === "nn" ? "no" : base] ?? code;
}

type CloudDictationProvider = "elevenlabs" | "mistral";
export type DictationProvider = "local" | CloudDictationProvider;

export interface DictationModel {
  id: string;
  provider: DictationProvider;
  name: string;
  meta: string;
  label: string;
  bytes?: number;
  langNote?: string;
}

export const DICTATION_MODELS: readonly DictationModel[] = [
  { id: "local:parakeet-unified", provider: "local", name: "Parakeet Unified", meta: "English", label: "Local · Parakeet Unified", bytes: 731_357_568, langNote: "in English" },
  { id: "local:nemotron-3.5-asr", provider: "local", name: "Nemotron 3.5", meta: "27 languages", label: "Local · Nemotron 3.5", bytes: 751_094_240, langNote: "in 27 languages" },
  { id: "elevenlabs:scribe_v3_live", provider: "elevenlabs", name: "Scribe v3 Live", meta: "ElevenLabs", label: "ElevenLabs · Scribe v3 Live" },
  { id: "elevenlabs:scribe_v2_realtime", provider: "elevenlabs", name: "Scribe v2 Realtime", meta: "ElevenLabs", label: "ElevenLabs · Scribe v2 Realtime" },
  { id: "mistral:voxtral-mini-transcribe-realtime-3-0", provider: "mistral", name: "Voxtral Mini", meta: "Mistral", label: "Mistral · Voxtral Mini Realtime" },
];

const DEFAULT_CLOUD_MODELS: readonly DictationModel[] = [
  DICTATION_MODELS[2]!,
  DICTATION_MODELS[4]!,
];

export const PROVIDER_NAMES: Record<DictationProvider, string> = {
  local: "Local",
  elevenlabs: "ElevenLabs",
  mistral: "Mistral",
};

/// The provider a live model id names; a bare id is ElevenLabs's, as the app reads it.
export function providerOf(model: string): DictationProvider | null {
  const [prefix, rest] = model.includes(":") ? model.split(":", 2) : ["elevenlabs", model];
  if (!rest) return null;
  if (prefix === "local") return DICTATION_MODELS.some(item => item.id === `local:${rest}`) ? "local" : null;
  return prefix === "elevenlabs" || prefix === "mistral" ? prefix : null;
}

/// The saved cloud API keys' last four characters, by provider.
export type DictationKeys = Partial<Record<CloudDictationProvider, string>>;

export interface LocalModelState {
  bytes: number;
  installed: boolean;
  downloading: boolean;
  downloadedBytes: number;
}

export type LocalModels = Record<string, LocalModelState>;

export function localModelStatus(id: string, localModels: LocalModels): LocalModelState | null {
  const entry = DICTATION_MODELS.find(model => model.id === id && model.provider === "local");
  if (!entry) return null;
  const current = localModels[id];
  return current ?? { bytes: entry.bytes ?? 0, installed: false, downloading: false, downloadedBytes: 0 };
}

/// The live model a dictation would use right now, or null when nothing is downloaded or keyed yet.
export function activeModel(model: string | null, keys: DictationKeys, localModels: LocalModels = {}): DictationModel | null {
  if (model !== null) {
    const provider = providerOf(model);
    if (!provider) return null;
    if (provider === "local") {
      const entry = DICTATION_MODELS.find(item => item.id === model) ?? null;
      return entry && localModelStatus(model, localModels)?.installed ? entry : null;
    }
    if (keys[provider] === undefined) return null;
    return DICTATION_MODELS.find(item => item.id === model) ?? {
      id: model,
      provider,
      name: model.includes(":") ? model.split(":", 2)[1]! : model,
      meta: PROVIDER_NAMES[provider],
      label: `${PROVIDER_NAMES[provider]} · ${model}`,
    };
  }

  for (const item of DICTATION_MODELS) {
    if (item.provider === "local" && localModelStatus(item.id, localModels)?.installed) return item;
  }

  for (const item of DEFAULT_CLOUD_MODELS) {
    if (item.provider !== "local" && keys[item.provider] !== undefined) return item;
  }

  return null;
}

/// The provider a dictation would use now, or null when nothing fits.
export function activeProvider(model: string | null, keys: DictationKeys, localModels: LocalModels = {}): DictationProvider | null {
  return activeModel(model, keys, localModels)?.provider ?? null;
}

/// The model whose language options should be shown in settings: the explicitly picked model
/// (even before download or API key setup), else the model Automatic would use right now.
function languageModel(model: string | null, keys: DictationKeys, localModels: LocalModels): DictationModel | null {
  if (model !== null) {
    const known = DICTATION_MODELS.find(item => item.id === model);
    if (known) return known;
    const provider = providerOf(model);
    if (!provider) return null;
    return {
      id: model,
      provider,
      name: model.includes(":") ? model.split(":", 2)[1]! : model,
      meta: PROVIDER_NAMES[provider],
      label: `${PROVIDER_NAMES[provider]} · ${model}`,
    };
  }
  return activeModel(null, keys, localModels);
}

/// Languages the selected or active dictation model supports.
export function dictationLanguages(model: string | null, keys: DictationKeys, localModels: LocalModels = {}): DictationLanguageSupport {
  const target = languageModel(model, keys, localModels);
  if (target?.id === "local:parakeet-unified") {
    return { fixed: ENGLISH_ONLY, options: [ENGLISH_ONLY], modelName: target.name };
  }
  if (target?.id === "local:nemotron-3.5-asr") {
    return { fixed: null, options: NEMOTRON_LANGUAGES, modelName: target.name };
  }
  if (target?.provider === "mistral") {
    return { fixed: null, options: MISTRAL_LANGUAGES, modelName: target.name };
  }
  return { fixed: null, options: ELEVENLABS_LANGUAGES, modelName: target?.name ?? null };
}

/// Subtitle for the dictation language row in Voice settings.
export function dictationLanguageNote(language: string | null, support: DictationLanguageSupport): string {
  if (support.fixed) return `${support.modelName ?? "This model"} supports ${support.fixed.name} only`;
  if (language === null) return "Pin one language or detect automatically";
  if (support.options.some(option => option.code === language)) return "Only uses this language during dictation";
  return `${languageName(language)} is not supported by ${support.modelName ?? "this model"} · detecting automatically`;
}

/// Live availability of the desktop's default audio input device.
export type MicStatus =
  | { kind: "available" }
  | { kind: "no_device" }
  | { kind: "lid_closed"; hasExternal: boolean };

export const MIC_AVAILABLE: MicStatus = { kind: "available" };

function sameMicStatus(a: MicStatus, b: MicStatus): boolean {
  if (a.kind !== b.kind) return false;
  return a.kind !== "lid_closed" || b.kind !== "lid_closed" || a.hasExternal === b.hasExternal;
}

export function parseMicStatus(value: unknown): MicStatus {
  if (typeof value !== "object" || value === null || !("kind" in value)) return MIC_AVAILABLE;

  switch (value.kind) {
    case "no_device":
      return { kind: "no_device" };
    case "lid_closed":
      return { kind: "lid_closed", hasExternal: "has_external" in value && value.has_external === true };
    default:
      return MIC_AVAILABLE;
  }
}

/// Accessible label and tooltip for the mic button when no usable microphone is ready.
export function micButtonNote(status: MicStatus): string | null {
  switch (status.kind) {
    case "available":
      return null;
    case "no_device":
      return "No microphone available";
    case "lid_closed":
      return status.hasExternal
        ? "Built-in microphone off while lid is closed · choose another input in Sound settings"
        : "No microphone available (lid closed)";
  }
}

function micSettingsNote(status: MicStatus): string | null {
  switch (status.kind) {
    case "available":
      return null;
    case "no_device":
      return "No microphone available · connect a microphone to start dictating";
    case "lid_closed":
      return status.hasExternal
        ? "Built-in microphone is off while the lid is closed · choose another input in Sound settings"
        : "No microphone available while the lid is closed · open the lid or connect a microphone";
  }
}

/// Classifies a `getUserMedia` rejection into a user-facing composer error and optional status update.
export function classifyMicError(error: unknown): { message: string; status: MicStatus | null } {
  const name = typeof error === "object" && error !== null && "name" in error && typeof error.name === "string"
    ? error.name
    : error instanceof Error ? error.name : "";
  if (name === "NotFoundError" || name === "DevicesNotFoundError" || name === "OverconstrainedError") {
    return { message: "No microphone available.", status: { kind: "no_device" } };
  }
  if (name === "NotReadableError" || name === "TrackStartError" || name === "AbortError") {
    return { message: "Microphone unavailable.", status: null };
  }
  if (name === "NotAllowedError" || name === "PermissionDeniedError" || name === "SecurityError") {
    return { message: "Microphone blocked.", status: null };
  }
  const text = reason(error);
  if (/no microphone|lid closed|unavailable/i.test(text)) {
    return { message: text, status: null };
  }
  return { message: "Microphone blocked.", status: null };
}

/// The line under the setting.
export function dictationNote(
  settings: DictationSettings,
  keys: DictationKeys,
  localModels: LocalModels = {},
  micStatus: MicStatus = MIC_AVAILABLE,
  /// Where on-device models run, as `hostName` says it.
  host = "this computer",
): string {
  if (!settings.enabled) return `Dictate prompts live on ${host} or with ElevenLabs or Mistral`;
  const unavailable = micSettingsNote(micStatus);
  const how = settings.shortcut ? "mic button or hold Option in composers" : "mic button in composers";

  if (settings.model !== null) {
    const provider = providerOf(settings.model);
    if (provider === "local") {
      const entry = DICTATION_MODELS.find(item => item.id === settings.model);
      const status = localModelStatus(settings.model, localModels);
      const total = status?.bytes ?? entry?.bytes ?? 0;
      if (entry && status?.downloading) return `Downloading ${entry.name} · ${bytes(status.downloadedBytes)} of ${bytes(total)}`;
      if (status?.installed) return unavailable ?? `Ready on ${host} · ${how}`;
      const lang = entry?.langNote ? ` ${entry.langNote}` : "";
      return `Download once (${bytes(total)}) to dictate live${lang} on ${host}`;
    }
    if (provider === "elevenlabs" || provider === "mistral") {
      if (keys[provider] !== undefined) return unavailable ?? `Live via ${PROVIDER_NAMES[provider]} · ${how}`;
      return `Add your ${PROVIDER_NAMES[provider]} API key in Credentials to start dictating`;
    }
    return "Pick a live dictation model";
  }

  const ready = activeModel(null, keys, localModels);
  if (ready?.provider === "local") return unavailable ?? `Ready on ${host} · ${how}`;
  if (ready) return unavailable ?? `Live via ${PROVIDER_NAMES[ready.provider]} · ${how}`;
  return "Download a local model or add an ElevenLabs or Mistral API key in Credentials to start dictating";
}

export function parseSettings(value: unknown): DictationSettings {
  if (typeof value !== "object" || value === null || !("enabled" in value) || typeof value.enabled !== "boolean") {
    throw new Error("The app sent unreadable dictation settings.");
  }
  const raw = "model" in value && typeof value.model === "string" ? value.model.trim() : "";
  const model = !raw || raw.startsWith("openrouter:") ? null : raw;
  const shortcut = !("shortcut" in value) || typeof value.shortcut !== "boolean" ? true : value.shortcut;
  const rawLang = "language" in value && typeof value.language === "string" ? value.language.trim().toLowerCase() : "";
  const language = rawLang || null;
  return { enabled: value.enabled, model, shortcut, language };
}

/// The live dictation keys among `list_credentials`' rows.
export function keysFrom(list: unknown): DictationKeys {
  const keys: DictationKeys = {};
  if (!Array.isArray(list)) return keys;
  const rows: unknown[] = list;

  for (const row of rows) {
    if (typeof row !== "object" || row === null || !("kind" in row) || row.kind !== "api_key" || !("provider" in row) || typeof row.provider !== "string") continue;
    if ("unreadable" in row && row.unreadable === true) continue;
    const provider: string = row.provider;
    if (provider === "elevenlabs" || provider === "mistral") keys[provider] = "last4" in row && typeof row.last4 === "string" ? row.last4 : "";
  }

  return keys;
}

function parseLocalModels(value: unknown): LocalModels {
  const out: LocalModels = {};
  if (!Array.isArray(value)) return out;
  const rows: unknown[] = value;

  for (const row of rows) {
    if (typeof row !== "object" || row === null || !("id" in row) || typeof row.id !== "string") continue;
    const total = "bytes" in row && typeof row.bytes === "number" ? row.bytes : 0;
    const installed = "installed" in row && row.installed === true;
    const downloading = "downloading" in row && row.downloading === true;
    const downloadedBytes = "downloaded_bytes" in row && typeof row.downloaded_bytes === "number" ? row.downloaded_bytes : 0;
    out[row.id] = { bytes: total, installed, downloading, downloadedBytes };
  }

  return out;
}

export type LocalDownloadEvent =
  | { kind: "progress"; downloadedBytes: number; totalBytes: number }
  | { kind: "done" }
  | { kind: "cancelled" }
  | { kind: "error"; message: string };

function parseDownloadEvent(value: unknown): LocalDownloadEvent | null {
  if (typeof value !== "object" || value === null || !("kind" in value)) return null;

  switch (value.kind) {
    case "progress":
      return "downloaded_bytes" in value && "total_bytes" in value && typeof value.downloaded_bytes === "number" && typeof value.total_bytes === "number"
        ? { kind: "progress", downloadedBytes: value.downloaded_bytes, totalBytes: value.total_bytes }
        : null;
    case "done":
      return { kind: "done" };
    case "cancelled":
      return { kind: "cancelled" };
    case "error":
      return { kind: "error", message: "message" in value && typeof value.message === "string" ? value.message : "Model download failed." };
    default:
      return null;
  }
}

type Call = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
export interface DownloadChannel { onmessage: (message: unknown) => void }

interface SettingsState {
  saved: DictationSettings | null;
  keys: DictationKeys;
  localModels: LocalModels;
  micStatus: MicStatus;
  busy: boolean;
  error: string;
}

/// The shared setting: loaded once per window, saved through the mesh, with local model downloads.
export function createDictationSettings(call: Call, makeChannel: () => DownloadChannel = () => ({ onmessage() {} })) {
  const state = createStore<SettingsState>()(() => ({ saved: null, keys: {}, localModels: {}, micStatus: MIC_AVAILABLE, busy: false, error: "" }));
  let loading: Promise<void> | null = null;

  const updateLocal = (id: string, patch: Partial<LocalModelState>) => {
    const current = localModelStatus(id, state.getState().localModels);
    if (!current) return;
    state.setState(prev => ({ localModels: { ...prev.localModels, [id]: { ...current, ...patch } } }));
  };

  const save = async (next: DictationSettings) => {
    const was = state.getState().saved;
    if (state.getState().busy || was === null) return;
    state.setState({ saved: next, busy: true, error: "" });
    try { await call("dictation_settings_save", { settings: next }); }
    catch (error) { state.setState({ saved: was, error: reason(error) }); }
    finally { state.setState({ busy: false }); }
  };

  return {
    state,
    load(): Promise<void> {
      loading ??= (async () => {
        state.setState({ error: "" });
        try {
          const [settings, list, locals, mic] = await Promise.all([
            call<unknown>("dictation_settings_get"),
            call<unknown>("list_credentials").catch(() => []),
            call<unknown>("dictation_local_models").catch(() => []),
            call<unknown>("dictation_mic_status").catch(() => null),
          ]);
          const parsedLocals = parseLocalModels(locals);
          state.setState(prev => ({
            saved: parseSettings(settings),
            keys: keysFrom(list),
            localModels: { ...prev.localModels, ...parsedLocals },
            micStatus: parseMicStatus(mic),
          }));
        } catch (error) { state.setState({ error: reason(error) }); }
        finally { loading = null; }
      })();
      return loading;
    },
    async refreshMic(): Promise<void> {
      try {
        const next = parseMicStatus(await call<unknown>("dictation_mic_status"));
        if (!sameMicStatus(state.getState().micStatus, next)) state.setState({ micStatus: next });
      } catch {
        // Leave the last known microphone status in place if the native read fails.
      }
    },
    setMicStatus(micStatus: MicStatus) {
      if (!sameMicStatus(state.getState().micStatus, micStatus)) state.setState({ micStatus });
    },
    setEnabled(enabled: boolean) { const saved = state.getState().saved; if (saved) void save({ ...saved, enabled }); },
    setModel(model: string | null) { const saved = state.getState().saved; if (saved) void save({ ...saved, model }); },
    setShortcut(shortcut: boolean) { const saved = state.getState().saved; if (saved) void save({ ...saved, shortcut }); },
    setLanguage(language: string | null) { const saved = state.getState().saved; if (saved) void save({ ...saved, language }); },
    async downloadModel(model: string): Promise<void> {
      const current = localModelStatus(model, state.getState().localModels);
      if (!current || current.installed || current.downloading) return;

      state.setState({ error: "" });
      updateLocal(model, { downloading: true, downloadedBytes: 0 });
      const channel = makeChannel();
      channel.onmessage = raw => {
        const event = parseDownloadEvent(raw);
        if (!event) return;
        const latest = localModelStatus(model, state.getState().localModels) ?? current;
        switch (event.kind) {
          case "progress":
            updateLocal(model, {
              bytes: event.totalBytes || latest.bytes,
              installed: false,
              downloading: true,
              downloadedBytes: event.downloadedBytes,
            });
            break;
          case "done":
            updateLocal(model, { installed: true, downloading: false, downloadedBytes: latest.bytes });
            break;
          case "cancelled":
            updateLocal(model, { installed: false, downloading: false, downloadedBytes: 0 });
            break;
          case "error":
            updateLocal(model, { installed: false, downloading: false, downloadedBytes: 0 });
            state.setState({ error: reason(event.message) });
            break;
        }
      };

      try {
        await call("dictation_model_download", { model, onEvent: channel });
      } catch (error) {
        updateLocal(model, { downloading: false, downloadedBytes: 0 });
        state.setState({ error: reason(error) });
      }
    },
    async cancelDownload(model: string): Promise<void> {
      updateLocal(model, { downloading: false, downloadedBytes: 0 });
      try {
        await call("dictation_model_cancel_download", { model });
      } catch (error) {
        state.setState({ error: reason(error) });
      }
    },
  };
}

// ----- A dictation turn -----

/// What the app streams back for one dictation (DictationEvent).
export type DictationEvent =
  | { kind: "ready" }
  | { kind: "transcript"; committed: string; partial: string }
  | { kind: "thinking" }
  | { kind: "done"; nothing_heard: boolean }
  | { kind: "error"; message: string };

export function parseEvent(value: unknown): DictationEvent | null {
  if (typeof value !== "object" || value === null || !("kind" in value)) return null;

  switch (value.kind) {
    case "ready": return { kind: "ready" };
    case "thinking": return { kind: "thinking" };
    case "transcript": return "committed" in value && "partial" in value && typeof value.committed === "string" && typeof value.partial === "string" ? { kind: "transcript", committed: value.committed, partial: value.partial } : null;
    case "done": return { kind: "done", nothing_heard: "nothing_heard" in value && value.nothing_heard === true };
    case "error": return { kind: "error", message: "message" in value && typeof value.message === "string" ? value.message : "Dictation failed." };
    default: return null;
  }
}

/// `starting` waits for the microphone and the provider; `settling` lets the animation finish.
type DictationPhase = "idle" | "starting" | "listening" | "thinking" | "settling" | "error";

export interface Turn { phase: DictationPhase; error: string }

export const IDLE: Turn = { phase: "idle", error: "" };

export function nextTurn(turn: Turn, event: DictationEvent): Turn {
  switch (event.kind) {
    case "ready": return turn.phase === "starting" ? { phase: "listening", error: "" } : turn;
    case "transcript": return turn;
    case "thinking": return turn.phase === "listening" || turn.phase === "starting" ? { phase: "thinking", error: "" } : turn;
    case "done": return event.nothing_heard ? { phase: "error", error: "Nothing heard." } : { phase: "settling", error: "" };
    case "error": return { phase: "error", error: event.message };
  }
}

/// The field's text around the caret when dictation started or was last edited.
export interface Anchor { before: string; after: string }

export function anchorOf(value: string, start: number, end: number): Anchor {
  return { before: value.slice(0, start), after: value.slice(end) };
}

/// The field with the transcript so far in place of the selection, spaced from
/// the text around it. `caret` is where the transcript ends.
export function spliceTranscript(anchor: Anchor, committed: string, partial: string): { value: string; caret: number } {
  const said = joinSaid(committed, partial);
  if (!said) return { value: anchor.before + anchor.after, caret: anchor.before.length };
  const lead = anchor.before && !/\s$/.test(anchor.before) ? " " : "";
  const tail = anchor.after && !/^\s/.test(anchor.after) ? " " : "";
  const head = anchor.before + lead + said;
  return { value: head + tail + anchor.after, caret: head.length };
}

function joinSaid(committed: string, partial: string) {
  const a = committed.trim(), b = partial.trim();
  return a && b ? `${a} ${b}` : a || b;
}

/// Tracks what the provider has sent and what is in the field, so manual edits
/// or caret moves while dictating are kept instead of overwritten.
export interface DictationDraft {
  anchor: Anchor;
  written: { value: string; start: number; end: number };
  committed: string;
  partial: string;
  skipCommitted: string;
  skipPartial: string;
  said: string;
}

export interface AppliedTranscript {
  draft: DictationDraft;
  write: { value: string; caret: number; lead: string; words: { before: string; word: string }[] } | null;
}

export function startDraft(value: string, start: number, end: number): DictationDraft {
  return { anchor: anchorOf(value, start, end), written: { value, start, end }, committed: "", partial: "", skipCommitted: "", skipPartial: "", said: "" };
}

/// Re-anchors at the current selection and marks what was heard so far as
/// already handled whenever the user edits the field or moves the caret.
export function reanchorDraft(draft: DictationDraft, value: string, start: number, end: number): DictationDraft {
  const { written } = draft;
  if (value === written.value && start === written.start && end === written.end) return draft;
  return {
    anchor: anchorOf(value, start, end),
    written: { value, start, end },
    committed: draft.committed,
    partial: draft.partial,
    skipCommitted: draft.committed,
    skipPartial: draft.partial,
    said: "",
  };
}

/// Applies a provider transcript update to `draft`, keeping any manual edits
/// made since the last write.
export function applyTranscript(draft: DictationDraft, value: string, start: number, end: number, committed: string, partial: string): AppliedTranscript {
  const base = reanchorDraft(draft, value, start, end);
  const afterCommitted = committed.startsWith(base.skipCommitted)
    ? committed.slice(base.skipCommitted.length)
    : committed.slice(skippedPrefixLen(committed, base.skipCommitted));

  let skipCommitted = base.skipCommitted;
  let skipPartial = base.skipPartial;
  let remCommitted = afterCommitted;
  let remPartial = partial;

  if (skipPartial) {
    if (committed === base.skipCommitted) {
      remCommitted = "";
      remPartial = partial.slice(skippedPrefixLen(partial, skipPartial));
    } else {
      const cut = skippedPrefixLen(afterCommitted, skipPartial);
      skipCommitted = committed.slice(0, committed.length - afterCommitted.length + cut);
      skipPartial = "";
      remCommitted = afterCommitted.slice(cut);
    }
  }

  const said = joinSaid(remCommitted, remPartial);
  if (!said && !base.said) {
    return { draft: { ...base, committed, partial, skipCommitted, skipPartial }, write: null };
  }

  const next = spliceTranscript(base.anchor, remCommitted, remPartial);
  const lead = next.value.slice(0, next.caret - said.length);
  const words = addedWords(base.said, said);
  return {
    draft: {
      anchor: base.anchor,
      written: { value: next.value, start: next.caret, end: next.caret },
      committed,
      partial,
      skipCommitted,
      skipPartial,
      said,
    },
    write: { value: next.value, caret: next.caret, lead, words },
  };
}

const WORD_CHAR = /[\p{L}\p{N}]/u;

/// How many leading characters of `text` correspond to `skip`, tolerating
/// punctuation, casing, or a provider rewriting an interim segment on commit.
function skippedPrefixLen(text: string, skip: string): number {
  if (!skip.trim()) return 0;
  if (text.startsWith(skip)) return skipTrailingPunct(text, skip.length);

  let ti = 0, si = 0;
  while (si < skip.length) {
    if (!WORD_CHAR.test(skip[si]!)) { si++; continue; }
    while (ti < text.length && !WORD_CHAR.test(text[ti]!)) ti++;
    if (ti >= text.length) return text.length;
    if (skip[si]!.toLowerCase() !== text[ti]!.toLowerCase()) return wordCountLen(text, skip);
    si++;
    ti++;
  }

  return skipTrailingPunct(text, ti);
}

function skipTrailingPunct(text: string, at: number): number {
  let i = at;
  while (i < text.length && !WORD_CHAR.test(text[i]!)) i++;
  return i;
}

function wordCountLen(text: string, skip: string): number {
  const count = skip.trim().split(/\s+/).filter(Boolean).length;
  const pattern = /\S+\s*/g;
  let seen = 0;
  for (let match = pattern.exec(text); match; match = pattern.exec(text)) {
    seen++;
    if (seen >= count) return match.index + match[0].length;
  }
  return text.length;
}

/// The words `next` adds at the end of `prev`, with the text before each: the
/// ones the animation flies in. A rewritten partial adds nothing.
export function addedWords(prev: string, next: string): { before: string; word: string }[] {
  if (!next.startsWith(prev)) return [];
  const added: { before: string; word: string }[] = [];
  const pattern = /\S+/g;
  for (let match = pattern.exec(next); match; match = pattern.exec(next)) {
    if (match.index + match[0].length <= prev.length) continue;
    if (match.index < prev.length) continue;
    added.push({ before: next.slice(0, match.index), word: match[0] });
  }
  return added;
}

/// `m:ss` for the elapsed time beside the field.
export function elapsed(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
}

/// How long Option/Alt must be held alone before push-to-talk starts, so quick
/// taps (`⌥ ⌥`) and `⌥` shortcuts never open the microphone.
export const HOLD_OPTION_MS = 220;

export interface OptionKey {
  key: string;
  repeat: boolean;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  isComposing: boolean;
}

export function isBareOptionDown(event: OptionKey): boolean {
  return event.key === "Alt" && !event.repeat && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.isComposing;
}

export interface PlayableMedia {
  readonly paused: boolean;
  readonly ended: boolean;
  pause(): void;
  play(): Promise<unknown> | void;
}

/// Pauses every currently playing media element and returns the ones it paused.
export function pausePlayingMedia<T extends PlayableMedia>(elements: Iterable<T>): T[] {
  const paused: T[] = [];
  for (const el of elements) {
    if (el.paused || el.ended) continue;
    try {
      el.pause();
      paused.push(el);
    } catch {
      // Detached or restricted media elements are skipped.
    }
  }
  return paused;
}

/// Resumes media elements paused for dictation that are still paused.
export function resumePausedMedia(elements: Iterable<PlayableMedia>): void {
  for (const el of elements) {
    if (!el.paused || el.ended) continue;
    try {
      const started = el.play();
      if (started && typeof started.catch === "function") void started.catch(() => {});
    } catch {
      // Ignore elements removed or blocked while dictating.
    }
  }
}
