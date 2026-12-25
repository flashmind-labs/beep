import { useStore } from "zustand";
import { shell, sideCollapsed, SideIcon, toggleSide } from "./window-shell.tsx";

/// The button that folds the sidebar.
export function SideToggle() {
  const collapsed = useStore(shell, s => sideCollapsed(s.side)), label = collapsed ? "Expand sidebar" : "Collapse sidebar";
  return <button type="button" className="cc-side-toggle" title={label} aria-label={label} aria-expanded={!collapsed} onClick={toggleSide}><SideIcon /></button>;
}
