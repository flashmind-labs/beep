import { moveViews, type MoveStatus, type MoveView } from "./move-view.tsx";
// Moving the open session to another machine: the machine name in the head is
// a menu, a turn that runs waits (or is stopped), steps tick above the
// composer, and the lists say "laptop to studio". The records are in the
// mesh; the target says how far it is (`move-state.ts` holds the logic).

import { type AgentHost, type AgentRow, AG, ensureAgentHosts } from "../../stores/agents/agents-state.ts";
import { agentKey } from "../../stores/agents/conversation-state.ts";
import { type MoveProgress, type MoveRecord, type MoveTarget, canMove, going, movePct, moveRows, targetNote } from "../../stores/agents/move-state.ts";
import { isStarting } from "../../stores/agents/starting-state.ts";
import { moveStore, nameOf, onMoves, stateOf } from "../../stores/agents/move-store.ts";
import { sessionsRead } from "../../stores/agents/sessions.ts";
import { S } from "../../stores/bar/core.ts";
import { sessionProject } from "../project/sessionproject.ts";
import { placeOf } from "../../stores/agents/place.ts";
import { invoke } from "../../ui/tauri.ts";
import { latest, onShownChange, paneShown, STALE } from "../../ui/active.ts";
import type { HarnessesView } from "../../stores/settings/providers-state.ts";
import type { ProjectMachineRow } from "../../stores/project/projects-state.ts";

/// `agents`: the harnesses the session uses, with a chat's threads.
const UI = { targets: [] as MoveTarget[], agents: [] as string[], open: false, loading: false, error: "", errorSession: "" };
let warningTimer: ReturnType<typeof setTimeout> | null = null;
/// The menu's read of the machines; closing the menu drops it.
const menuRead = latest();
let menuSession = "";

function warn(s: AgentRow, error: unknown) {
  if (warningTimer !== null) clearTimeout(warningTimer);
  UI.error = String(error);
  UI.errorSession = s.id;
  warningTimer = setTimeout(() => { UI.error = ""; warningTimer = null; drawMove(); }, 5000);
}

/// How long a machine may take to say whether it takes the move.
const PROBE_MS = 3000;

/// `ask`, or `fallback` when it fails or takes longer than `PROBE_MS`.
function probe<T>(ask: Promise<T>, fallback: T): Promise<T> {
  return Promise.race([ask.catch(() => fallback), new Promise<T>(done => setTimeout(() => done(fallback), PROBE_MS))]);
}

const here = (s: AgentRow) => moveStore.getState().records.get(s.id);

/// When the window first saw each session's files coming, for their speed.
const filesSince = new Map<string, number>();

/// A move's first answer, before the target says anything.
const waiting = (sourceAway: boolean): MoveProgress => ({
  answer: "known", phase: "waiting", copied: 0, total: 0, source_away: sourceAway, reason: null, worktree: null, worktree_at: 0, worktrees: 0, edits_left: false, files_copied: 0, files_total: 0,
});

/// Draws the machine menu in the head and the move above the composer.
export function drawMove() {
  const s = AG.page?.session;
  if (!s) return;
  const key = agentKey(s);
  if (menuSession !== key) { menuSession = key; menuRead.cancel(); UI.open = false; UI.loading = false; UI.targets = []; closeOutside(); }
  const placed = !!sessionProject(s)?.name;
  const eligible = canMove(s) && !s.external && !s.assistant && !isStarting(s.id) && placed;
  const mid = going(stateOf(s.id)) && here(s)?.from === s.machine_id;
  moveViews.setState({
    key,
    menu: eligible ? {
      machine: s.machine_name, moving: mid, open: UI.open, loading: UI.loading,
      targets: UI.targets.map(target => ({ id: target.id, name: target.name, ...targetNote(target, UI.agents) })),
      toggle: () => { void toggle(s); }, pick: (id: string) => { const target = UI.targets.find(t => t.id === id); if (target) void start(s, target, false); },
    } : null,
    status: moveStatus(s),
  });
}

// The open session follows its move once its new machine lists it. Only while it has one
// do the session lists matter: any machine's session changes would read every machine.
const viewing = () => !!AG.open && S.view === "agent" && paneShown();
const following = () => {
  const s = AG.page?.session, phase = s ? stateOf(s.id)?.phase : null;
  return !!s && here(s)?.from === s.machine_id && phase !== "failed" && phase !== "cancelled";
};
// How far a move is, the target says, and arrives with the `moves` push.
// The lists arrive by the home push: a move or a session change draws the move again while one shows.
sessionsRead.add(() => { if (viewing() && following()) drawMove(); });
onMoves(() => { if (viewing()) drawMove(); });
const outside = () => { UI.open = false; menuRead.cancel(); closeOutside(); drawMove(); };

/// Closes the machine menu; false when it was not open.
export function closeMoveMenu() {
  if (!UI.open) return false;
  outside();
  return true;
}
// The center keeps a session's page while another view shows: hiding it closes the menu.
onShownChange(shown => { if (!shown) closeMoveMenu(); }, true);

/// Closes the menu and forgets the views, as when the session leaves the page.
export function closeMove() {
  // The click listener is there only while the menu is open.
  if (UI.open) closeOutside();
  UI.open = false; UI.loading = false; UI.targets = [];
  menuRead.cancel();
  menuSession = "";
  moveViews.setState({ key: "", menu: null, status: null }, true);
}

function closeOutside() { document.removeEventListener("click", outside); }
async function toggle(s: AgentRow) {
  UI.open = !UI.open;
  closeOutside();

  if (!UI.open) {
    menuRead.cancel();
    return drawMove();
  }

  UI.targets = []; UI.agents = [s.agent]; UI.loading = true;
  document.addEventListener("click", outside);
  drawMove();
  const found = await menuRead.run(targets(s));
  if (found === STALE || !UI.open || AG.page?.session.id !== s.id || AG.page.session.machine_id !== s.machine_id) return;
  UI.loading = false; UI.targets = found;
  drawMove();
}

/// The Antigravity installed on `machineId`, or null when it has none or cannot be asked.
async function agyOn(machineId: string): Promise<string | null> {
  const view = await invoke<HarnessesView | null>("agent_harnesses", { machineId, refresh: false }).catch(() => null);
  const agy = view?.harnesses.find(h => h.agent === "agy" && h.installed);
  return agy?.version ?? null;
}

/// What each machine's Antigravity is, with the one `from` runs, for the session's move.
async function agyVersions(from: string, ids: readonly string[]): Promise<Map<string, MoveTarget["agy"]>> {
  const [source, ...found] = await Promise.all([from, ...ids].map(agyOn));
  return new Map(ids.map((id, i) => [id, { here: found[i], from: source }]));
}

/// The machines of the mesh the session could go to, with what each has.
async function targets(s: AgentRow): Promise<MoveTarget[]> {
  const project = sessionProject(s)?.name;
  if (!project) return [];
  const [rows, hosts] = await Promise.all([
    invoke<ProjectMachineRow[] | null>("project_machines", { project }).catch(() => null),
    ensureAgentHosts().catch(() => [] as AgentHost[]),
  ]);
  const others = (rows ?? []).filter(m => m.id !== s.machine_id);
  // A node from before moves would ignore the move, so it is not offered. One
  // that cannot be asked (offline) is offered: it answers when it returns.
  // An offline one is not asked: the dial would only time out.
  const takes = await Promise.all(others.map(m => m.online ? probe(invoke<boolean>("session_move_probe", { machineId: m.id }), true) : Promise.resolve(true)));
  // An Antigravity session moves only between nodes that know how.
  const needsAgy = s.agent === "agy";
  const agy = needsAgy ? await agyVersions(s.machine_id, others.filter(m => m.online).map(m => m.id)) : new Map<string, MoveTarget["agy"]>();
  const sourceOld = needsAgy && !hosts.find(h => h.machine_id === s.machine_id)?.moves_agy;
  return others.map((m, i) => ({
    id: m.id,
    name: m.name,
    online: m.online,
    harnesses: hosts.find(h => h.machine_id === m.id)?.agents ?? [],
    checkout: !!m.folder,
    agy: agy.get(m.id),
    old: !takes[i] || sourceOld || (needsAgy && !hosts.find(h => h.machine_id === m.id)?.moves_agy),
  }));
}

/// Asks the machine to take the session over.
async function start(s: AgentRow, to: MoveTarget, stop: boolean) {
  UI.open = false; menuRead.cancel(); closeOutside();
  UI.error = "";

  try {
    const moved = await moveSession(s, to, stop);
    const records = new Map(moveStore.getState().records), progress = new Map(moveStore.getState().progress);
    records.set(moved.session, moved);
    progress.set(moved.session, waiting(!to.online));
    moveStore.setState({ records, progress });
  } catch (e) {
    warn(s, e);
  }

  drawMove();
}

function moveSession(s: AgentRow, to: MoveTarget, stop: boolean) {
  const project = sessionProject(s)?.name ?? "";
  // A session that worked in a worktree resumes in the project folder.
  const tree = placeOf(s);
  return invoke<MoveRecord>("session_move", {
    machineId: s.machine_id, to: to.id, agent: s.agent, session: s.id, project, cwd: tree?.linked ? tree.main : s.cwd,
    mode: null, model: s.model ?? null, stop,
  });
}

/// Takes the move back: a chat's with its threads', which were asked at once.
async function cancel(s: AgentRow) {
  const r = here(s), { records, progress } = moveStore.getState();
  const ids = r ? [...records.values()].filter(o => o.at === r.at && o.from === r.from).map(o => o.session) : [s.id];
  const results = await Promise.allSettled(ids.map(session => invoke("session_move_cancel", { session })));
  const failed = results.find(result => result.status === "rejected");
  if (failed) warn(s, failed.reason);
  const left = new Map(records), told = new Map(progress);
  for (const id of ids) { left.delete(id); told.delete(id); }
  moveStore.setState({ records: left, progress: told });
  drawMove();
}

function moveStatus(s: AgentRow): Parameters<typeof MoveStatus>[0] {
  const r = here(s), p = stateOf(s.id);
  let view: MoveView = { kind: "none" };
  if (UI.error && UI.errorSession === s.id) view = { kind: "warning", text: UI.error };
  else if (!r || r.from !== s.machine_id || !p || !going(p)) {
    if (p?.answer === "known" && p.phase === "failed" && r?.from === s.machine_id) view = { kind: "failed", text: `Move failed: ${p.reason ?? "the move did not finish"}. Still on ${s.machine_name}.` };
  } else {
    const to = nameOf(r.to), now = Date.now();
    if (p.phase === "files") filesSince.set(s.id, filesSince.get(s.id) ?? now); else filesSince.delete(s.id);
    const since = filesSince.get(s.id);
    if (p.phase === "waiting" && !p.source_away && (s.status === "working" || s.status === "asking")) view = { kind: "waiting", to };
    else view = { kind: "progress", to, cancelable: p.phase !== "resuming", rows: moveRows(p, s.machine_name, to, UI.targets.find(t => t.id === r.to)?.online ?? true, "session", since === undefined ? null : { since, now }), pct: movePct(p) };
  }
  return {
    view, cancel: () => { void cancel(s); },
    stop: () => { if (r) void start(s, UI.targets.find(t => t.id === r.to) ?? { id: r.to, name: nameOf(r.to), online: true, harnesses: [], checkout: true }, true); },
  };
}
