import { Communication, coordination, relay, type Contact } from "./communication.tsx";
import { plural } from "../../ui/format.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import { projectWindowProps, setProjectOnTop } from "../../parts/project/projectops.ts";
import { Button, SheetHead, NO_AUTO } from "../../ui/kit.tsx";
import { useStore } from "zustand";
import type { MachineCard } from "../../parts/machines/machine-state.ts";
import { useEffect, useMemo, useState, type MouseEvent } from "react";
import { HarnessIcon } from "../../ui/icons.tsx";
import { projectOf } from "../../stores/agents/running-state.ts";
import type { AgentRow } from "../../stores/agents/agents-state.ts";
import { sessionKey } from "../../stores/agents/conversation-state.ts";
import { nativeHistory, readNativeHistory, sessions, sessionsRead } from "../../stores/agents/sessions.ts";
import { getItem, onStorageChange, setItem } from "../../ui/storage.ts";
import { runningKey } from "../../stores/agents/running-state.ts";
import { createStore } from "zustand/vanilla";
import { Icon } from "../../ui/icons.tsx";
import { projectName, splitOnTop, type Project } from "../../stores/project/projects-state.ts";
import { state } from "../../stores/center/state.ts";
import { go } from "../../parts/center/nav.ts";
import { openProjects, addProject } from "../../parts/project/addflow.ts";
import { openSheet } from "../../ui/parts.tsx";
import { writeClipboard } from "../../ui/clipboard.ts";
import { sessionOffers } from "../../stores/agents/sessionmenu-state.ts";
import { closeAgentSession } from "../../parts/session/session.tsx";
import { confirmSheet, openMenu, type MenuItem } from "../../ui/menu.tsx";

const sidebarKey = "beep.library.sidebar";
export const librarySidebar = createStore(() => getItem(sidebarKey) === "true");
onStorageChange(key => {
  if (!key || key === sidebarKey) librarySidebar.setState(getItem(sidebarKey) === "true");
});

const nativePins = "beep.native-projects.pins";

function savedPins(): string[] {
  try {
    const pins: unknown = JSON.parse(getItem(nativePins) ?? "[]");
    return Array.isArray(pins) ? pins.filter((p: unknown): p is string => typeof p === "string") : [];
  } catch { return []; }
}

function nativeFolder(row: AgentRow) {
  const place = row.place;
  return typeof place?.main === "string" && place.main ? place.main : row.cwd;
}

const pinnedFolders = createStore(savedPins);
onStorageChange(key => {
  if (key === null || key === nativePins) pinnedFolders.setState(savedPins(), true);
});

type LibraryProject = Project & { chats: AgentRow[] };
type Sidebar = { selected: string | null; open(): void };

// Local presentation only. Neither names nor placement change a native session or its cwd.
const storageKey = "beep.library.organization";
const chatId = (row: AgentRow) => JSON.stringify(["chat", row.machine_id, row.agent, row.id]);
const folderId = (name: string) => JSON.stringify(["folder", name]);
const unfiled = (machine: string) => JSON.stringify(["unfiled", machine, null]);

function readOrganization() {
  const result = new Map<string, string>();
  try {
    const entries: unknown = JSON.parse(getItem(storageKey) ?? "[]");
    if (Array.isArray(entries)) for (const pair of entries) {
      if (Array.isArray(pair) && typeof pair[0] === "string" && typeof pair[1] === "string") result.set(pair[0], pair[1]);
    }
  } catch { return result; }
  return result;
}

const organization = createStore(readOrganization);
onStorageChange(key => {
  if (key === null || key === storageKey) organization.setState(readOrganization(), true);
});

function change(key: string, value: string | null) {
  const next = new Map(organization.getState());
  if (value) next.set(key, value);
  else next.delete(key);
  organization.setState(next, true);
  setItem(storageKey, JSON.stringify([...next]));
}

function rename(id: string, label: string, title: string) {
  const { render, close } = openSheet(title, "am-sheet project-rename-sheet");
  render(<form className="pr-form" onSubmit={event => {
    event.preventDefault();
    const name = new FormData(event.currentTarget).get("name");
    if (typeof name !== "string" || !name.trim()) return;
    change(id, name.trim());
    close();
  }}>
    <SheetHead title={title} />
    <input name="name" aria-label="Display name" className="gp-field pr-name" {...NO_AUTO} autoFocus onFocus={e => e.currentTarget.select()} defaultValue={label} maxLength={200} required pattern=".*\S.*" />
    <p className="pr-loading">Only the name in Projects on this Mac changes.</p>
    <div className="gp-foot"><Button look="quiet" onClick={close}>Cancel</Button><Button type="submit" look="primary">Rename</Button></div>
  </form>);
}

function naming(id: string, label: string, title: string): MenuItem[] {
  const items: MenuItem[] = [{ label: title, on: () => rename(id, label, title) }];
  if (organization.getState().has(id)) items.push({ label: "Reset name", on: () => change(id, null) });
  return items;
}

export function ProjectLibrary({ machines, sidebar, communication = false }: { machines: MachineCard[]; sidebar?: Sidebar; communication?: boolean }) {
  const inSidebar = useStore(librarySidebar);
  const history = useStore(nativeHistory);
  const [live, setLive] = useState(sessions);
  const pins = useStore(pinnedFolders);
  const [expanded, setExpanded] = useState<string | null>(null);
  const managed = projectRows();
  const prefs = useStore(organization);
  const [view, setView] = useState<"active" | "archive">("active");
  const showClosed = view === "archive";
  const chatName = (row: AgentRow) => prefs.get(chatId(row)) || row.title?.trim() || row.agent + " · " + row.id.slice(0, 8);
  const [limit, setLimit] = useState(12);
  const [filter, setFilter] = useState("");
  const refresh = !!sidebar;
  const online = machines.filter(m => m.online && m.can_host !== false).map(m => m.id).sort().join(" ");
  const imported = state.home?.projects;
  useEffect(() => {
    const changed = () => setLive(sessions);
    sessionsRead.add(changed);
    changed();
    return () => { sessionsRead.delete(changed); };
  }, []);
  useEffect(() => {
    for (const id of online.split(" ").filter(Boolean)) void readNativeHistory(id, refresh);
  }, [online, refresh]);
  const available = new Set(machines.map(m => m.id));
  const loading = [...history].some(([id, item]) => available.has(id) && item.loading);
  const failed = machines.filter(m => m.online && history.get(m.id)?.failed);
  const folders = useMemo(() => {
    const rows = new Map<string, AgentRow>();
    for (const m of machines) for (const row of history.get(m.id)?.rows ?? []) {
      if (!row.parent && !row.reviewer && !row.background) rows.set(sessionKey(row), row);
    }
    for (const row of live) {
      if (row.cwd && !row.parent && !row.reviewer && !row.assistant
        && !row.background && machines.some(m => m.id === row.machine_id)) {
        const key = sessionKey(row);
        rows.set(key, { ...row, place: row.place ?? rows.get(key)?.place });
      }
    }
    // These rows exist only in the UI. Opening a chat always uses its native identity.
    const projects = new Map<string, LibraryProject>();
    for (const p of managed ?? []) if (p.imported) projects.set(p.name, { ...p, chats: [] });
    const newest = (row: AgentRow) => row.last_activity || row.started_at || 0;
    for (const row of [...rows.values()].sort((a, b) => newest(b) - newest(a))) {
      const folder = nativeFolder(row);
      if (!folder) continue;
      const match = projectOf({ ...row, main: folder }, imported ?? []);
      const detached = prefs.has("detach:" + chatId(row));
      const key = detached ? unfiled(row.machine_id) : match?.name ?? JSON.stringify([row.machine_id, folder]);
      let project = projects.get(key);
      if (!project) {
        project = { name: key, display_name: detached ? "Unfiled" : folder.split("/").filter(Boolean).at(-1) ?? folder,
          machines: [{ id: row.machine_id, name: row.machine_name, folder }], url: null,
          agents: 0, last: null, imported: false, chats: [] };
        projects.set(key, project);
      }
      project.chats.push(row);
      project.last = Math.max(project.last ?? 0, newest(row));
    }
    return [...projects.values()].sort((a, b) => (b.last ?? 0) - (a.last ?? 0) || projectName(a).localeCompare(projectName(b)));
  }, [machines, history, live, managed, imported, prefs]);
  const projectLabel = (p: Project) => prefs.get(folderId(p.name)) || projectName(p);
  const isClosed = (p: Project) => prefs.has("closed:" + folderId(p.name));
  const closedChat = (r: AgentRow) => prefs.has("closed:" + chatId(r));
  function statusOf(row: AgentRow) {
    const active = live.find(r => r.machine_id === row.machine_id && r.id === row.id && r.agent === row.agent);
    return !machines.some(m => m.id === row.machine_id && m.online) ? "Offline"
      : !active || active.status === "ended" ? "History"
      : active.status === "working" ? "Working" : active.status === "asking" ? "Needs you"
      : active.status === "idle" || active.status === "waiting" ? "Ready" : "Connected";
  }
  const contacts: Contact[] = folders.flatMap(p => p.chats.map(row => ({
    row, status: statusOf(row), group: p.name, name: chatName(row), project: projectLabel(p), online: machines.some(m => m.id === row.machine_id && m.online),
  })));
  const archived = new Set(folders.filter(isClosed).flatMap(p => p.chats));
  const destinations = contacts.filter(c => !closedChat(c.row) && !archived.has(c.row));
  if (communication) return <Communication contacts={contacts} destinations={destinations} />;
  const query = filter.trim().toLowerCase();
  const matches = (s: string | null | undefined) => s?.toLowerCase().includes(query);
  const visible = folders.flatMap(p => {
    if (!showClosed && isClosed(p)) return [];
    const whole = isClosed(p) && showClosed;
    let chats = p.chats.filter(r => whole || closedChat(r) === showClosed);
    if (!whole && !chats.length && (showClosed || !p.imported)) return [];
    if (query && !matches(projectLabel(p)) && !matches(projectName(p)) && !p.machines.some(m => matches(m.name) || matches(m.folder))) {
      chats = chats.filter(r => matches(chatName(r)) || matches(r.title) || matches(r.cwd) || matches(r.agent === "agy" ? "Antigravity" : r.agent));
      if (!chats.length) return [];
    }
    return [{ ...p, chats }];
  });
  const { onTop, rest } = splitOnTop(visible, [...(state.top ?? []), ...pins]);
  const keep = (next: string[]) => { pinnedFolders.setState(next, true); setItem(nativePins, JSON.stringify(next)); };
  function setClosed(id: string, close: boolean) {
    change("closed:" + id, close ? "1" : null);
    if (!close) setView("active");
  }

  function chatMenu(event: MouseEvent, row: AgentRow, detached: boolean) {
    event.preventDefault();
    event.stopPropagation();
    const id = chatId(row);
    const title = chatName(row);
    const current = live.find(r => sessionKey(r) === sessionKey(row) && r.agent === row.agent);
    const running = !!current && machines.some(m => m.id === row.machine_id && m.online) && sessionOffers(current).close;
    const items: MenuItem[] = [
      ...naming(id, title, "Rename chat"),
      { label: "Send to agent…", on: () => {
        const source = contacts.find(c => c.row === row);
        if (source) relay(source, destinations);
      } },
      { label: "Agent messaging", on: () => {
        const source = contacts.find(c => c.row === row);
        if (source) coordination(source, destinations);
      } },
      { label: "Copy session ID", on: () => void writeClipboard(row.id) },
      { kind: "separator" },
      { label: detached ? "Return to project" : "Move to Unfiled", on: () => change("detach:" + id, detached ? null : "1") },
      { label: closedChat(row) ? "Restore chat" : "Archive chat", on: () => setClosed(id, !closedChat(row)) },
    ];
    if (running && current) items.push({ label: "Stop session…", warn: true, on: () => confirmSheet({
      title: "Stop session?", text: "Stops this session on " + row.machine_name + ". Its conversation stays in Projects.",
      action: "Stop session", run: () => closeAgentSession(current),
    }) });
    openMenu(event.nativeEvent, title, items);
  }

  function projectRow(project: LibraryProject, pinned: boolean, machineId: string) {
    const label = projectLabel(project);
    const { name: key, chats: list } = project;
    const detached = project.machines.some(m => key === unfiled(m.id));
    const folder = detached ? "Chats kept outside their project" : project.machines.map(m => m.folder).join("\n");

    const controls = project.imported ? projectWindowProps(key) : null;
    const rowKey = JSON.stringify([machineId, key]);
    const open = expanded === rowKey;
    const toggle = () => {
      if (project.imported) void setProjectOnTop(key, !pinned);
      else keep(pinned ? pins.filter(p => p !== key) : [key, ...pins]);
    };
    return <div className="native-folder" key={rowKey}>
      <div className="native-folder-head">
        <Button className="cc-org" look="plain" title={folder} aria-expanded={list.length ? open : undefined} {...controls?.clicks}
          onClick={() => { if (!list.length) return openProjects(key); setExpanded(open ? null : rowKey); setLimit(12); }}
          onContextMenu={event => {
            event.preventDefault();
            const items: MenuItem[] = [
              ...detached ? [] : naming(folderId(key), label, "Rename project"),
              { label: pinned ? "Unpin" : "Pin to top", on: toggle },
            ];
            if (!controls && pinned && pins[0] !== key) items.push({ label: "Move to top", on: () => keep([key, ...pins.filter(p => p !== key)]) });
            if (controls) items.push({ label: "Manage project…", on: () => controls.menu.onContextMenu(event) });
            if (!detached) items.push({ label: isClosed(project) ? "Restore project" : "Archive project", on: () => setClosed(folderId(key), !isClosed(project)) });
            openMenu(event.nativeEvent, label, items);
          }}>
          <Icon name="folder" /><span>{label}<small>{plural(list.length, "chat", "chats")}{isClosed(project) ? " · Archived project" : ""}</small></span>
        </Button>
        {controls && !!list.length && <Button look="plain" className="native-pin" aria-label={"Open project " + label} title="Open project" onClick={() => openProjects(key)}><Icon name="chev" /></Button>}
        <Button look="plain" className="native-pin" aria-label={`${pinned ? "Unpin" : "Pin"} ${label}`} aria-pressed={pinned} onClick={toggle}><Icon name="pin" /></Button>
      </div>
      {open && <div className="native-chats">
        {list.slice(0, limit).map(row => {
          const title = chatName(row);
          const status = statusOf(row);
          return <Button key={sessionKey(row)} className="cc-si" look="plain" title={title + " · " + status + " · " + row.cwd}
            onContextMenu={event => chatMenu(event, row, detached)}
            aria-current={runningKey(row) === sidebar?.selected ? "true" : undefined}
            onClick={() => go("pane", { agent: row })}><HarnessIcon agent={row.agent} /><span className="library-title">{title}</span>
            {status !== "History" && <small aria-hidden="true" className="library-status" data-state={status}>{status}</small>}</Button>;
        })}
        {list.length > limit && <Button look="quiet" onClick={() => setLimit(limit + 24)}>More chats</Button>}
      </div>}
    </div>;
  }
  return <div className={sidebar ? "cc-grp projects native-projects" : "native-projects project-library"}>
    <h3>{sidebar && <Button look="plain" className="cc-gt" onClick={sidebar.open}>Projects</Button>}
      <Button look="plain" disabled={loading} aria-label="Refresh projects" title="Refresh projects"
        onClick={() => { for (const id of online.split(" ").filter(Boolean)) void readNativeHistory(id, true); }}>↻</Button>
      {sidebar && <Button look="plain" aria-label="Add a project" onClick={addProject}><Icon name="plus" /></Button>}
    </h3>
    <div className="library-tabs">
      {(["active", "archive"] as const).map(tab =>
        <Button key={tab} small look="quiet" aria-pressed={view === tab} onClick={() => {
          setView(tab); setFilter(""); setExpanded(null);
        }}>{tab === "active" ? "All" : "Archive"}</Button>)}
      {!sidebar && <Button small look="quiet" aria-pressed={inSidebar} onClick={() => {
        setItem(sidebarKey, String(!inSidebar));
        librarySidebar.setState(!inSidebar);
      }}>Show chats in sidebar</Button>}
    </div>
    <input type="search" aria-label="Filter projects" placeholder="Find a project or chat" value={filter} onChange={e => setFilter(e.currentTarget.value)} />
    {machines.map(machine => {
      const items = [...onTop, ...rest].filter(p => p.machines.some(m => m.id === machine.id));
      if (!items.length) return null;
      return <section className="library-machine" key={machine.id}>
        <h4>{machine.name}{!machine.online && " · Offline"}</h4>
        {items.map(p => projectRow({ ...p, machines: p.machines.filter(m => m.id === machine.id),
          chats: p.chats.filter(r => r.machine_id === machine.id) }, onTop.includes(p), machine.id))}
      </section>;
    })}
    {loading && <small>Reading agent history…</small>}
    {!loading && !visible.length && <small>{filter ? "No matching projects or chats" : showClosed ? "Nothing archived" : "No projects yet"}</small>}
    {failed.map(m => <Button key={m.id} look="quiet" onClick={() => void readNativeHistory(m.id, true)}>Retry {m.name}</Button>)}
  </div>;
}
