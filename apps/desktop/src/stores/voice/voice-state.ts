// The pure parts of a voice session: what its updates do to the view.

export type VoiceProvider = "openai" | "gemini" | "elevenlabs";

export type VoicePhase =
  | { kind: "idle" }
  | { kind: "connecting" }
  | { kind: "listening" }
  | { kind: "thinking"; tool: string | null }
  | { kind: "speaking" }
  | { kind: "missing_key"; provider: VoiceProvider }
  | { kind: "error"; message: string };

export interface VoiceLine {
  /// Counts up from the first line of the session, so a line keeps its key as older ones leave.
  id: number;
  role: "user" | "agent";
  text: string;
  /// False while the transcript still grows.
  done: boolean;
}

export interface VoiceView {
  phase: VoicePhase;
  /// The last two lines, oldest first.
  lines: readonly VoiceLine[];
  muted: boolean;
}

export const VOICE_IDLE: VoiceView = { phase: { kind: "idle" }, lines: [], muted: false };

/// What `voice_start` answers with.
export interface VoiceStarted { id: string; inputRate: number; outputRate: number }

/// What a voice session sends the window, as `VoiceUpdate` names it in Rust.
export type VoiceUpdate =
  | { kind: "ready" }
  | { kind: "user_speech_started" }
  | { kind: "user_text"; text: string; done: boolean }
  | { kind: "agent_audio"; pcmBase64: string }
  | { kind: "agent_text"; text: string; done: boolean }
  | { kind: "tool_call"; callId: string; name: string; arguments: unknown }
  | { kind: "turn_done" }
  | { kind: "missing_key"; provider: VoiceProvider }
  | { kind: "error"; message: string }
  | { kind: "closed" };

const MAX_LINES = 2;

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;

const PROVIDERS: readonly VoiceProvider[] = ["openai", "gemini", "elevenlabs"];
const providerOf = (value: unknown): VoiceProvider | null => PROVIDERS.find(p => p === value) ?? null;

/// An update from the channel, or null when it is not one.
export function parseVoiceUpdate(raw: unknown): VoiceUpdate | null {
  if (!isRecord(raw)) return null;
  const { kind } = raw;

  switch (kind) {
    case "ready":
    case "user_speech_started":
    case "turn_done":
    case "closed":
      return { kind };
    case "user_text":
    case "agent_text":
      return typeof raw.text === "string" && typeof raw.done === "boolean" ? { kind, text: raw.text, done: raw.done } : null;
    case "agent_audio":
      return typeof raw.pcmBase64 === "string" ? { kind, pcmBase64: raw.pcmBase64 } : null;
    case "tool_call":
      return typeof raw.callId === "string" && typeof raw.name === "string" ? { kind, callId: raw.callId, name: raw.name, arguments: raw.arguments } : null;
    case "missing_key": {
      const provider = providerOf(raw.provider);
      return provider ? { kind, provider } : null;
    }
    case "error":
      return typeof raw.message === "string" ? { kind, message: raw.message } : null;
    default:
      return null;
  }
}

/// The answer of `voice_start`, or null when it is not one.
export function parseVoiceStarted(raw: unknown): VoiceStarted | null {
  if (!isRecord(raw)) return null;
  const { id, inputRate, outputRate } = raw;
  return typeof id === "string" && typeof inputRate === "number" && typeof outputRate === "number" ? { id, inputRate, outputRate } : null;
}

/// An agent transcript without the expressive tags a voice model speaks in, such as "[happy]" or "[laughs]".
export function hideStyleTags(text: string): string {
  return text.replace(/(^|[\s.,;:!?])((?:\[[A-Za-z][A-Za-z ,'-]{1,30}\](?!\()\s*)+)/g, (_all, lead: string, tags: string) => (/\S/.test(lead) && /\s$/.test(tags) ? `${lead} ` : lead));
}

function withText(lines: readonly VoiceLine[], role: VoiceLine["role"], text: string, done: boolean): VoiceLine[] {
  const last = lines[lines.length - 1];
  const shown = (value: string) => (role === "agent" ? hideStyleTags(value) : value);

  // A transcript grows by deltas and ends with the whole text. It may end after the other
  // side's line began, so it joins the last open line of its own role.
  const at = lines.findLastIndex(line => line.role === role && !line.done);
  const open = at >= 0 ? lines[at] : undefined;
  if (open) {
    const joined = done ? text : open.text + text;
    return lines.map((line, i) => (i === at ? { id: open.id, role, text: shown(joined), done } : line)).slice(-MAX_LINES);
  }

  return [...lines, { id: last ? last.id + 1 : 0, role, text: shown(text), done }].slice(-MAX_LINES);
}

/// The view after `update`.
export function voiceReduce(view: VoiceView, update: VoiceUpdate): VoiceView {
  switch (update.kind) {
    case "ready":
      return { ...view, phase: { kind: "listening" } };
    case "user_speech_started":
      return view.phase.kind === "speaking" ? { ...view, phase: { kind: "listening" } } : view;
    case "user_text":
      return { ...view, lines: withText(view.lines, "user", update.text, update.done) };
    case "agent_audio":
      return { ...view, phase: { kind: "speaking" } };
    case "agent_text":
      return { ...view, lines: withText(view.lines, "agent", update.text, update.done) };
    case "tool_call":
      return { ...view, phase: { kind: "thinking", tool: update.name } };
    case "turn_done":
      return view.phase.kind === "speaking" ? { ...view, phase: { kind: "listening" } } : view;
    case "missing_key":
      return { ...view, phase: { kind: "missing_key", provider: update.provider } };
    case "error":
      return { ...view, phase: { kind: "error", message: update.message } };
    case "closed":
      return view.phase.kind === "error" || view.phase.kind === "missing_key" ? view : { ...view, phase: { kind: "idle" } };
  }
}

/// Whether `update` starts a new exchange, so the previous response no longer counts as done.
/// A user transcript that completes while the voice is speaking belongs to the reply in progress.
export function resetsResponse(phase: VoicePhase, update: VoiceUpdate): boolean {
  switch (update.kind) {
    case "user_speech_started":
    case "tool_call":
      return true;
    case "user_text":
      return phase.kind !== "speaking";
    default:
      return false;
  }
}

/// The phase after a tool call has its answer: speech follows, else it listens.
export function afterTool(view: VoiceView): VoiceView {
  return view.phase.kind === "thinking" ? { ...view, phase: { kind: "listening" } } : view;
}
