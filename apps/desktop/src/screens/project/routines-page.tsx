import { useSyncExternalStore, type ReactNode } from "react";
import { EmptyPanel, Section } from "../../ui/kit.tsx";
import { MACHINES, machinesChanged } from "../../stores/machines/machine-store.ts";
import { homeDataChanged, state } from "../../stores/center/state.ts";
import { routineRows, type RoutineRow, type RoutineView } from "../../stores/agentpane/routines-state.ts";
import type { SessionRow } from "../../stores/project/projects-state.ts";
import { RoutinesList } from "../../parts/session/routines-view.tsx";
import { useRoutineList } from "../../parts/session/routines.ts";
import { homeSessions } from "../center/homesessions.ts";

/// The rows of every machine's routines, with the chats they belong to and the project of each.
/// `sessions` adds to the Home list the chats a project page read.
export function routineRowsOf(byMachine: ReadonlyMap<string, readonly RoutineView[]>, sessions: readonly SessionRow[] = []): RoutineRow[] {
  const names = new Map((MACHINES.list ?? []).map(machine => [machine.id, machine.name]));

  return routineRows(byMachine, [...sessions, ...homeSessions()], names, state.home?.projects ?? []);
}

let homeVersion = 0;
const homeWatchers = new Set<() => void>();
const homeMoved = () => { homeVersion++; for (const watcher of homeWatchers) watcher(); };
homeDataChanged.follow(homeMoved);

/// Counts the changes of the chats, projects and machine names the rows are named from.
function watchHome(changed: () => void) {
  homeWatchers.add(changed);
  machinesChanged.add(homeMoved);

  return () => {
    homeWatchers.delete(changed);
    if (!homeWatchers.size) machinesChanged.delete(homeMoved);
  };
}

/// `routineRowsOf` for a view: it draws again when a node pushes its routines, and when the chats,
/// projects or machine names they are named from change.
export function useRoutineRows(sessions: readonly SessionRow[] = []): RoutineRow[] {
  useSyncExternalStore(watchHome, () => homeVersion);

  return routineRowsOf(useRoutineList(), sessions);
}

/// The routines of the chats in project `project`.
export function ProjectRoutines({ project, sessions }: { project: string; sessions: readonly SessionRow[] }) {
  const rows = useRoutineRows(sessions).filter(row => row.project === project);

  return <div className="cc-routines">{rows.length
    ? <Section title="Routines" count={rows.length}><RoutinesList rows={rows} /></Section>
    : <EmptyPanel text="No routines in this project's chats." />}</div>;
}

/// The routines of every chat, grouped by project.
export function AllRoutines() {
  const rows = useRoutineRows();
  if (!rows.length) return <EmptyPanel text="No routines yet. An agent makes one when you ask it to repeat a prompt." />;

  const groups = new Map<string, RoutineRow[]>();
  for (const row of rows) groups.set(row.project ?? "No project", [...groups.get(row.project ?? "No project") ?? [], row]);

  return <div className="cc-routines">{[...groups].map(([project, group]): ReactNode =>
    <Section key={project} title={project} count={group.length}><RoutinesList rows={group} /></Section>)}</div>;
}
