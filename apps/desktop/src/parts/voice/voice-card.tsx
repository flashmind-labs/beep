// The voice card: the mound, what the session is doing, the last two lines of the talk and the
// Mute and End buttons. It is the whole page of the voice window, and a panel in a browser tab.
import { useEffect, useRef, useSyncExternalStore, type PointerEvent } from "react";
import { Button } from "../../ui/kit.tsx";
import { Icon } from "../../ui/icons.tsx";
import { invoke, listen } from "../../ui/tauri.ts";
import type { VoicePhase, VoiceProvider, VoiceView } from "../../stores/voice/voice-state.ts";
import { Orb } from "./orb.tsx";
import { voice } from "./voice.ts";

const PROVIDER_NAMES: Record<VoiceProvider, string> = { openai: "OpenAI", gemini: "Gemini", elevenlabs: "ElevenLabs" };
/// The window's room around the card, for its shadow, on both sides.
const WINDOW_PADDING = 48;

const useVoice = () => useSyncExternalStore(voice.subscribe, voice.view);

/// What the session is doing, in one line.
function status(phase: VoicePhase): string {
  switch (phase.kind) {
    case "connecting": return "Connecting";
    case "listening": return "Listening";
    case "thinking": return phase.tool ? `Thinking: ${phase.tool}` : "Thinking";
    case "speaking": return "Speaking";
    case "idle":
    case "missing_key":
    case "error":
      return "";
  }
}

function Body({ view, openKeys }: { view: VoiceView; openKeys(): void }) {
  const { phase } = view;

  if (phase.kind === "missing_key") {
    return <>
      <p className="vo-note" role="status">{`Add an ${PROVIDER_NAMES[phase.provider]} key in Settings.`}</p>
      <div className="vo-row">
        <Button look="primary" onClick={openKeys}>Open Keys</Button>
        <Button onClick={voice.close}>End</Button>
      </div>
    </>;
  }

  if (phase.kind === "error") {
    return <>
      <p className="vo-note" role="alert">{phase.message}</p>
      <div className="vo-row">
        <Button look="primary" onClick={() => void voice.open()}>Retry</Button>
        <Button onClick={voice.close}>End</Button>
      </div>
    </>;
  }

  return <>
    <p className="vo-status" aria-live="polite">{status(phase)}</p>
    <div className="vo-lines">
      {view.lines.map(line => <p key={line.id} className="vo-line" data-role={line.role} data-done={line.done}>{line.text}</p>)}
    </div>
    <div className="vo-row">
      <Button aria-pressed={view.muted} onClick={voice.toggleMute}><Icon name={view.muted ? "micOff" : "mic"} size={12} />Mute</Button>
      <Button danger onClick={voice.close}>End</Button>
    </div>
  </>;
}

export function VoiceCard({ openKeys }: { openKeys(): void }) {
  const view = useVoice();
  const box = useRef<HTMLDivElement>(null);

  // The window follows the card's height, and again when the page zoom changes its scale.
  useEffect(() => {
    const root = box.current;
    if (!root) return;
    const fit = () => { void invoke("voice_orb_fit", { height: Math.ceil(root.offsetHeight) + WINDOW_PADDING }); };
    const observer = new ResizeObserver(fit);
    observer.observe(root);
    const zoomed = listen<unknown>("zoom", fit);
    return () => { observer.disconnect(); void zoomed.then(off => off()); };
  }, []);

  // The card moves the window, except where a button takes the press.
  const drag = (e: PointerEvent) => {
    if (e.button !== 0 || (e.target instanceof Element && e.target.closest("button"))) return;
    void window.__TAURI__.webviewWindow.getCurrentWebviewWindow().startDragging();
  };

  return <div className="vo" ref={box} role="dialog" aria-label="Voice" data-phase={view.phase.kind} onPointerDown={drag}>
    <Orb state={view.phase.kind} muted={view.muted} />
    <Body view={view} openKeys={openKeys} />
  </div>;
}
