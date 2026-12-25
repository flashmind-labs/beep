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
import { currentLocation, go, drawTop, aloneProject, openFromMain } from "../../parts/center/nav.ts";
import { fsync, syncProjectFollow } from "../../parts/project/sections.ts";
import { conflictList } from "../../parts/project/filesync.ts";
import { projectRail } from "../../screens/project/loads.tsx";
import { railSessions } from "../../parts/project/sessionsload.ts";
import { openProjects, addProject } from "../../parts/project/addflow.ts";
import { noteRecent, projectRows } from "../../stores/project/projectrows.ts";
import { projectWindowProps } from "../../parts/project/projectops.ts";
import { IC } from "../../ui/icons.tsx";
import type { MachineCard } from "../../parts/machines/machine-state.ts";
import { type ReactNode } from "react";
import { placeWindowParts } from "../../parts/center/window-root.tsx";
import { railProject, setRail, shell } from "../../parts/center/window-shell.tsx";
import { sessionsRead } from "../../stores/agents/sessions.ts";
import { SidebarShell, SidebarGroup as SidebarGroupView, type SideFooter, type SideLink, type SideTool } from "./sidebar-shell.tsx";
import { SidebarChatRow, SidebarProjectRow } from "./sidebar-rows.tsx";
import { AG } from "../../stores/agents/agents-state.ts";
import { projectChanged } from "../../stores/project/barstate.ts";
import { HOME_TAB_EVENT, jump, onMachines } from "../../screens/center/home.tsx";
import { openAsking } from "../../screens/center/needs.ts";
import type { NeedsYou } from "../../stores/center/home-state.ts";
import { placeOf } from "../../stores/agents/place.ts";
import { newChatTarget } from "../../stores/project/agent.ts";
import { runningKey, runningWhen, sessionIdle, type RunningAgent } from "../../stores/agents/running-state.ts";
import { sidebarProjects, type SidebarProject } from "../../stores/center/sidebar-state.ts";
import { sessionOffers } from "../../stores/agents/sessionmenu-state.ts";
import { closeAgentSession } from "../../parts/session/session.tsx";
import { sessionMenu } from "../../parts/session/sessionmenu.ts";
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

/// Draws a project window's sessions in its left column: that window has no sidebar. The main
/// window lists every project's conversations in the sidebar instead. Their reads redraw only this.
export function drawRail() {
  const project = onPhone() || isMobile() ? null : aloneProject();
  setRail(project ? { kind: "project", project } : null);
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
  const asking = home?.needs_you ?? [];
  const links: SideLink[] = [
    { svg: IC.write, label: "New conversation", count: 0, current: location === "pane" && AG.draft !== null, open: () => windowRequests.notify({ kind: "new-agent" }), shortcut: shortcut("Ctrl+N", "⌘N") },
    { svg: IC.find, label: "Search", count: 0, className: "cc-search", open: openPalette, shortcut: shortcut("Ctrl+K", "⌘K") },
  ];
  if (phone) links.push({ svg: IC.grid, label: "Home", count: asking.length, current: location === "home" && !onMachines(), hot: true, open: () => jump() });
  else if (asking.length) links.push({ svg: IC.chat, label: "Needs you", count: asking.length, hot: true, open: openNextAsking });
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
  if (!phone) tools.push({ svg: IC.grid, label: "Board", current: location === "home" && !onMachines(), open: () => jump() });

  drawRail();
  placeWindowParts({ sidebar: <SidebarShell links={links} groups={side} tools={tools} footer={footer(home?.machines)} machines={{ current: location === "home" && onMachines(), open: () => jump("sec-machines") }} /> });
  if (currentLocation()?.view === "pane") drawTop();
}

const askingKey = (need: NeedsYou) => runningKey({ machine_id: need.machine_id, id: need.session });
let lastAsked: string | null = null;

/// Opens the next conversation that asks, so clicking again walks them all. One in its project's own
/// window leaves this one as it is, so the walk goes on from the last it opened.
function openNextAsking() {
  const asking = state.home?.needs_you ?? [], open = openKey();
  const after = (key: string | null) => {
    const at = asking.findIndex(need => askingKey(need) === key);
    return asking.at((at + 1) % asking.length);
  };
  const from = asking.some(need => askingKey(need) === lastAsked) ? lastAsked : open;
  let next = after(from);
  // The one on screen needs no opening.
  if (next && askingKey(next) === open) next = after(open);
  if (!next) return;

  lastAsked = askingKey(next);
  openAsking(next);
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
        return <SidebarChatRow chat={chat} age={runningWhen(chat).replace(/ ago$/, "")} current={currentLocation()?.view === "pane" && openKey() === runningKey(chat)}
          open={() => { noteRecent(project); openFromMain({ view: "pane", arg: { agent: chat } }, project); }}
          close={sessionIdle(chat) && sessionOffers(chat).close ? () => void closeAgentSession(chat) : null}
          menu={event => void sessionMenu(event.nativeEvent, chat, picked => go("pane", { agent: picked }), true)} />;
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
