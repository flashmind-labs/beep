import { invoke } from "../../ui/tauri.ts";
import type { TaskSession } from "./projectbar.ts";

const RETRY_MS = 60_000;

type Entry =
  | { kind: "checking"; promise: Promise<TaskSession | null>; listeners: Set<() => void> }
  | { kind: "checked"; session: TaskSession | null; at: number };

const keyOf = (project: string, title: string) => `${project}\0${title}`;

async function findByTitle(project: string, title: string): Promise<TaskSession | null> {
  return invoke<TaskSession | null>("project_task_session", { project, title });
}

/// Shared lookup cache for task sessions (`Review #N`, `Issue #N`, `Fix run #N`)
/// that fell past the first paginated page of project history.
export function createTaskSessionLookup(
  find: (project: string, title: string) => Promise<TaskSession | null> = findByTitle,
  now: () => number = () => Date.now(),
) {
  const lookups = new Map<string, Entry>();
  const pendingRedraws = new Set<() => void>();
  let redrawScheduled = false;

  function scheduleRedraws(listeners: Iterable<() => void>) {
    for (const listener of listeners) pendingRedraws.add(listener);
    if (redrawScheduled) return;
    redrawScheduled = true;
    queueMicrotask(() => {
      redrawScheduled = false;
      const batch = [...pendingRedraws];
      pendingRedraws.clear();
      for (const listener of batch) listener();
    });
  }

  function startLookup(project: string, title: string, redraw?: () => void): Promise<TaskSession | null> {
    const key = keyOf(project, title);
    const saved = lookups.get(key);
    if (saved?.kind === "checking") {
      if (redraw) saved.listeners.add(redraw);
      return saved.promise;
    }

    const listeners = new Set<() => void>(redraw ? [redraw] : []);
    const promise = find(project, title).catch(() => null).then(session => {
      // Only overwrite if this entry was not invalidated or replaced while in flight.
      if (lookups.get(key)?.kind === "checking") {
        lookups.set(key, { kind: "checked", session, at: now() });
        if (session) scheduleRedraws(listeners);
      }
      return session;
    });
    lookups.set(key, { kind: "checking", promise, listeners });
    return promise;
  }

  function lookup(project: string, title: string, redraw: () => void): TaskSession | null {
    const saved = lookups.get(keyOf(project, title));
    if (saved?.kind === "checked") {
      if (saved.session !== null || now() - saved.at < RETRY_MS) return saved.session;
    } else if (saved?.kind === "checking") {
      saved.listeners.add(redraw);
      return null;
    }
    void startLookup(project, title, redraw);
    return null;
  }

  function resolve(project: string, title: string): Promise<TaskSession | null> {
    const saved = lookups.get(keyOf(project, title));
    if (saved?.kind === "checked" && (saved.session !== null || now() - saved.at < RETRY_MS)) {
      return Promise.resolve(saved.session);
    }
    return startLookup(project, title);
  }

  function remember(project: string, title: string, session: TaskSession) {
    lookups.set(keyOf(project, title), { kind: "checked", session, at: now() });
  }

  function forgetTitle(title: string) {
    const suffix = `\0${title}`;
    for (const key of [...lookups.keys()]) {
      if (key.endsWith(suffix)) lookups.delete(key);
    }
  }

  function forgetAll() {
    lookups.clear();
  }

  return { lookup, resolve, remember, forgetTitle, forgetAll };
}

export const taskSessions = createTaskSessionLookup();
