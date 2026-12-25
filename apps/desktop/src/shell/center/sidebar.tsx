import { MACHINES } from "../../stores/machines/machine-store.ts";
import { WINDOWS, onPhone, isMobile } from "../../ui/platform.ts";
// The sidebar: the projects in use with their conversations, and the pages around them.
import { onClosing, sessionVisible } from "../../stores/agents/closing.ts";
import { plural } from "../../ui/format.ts";
import { openPalette } from "./palette.tsx";
import { S, type View, windowRequests } from "../../stores/bar/core.ts";
import { ALL } from "../../stores/terminals/terminal-list.ts";
import { state, stuck, type SidebarGroup, groups, listsChanged, sessionsChanged, syncChanged } from "../../stores/center/state.ts";
import { allTerms, termsChanged } from "../../parts/center/allterms.ts";
import { currentLocation, go, drawTop, aloneProject, openFromMain, windowAlone } from "../../parts/center/nav.ts";
import { fsync, syncProjectFollow } from "../../parts/project/sections.ts";
import { conflictList } from "../../parts/project/filesync.ts";
import { projectRail } from "../../screens/project/loads.tsx";
import { railSessions } from "../../parts/project/sessionsload.ts";
import { openProjects, addProject } from "../../parts/project/addflow.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import { projectWindowProps } from "../../parts/project/projectops.ts";
import { IC, Icon } from "../../ui/icons.tsx";
import { Button } from "../../ui/kit.tsx";
import { useStore } from "zustand";
import { goPrevious } from "../../parts/session/leave.ts";
import type { MachineCard } from "../../parts/machines/machine-state.ts";
import { type ReactNode } from "react";
import { placeWindowParts } from "../../parts/center/window-root.tsx";
import { railProject, setRail, shell } from "../../parts/center/window-shell.tsx";
import { sessionsRead } from "../../stores/agents/sessions.ts";
import { SidebarShell, SidebarGroup as SidebarGroupView, type SideFooter, type SideLink, type SideTool } from "./sidebar-shell.tsx";
import { SidebarProjectRow } from "./sidebar-rows.tsx";
import { ProjectChat } from "../../parts/session/chat-row.tsx";
import { AG } from "../../stores/agents/agents-state.ts";
import { projectChanged } from "../../stores/project/barstate.ts";
import { HOME_TAB_EVENT, jump, onMachines } from "../../screens/center/home.tsx";
import { placeOf } from "../../stores/agents/place.ts";
import { newChatTarget } from "../../stores/project/agent.ts";
import { runningKey, type RunningAgent } from "../../stores/agents/running-state.ts";
import { sidebarProjects, type SidebarProject } from "../../stores/center/sidebar-state.ts";
import { pluginsStore } from "../../stores/plugins/plugins-state.ts";

function registerSidebarGroup<T>(name: string, group: SidebarGroup<T>) {
  groups.set(name, group as SidebarGroup<unknown>);
}

/// What the pane shows, for the sidebar's highlight; null off the pane.
export function paneOn(): { view: View | null } {
  return { view: currentLocation()?.view === "pane" ? S.view : null };
}

/// The project on screen, its page or a session of it, and the machine
/// its start input opens on; null elsewhere.
export function projectHere() {
  const on = paneOn();
  if (on.view === "agent" && AG.draft) return { project: AG.draft, machine: null };
  // The session on screen, which the pane may have moved to since the window opened it.
  const page = currentLocation();
  const target = page?.view === "pane" ? page.arg : null;
  const open = AG.page?.session ?? (target && typeof target === "object" && "agent" in target ? target.agent : null);
  const agent = on.view === "agent" && open ? { machine_id: open.machine_id, cwd: open.cwd, main: placeOf(open)?.main } : null;
  return newChatTarget({ shown: currentLocation()?.view ?? null, picked: state.picked, view: on.view, agent, mac: MACHINES.mac?.id }, state.home?.projects);
}

pluginsStore.subscribe((now, was) => { if (now.views !== was.views) drawSide(); });

/// Whether the page being opened is a conversation, until the pane shows it; null once it does.
let chatOpening: boolean | null = null;

/// Whether a conversation shows beside the main window's sidebar, or is about to.
const inChat = () => !windowAlone && !onPhone() && !isMobile() && currentLocation()?.view === "pane" && (chatOpening ?? S.view === "agent");

/// The page wanted opens a conversation, or not, and null once it shows: the sidebar steps aside before the page draws, so
/// it is laid out once, at the width it keeps.
export function openingChat(on: boolean | null) {
  chatOpening = on;
  setRail(shell.getState().side.rail, inChat());
}

/// Leaves the conversation the window is given to, beside the button that shows the sidebar.
function ChatBack() {
  const on = useStore(shell, s => s.side.inChat);
  return on && <Button look="quiet" className="ibtn" title={`Back${WINDOWS ? " (Ctrl+[)" : " (⌘[)"}`} aria-label="Back" onClick={goPrevious}><Icon name="back" size={16} /></Button>;
}

placeWindowParts({ "chat-back": <ChatBack /> });

/// Draws a project window's sessions in its left column: that window has no sidebar. The main
/// window lists every project's conversations in the sidebar instead, which steps aside for an open
/// conversation. Their reads redraw only this.
export function drawRail() {
  const project = onPhone() || isMobile() ? null : aloneProject();
  setRail(project ? { kind: "project", project } : null, inChat());
  syncProjectFollow();
  placeWindowParts({ rail: project ? projectRail(project, openKey()) : null });
}

sessionsRead.add(() => {
  if (currentLocation()?.view === "pane") drawRail();
});

/// The sidebar's projects and their conversations; null until Home has loaded.
function listedProjects() {
  const rows = projectRows();
  if (!rows) return null;
  const here = projectHere()?.project ?? (currentLocation()?.view === "projects" ? state.picked : null);

  return sidebarProjects(rows, (state.home?.running ?? []).filter(sessionVisible), state.home?.projects ?? [], state.top, here, openKey());
}

/// The conversations of `project` listed in this window: by the rail in the project's own, else by the sidebar.
const listedChats = (project: string): readonly RunningAgent[] => (aloneProject() ? railSessions(project)?.running
  : listedProjects()?.shown.find(row => row.project.name === project)?.chats) ?? [];

/// The running key of the session on screen; null for a draft or none.
const openKey = () => AG.open && !AG.draft ? runningKey({ machine_id: AG.open.machine_id, id: AG.open.session }) : null;

// ⌃Tab in a project's session opens the next of its running sessions, in the order listed beside it and
// round to the first; ⌃⇧Tab the one before. A side pane with focus takes it for its tabs first.
document.addEventListener("keydown", e => {
  if (e.key !== "Tab" || !e.ctrlKey || e.altKey || e.metaKey || e.isComposing || currentLocation()?.view !== "pane") return;
  const project = projectHere()?.project, running = project ? listedChats(project) : [];
  if (!running.length) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  const at = running.findIndex(row => runningKey(row) === openKey());
  const next = at < 0 ? (e.shiftKey ? running.length - 1 : 0) : (at + (e.shiftKey ? -1 : 1) + running.length) % running.length;
  if (next !== at) go("pane", { agent: running[next] });
}, true);

export function drawSide() {
  const home = state.home, location = currentLocation()?.view, phone = onPhone() || isMobile();
  const links: SideLink[] = [
    { svg: IC.write, label: "New conversation", count: 0, current: location === "pane" && AG.draft !== null, open: () => windowRequests.notify({ kind: "new-agent" }), shortcut: shortcut("Ctrl+N", "⌘N") },
    { svg: IC.find, label: "Search", count: 0, className: "cc-search", open: openPalette, shortcut: shortcut("Ctrl+K", "⌘K") },
    { svg: IC.home, label: "Home", count: home?.needs_you?.length ?? 0, current: location === "home" && !onMachines(), hot: true, open: () => onMachines() ? jump() : go("home") },
  ];
  if (!phone) {
    for (const view of pluginsStore.getState().views) {
      if (view.shortcut !== "home") continue;
      const active = location === "plugin" && state.pluginView?.plugin === view.plugin && state.pluginView?.view === view.id;
      links.push({ svg: IC.grid, label: view.title, count: 0, current: active, open: () => go("plugin", { plugin: view.plugin, view: view.id }) });
    }
  }
  const side: ReactNode[] = [];

  for (const [name, g] of [...groups].sort((a, b) => a[1].order - b[1].order)) {
    const items = g.load();
    if (items != null) side.push(<SidebarGroupView key={name} name={name} group={{ title: "", ...g, items }} />);
  }

  const tools: SideTool[] = [{ svg: IC.gear, label: "Settings", current: false, open: () => go("pane", "settings") }];
  if (home?.machines && allTerms.list(ALL)) tools.push({ svg: IC.term, label: "Terminals", current: location === "terminals", open: () => go("terminals") });
  if (home?.machines && !phone) tools.push({ svg: IC.timeline, label: "Timeline", current: location === "timeline", open: () => go("timeline") });

  drawRail();
  placeWindowParts({ sidebar: <SidebarShell links={links} groups={side} tools={tools} footer={footer(home?.machines)} machines={{ current: location === "home" && onMachines(), open: () => jump("sec-machines") }} /> });
  if (currentLocation()?.view === "pane") drawTop();
}

function footer(machines: MachineCard[] | null | undefined): SideFooter {
  if (!state.home) return { dot: stuck() ? "bad" : "off", text: stuck() ? "Not connected" : "Connecting to your machines…" };
  if (!machines) return { dot: null, text: "Machines unavailable" };
  if (!machines.length) return { dot: null, text: "No machines linked" };
  const dialing = machines.filter(m => m.connecting).map(m => m.name);
  if (dialing.length) return { dot: "dial", text: `Connecting to ${dialing[0]}${dialing.length > 1 ? ` and ${dialing.length - 1} more` : ""}…`, title: dialing.join(", ") };
  return { dot: "on", count: machines.filter(m => m.online).length, text: ` of ${machines.length} online` };
}

type SideRow = { kind: "project"; row: SidebarProject } | { kind: "chat"; project: string; chat: RunningAgent } | { kind: "more"; project: string; count: number } | { kind: "all"; count: number };

// The projects in use, each over its open conversations. It shows once Home has loaded, empty or not.
registerSidebarGroup<SideRow>("projects", {
  order: 5,
  title: "Projects",
  onTitle: () => openProjects(),
  action: { label: "Add a project", run: addProject },
  empty: "No projects yet",
  load: () => {
    const listed = listedProjects();
    if (!listed) return null;
    const { shown, hidden } = listed;
    const items = shown.flatMap((row): SideRow[] => [
      { kind: "project", row },
      ...row.chats.map((chat): SideRow => ({ kind: "chat", project: row.project.name, chat })),
      ...(row.more ? [{ kind: "more", project: row.project.name, count: row.more } as const] : []),
    ]);

    return hidden ? [...items, { kind: "all", count: hidden }] : items;
  },
  key: item => {
    switch (item.kind) {
      case "project": return `project:${item.row.project.name}`;
      case "chat": return runningKey(item.chat);
      case "more": return `more:${item.project}`;
      case "all": return "all";
    }
  },
  render: item => {
    switch (item.kind) {
      case "project": {
        const { project, pinned } = item.row, page = { view: "projects", arg: { project: project.name } } as const;
        return <SidebarProjectRow project={project} pinned={pinned} conflicts={conflictList(fsync.detail(project.name)).length}
          current={currentLocation()?.view === "projects" && state.picked === project.name}
          open={() => openFromMain(page, project.name)} start={() => go("pane", { draft: { project: project.name, machine: null } })}
          windowProps={projectWindowProps(project.name)} />;
      }
      case "chat": {
        const { chat, project } = item;
        return <ProjectChat chat={chat} project={project} current={currentLocation()?.view === "pane" && openKey() === runningKey(chat)} />;
      }
      case "more": return <button type="button" className="cc-si more" onClick={() => openFromMain({ view: "projects", arg: { project: item.project, tile: "agents" } }, item.project)}>{item.count} more</button>;
      case "all": return <button type="button" className="cc-si more all" onClick={() => openProjects()}>{plural(item.count, "more project", "more projects")}</button>;
    }
  },
});

onClosing(() => drawSide());
listsChanged.follow(drawSide);
document.addEventListener(HOME_TAB_EVENT, drawSide);
termsChanged.follow(drawSide);
syncChanged.follow(drawSide);

// The project's sessions beside one of them or beside its page show its card.
sessionsChanged.follow(project => {
  if (project === null || railProject(shell.getState().side.rail) === project) drawRail();
});
projectChanged.follow(() => {
  if (currentLocation()?.view === "pane" || railProject(shell.getState().side.rail)) drawRail();
});

/// A sidebar item's key hint: none on a phone, whose keyboard rarely has the keys.
function shortcut(windows: string, apple: string): string | undefined {
  if (onPhone()) return undefined;

  return WINDOWS ? windows : apple;
}
