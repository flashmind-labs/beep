// The routines of the open session and of every machine, as the nodes push them, and Cancel for each.
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { subscribeEach, topic } from "../../ui/mesh-events.ts";
import { normalizeTopic } from "../../ui/topic-state.ts";
import { TopicValues } from "../../ui/topic-values-state.ts";
import { invoke } from "../../ui/tauri.ts";
import { reason } from "../../ui/format.ts";
import { MACHINES, machinesChanged } from "../../stores/machines/machine-store.ts";
import { hasRoutine, parseRoutines, type RoutineView } from "../../stores/agentpane/routines-state.ts";

/// The lists of the sessions seen lately, so one shows at once when its conversation opens again.
const lists = new TopicValues<RoutineView[]>(parseRoutines, 32);

/// Cancels a routine of a session on a machine, and says which are going and why one failed. The
/// row leaves with the node's next push.
export function useRoutineCancel() {
  const [cancelling, setCancelling] = useState<ReadonlySet<string>>(new Set());
  const [error, setError] = useState("");

  const cancel = useCallback((machine: string, session: string, id: string) => {
    setCancelling(was => new Set(was).add(id));
    setError("");
    invoke("agent_cancel_routine", { machineId: machine, session, id })
      .catch(e => setError(reason(e)))
      .finally(() => setCancelling(was => { const next = new Set(was); next.delete(id); return next; }));
  }, []);

  return { cancelling, cancel, error };
}

/// The routines of `session` on `machine`, and a cancel that leaves the row to the node's next push, with why one failed.
export function useRoutines(machine: string, session: string) {
  const [list, setList] = useState<RoutineView[]>([]);
  const { cancelling, cancel: cancelOne, error } = useRoutineCancel();

  useEffect(() => {
    setList([]);
    if (!machine || !session) return;

    return lists.watch(machine, topic("routines", session), setList);
  }, [machine, session]);

  const cancel = useCallback((id: string) => cancelOne(machine, session, id), [cancelOne, machine, session]);

  return { list, cancelling, cancel, error };
}

// ----- Every routine of every machine -----

const LIST_TOPIC = topic("routine-list");
/// The routines each machine's node pushed on its `routine-list` topic, by machine id. A machine
/// from before the topic has none.
let byMachine: ReadonlyMap<string, RoutineView[]> = new Map();
const watchers = new Set<() => void>();
let unfollow: (() => void) | null = null;

/// Forgets the routines of machines the fleet no longer lists.
function dropGone() {
  if (!MACHINES.list) return;

  const here = new Set(MACHINES.list.map(machine => machine.id));
  const kept = [...byMachine].filter(([id]) => here.has(id));
  if (kept.length === byMachine.size) return;

  byMachine = new Map(kept);
  for (const watcher of watchers) watcher();
}

/// Follows the list while anything watches it: the first watcher subscribes, the last unsubscribes.
function watchList(changed: () => void) {
  watchers.add(changed);
  machinesChanged.add(dropGone);
  dropGone();
  unfollow ??= subscribeEach(LIST_TOPIC, event => {
    // The topic's own update, not an answer to a query.
    if (event.query != null || normalizeTopic(event.topic) !== LIST_TOPIC) return;
    const routines = parseRoutines(event.data);
    if (routines === null) return;

    byMachine = new Map(byMachine).set(event.machine_id, routines);
    for (const watcher of watchers) watcher();
  });

  return () => {
    watchers.delete(changed);
    if (watchers.size) return;
    machinesChanged.delete(dropGone);
    unfollow?.();
    unfollow = null;
  };
}

/// The routines of every machine as last pushed, for code that is not a view. A view calls `useRoutineList`.
export const routineSnapshot = () => byMachine;

/// The routines of every machine while the view shows.
export function useRoutineList() {
  return useSyncExternalStore(watchList, routineSnapshot);
}

/// Whether `session` on `machine` has a routine.
export function useHasRoutine(machine: string, session: string) {
  return hasRoutine(useRoutineList(), machine, session);
}
