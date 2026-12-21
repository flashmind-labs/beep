import "../../stores/agents/copy-markdown.ts";
import "./bar-app.tsx";
import "../center/screens.ts";
import { initConversationSwitcher } from "../../parts/session/conversation-switcher.tsx";
import { openSession } from "../../parts/session/open-state.ts";
import "../../parts/session/diagrams.tsx";
// bar/: the bar's page, its views, keys and hints, and the pane
// the command center embeds it as. Entry: this file (dist/app.js).
// The bar: the popover the Option double tap opens.
import "../../ui/window-defaults.ts";
import "../../ui/zoom.ts";
import { followSkin } from "../../ui/skin.ts";
import { guardClicks } from "../../ui/clickguard.ts";
import { followToolUpdates } from "../../screens/machines/machines.tsx";
import { perfView } from "../../ui/perf.ts";
followSkin();
guardClicks();
followToolUpdates();
perfView("bar");
initConversationSwitcher({ open: session => openSession(session) });
import "./events.ts";
import { show } from "./views.ts";
import { loadViewMemory } from "../../stores/agentpane/view-memory.ts";
import { loadUiStorage } from "../../ui/storage.ts";

void loadUiStorage().catch(e => console.warn("ui storage:", e));
void loadViewMemory().catch(e => console.warn("view memory:", e));
show(null);
