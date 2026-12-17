import { useStore } from "zustand";
import { shell, sideCollapsed, SideIcon, toggleSide } from "./window-shell.tsx";

/// The button that folds the sidebar, or beside a project's session swaps it with the project's
/// sessions. The sidebar and the sessions each show it in the same place.
export function SideToggle() {
  const side = useStore(shell, s => s.side), collapsed = sideCollapsed(side);
  const label = side.rail ? (side.railHidden ? "Show the project's sessions" : "Show the sidebar") : collapsed ? "Expand sidebar" : "Collapse sidebar";
  return <button type="button" className="cc-side-toggle" title={label} aria-label={label} aria-expanded={!collapsed} onClick={toggleSide}><SideIcon /></button>;
}
