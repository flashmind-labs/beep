// The voice window: the card, and the voice session it owns. Entry: this file (dist/voice.js).
import "../../ui/window-defaults.ts";
import { followSkin } from "../../ui/skin.ts";
import { loadUiStorage } from "../../ui/storage.ts";
import { createRoot } from "react-dom/client";
import { VoiceCard } from "../../parts/voice/voice-card.tsx";
import { voice } from "../../parts/voice/voice.ts";

followSkin();
void loadUiStorage().catch(e => console.warn("ui storage:", e));
const root = document.getElementById("voice");
if (root) createRoot(root).render(<VoiceCard />);
void voice.open();
