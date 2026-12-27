// A browser tab keeps some shortcuts for itself. Where the page runs in one, the app has none
// of them: it takes the event from its own handlers and leaves it to the browser.

import { APPLE } from "./platform.ts";
import { useBuildCapabilities } from "./tauri.ts";

/// The keys a browser keeps with its app modifier: tabs, windows, reload, the address and the
/// numbered tabs.
const KEPT = /^[wtnrl0-9]$/i;

export function browserKeeps(e: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey">, apple = APPLE) {
  return (apple ? e.metaKey : e.ctrlKey) && KEPT.test(e.key);
}

// Before every other listener. A terminal keeps the Control keys its shell reads, such as ⌃R.
if (!useBuildCapabilities.getState().app_window) window.addEventListener("keydown", e => {
  if (!browserKeeps(e)) return;
  if (e.ctrlKey && !e.metaKey && e.target instanceof Element && e.target.closest(".tm-term")) return;
  e.stopImmediatePropagation();
}, true);
