// Imported projects merged with the folders agents run in.
import { getItem, onStorageChange, setItem } from "../../ui/storage.ts";
import { parseRecent, touchRecent } from "./projectloads.ts";
import { mergeProjects, type Project } from "./projects-state.ts";
import { state } from "../center/state.ts";
import type { HomeView } from "../center/home-state.ts";

/// Imported projects merged with the folders agents run in.
export function projectRows() {
  const home = state.home;
  if (!home || (!home.running && !home.projects)) return null;
  // Home, the sidebar and the pages all ask on each draw; the answer only
  // changes with the lists it is made from.
  if (merged?.projects !== home.projects || merged.running !== home.running) {
    merged = { projects: home.projects, running: home.running, rows: mergeProjects(home.projects, home.running) };
  }
  return merged.rows;
}
let merged: { projects: HomeView["projects"]; running: HomeView["running"]; rows: Project[] } | undefined;

/// A project's checkout on each machine, for the start form.
export function projectPlaces(p: Project) {
  return p.machines.filter(m => m.folder).map(m => ({ machine: m.id, cwd: m.folder }));
}

/// The projects used last, newest first, kept for next time.
const RECENT_KEY = "beep.center.recentProjects";
let recent: string[] = parseRecent(getItem(RECENT_KEY));
onStorageChange(key => { if (key === null || key === RECENT_KEY) recent = parseRecent(getItem(RECENT_KEY)); });

export const recentProjects = (): readonly string[] => recent;

export function noteRecent(name: string) {
  recent = touchRecent(recent, name);
  setItem(RECENT_KEY, JSON.stringify(recent));
}
