// Commands the session left running, as the node pushes them while its pane shows.
// `RunningPane` in running-view.tsx draws `runningModel`.
import { createStore } from "zustand";
import type { RunningActions, RunningModel } from "./running-view.tsx";
import { refreshTopicSubscriptions, topic } from "../../ui/mesh-events.ts";
import { TopicValues } from "../../ui/topic-values-state.ts";
import { loopbackUrl, parseProcesses, runningTrees, type ProcessesValue, type RunningContainer, type RunningProcess } from "../../stores/agentpane/running-state.ts";
import { paneSession, redraw, type PaneSession } from "../../stores/agentpane/pane-state.ts";
import { shellSize } from "./media-layout.ts";
import { viewKey } from "../../stores/agentpane/view-memory.ts";
import { paneShown } from "../../ui/active.ts";
import { buildCapabilities, invoke } from "../../ui/tauri.ts";
import { showFailure } from "../../ui/failbanner-view.tsx";
import type { AgentTask } from "../../stores/agents/agents-state.ts";
import { AGENT_ACTIVE } from "../../stores/agents/sessionmenu-state.ts";
import { sessions, sessionsRead } from "../../stores/agents/sessions.ts";
import { runs, transcriptKey, transcripts } from "../../stores/agents/transcript-cache-state.ts";
import { readError } from "../../stores/agentpane/read-file.ts";

let key = "";
let unfollow: (() => void) | undefined;
/// The lists of the sessions seen lately, so one shows at once when its conversation opens again.
const lists = new TopicValues<ProcessesValue>(parseProcesses, 32);
let list: RunningProcess[] = [];
let containers: RunningContainer[] = [];
let error = "";
/// Set while `syncSession` takes the kept list, which its caller draws.
let syncing = false;
/// Set once the current session's live process snapshot has arrived.
let primed = false;
let lastWanted = false;

/// The Stop clicks of the background commands the session's agent runs, which the Running tab lists
/// above its processes. The commands are the open session's `transcripts` extras; the log shows only
/// their count.
export interface BackgroundStops { stopping: ReadonlySet<string>; stop(id: string): void }
export const backgroundStops = createStore<BackgroundStops>(() => ({ stopping: new Set(), stop() {} }));

/// The tasks asked to stop, as the open log draws them; the one place that changes `backgroundStops`.
export function publishBackgroundStops(next: BackgroundStops) {
  const before = backgroundStops.getState().stopping;
  if (next.stop === backgroundStops.getState().stop && next.stopping.size === before.size && [...next.stopping].every(id => before.has(id))) return;
  backgroundStops.setState(next, true);
}

/// The key of session `s` in the Running tab.
export const sessionKey = (s: { machine_id: string; id: string } | null | undefined) => s ? viewKey(s.machine_id, s.id) : "";

/// The key of the session the pane shows in `transcripts`, or null.
export const paneKey = () => {
  const s = paneSession();
  return s ? transcriptKey({ machine_id: s.machine_id, agent: s.agent, session: s.id }) : null;
};

/// The background commands of the session the pane shows, from what its follow last said.
export function paneTasks(tasks: readonly AgentTask[] = transcripts.tasks(paneKey() ?? "")) {
  return tasks.filter(runs);
}

/// The pane's count of commands when last drawn: the tab shows while there are some, and its count
/// follows at once.
let drawnTasks = 0;
sessionsRead.add(syncWanted);
transcripts.subscribe(() => {
  syncWanted();
  if (paneTasks().length !== drawnTasks) redraw();
});

/// What the view draws, for the session the pane shows.
export const runningModel = createStore<{ model: RunningModel; actions: RunningActions } | null>(() => null);
const stopping = new Set<number>();
/// The containers asked to stop, by Docker id.
const stoppingContainers = new Set<string>();
/// Rows whose whole command shows, by pid.
const whole = new Set<number>();

function syncSession() {
  const s = paneSession();
  const next = sessionKey(s);
  if (key === next) return;
  key = next;
  unfollow?.();
  unfollow = undefined;
  list = [];
  containers = [];
  error = "";
  runningModel.setState(null, true);
  stopping.clear();
  stoppingContainers.clear();
  primed = false;
  lastWanted = false;
  if (!s?.id || s.external) return;

  // The kept list is applied before this returns, with no draw: the caller draws.
  syncing = true;
  lastWanted = wanted();
  unfollow = lists.watch(s.machine_id, topic("processes", s.id), update, wanted);
  syncing = false;
  if (list.length || containers.length || error) queueMicrotask(() => { if (key === next) { render(); redraw(); } });
}

/// Takes a pushed list. A node that could not list keeps the last one on screen with the reason.
function update(value: ProcessesValue) {
  const count = list.length + containers.length;

  if (value.kind === "list") {
    list = value.processes;
    containers = value.containers;
    error = "";
  } else {
    error = value.message;
  }

  if (!syncing) {
    primed = true;
    syncWanted();
  }

  if (syncing || !visible()) return;
  render();
  if (list.length + containers.length !== count) redraw();
}

export function runningCount() {
  syncSession();
  syncWanted();
  drawnTasks = paneTasks().length;
  return runningTrees(list).length + containers.length + drawnTasks;
}

const visible = () => paneShown() && shellSize().width > 0;

function wanted() {
  if (!visible()) return false;
  if (!primed || list.length > 0 || containers.length > 0) return true;
  const s = paneSession();
  if (!s) return false;
  const row = sessions.find(item => item.machine_id === s.machine_id && item.id === s.id);
  const page = transcripts.get(paneKey() ?? "")?.page.session;
  return AGENT_ACTIVE.has(row?.status) || AGENT_ACTIVE.has(page?.status);
}

function syncWanted() {
  const now = wanted();
  if (now === lastWanted) return;
  lastWanted = now;
  refreshTopicSubscriptions();
}

// The list changed while the pane was hidden: it draws now.
window.addEventListener("agent-pane-shown", () => { syncSession(); render(); });

const actions: RunningActions = {
  open: port => void openPort(port),
  toggle: pid => {
    if (!whole.delete(pid)) whole.add(pid);
    render();
  },
  stop: (pids, ids) => void stopAll(pids, ids),
};

function render() {
  const session = paneSession();
  if (!session || key !== sessionKey(session)) return;
  runningModel.setState({ model: { processes: list, containers, stopping: new Set(stopping), stoppingContainers: new Set(stoppingContainers), whole: new Set(whole), machine: session.machine_name, error }, actions }, true);
}

/// Opens `url` in the browser, forwarding loopback ports from `machineId` first.
export async function openMachineUrl(machineId: string | null | undefined, url: string, onError?: (message: string) => void) {
  const target = machineId ? loopbackUrl(url) : null;
  if (target && !(await buildCapabilities()).forwards) {
    (onError ?? showFailure)(`${new URL(url).host} opens only on that machine.`);
    return;
  }
  if (!target || !machineId) {
    await invoke("open_url", { url }).catch(e => {
      if (onError) onError(readError(e));
      else console.warn("opening a link:", e);
    });
    return;
  }

  try {
    const local = await invoke<number>("machine_forward_port", { machineId, port: target.port });
    await invoke("open_url", { url: target.withPort(local) });
  } catch (e) {
    if (onError) onError(readError(e));
    else console.warn("opening a forwarded link:", e);
  }
}

/// Another machine's port opens through a forward to this computer, on the same port when it is free.
async function openPort(port: number) {
  const s = paneSession(), asked = key;
  if (!s) return;

  await openMachineUrl(s.machine_id, `http://localhost:${port}/`, message => {
    if (key !== asked) return;
    error = message;
    render();
  });
}

/// Stops processes `pids` and containers `ids` together, and shows every failure.
async function stopAll(pids: number[], ids: string[]) {
  const asked = key;
  const failed = (await Promise.all([pids.length ? stop(pids) : [], ids.length ? stopContainers(ids) : []])).flat();
  if (key !== asked) return;
  error = failed.join(" ");
  render();
  redraw();
}

async function stopEach<T>(
  items: T[],
  pending: Set<T>,
  batch: number,
  stop: (s: Readonly<PaneSession>, item: T) => Promise<unknown>,
  drop: (s: Readonly<PaneSession>, item: T) => void,
) {
  const s = paneSession(), asked = key;
  if (!s) return [];
  for (const item of items) pending.add(item);
  error = "";
  render();
  const failed: string[] = [];

  for (let i = 0; i < items.length; i += batch) {
    if (key !== asked) return failed;
    await Promise.all(items.slice(i, i + batch).map(async item => {
      try {
        await stop(s, item);
        if (key === asked) drop(s, item);
      } catch (e) { failed.push(readError(e)); }
      finally { if (key === asked) pending.delete(item); }
    }));
  }

  return failed;
}

// Keep a large list from opening an unbounded number of mesh streams.
function stop(pids: number[]) {
  return stopEach(
    pids,
    stopping,
    4,
    (s, pid) => invoke("agent_stop_process", { machineId: s.machine_id, session: s.id, pid }),
    (s, pid) => {
      list = list.filter(p => p.pid !== pid);
      lists.put(s.machine_id, topic("processes", s.id), { kind: "list", processes: list, containers });
    },
  );
}

/// Docker gives each container ten seconds to end, so they stop together.
function stopContainers(ids: string[]) {
  return stopEach(
    ids,
    stoppingContainers,
    ids.length,
    (s, id) => invoke("agent_stop_container", { machineId: s.machine_id, session: s.id, id }),
    (s, id) => {
      containers = containers.filter(c => c.id !== id);
      lists.put(s.machine_id, topic("processes", s.id), { kind: "list", processes: list, containers });
    },
  );
}
