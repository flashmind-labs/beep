// The menu at the end of an open session's header: its side pane's tabs, what it has used, and
// its other actions.
import { useBuildCapabilities } from "../../ui/tauri.ts";
import { openMenu, type MenuItem } from "../../ui/menu.tsx";
import { toggleShortcuts } from "../../ui/shortcutsheet.tsx";
import { type AgentRow, AG, sessionUsage } from "../../stores/agents/agents-state.ts";
import { PANE } from "../../stores/bar/core.ts";
import { openInWindow } from "../../stores/bar/hints.ts";
import { WINDOWS } from "../../ui/platform.ts";
import { openSession } from "./open-state.ts";
import { newTerminal } from "./media.ts";
import { tabIds } from "./media-layout.ts";
import { focusTab } from "./pane-open.ts";
import { paneTabItem } from "./pane-tabs.ts";
import { sessionMenu } from "./sessionmenu.ts";
import { stashMessage } from "./stash.tsx";

/// Opens the menu of session `s` under the button clicked.
export function openHeadMenu(event: MouseEvent, s: AgentRow) {
  const button = event.target instanceof Element ? event.target.closest("button")?.getBoundingClientRect() : null;
  const at = button ? new MouseEvent("click", { clientX: button.left, clientY: button.bottom + 6 }) : event;
  const key = (mac: string, windows: string) => WINDOWS ? windows : mac;
  const used = AG.page?.usage ? sessionUsage(AG.page.usage) : null;
  const fact = (label: string, detail: string) => ({ label, detail, disabled: true, on: () => {} });
  const usage = [
    ...(used?.context ? [fact("Context", `${used.context.percent}% of ${used.context.size}`)] : []),
    ...(used?.tokens ? [fact("Tokens", used.tokens)] : []),
    ...(used?.spend ? [fact("Spend", used.spend)] : []),
  ];

  const items: MenuItem[] = [
    ...tabIds().map(id => paneTabItem(id)).filter(tab => !tab.closeIcon).map(tab => ({ label: tab.name, detail: tab.count ? String(tab.count) : undefined, on: () => focusTab(tab.id) })),
    { label: "New terminal", detail: useBuildCapabilities.getState().app_window ? key("⌘T", "Ctrl+T") : undefined, on: () => newTerminal() },
    ...(usage.length ? [{ kind: "separator" } as const, { kind: "section", label: "Used", items: usage } as const] : []),
    { kind: "separator" },
    { label: "Stash message", detail: key("⌃S", "Ctrl+S"), on: stashMessage },
    ...(PANE ? [] : [{ label: "Open in window", detail: key("⌘O", "Ctrl+O"), on: openInWindow }]),
    { label: "Keyboard shortcuts", detail: key("⌘/", "Ctrl+/"), on: toggleShortcuts },
    { label: "Conversation", chevron: true, on: () => void sessionMenu(at, s, openSession) },
  ];
  openMenu(at, s.title || "Conversation", items);
}
