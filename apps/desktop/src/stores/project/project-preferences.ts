import { getItem, onStorageChange, setItem } from "../../ui/storage.ts";
import { parseProjectFilter, parseProjectSort, type ProjectFilter, type ProjectSort } from "./overview-state.ts";

const SORT_KEY = "beep.projects.sort";
const FILTER_KEY = "beep.projects.filter";

export function readProjectSort(): ProjectSort {
  return parseProjectSort(getItem(SORT_KEY));
}

export function saveProjectSort(sort: ProjectSort) {
  setItem(SORT_KEY, sort);
}

export function readProjectFilter(): ProjectFilter {
  return parseProjectFilter(getItem(FILTER_KEY));
}

export function saveProjectFilter(filter: ProjectFilter) {
  setItem(FILTER_KEY, filter);
}

const VISITS_KEY = "beep.projects.visited";
function readVisits(): Map<string, number> {
  try {
    const saved: unknown = JSON.parse(getItem(VISITS_KEY) ?? "{}");
    if (saved && typeof saved === "object") {
      return new Map(Object.entries(saved).filter((entry): entry is [string, number] => typeof entry[1] === "number" && Number.isFinite(entry[1])));
    }
  } catch { /* none kept */ }
  return new Map();
}
let visits = readVisits();
onStorageChange(key => { if (key === null || key === VISITS_KEY) visits = readVisits(); });
let visiting: string | null = null;

export const lastProjectVisit = (name: string): number | null => visits.get(name) ?? null;
export const leaveProject = () => { visiting = null; };

export function noteProjectVisit(name: string) {
  if (visiting === name) return;
  visiting = name;
  visits.set(name, Date.now());
  setItem(VISITS_KEY, JSON.stringify(Object.fromEntries(visits)));
}
