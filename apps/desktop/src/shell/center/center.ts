// The window renders first, so modules that load after it find its elements.
import "../../ui/tabkeys.ts";
import { ensureMac } from "../../stores/machines/machine-store.ts";
import "../bar/bar-app.tsx";
import "../../parts/center/window-root.tsx";
import { isMobile, onPhone, WINDOWS } from "../../ui/platform.ts";
import { initConversationSwitcher } from "../../parts/session/conversation-switcher.tsx";
// center/: the command center window: sidebar, Home, palette, usage pill and
// the window's shared state (state.ts). Entry: this file (dist/center.js).
import "../../ui/window-defaults.ts";
import "../../ui/zoom.ts";
import { followTab } from "./tab.ts";
import { initMobile } from "./mobile.tsx";
import { toggleSide, toggleSideHidden } from "../../parts/center/window-shell.tsx";
import { closeFocusedTab } from "../../parts/session/media.ts";
import { isCloseKey, isZoomKey } from "../../stores/agentpane/media-state.ts";
import { isNewKey } from "../../stores/terminals/newkey-state.ts";
import { allTerms } from "../../parts/center/allterms.ts";
import { buildCapabilities, invoke, listen, useBuildCapabilities } from "../../ui/tauri.ts";
import { initPalette, openPalette } from "./palette.tsx";
import type { ProjectPaletteScope } from "./palette-rank.ts";
import { windowRequests } from "../../stores/bar/core.ts";
import { seed, type CachedViews } from "../../stores/center/cached.ts";
import { mainTarget, savedWindowSession, setCurrentWindowAlone, setOpenWindows, windowTitle, type Alone, type CenterTarget } from "../../stores/project/projectwindow.ts";
import type { AgentSession } from "../../stores/agents/agents-state.ts";
import { ensureSessions, nextSessions } from "../../stores/agents/sessions.ts";
import { sessionVisible } from "../../stores/agents/closing.ts";
import { mountUsage } from "../../screens/center/usage.tsx";
import { mountNotices } from "../../screens/center/notices.tsx";
import { pairing } from "../../screens/center/pairing.tsx";
import { windowCommand } from "../../ui/windowkeys.ts";
import { mountVoice } from "../../parts/voice/voice-button.tsx";
import { state, pagesAccount, keepPagesFile, listsChanged, sessionsChanged, sessionsDue, sessionsOf } from "../../stores/center/state.ts";
import { draw, homeTab, jump } from "../../screens/center/home.tsx";
import { openDetachedWindow } from "./views.tsx";
import { windowHistory } from "../../stores/center/window-router.ts";
import { currentLocation, windowAlone, aloneProject, go, goHistory, hasHistory, openFromMain } from "../../parts/center/nav.ts";
import { drawSide, paneOn, projectHere } from "./sidebar.tsx";
import { openProjects, addProject, openAddMachine } from "../../parts/project/addflow.ts";
import { openProjectWindow } from "../../parts/project/projectops.ts";
import { projectRows, recentProjects } from "../../stores/project/projectrows.ts";
import { projectName } from "../../stores/project/projects-state.ts";
import { projectRef } from "../../stores/project/localid.ts";
import { shortName } from "../../stores/project/agent.ts";
import { loadSessions } from "../../parts/project/sessionsload.ts";
import { terms, thr } from "../../parts/project/stores.ts";
import { sortedPrs } from "../../parts/project/threads.ts";
import { teamNote } from "../../parts/project/team.ts";
import { openProjectHarnesses } from "../../parts/project/project-harnesses.tsx";
import { escUp } from "../../stores/center/escup-state.ts";
import { runningKey } from "../../stores/agents/running-state.ts";
import { itemScroll, setHeroCard, trackpadSwipe, withMove } from "../../ui/motion.ts";
import { pa, projectChanged } from "../../stores/project/barstate.ts";
import { AG, type AgentRow } from "../../stores/agents/agents-state.ts";
import { debugWithAgent, markCenterReady, readPending, showPending } from "./pane.tsx";
import { homeCached, refresh } from "../../parts/center/refresh.ts";
import { openSettings, embedView, unembedView, closeSettings, openMachineSettings, openAgentSettings } from "../settings/sheet.ts";
import { openProjectSkills } from "../../screens/project/project-skills.tsx";
import { followSkin, frontLayout } from "../../ui/skin.ts";
import { guardClicks } from "../../ui/clickguard.ts";
import { keepConnecting } from "../../parts/machines/machine-state.ts";
import { followToolUpdates } from "../../screens/machines/machines.tsx";
import { dialogOpen } from "../../ui/parts.tsx";
import { startupDrawn, startupStage } from "../../ui/perf.ts";
import { dropKeptFrame, followHomeFrame } from "../../screens/center/home-frame.ts";
import { loadViewMemory } from "../../stores/agentpane/view-memory.ts";
import { projectsByUse } from "../../stores/center/sidebar-state.ts";
import { loadUiStorage } from "../../ui/storage.ts";

const showShortcuts = () => void import("../../ui/shortcutsheet.tsx").then(m => m.toggleShortcuts());
const showReport = () => void import("../../screens/report/report.tsx").then(m => m.openReport(document.body, debugWithAgent));

let diagramsLoaded = false;
const ensureDiagrams = () => {
  if (diagramsLoaded) return;
  diagramsLoaded = true;
  void import("../../parts/session/diagrams.tsx");
};
document.addEventListener("animationstart", e => { if (e.animationName === "diagram-found") ensureDiagrams(); });
if (document.getElementsByClassName("language-mermaid").length) ensureDiagrams();

startupStage("scripts run");
followSkin();
followHomeFrame();
guardClicks();
followToolUpdates();
initConversationSwitcher({
  current: () => currentLocation()?.view === "pane" && paneOn().view === "agent" && !AG.draft ? AG.page?.session ?? null : null,
  rows: () => (state.home?.running ?? []).filter(row => row.kind === "agent"),
  // The next conversation slides in, and Back from it returns to that session's card.
  open: agent => { setHeroCard(runningKey(agent)); withMove("next", () => { go("pane", { agent }); }); },
});

// ---------- Keys ----------

initMobile();
itemScroll();
// A browser navigates by its own swipe and buttons, and the app follows its history.
if (useBuildCapabilities.getState().app_window) {
  trackpadSwipe({ has: to => !dialogOpen() && hasHistory(to === "forward"), go: to => { goHistory(to === "forward"); } });
  // A mouse's back (3) and forward (4) side buttons step like ⌘[ and ⌘]; the webview does not navigate itself.
  for (const type of ["mousedown", "mouseup"] as const) document.addEventListener(type, e => {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    if (type === "mouseup" && !dialogOpen()) goHistory(e.button === 4);
  }, true);
} else followTab(openNotified);
mountUsage(onPhone() ? null : () => openSettings("usage"));

function paletteScope(): ProjectPaletteScope<AgentRow> | null {
  const project = aloneProject();
  if (!project) return null;
  const row = projectRows()?.find(r => r.name === project) ?? null;
  const pid = projectRef(project).project_id;
  const prs = thr.prs(pid);
  return {
    project,
    label: row ? projectName(row) : shortName(project),
    imported: row ? row.imported : true,
    board: frontLayout("project") === "board",
    hasTeam: !isMobile() && teamNote(project) !== null,
    hasCheckout: !!row?.machines.length,
    folders: row?.machines ?? [],
    prs: prs ? sortedPrs(prs) : null,
    issues: thr.issues(pid) ?? null,
    terminals: terms.list(project) ?? null,
    sessions: sessionsOf(project)?.filter(sessionVisible) ?? null,
  };
}

function preparePaletteScope(project: string) {
  const row = projectRows()?.find(r => r.name === project) ?? null;
  if (row && !row.imported) return;
  const pid = projectRef(project).project_id;
  thr.ensure(pid);
  if (terms.list(project) === undefined) terms.load(project);
  if (sessionsOf(project) === undefined || sessionsDue.has(project)) void loadSessions(project);
}

function openProjectTerminal() {
  const to = projectHere();
  const project = to?.project ?? aloneProject();
  if (!project) return;
  const machine = to?.machine ?? state.home?.projects?.find(p => p.name === project)?.machine_id ?? null;
  go("pane", { draft: { project, machine, terminal: true } });
}

initPalette({
  go, jump, scope: paletteScope, prepareScope: preparePaletteScope,
  followScope: redraw => {
    projectChanged.follow(redraw);
    listsChanged.follow(redraw);
    sessionsChanged.follow(project => { if (project === null || project === aloneProject()) redraw(); });
  },
  settings: openSettings, providers: () => go("providers"),
  project: name => openFromMain({ view: "projects", arg: { project: name } }, name),
  session: (agent, project) => openFromMain({ view: "pane", arg: { agent } }, project),
  projects: () => void openProjects(null), terminals: () => void go("terminals"), timeline: onPhone() ? undefined : () => { if (!isMobile()) void go("timeline"); },
  newSession: newAgentHere, newTerminal: openProjectTerminal,
  addProject, joinTeam: onPhone() ? undefined : () => void import("../../screens/project/teamjoin.tsx").then(t => t.openTeamJoin(null)),
  addMachine: openAddMachine, shortcuts: showShortcuts, report: showReport,
  branches: name => openFromMain({ view: "projects", arg: { project: name, tile: "branches" } }, name),
  openTile: (project, tile) => { void go("projects", { project, tile }); },
  openTerminal: (project, id) => {
    const row = terms.list(project)?.find(t => t.id === id);
    if (row) go("pane", { draft: { project, machine: row.machine_id, terminal: row } });
  },
  projectSkills: openProjectSkills,
  projectHarnesses: openProjectHarnesses,
});

// Capture before the terminal handles the key, so Shift+Esc never reaches the shell.
// A development build reloads the window on Cmd+R, as a browser does.
if (process.env.NODE_ENV === "development") document.addEventListener("keydown", e => {
  if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key === "r") { e.preventDefault(); location.reload(); }
});

document.addEventListener("keydown", e => {
  if (currentLocation()?.view !== "terminals" || !isZoomKey(e) || e.isComposing || e.defaultPrevented || dialogOpen()) return;
  if (!allTerms.focusOpen()) return;
  e.preventDefault();
  e.stopPropagation();
}, true);

function onWindowKey(e: KeyboardEvent) {
  // Keys typed into a terminal are the terminal's, Esc and Tab too, but not ⌘W or ⌘N.
  if (WINDOWS && e.ctrlKey && e.target instanceof Element && e.target.closest(".tm-term")) return;
  if (e.target instanceof Element && e.target.closest(".tm-term") && !isCloseKey(e) && !isNewKey(e)) return;

  // Esc goes up one page: a project's open tile closes, then the Projects page, then Home, then its Overview tab.
  if (e.key === "Escape" && !(currentLocation()?.view === "terminals" && isZoomKey(e)) && !e.defaultPrevented) {
    const up = escUp({ page: currentLocation()?.view ?? null, picked: state.picked, tile: !!pa.tile, alone: !!windowAlone, homeTab: homeTab !== "overview" });

    if (up) {
      e.preventDefault();
      if (up.to === "overview") return jump();
      if (up.to === "tile") return void import("../../screens/project/tiles.tsx").then(m => m.openTile(null));
      return up.to === "home" ? go("home") : void openProjects();
    }
  }

  const command = windowCommand(e, {
    page: currentLocation()?.view ?? null,
    project: state.picked,
    alone: windowAlone !== null,
  });
  if (!command) return;

  // With no tab to close, a window of the app's own is the browser's to close.
  if (command.kind === "close" && useBuildCapabilities.getState().own_window) {
    if (closeFocusedTab()) e.preventDefault();
    return;
  }

  // A project terminal only takes the key when a project can provide its folder.
  if (command.kind === "project-terminal") {
    const to = projectHere();
    if (to) { e.preventDefault(); go("pane", { draft: { project: to.project, machine: to.machine, terminal: true } }); }
    return;
  }

  e.preventDefault();

  switch (command.kind) {
    case "history": return goHistory(command.forward);
    case "close":
      if (!closeFocusedTab()) invoke("center_close_window").catch(() => window.close());
      return;
    case "project-window": return openProjectWindow(command.project);
    case "palette": return openPalette();
    case "settings": return openSettings();
    case "shortcuts": return showShortcuts();
    // A project's window has its sessions for a sidebar, which hide whole. A chat's window has none.
    case "sidebar": return aloneProject() ? toggleSideHidden() : windowAlone ? undefined : toggleSide();
    case "hide-sidebar": return toggleSideHidden();
    case "new-agent":
      if (currentLocation()?.view === "terminals" && isNewKey(e) && allTerms.newLikeOpen()) return;
      return newAgentHere();
  }
}

/// ⌘N: the agent view with an empty conversation and the start input, focused, in the project on
/// screen or the one used last; Home, which offers to add one, without a project.
function newAgentHere() {
  const to = projectHere(), rows = projectRows() ?? [];
  const project = to?.project ?? projectsByUse(rows, recentProjects(), (state.home?.running ?? []).filter(sessionVisible), state.home?.projects ?? [])[0]?.name ?? null;
  if (project === null) return jump();

  go("pane", { draft: { project, machine: to?.machine ?? null } });
}
windowRequests.follow(request => {
  switch (request.kind) {
    case "settings": return openSettings();
    case "shortcuts":
      closeSettings();
      return showShortcuts();
    case "report":
      closeSettings();
      return showReport();
    case "new-agent": return newAgentHere();
    case "embed": return embedView(request.name, request.root, request.arg, request.token);
    case "unembed": return unembedView(request.token);
    case "machine-settings": return openMachineSettings(request.id);
    case "agent-settings": return openAgentSettings(request.id);
    case "open-agent": return;
    case "open-session": return void go("pane", { agent: request.agent });
    case "open-session-link": return;
  }
});

/// What the window opens on: its project or chat, with the chat's row as far as the sessions
/// know it, or for the main window what the bar or tray asked for. Asked at load, beside the
/// kept views and Home's reads.
type Opening = { alone: null; pending: CenterTarget | null; later: Sought["later"] }
  | { alone: Alone; pending: CenterTarget | null; later: Sought["later"]; saved: ReturnType<typeof savedWindowSession> };

let windowsFromEvent = false;
listen<Alone[]>("center-windows", ({ payload }) => {
  windowsFromEvent = true;
  setOpenWindows(payload ?? []);
});

/// How long a tab waits for a server that has not read its sessions yet.
const LIST_WAIT_MS = 10_000;

/// What a tab's address asks for: `pending` to open with, else `later` for a session the
/// server does not know yet.
interface Sought { pending: CenterTarget | null; later: Promise<CenterTarget | null> | null }

/// A tab is told which session by its address, and takes the rest from the server, which also
/// knows the ones the list leaves out, such as a reviewer. None it does not know opens.
async function listedOnly(pending: CenterTarget | null): Promise<Sought> {
  if (useBuildCapabilities.getState().app_window || typeof pending !== "object" || !pending || !("agent" in pending)) return { pending, later: null };
  const { id, machine_id, reviewer } = pending.agent;
  await ensureSessions().catch(e => console.warn("sessions:", e));
  const find = async () => {
    const row = await invoke<AgentSession | null>("agent_session_find", { session: id, machine: machine_id, preferMachineId: machine_id }).catch(() => null);
    return row && mainTarget({ view: "pane", arg: { agent: { ...row, ...(reviewer ? { reviewer } : {}) } } });
  };
  // A server just started knows a session only once that session's machine has answered.
  const search = async () => {
    for (const until = Date.now() + LIST_WAIT_MS;;) {
      const changed = nextSessions(Math.max(0, until - Date.now()));
      const found = await find();
      if (found || Date.now() >= until) return found;
      await changed;
    }
  };
  const now = await find();

  return now ? { pending: now, later: null } : { pending: null, later: search() };
}

/// Opens a session found after the first page showed, unless the person has moved on.
async function openFound(later: Promise<CenterTarget | null>) {
  const stood = windowHistory.id;
  const found = await later;
  if (typeof found !== "object" || !found || !("agent" in found) || windowHistory.id !== stood) return;
  // A project's own tab offers what is elsewhere as a link to open.
  showPending(found, null);
}

/// Shows what a click on a browser's notification is about.
async function openNotified(target: CenterTarget) {
  closeSettings();
  const { pending, later } = await listedOnly(target);
  if (pending) showPending(pending, null);
  if (later) await openFound(later);
}

async function readOpening(): Promise<Opening> {
  const [alone, openWindows] = await Promise.all([
    invoke<Alone | null>("center_window_alone").catch(() => null),
    invoke<Alone[]>("center_open_windows").catch(() => []),
  ]);
  setCurrentWindowAlone(alone);
  if (!windowsFromEvent) setOpenWindows(openWindows ?? []);
  if (!alone) { mountNotices(); mountVoice(); }
  document.addEventListener("keydown", onWindowKey);

  const { pending, later } = await listedOnly(await readPending());
  if (!alone) return { alone, pending, later };
  const saved = savedWindowSession();
  if (saved || pending) await ensureSessions().catch(() => {});
  return { alone, pending, later, saved };
}

function start(opening: Opening) {
  dropKeptFrame();
  document.title = windowTitle(opening.alone);
  if (!opening.alone) showPending(opening.pending, "home");
  else openDetachedWindow(opening.alone, opening.saved, opening.pending, target => showPending(target, null));
  if (opening.later) void openFound(opening.later);
  markCenterReady();
}

/// Shows the views the app kept from its last answers, so the window
/// opens on Home, its projects and sidebar before the mesh answers.
async function showCached() {
  const [cached, mac] = await Promise.all([
    invoke<CachedViews | null>("center_cached").catch(e => { console.warn("kept views:", e); return null; }),
    ensureMac().catch(() => null),
    loadViewMemory().catch(e => console.warn("view memory:", e)),
    loadUiStorage().catch(e => console.warn("ui storage:", e)),
  ]);
  startupStage("kept views read");
  const home = seed(state, cached);
  keepPagesFile(cached?.pages);
  pagesAccount(mac);
  if (!home) return;
  keepConnecting(state.home?.machines ?? null);
  draw();
  homeCached();
  drawSide();
  startupStage("home drawn");
}

// Home's reads start with the window; the first view waits only for the kept views.
const opening = readOpening();
void pairing().then(async () => {
  void refresh();
  const [, open] = await Promise.all([showCached(), opening]);
  // Only a build that hosts work has a first run: a phone browser on a server does, the app on
  // a phone does not.
  void buildCapabilities().then(capabilities => {
    if (capabilities.local_host) void import("../../screens/center/firstrun.tsx").then(m => m.firstRun());
  });
  start(open);
  startupDrawn();
}).catch(e => {
  dropKeptFrame();
  throw e;
});
