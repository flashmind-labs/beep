// The bar's page as a pane in the window: its header, and handoffs from
// other windows.
import { noteRecent } from "../../stores/project/projectrows.ts";
import { ensureMac } from "../../stores/machines/machine-store.ts";
import { placeOf } from "../../stores/agents/place.ts";
import { sessions } from "../../stores/agents/sessions.ts";
import { invoke } from "../../ui/tauri.ts";
import { changeListeners, type View } from "../../stores/bar/core.ts";
import { pane } from "../bar/pane.ts";
import type { CenterTarget } from "../../stores/project/projectwindow.ts";
import { type CenterView, type ViewHead } from "../../stores/center/state.ts";
import { currentLocation, drawTop, go } from "../../parts/center/nav.ts";
import { drawSide, paneOn } from "./sidebar.tsx";
import { Button } from "../../ui/kit.tsx";
import { ensureHome } from "../../parts/center/refresh.ts";
import { showNotices } from "../../screens/center/notices.tsx";
import { openSettings } from "../settings/sheet.ts";
import { debugPrompt } from "../../stores/report/report-state.ts";

/// Titles of the pane's views.
const PANE_TITLES: Record<View, [string, string]> = {
  settings: ["Settings", ""],
  machines: ["Settings", ""],
  waiting: ["Sessions", ""],
  agents: ["Coding agents", "On your machines"],
  agentnew: ["Start a coding agent", "It runs on your machine; follow it and answer it here"],
  agent: ["Coding agents", "Follow it and answer it here"],
};

function paneTitle(): ViewHead {
  const on = paneOn();
  const [title, sub] = on.view ? PANE_TITLES[on.view] : ["Beep", ""];
  // The phone hides the list's own header, so New sits in the page header there.
  if (on.view === "agents") return { title, sub, reactTools: <Button small className="ag-new-top" onClick={() => go("projects", { project: null })}>New</Button> };
  if (on.view === "agentnew") return { title, sub, reactTools: <Button small onClick={() => go("pane", "agents")}>All sessions</Button> };
  return { title, sub };
}

/// Mounts or tears down the shared live pane when Timeline opens a session beside its column.
export function setTimelinePane(on: boolean) {
  if (on) {
    pane.mounted(true);
  } else {
    pane.mounted(false);
    pane.leave();
  }
}

export const paneView: CenterView<"pane"> = {
  title: paneTitle,
  mount(_el, arg) {
    pane.mounted(true);
    const opened = pane.open(arg);
    if (arg && typeof arg === "object" && "draft" in arg) noteRecent(arg.draft.project);
    // The sidebar marks what shows, which a view that loads first knows only now.
    if (opened && typeof opened.then === "function") return opened.then(() => { drawTop(); drawSide(); });
    drawTop();
  },
  unmount() {
    pane.mounted(false);
    pane.leave();
  },
};

changeListeners.push(() => {
  drawTop();
  drawSide();
});

// ---------- Handoffs ----------

/// The Report a problem sheet's "Debug with an agent": the start form on this
/// Mac, when Beep may use it, with a prompt to look into Beep and file a report.
export async function debugWithAgent(text: string) {
  const mac = await ensureMac().catch(() => null);
  go("pane", { agentnew: { prompt: debugPrompt(text), at: mac?.enabled ? { machine: mac.id } : null } });
}

/// What the bar or tray asked the window to show, taken once.
export const readPending = () => invoke<CenterTarget | null>("center_pending").catch(() => null);

/// Shows what the bar or tray asked for, once; Home when nothing is waiting.
async function takePending(fallback: "home" | null) {
  showPending(await readPending(), fallback);
}

/// Whether `target` opens over the page on screen, and needs one behind it.
export const opensOver = (target: CenterTarget) => target === "settings" || target === "report" || target === "machines" || typeof target === "object" && "notice" in target;

/// Shows `target`, read with `readPending`; `fallback` when nothing was waiting.
export function showPending(target: CenterTarget | null, fallback: "home" | null) {
  if (target == null) return fallback && go(fallback);
  if (target === "home" || target === "instructions" || target === "providers" || target === "terminals" || target === "timeline") return go(target);

  // The report target: the Report a problem sheet over the page on screen.
  if (target === "report") {
    if (!currentLocation()) go("home");
    return void import("../../screens/report/report.tsx").then(m => m.openReport(document.body, debugWithAgent));
  }

  // A beep-node update's notification: Machines in Settings.
  if (target === "machines") {
    if (!currentLocation()) go("home");
    return openSettings("machines");
  }

  if (typeof target === "object" && "projects" in target) return go("projects", target.projects);

  // A notification's click: the page behind stays, the pane opens over it.
  if (typeof target === "object" && "notice" in target) {
    if (!currentLocation()) go("home");
    return showNotices();
  }

  if (typeof target === "object" && "agent" in target) {
    const row = sessions.find(s => s.machine_id === target.agent.machine_id && s.id === target.agent.id);
    const place = row?.place ?? target.agent.place ?? placeOf(target.agent);
    const agent = { ...(row ?? target.agent), ...(place ? { place } : {}), ...(target.agent.reviewer ? { reviewer: true } : {}) };
    go("pane", { agent });
    ensureHome();
    return;
  }

  go("pane", target);
  // Home is not on screen, but the sidebar counts come from it. After the
  // first load its topics keep them current.
  ensureHome();
}

let centerReady = false;
let pendingQueued = false;

export function markCenterReady() {
  centerReady = true;
  if (!pendingQueued) return;
  pendingQueued = false;
  void takePending(null);
}

void window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("center-open", () => {
  if (centerReady) void takePending(null);
  else pendingQueued = true;
});
