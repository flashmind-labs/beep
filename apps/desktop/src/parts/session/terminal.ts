// Terminals in a coding agent session's pane: a shell on the session's machine
// in its folder, kept running by the node like any terminal (Home lists it
// under the machine).

import { attachLive, changeTerminalLink, leaveLive, newView, Replay, START_SIZE, terminalFollowing, wireLiveScreen, type LiveStream, type Screen, type TerminalLink, type TerminalRow } from "../../stores/terminals/terminal-state.ts";
import { indexedChannel, invoke } from "../../ui/tauri.ts";
import { onShownChange } from "../../ui/active.ts";

/// One terminal tab.
export interface PaneTerm extends LiveStream {
  row: TerminalRow;
  /// Its shell exited, or its machine no longer has it.
  onEnd: () => void;
  /// How it stands changed.
  onLink: () => void;
  /// Esc was typed in it: the conversation's input takes the keys.
  onEscape: () => void;
}

/// Where a new terminal starts: a machine and folder, and the project it
/// belongs to ("" for none), which lists it on the project's page.
export interface TermPlace {
  machine_id: string;
  machine_name: string;
  cwd: string;
  name: string;
  project: string;
  session_id?: string;
}

type TermHooks = Pick<PaneTerm, "onEnd" | "onLink" | "onEscape">;

/// Starts a shell at `place` and attaches to it.
export async function openTerm(place: TermPlace, hooks: TermHooks): Promise<PaneTerm> {
  const row = await invoke<TerminalRow>("terminal_open", {
    terminal: { project: place.project, machineId: place.machine_id, name: place.name, command: "", cwd: place.cwd, sessionId: place.session_id ?? null, ...START_SIZE },
  });
  return followTerm(row, hooks, true);
}

/// Associates terminal `id` with coding agent session `sessionId`.
export function bindTermSession(id: string, sessionId: string): Promise<void> {
  return invoke("terminal_bind_session", { id, sessionId });
}

/// Follows terminal `row`, one that already runs, in a tab; `opened` when
/// this tab just started it.
export async function followTerm(row: TerminalRow, hooks: TermHooks, opened = false): Promise<PaneTerm> {
  const { makeScreen } = await import("../terminals/termview.ts");
  const t = paneTerm(row, makeScreen(), hooks, opened);
  attach(t);
  return t;
}

/// Terminal `row` on `screen`, with typing and resizes wired to it; not
/// attached yet.
export function paneTerm(row: TerminalRow, screen: Screen, hooks: TermHooks, opened = false): PaneTerm {
  const t: PaneTerm = { row, screen, link: { kind: "detached" }, next: 0, view: newView(), sent: null, replay: new Replay(opened), ...hooks };
  wireLiveScreen(t, row.id, invoke);
  screen.onEscape(() => t.onEscape());
  follow(t);
  return t;
}

const tabs = new Set<PaneTerm>();
let watching = false;

function follow(t: PaneTerm) {
  tabs.add(t);
  if (watching || typeof document === "undefined") return;
  watching = true;
  onShownChange(shown => {
    for (const tab of tabs) {
      if (shown) { if (tab.link.kind === "paused") attach(tab); }
      else if (terminalFollowing(tab.link)) leave(tab, { kind: "paused" });
    }
  }, true);
}

/// Follows `t` from where its screen got to, until it ends or is detached.
export function attach(t: PaneTerm, tries = 0) {
  attachLive(t, t.row.id, {
    invoke,
    channel: indexedChannel,
    onAttaching: () => t.onLink(),
    onLink: () => t.onLink(),
    onExit: () => t.onEnd(),
    onRowState: (state, code) => { t.row = { ...t.row, state, code }; },
  }, tries);
}

/// Stops following `t` here; it keeps running on its machine.
export function detachTerm(t: PaneTerm) {
  if (t.link.kind !== "disposed" && t.link.kind !== "closing") leave(t, { kind: "detached" });
}

function leave(t: PaneTerm, link: TerminalLink) {
  leaveLive(t, t.row.id, link, invoke);
}

/// Detaches `t` and lets go of its screen.
export function dropTerm(t: PaneTerm) {
  if (t.link.kind === "disposed") return;
  tabs.delete(t);
  leave(t, { kind: "disposed" });
  t.screen.dispose();
}

/// Stops `t`'s shell on its machine and lets go of its screen. The tab
/// stops following it first, so the end the stop causes is not taken for
/// one of its own; when the stop fails it follows it again.
export function killTerm(t: PaneTerm): Promise<void> {
  const was = t.link;
  if (was.kind === "closing") return was.completion;

  const completion = Promise.resolve().then(stop);
  if (was.kind !== "disposed") {
    leave(t, { kind: "closing", completion });
    t.onLink();
  }
  return completion;

  async function stop() {
    try {
      await invoke("terminal_close", { id: t.row.id });
    } catch (e) {
      if (t.link.kind === "closing") {
        if (terminalFollowing(was)) {
          changeTerminalLink(t, { kind: "detached" });
          attach(t);
        } else {
          changeTerminalLink(t, was);
          t.onLink();
        }
      }

      throw e;
    }

    dropTerm(t);
  }
}

/// Forgets an ended terminal on its machine, as Home does.
export function forgetTerm(t: PaneTerm) {
  dropTerm(t);
  invoke("terminal_close", { id: t.row.id }).catch(e => console.warn("closing an ended terminal:", e));
}

/// The footer line of a terminal tab.
export function termStatus(t: PaneTerm, machine: string) {
  switch (t.link.kind) {
    case "attaching": return t.link.tries ? `Reconnecting to ${machine}…` : "Attaching…";
    case "retrying": return `Reconnecting to ${machine}…`;
    case "attached": return `${machine} · what you type goes there`;
    case "closing": return "Closing…";
    case "paused":
    case "disposed":
    case "detached": return "Detached: it keeps running";
    case "view_only":
    case "ended": return t.row.state === "offline" ? `${machine} is offline; it may still run there` : "Ended";
  }
}
