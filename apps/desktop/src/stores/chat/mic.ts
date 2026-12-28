// Microphone capture shared by dictation and voice mode.

/// The app takes chunks of at most 256 KB.
export const MAX_CHUNK_BYTES = 262_144;

const DEFAULT_RATE = 16_000;

export const MIC_NEEDS_HTTPS = "The microphone needs HTTPS or localhost.";

/// A browser gives no microphone to a page on plain HTTP, unless it is on localhost.
export const micNeedsHttps = () => window.isSecureContext === false;

/// An open microphone. `level` feeds loudness meters; `close` releases the device.
export interface Mic {
  level: AnalyserNode;
  close(): Promise<void>;
}

/// Turns float samples at the microphone's rate into 16-bit PCM at `outputRate`,
/// averaging each output sample's span. Keeps its place across buffers.
export class Resampler {
  private readonly step: number;
  private pos = 0;
  private sum = 0;
  private count = 0;

  constructor(inputRate: number, outputRate: number = DEFAULT_RATE) {
    this.step = inputRate / outputRate;
  }

  push(input: Float32Array): Int16Array {
    const out: number[] = [];

    for (const sample of input) {
      this.sum += sample;
      this.count++;
      this.pos++;
      if (this.pos < this.step) continue;

      this.pos -= this.step;
      const mean = this.sum / this.count;
      const clamped = Math.max(-1, Math.min(1, mean));
      out.push(clamped < 0 ? Math.round(clamped * 0x8000) : Math.round(clamped * 0x7fff));
      this.sum = 0;
      this.count = 0;
    }

    return Int16Array.from(out);
  }
}

/// Little-endian bytes of `pcm`, base64-encoded, split to the app's chunk limit.
export function pcmChunks(pcm: Int16Array): string[] {
  const bytes = new Uint8Array(pcm.length * 2);
  const view = new DataView(bytes.buffer);
  pcm.forEach((sample, i) => view.setInt16(i * 2, sample, true));
  const chunks: string[] = [];

  for (let at = 0; at < bytes.length; at += MAX_CHUNK_BYTES) chunks.push(base64(bytes.subarray(at, at + MAX_CHUNK_BYTES)));

  return chunks;
}

/// Sends PCM in order, one chunk at a time: what comes while one is on its way joins into the
/// next, so a slow link does not fall further behind with each chunk. It holds what comes
/// before `open`.
export function pcmSender(failed: (error: unknown) => void) {
  let waiting: Int16Array[] = [];
  let send: ((pcmBase64: string) => Promise<unknown>) | null = null;
  let sending: Promise<void> | null = null;

  const drain = async (to: (pcmBase64: string) => Promise<unknown>) => {
    while (waiting.length) {
      for (const chunk of pcmChunks(join(waiting.splice(0)))) await to(chunk).catch(failed);
    }
    sending = null;
  };
  const start = () => {
    if (send && !sending && waiting.length) sending = drain(send);
  };

  return {
    push(pcm: Int16Array) {
      waiting.push(pcm);
      start();
    },
    open(to: (pcmBase64: string) => Promise<unknown>) {
      send = to;
      start();
    },
    /// Whether audio waits to be sent.
    waits: () => waiting.length > 0,
    /// Resolves once all that waits is sent.
    sent: () => sending ?? Promise.resolve(),
    /// Forgets what waits, for a session that is over.
    drop() {
      waiting = [];
    },
  };
}

export type PcmSender = ReturnType<typeof pcmSender>;

function join(parts: Int16Array[]) {
  const all = new Int16Array(parts.reduce((length, part) => length + part.length, 0));
  let at = 0;
  for (const part of parts) {
    all.set(part, at);
    at += part.length;
  }
  return all;
}

function base64(bytes: Uint8Array) {
  let text = "";
  for (let at = 0; at < bytes.length; at += 0x8000) text += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(text);
}

/// The Tauri bridge needs a window at import, which unit tests of the pure parts above do not have.
const bridge = () => import("../../ui/tauri.ts");

async function audioInputLabels(): Promise<string[]> {
  if (typeof navigator.mediaDevices?.enumerateDevices !== "function") return [];
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    return devices.filter(device => device.kind === "audioinput").map(device => device.label || device.deviceId || "unnamed");
  } catch {
    return [];
  }
}

/// Opens the microphone with echo cancellation and sends 16-bit mono PCM at
/// `rate` to `onPcm`. `lost` runs when the device disconnects.
export async function openMic(rate: number, onPcm: (pcm: Int16Array) => void, lost: () => void = () => {}): Promise<Mic> {
  const { logError, logInfo } = await bridge();

  if (typeof navigator.mediaDevices?.getUserMedia !== "function") {
    const err = new DOMException("No audio capture API", "NotFoundError");
    logError(`mic failed: ${JSON.stringify({ error: `${err.name}: ${err.message}`, inputs: [] })}`);
    throw err;
  }

  let stream: MediaStream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
  } catch (error: unknown) {
    const inputs = await audioInputLabels();
    const detail = error instanceof Error ? `${error.name}: ${error.message}` : String(error);
    logError(`mic failed: ${JSON.stringify({ error: detail, inputs })}`);
    throw error;
  }

  const tracks = stream.getAudioTracks();
  const primary = tracks[0];
  if (!primary || primary.readyState === "ended") {
    for (const track of stream.getTracks()) track.stop();
    const inputs = await audioInputLabels();
    const err = new DOMException("No live audio track", "NotFoundError");
    logError(`mic failed: ${JSON.stringify({ error: `${err.name}: ${err.message}`, inputs })}`);
    throw err;
  }

  const context = new AudioContext();
  if (context.state === "suspended") await context.resume().catch(() => {});
  void audioInputLabels().then(inputs => {
    logInfo(`mic opened: ${JSON.stringify({
      label: primary.label,
      muted: primary.muted,
      state: primary.readyState,
      sampleRate: context.sampleRate,
      contextState: context.state,
      inputs,
    })}`);
  });

  const source = context.createMediaStreamSource(stream);
  const analyser = context.createAnalyser();
  analyser.fftSize = 256;
  // ScriptProcessor runs in every webview Beep ships in, without a worklet module to load.
  const processor = context.createScriptProcessor(4096, 1, 1);
  const resampler = new Resampler(context.sampleRate, rate);
  const mute = context.createGain();
  mute.gain.value = 0;
  processor.onaudioprocess = event => {
    const pcm = resampler.push(event.inputBuffer.getChannelData(0));
    if (pcm.length) onPcm(pcm);
  };
  source.connect(analyser);
  source.connect(processor);
  processor.connect(mute);
  mute.connect(context.destination);

  const listeners = tracks.map(track => {
    const onEnded = () => {
      logError(`mic disconnected: ${JSON.stringify({ label: track.label, muted: track.muted, state: track.readyState })}`);
      lost();
    };
    track.addEventListener("ended", onEnded);
    return () => track.removeEventListener("ended", onEnded);
  });

  return {
    level: analyser,
    close: async () => {
      for (const off of listeners) off();
      for (const track of stream.getTracks()) track.stop();
      await context.close().catch(() => {});
    },
  };
}
