// The voice button in the command center's top bar, which opens or closes the voice window.
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import { placeWindowParts } from "../center/window-root.tsx";
import { Button } from "../../ui/kit.tsx";
import { Icon } from "../../ui/icons.tsx";
import { invoke, listen, buildCapabilities } from "../../ui/tauri.ts";

/// Whether the voice window is open, as Rust tells it.
const orbOpen = createStore<{ open: boolean }>(() => ({ open: false }));

void buildCapabilities().then(async can => {
  if (can.voice) orbOpen.setState({ open: await invoke<boolean>("voice_orb_shown") === true });
}).catch(() => {});
void listen<boolean>("voice-orb", ({ payload }) => orbOpen.setState({ open: payload === true }));

export const orbShown = () => orbOpen.getState().open;

function VoiceButton() {
  const open = useStore(orbOpen, s => s.open);

  return <Button look="quiet" className="vo-btn" aria-label="Voice" aria-pressed={open} title="Voice" onClick={() => void invoke(open ? "voice_orb_close" : "voice_orb_open")}><Icon name="voice" /></Button>;
}

/// Puts the button in the top bar.
export function mountVoice() {
  void buildCapabilities().then(can => { if (can.voice) placeWindowParts({ voice: <VoiceButton /> }); });
}
