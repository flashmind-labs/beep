// The window's voice session: connects the microphone and speaker to the app's voice
// commands, and runs the model's direct Beep tools.
import { Channel, invoke, listen, logError } from "../../ui/tauri.ts";
import { reason } from "../../ui/format.ts";
import { MIC_NEEDS_HTTPS, micNeedsHttps, openMic, pcmChunks, type Mic } from "../../stores/chat/mic.ts";
import { Playback } from "../../stores/voice/playback.ts";
import {
  afterTool, parseVoiceStarted, parseVoiceUpdate, resetsResponse, voiceReduce, VOICE_IDLE,
  type VoiceUpdate, type VoiceView,
} from "../../stores/voice/voice-state.ts";

/// One open voice session, from `voice_start` to its close.
interface Run {
  id: string | null;
  mic: Mic | null;
  playback: Playback | null;
  /// Audio chunks go out one after another.
  sending: Promise<unknown>;
  closed: boolean;
  /// The model's current response is complete, so queued speech ending ends "speaking".
  responseDone: boolean;
}

let view: VoiceView = { ...VOICE_IDLE };
let run: Run | null = null;
const listeners = new Set<() => void>();

function show(next: VoiceView) {
  view = next;
  for (const listener of [...listeners]) listener();
}

const apply = (update: VoiceUpdate) => show(voiceReduce(view, update));

function fail(r: Run, message: string) {
  if (r.closed) return;
  show(voiceReduce(view, { kind: "error", message }));
  finish(r);
}

/// Releases the run's devices and the app's session. The view keeps its phase.
function finish(r: Run) {
  if (r.closed) return;
  r.closed = true;
  if (run === r) run = null;
  const { id, mic, playback } = r;
  playback?.close();
  void r.sending.then(() => mic?.close()).catch(() => {});
  if (id) void invoke("voice_stop", { id }).catch((error: unknown) => logError(`voice stop: ${String(error)}`));
}

function sendPcm(r: Run, pcm: Int16Array) {
  const id = r.id;
  if (!id || r.closed) return;

  // Muted audio is silence, so the model's turn detection still hears the user stop.
  for (const pcmBase64 of pcmChunks(view.muted ? new Int16Array(pcm.length) : pcm)) {
    r.sending = r.sending.then(() => invoke("voice_audio", { id, pcmBase64 })).catch((error: unknown) => logError(`voice audio: ${String(error)}`));
  }
}

async function open() {
  if (run) return;
  // Before the provider is asked: a session with no microphone only costs.
  if (micNeedsHttps()) {
    show({ ...VOICE_IDLE, phase: { kind: "error", message: MIC_NEEDS_HTTPS }, muted: view.muted });
    return;
  }

  const r: Run = { id: null, mic: null, playback: null, sending: Promise.resolve(), closed: false, responseDone: false };
  run = r;
  show({ ...VOICE_IDLE, phase: { kind: "connecting" }, muted: view.muted });

  const onEvent = new Channel<unknown>();
  onEvent.onmessage = raw => {
    const update = parseVoiceUpdate(raw);
    if (!update) return;
    // The start's rejection can land first and close the run; the key's fix still shows.
    if (r.closed) {
      if (update.kind === "missing_key" && view.phase.kind === "error") apply(update);
      return;
    }
    handle(r, update);
  };

  try {
    const started = parseVoiceStarted(await invoke<unknown>("voice_start", { onEvent }));
    if (!started) throw new Error("The app sent no voice session.");
    r.id = started.id;

    if (r.closed) {
      void invoke("voice_stop", { id: started.id }).catch(() => {});
      return;
    }

    r.playback = new Playback(started.outputRate, () => settleSpeaking(r));
    r.mic = await openMic(started.inputRate, pcm => sendPcm(r, pcm), () => fail(r, "Microphone disconnected."));
    if (r.closed) void r.mic.close();
  } catch (error: unknown) {
    // A missing key already told the view, which shows how to fix it.
    if (view.phase.kind === "missing_key") finish(r);
    else fail(r, reason(error));
  }
}

function close() {
  const r = run;
  if (r) finish(r);
  show({ ...VOICE_IDLE, muted: view.muted });
  void invoke("voice_orb_close");
}

function handle(r: Run, update: VoiceUpdate) {
  if (resetsResponse(view.phase, update)) r.responseDone = false;

  switch (update.kind) {
    case "agent_audio":
      r.playback?.push(update.pcmBase64);
      apply(update);
      return;
    case "agent_text":
      apply(update);
      if (update.done) {
        r.responseDone = true;
        settleSpeaking(r);
      }
      return;
    case "user_speech_started": {
      const playback = r.playback;
      // Only audio still queued was cut off; there is nothing to truncate otherwise.
      if (playback?.busy && r.id) {
        const id = r.id;
        void invoke("voice_interrupted", { id, playedMs: Math.round(playback.clear()) }).catch((error: unknown) => logError(`voice interrupted: ${String(error)}`));
      }
      apply(update);
      return;
    }
    case "turn_done":
      r.responseDone = true;
      settleSpeaking(r);
      return;
    case "tool_call":
      apply(update);
      void runTool(r, update.callId, update.name, update.arguments);
      return;
    case "closed":
      apply(update);
      finish(r);
      // A clean close would leave an empty card with live buttons.
      if (view.phase.kind === "idle") void invoke("voice_orb_close");
      return;
    default:
      apply(update);
  }
}

/// Speaking ends when the response is complete and its queued speech has played out, so gaps
/// between streamed chunks do not flip the phase.
function settleSpeaking(r: Run) {
  if (r.closed || !r.responseDone || r.playback?.busy || view.phase.kind !== "speaking") return;
  apply({ kind: "turn_done" });
}

function toggleMute() {
  show({ ...view, muted: !view.muted });
}

/// Runs one tool call and gives the model its answer.
async function runTool(r: Run, callId: string, name: string, args: unknown) {
  let output: string;

  try {
    output = await invoke<string>("voice_tool_run", { name, arguments: args ?? {} });
  } catch (error: unknown) {
    output = `Tool failed: ${reason(error)}`;
  }

  const id = r.id;
  if (r.closed || !id) return;
  show(afterTool(view));
  await invoke("voice_tool_result", { id, callId, output }).catch((error: unknown) => logError(`voice tool result: ${String(error)}`));
}

// A browser tab that lost its server: the session is over.
void listen("web-lost", () => {
  if (run) fail(run, "Voice ended: the connection was lost.");
});

export const voice = {
  view: () => view,
  /// The live meters of the microphone and the speaker, for the orb.
  levels: (): { mic: AnalyserNode | null; out: AnalyserNode | null } => ({ mic: run?.mic?.level ?? null, out: run?.playback?.level ?? null }),
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  },
  open,
  close,
  toggleMute,
};
