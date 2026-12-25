import { useStore } from "zustand";
import { shell, sideCollapsed, SideIcon, toggleSide } from "./window-shell.tsx";

/// The button that folds the sidebar, or hides it beside a conversation.
export function SideToggle() {
  const collapsed = useStore(shell, s => sideCollapsed(s.side)), inChat = useStore(shell, s => s.side.inChat);
  const label = inChat ? "Hide sidebar" : collapsed ? "Expand sidebar" : "Collapse sidebar";
  return <button type="button" className="cc-side-toggle" title={label} aria-label={label} aria-expanded={!collapsed} onClick={toggleSide}><SideIcon /></button>;
}
