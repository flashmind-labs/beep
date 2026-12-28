// The voice button in the command center's top bar, which opens or closes the voice window. In
// a browser tab there is no second window: the page shows the card itself.
import { useEffect } from "react";
import { createPortal } from "react-dom";
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import { placeWindowParts } from "../center/window-root.tsx";
import { Button } from "../../ui/kit.tsx";
import { Icon } from "../../ui/icons.tsx";
import { invoke, listen, buildCapabilities, useBuildCapabilities } from "../../ui/tauri.ts";
import { openScreen } from "../center/nav.ts";
import { VoiceCard } from "./voice-card.tsx";
import { voice } from "./voice.ts";

/// Whether the voice window is open, as Rust tells it.
const orbOpen = createStore<{ open: boolean }>(() => ({ open: false }));

void buildCapabilities().then(async can => {
  if (can.voice) orbOpen.setState({ open: await invoke<boolean>("voice_orb_shown") === true });
}).catch(() => {});
void listen<boolean>("voice-orb", ({ payload }) => orbOpen.setState({ open: payload === true }));

export const orbShown = () => orbOpen.getState().open;

/// The card in the page, which owns its session as the voice window's page does.
function VoicePanel() {
  useEffect(() => { void voice.open(); }, []);

  return <VoiceCard openKeys={() => openScreen({ screen: "settings", section: "creds" })} />;
}

function VoiceButton() {
  const open = useStore(orbOpen, s => s.open);
  const inPage = useBuildCapabilities(can => !can.app_window);
  const press = () => {
    if (!open) void invoke("voice_orb_open");
    // Ends the session with the card; a window of its own ends it as it closes.
    else if (inPage) voice.close();
    else void invoke("voice_orb_close");
  };

  return <>
    <Button look="quiet" className="vo-btn" aria-label="Voice" aria-pressed={open} title="Voice" onClick={press}><Icon name="voice" /></Button>
    {inPage && open && createPortal(<VoicePanel />, document.body)}
  </>;
}

/// Puts the button in the top bar.
export function mountVoice() {
  void buildCapabilities().then(can => { if (can.voice) placeWindowParts({ voice: <VoiceButton /> }); });
}
