import { projectName, foldKey, parseFolded, sideProjects, splitOnTop, type GroupHeading, type OrgHeading, type Placed, type Project } from "../../stores/project/projects-state.ts";
import { MACHINES } from "../../stores/machines/machine-store.ts";
import { WINDOWS, onPhone, isMobile } from "../../ui/platform.ts";
// The sidebar: its groups (pinned, views, projects, machines).
import { onClosing } from "../../stores/agents/closing.ts";
import { plural } from "../../ui/format.ts";
import { openPalette } from "./palette.tsx";
import { S, type View, windowRequests } from "../../stores/bar/core.ts";
import { openMenu, type MenuItem } from "../../ui/menu.tsx";
import { ALL } from "../../stores/terminals/terminal-list.ts";
import { state, stuck, type SidebarGroup, groups, listsChanged, sessionsChanged, syncChanged } from "../../stores/center/state.ts";
import { allTerms, termsChanged } from "../../parts/center/allterms.ts";
import { currentLocation, go, drawTop, aloneProject, windowAlone, openFromMain } from "../../parts/center/nav.ts";
import { fsync, syncProjectFollow } from "../../parts/project/sections.ts";
import { conflictList } from "../../parts/project/filesync.ts";
import { projectRail } from "../../screens/project/loads.tsx";
import { runningNow } from "../../parts/project/sessionsload.ts";
import { openAddMachine, openProjects, addProject } from "../../parts/project/addflow.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import { projectWindowProps, setProjectOnTop } from "../../parts/project/projectops.ts";
import { IC, Icon } from "../../ui/icons.tsx";
import { Button } from "../../ui/kit.tsx";
import { useStore } from "zustand";
import { goPrevious } from "../../parts/session/leave.ts";
import type { MachineCard } from "../../parts/machines/machine-state.ts";
import { type ReactNode } from "react";
import { placeWindowParts } from "../../parts/center/window-root.tsx";
import { type Rail, railProject, setRail, shell, sideHidden } from "../../parts/center/window-shell.tsx";
import { ProjectLibrary, librarySidebar } from "../../screens/project/library.tsx";
import { sessionsRead } from "../../stores/agents/sessions.ts";
import { SidebarShell, SidebarItem, SidebarGroup as SidebarGroupView, type SideFooter, type SideLink } from "./sidebar-shell.tsx";
import { SidebarProjectRow } from "./sidebar-rows.tsx";
import { AG } from "../../stores/agents/agents-state.ts";
import { projectChanged } from "../../stores/project/barstate.ts";
import { useBuildCapabilities, hostName, ownsKeys } from "../../ui/tauri.ts";
import { getItem, onStorageChange, setItem } from "../../ui/storage.ts";
import { linkLabel, unlinkedServer } from "../../screens/machines/jointicket.tsx";
import { SidebarMachine } from "../../screens/machines/sidebar-machine-view.tsx";
import { jump, openHomeTab } from "../../screens/center/home.tsx";
import { thisMacRow, type MacRow } from "../../parts/machines/machine-state.ts";
import { placeOf } from "../../stores/agents/place.ts";
import { newChatTarget } from "../../stores/project/agent.ts";
import { runningKey } from "../../stores/agents/running-state.ts";
import { familyRows, familyStore } from "../../stores/agents/family.ts";
import { chatOf } from "../../stores/agents/nesting-state.ts";
import { pluginsStore } from "../../stores/plugins/plugins-state.ts";

function registerSidebarGroup<T>(name: string, group: SidebarGroup<T>) {
  groups.set(name, group as SidebarGroup<unknown>);
}

/// What the pane shows, for the sidebar's highlight; null off the pane.
export function paneOn(): { view: View | null } {
  return { view: currentLocation()?.view === "pane" ? S.view : null };
}

/// The project on screen, its page or a session of it, and the machine
/// its start input opens on; null elsewhere. With `listed`, a session another started counts as
/// its chat, whose project's list has it.
export function projectHere(listed = false) {
  const page = currentLocation(), arg = page?.view === "pane" ? page.arg : null;
  const target = arg && typeof arg === "object" ? arg : null, wanted = target && "agent" in target ? target.agent : null;
  // A conversation being opened is the page's own, while the pane still holds the last one.
  const view = chatOpening ? "agent" : paneOn().view;
  const draft = !chatOpening ? AG.draft : target && "draft" in target ? target.draft.project : null;
  if (view === "agent" && draft) return { project: draft, machine: null };
  // The session on screen, which the pane may have moved to since the window opened it.
  const shown = chatOpening ? wanted : AG.page?.session ?? wanted;
  const open = listed && shown ? chatOf(familyRows(), shown) : shown;
  const agent = view === "agent" && open ? { machine_id: open.machine_id, cwd: open.cwd, main: placeOf(open)?.main } : null;
  return newChatTarget({ shown: page?.view ?? null, picked: state.picked, view, agent, mac: MACHINES.mac?.id }, state.home?.projects);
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
  drawRail();
}

/// The project whose sessions take the left column: a project window's own, or that of the conversation
/// on screen while the column shows, so a hidden one reads nothing. One just hidden keeps
/// them while it slides out. The phone layout has no column for them.
function railNow(): Rail | null {
  if (onPhone() || isMobile()) return null;
  const { side } = shell.getState(), alone = aloneProject();
  if (alone) return { kind: "project", project: alone };

  const project = inChat() ? projectHere(true)?.project : null;
  if (!project || !projectRows()?.some(row => row.name === project)) return null;
  return !sideHidden({ ...side, inChat: true }) || railProject(side.rail) === project ? { kind: "project", project } : null;
}

// Brought back beside a conversation, the column draws its project's sessions.
shell.subscribe((now, was) => { if (now.side.inChat && !sideHidden(now.side) && sideHidden(was.side)) drawRail(); });

/// Leaves the conversation the window is given to, beside the button that shows the sidebar.
function ChatBack() {
  const on = useStore(shell, s => s.side.inChat);
  return on && <Button look="quiet" className="ibtn" title={`Back${WINDOWS ? " (Ctrl+[)" : " (⌘[)"}`} aria-label="Back" onClick={goPrevious}><Icon name="back" size={16} /></Button>;
}

placeWindowParts({ "chat-back": <ChatBack /> });

/// Draws the project's sessions in the left column, in place of the sidebar, or the sidebar again.
/// Their reads redraw only this.
export function drawRail() {
  const rail = railNow();
  setRail(rail, inChat());
  syncProjectFollow();
  placeWindowParts({ rail: rail ? projectRail(rail.project, openKey()) : null });
}

// A project window keeps the rail beside its page too.
sessionsRead.add(() => {
  if (currentLocation()?.view === "pane" || railProject(shell.getState().side.rail)) drawRail();
});

// The open chat's finished children come with its family.
familyStore.subscribe((now, was) => {
  if (now && now.agents !== was?.agents && (now.agents.length || was?.agents.length)) drawRail();
});

/// The running key of the session on screen; null for a draft or none.
const openKey = () => AG.open && !AG.draft ? runningKey({ machine_id: AG.open.machine_id, id: AG.open.session }) : null;

// ⌃Tab in a project's session opens the next of its running sessions, in the order listed beside it and
// round to the first; ⌃⇧Tab the one before. A side pane with focus takes it for its tabs first.
document.addEventListener("keydown", e => {
  if (e.key !== "Tab" || !e.ctrlKey || e.altKey || e.metaKey || e.isComposing || currentLocation()?.view !== "pane") return;
  const project = projectHere(true)?.project, running = project ? runningNow(project) : [];
  if (!running.length) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  const at = running.findIndex(row => runningKey(row) === openKey());
  const next = at < 0 ? (e.shiftKey ? running.length - 1 : 0) : (at + (e.shiftKey ? -1 : 1) + running.length) % running.length;
  if (next !== at) go("pane", { agent: running[next] });
}, true);

export function drawSide() {
  const home = state.home, location = currentLocation()?.view;
  const links: SideLink[] = [
    { svg: IC.write, label: "New conversation", count: 0, current: location === "pane" && AG.draft !== null, open: () => windowRequests.notify({ kind: "new-agent" }), shortcut: ownsKeys() ? shortcut("Ctrl+N", "⌘N") : undefined },
    { svg: IC.find, label: "Search", count: 0, className: "cc-search", open: openPalette, shortcut: shortcut("Ctrl+K", "⌘K") },
    { svg: IC.home, label: "Home", count: home?.needs_you.length ?? 0, current: location === "home", hot: true, open: () => go("home") },
  ];
  const terms = allTerms.list(ALL);
  if (home?.machines && terms) links.push({ svg: IC.term, label: "Terminals", count: terms.length, current: location === "terminals", open: () => go("terminals") });
  if (home?.machines && !onPhone() && !isMobile()) links.push({ svg: IC.timeline, label: "Timeline", count: 0, current: location === "timeline", open: () => go("timeline") },
    { svg: IC.chat, label: "Communication", count: 0, current: location === "communication", open: () => go("communication") });
  if (!onPhone() && !isMobile()) {
    for (const view of pluginsStore.getState().views) {
      if (view.shortcut !== "home") continue;
      const active = location === "plugin" && state.pluginView?.plugin === view.plugin && state.pluginView?.view === view.id;
      links.push({ svg: IC.grid, label: view.title, count: 0, current: active, open: () => go("plugin", { plugin: view.plugin, view: view.id }) });
    }
  }
  const side: ReactNode[] = [];

  for (const [name, g] of [...groups].sort((a, b) => a[1].order - b[1].order)) {
    if ((name === "projects" || name === "pinned") && librarySidebar.getState() && home?.machines && !isMobile() && !onPhone()) {
      if (name === "projects") side.push(<ProjectLibrary key="projects" machines={home.machines}
        sidebar={{ selected: openKey(), open: () => { if (go("home")) openHomeTab("projects"); } }} />);
      continue;
    }
    const items = g.load();
    if (items != null) side.push(<SidebarGroupView key={name} name={name} group={{ title: "", ...g, items }} />);
  }

  drawRail();
  placeWindowParts({ sidebar: <SidebarShell links={links} groups={side} footer={footer(home?.machines)} addMachine={openAddMachine} /> });
  if (currentLocation()?.view === "pane") drawTop();
}

function footer(machines: MachineCard[] | null | undefined): SideFooter {
  const action = machines ? "add" : null;
  if (!state.home) return { dot: stuck() ? "bad" : "off", text: stuck() ? "Not connected" : "Connecting to your machines…", action };
  if (!machines) return { dot: null, text: "Machines unavailable", action };
  if (!machines.length) return { dot: null, text: "No machines linked", action };
  const dialing = machines.filter(m => m.connecting).map(m => m.name);
  if (dialing.length) return { dot: "dial", text: `Connecting to ${dialing[0]}${dialing.length > 1 ? ` and ${dialing.length - 1} more` : ""}…`, title: dialing.join(", "), action };
  return { dot: "on", count: machines.filter(m => m.online).length, text: ` of ${plural(machines.length, "machine", "machines")} online`, action };
}

/// The projects pinned to the top, the rows of the Pinned group.
function pinnedProjects(): Placed<Project>[] {
  const rows = projectRows();
  if (!rows) return [];
  return splitOnTop(rows, state.top).onTop;
}

function projectReact(project: Placed<Project>, label: string, pinned: boolean, indented: boolean) {
  return <SidebarProjectRow project={project} label={label} pinned={pinned} indented={indented} conflicts={conflictList(fsync.detail(project.name)).length}
    current={currentLocation()?.view === "projects" && state.picked === project.name}
    open={() => openFromMain({ view: "projects", arg: { project: project.name } }, project.name)} pin={() => { void setProjectOnTop(project.name, !pinned); }}
    windowProps={projectWindowProps(project.name)} />;
}
registerSidebarGroup<Placed<Project>>("pinned", {
  order: 2,
  title: "Pinned",
  load: pinnedProjects,
  render: p => projectReact(p, projectName(p), true, false),
  key: p => `project:${p.name}`,
});

registerSidebarGroup("views", {
  order: 6,
  title: "Beep",
  load: () => ["settings" as const],
  key: v => v,
  render: v => <SidebarItem svg={IC.gear} label="Settings" shortcut={shortcut("Ctrl+,", "⌘,")} open={() => go("pane", v)} />,
});

/// The project headings folded in the sidebar, kept between launches. Only
/// the main window has a sidebar.
librarySidebar.subscribe(() => drawSide());
const FOLDED_KEY = "beep.sideFolded";
let folded = parseFolded(getItem(FOLDED_KEY));
onStorageChange(key => {
  if (key !== null && key !== FOLDED_KEY) return;
  folded = parseFolded(getItem(FOLDED_KEY));
  drawSide();
});

/// Makes `head` fold the projects under it. Folded, it lights up while it
/// holds the open project.
function toggleFold(p: OrgHeading | GroupHeading) {
  const key = foldKey(p);
  if (!folded.delete(key)) folded.add(key);
  setItem(FOLDED_KEY, JSON.stringify([...folded]));
  drawSide();
}

function foldItem(p: OrgHeading | GroupHeading): MenuItem {
  return { label: p.folded ? "Unfold" : "Fold", on: () => toggleFold(p) };
}

// Imported projects and the folders agents run in. It shows once Home has
// loaded, empty or not.
registerSidebarGroup("projects", {
  order: 5,
  title: "Projects",
  onTitle: () => openProjects(),
  action: { label: "Add a project", run: addProject },
  empty: "No projects yet",
  load: () => {
    const rows = projectRows();
    // Those pinned to the top show under Pinned instead.
    return rows ? sideProjects(splitOnTop(rows, state.top).rest, state.groups, folded) : null;
  },
  key: p => p.group ? `group:${p.group.id}` : p.org !== undefined ? `org:${p.org}` : `project:${p.name}`,
  render: p => {
    if (!p.group && p.org === undefined) return projectReact(p, p.repo ?? projectName(p), false, !!p.repo);
    const title = p.group ? p.group.name : `${p.org}/`;
    const label = p.group ? <span className="sidebar-icon" style={{ display: "contents" }}><Icon name="folder" /></span> : null;
    return <button type="button" className={`cc-org${p.group ? " gp" : ""}`}
      title={p.group ? `${title}\n${p.group.paths.join(", ")} on every machine` : title} aria-label={title}
      aria-expanded={!p.folded} aria-current={currentLocation()?.view === "projects" && state.picked && p.folded?.includes(state.picked) ? "true" : undefined}
      onClick={() => toggleFold(p)} onContextMenu={(event: React.MouseEvent) => {
        const native = event.nativeEvent;
        if (p.group) { const grp = p.group; void import("../../screens/project/groups.tsx").then(m => m.groupMenu(native, grp, [foldItem(p)])); }
        else openMenu(native, p.org ?? "", [foldItem(p)]);
      }}>
      <span className={`twist${p.folded ? "" : " open"}`}><Icon name="twist" /></span>{label}<span className="tt">{title}</span>
    </button>;
  },

});

// The machines Home lists, each with its online dot. It shows once Home has
// loaded, empty or not.
registerSidebarGroup<MachineCard | { thisMac: MacRow } | { link: string }>("machines", {
  order: 5.5,
  title: "Machines",
  onTitle: () => jump("sec-machines"),
  action: { label: "Add a machine", run: openAddMachine },
  empty: "No machines yet",
  load: () => {
    const machines = state.home?.machines;
    if (!machines) return null;
    const mac = useBuildCapabilities.getState().local_host ? thisMacRow(MACHINES.mac, machines, hostName() === "this server" ? "This server" : "This computer") : null;
    return [...machines, ...mac ? [{ thisMac: mac }] : [], ...unlinkedServer(machines) ? [{ link: linkLabel() }] : []];
  },
  key: m => "link" in m ? "link" : "thisMac" in m ? "this-mac" : m.id,
  render: m => <SidebarMachine machine={m} />,
});

onClosing(() => drawSide());
listsChanged.follow(drawSide);
termsChanged.follow(drawSide);
syncChanged.follow(drawSide);

// This computer's row in the Machines group waits for the build to say it can host.
useBuildCapabilities.subscribe(drawSide);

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
