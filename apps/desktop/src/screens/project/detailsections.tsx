// The sections that show a project's machines, running agents and custom agents.
import { useBuildCapabilities } from "../../ui/tauri.ts";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import { clockWarning } from "../../stores/machines/clock.ts";
import { formatAgo, plural } from "../../ui/format.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button, Chip, EmptyPanel, SectionHead, Spinner } from "../../ui/kit.tsx";
import { confirmSheet, openMenu, type MenuItem } from "../../ui/menu.tsx";
import type { Freshness } from "../../ui/pagecache.ts";
import { gitSyncWarning } from "../../stores/project/gitsync-state.ts";
import { syncedBySyncthing, whereCount, type Project, type WhereRow } from "../../stores/project/projects-state.ts";
import { conflictList, conflictSub, gitConflict, machineMeta, plainPath, stateChip, stateNote, syncPct, syncSummary, waitingList, type Conflict, type MachineDetail, type makeFileSync } from "../../parts/project/filesync.ts";
import { AgentButton } from "../../parts/review/feedback-view.tsx";
import { makeCustomAgents } from "../../parts/project/customagents.tsx";
import { type AgentsPlace, type CustomAgentRow, agentPrompt, agentsPlace } from "../../stores/project/customagents-state.ts";
import { state, pageFresh } from "../../stores/center/state.ts";
import { showMachineMenu } from "../machines/table.ts";
import { ProjectRunning } from "./running-view.tsx";
import { blocked, confirmRemove, removeMenuItems } from "./removemachine.ts";
import { changeFolder, changeFolderItems } from "./changefolder.ts";
import { fsync } from "../../parts/project/sections.ts";
import { terms } from "../../parts/project/stores.ts";
import { pc, projectChanged } from "../../stores/project/barstate.ts";
import { drawProjectComp, fillBar } from "../../parts/project/composer.tsx";
import { missingMachine, gitControls, checkoutItems, readingWhere } from "./loads.tsx";
import { terminalNote, terminalWhere } from "../../stores/terminals/terminal-list.ts";
import { go } from "../../parts/center/nav.ts";
import { type RunningAgent } from "../../stores/agents/running-state.ts";

type Sync = ReturnType<typeof makeFileSync>;
interface ProjectMachineItem {
  id: string; name: string; online: boolean; folder: string | null; change: (() => void) | null; remove: { why: string | null; run(): void } | null;
  missing: ReturnType<typeof missingMachine> | null; git: ReturnType<typeof gitControls>; terminals: { id: string; name: string; title: string; sub: string; note: string; running: boolean; open(): void }[]; terminalSummary: string; menu: ((event: MouseEvent) => void) | null;
}

function DiffHost({ node }: { node: HTMLElement }) {
  const host = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => { const el = host.current; if (!el) return; el.append(node); return () => { node.remove(); }; }, [node]);
  return <div ref={host} style={{ display: "contents" }} />;
}

function gitFix(sync: Sync, project: string, machine: MachineDetail) {
  return sync.repairButton && !machine.paused && machine.error && gitSyncWarning(machine) ? sync.repairButton(project, machine.machine_id, machine.error) : null;
}

function SyncMachine({ sync, project, machine, extra = null }: { sync: Sync; project: string; machine: MachineDetail; extra?: ReactNode }) {
  const syncthing = useBuildCapabilities(can => can.syncthing), held = syncedBySyncthing(machine);
  const chip = stateChip(machine, syncthing), fix = gitFix(sync, project, machine), pct = machine.paused ? null : syncPct(machine), clock = clockWarning(machine.machine_id, null), note = stateNote(machine, syncthing);
  // What the node says of a folder it leaves alone names what holds it.
  const why = held && !syncthing ? "" : machine.error || "";
  return <div className="fs-row pm-sync">
    <div className="fs-h"><b>{machine.git_only ? "Git sync" : "File sync"}</b><Chip kind={chip.wait ? "wait" : ""} text={chip.text} title={why} />{fix && <AgentButton item={fix} />}{extra}</div>
    {pct !== null && <div className="fs-bar"><i style={{ width: `${pct}%` }} /></div>}{!machine.git_only && <div className="fs-m">{machineMeta(machine).map((part, i) => <span key={i}>{part}</span>)}</div>}
    {clock && <div className="fs-m"><span className="clockoff" title={clock.title}>{clock.text}</span></div>}{note && <div className={machine.status === "syncthing" || held && !syncthing ? "fs-m" : "cc-err"} title={why}>{note}</div>}
    {machine.can_start_over && !machine.paused && <div className="fs-m"><Button small title="Syncs the folder now at this path from nothing; nothing is deleted on other machines" onClick={() => void sync.startOver(project, machine)}>Start over with this folder</Button></div>}{machine.hint && <div className="fs-m">Rescanned instead of watched. To watch it, run {machine.hint}</div>}
  </div>;
}

function ConflictRow({ sync, project, conflict, machines, busy, paused }: { sync: Sync; project: string; conflict: Conflict; machines: MachineDetail[]; busy: string | null; paused: boolean }) {
  const shown = sync.compared(project, conflict.path), comparing = shown !== undefined, disabled = !!busy || paused;
  const where = conflict.on.map(id => machines.find(machine => machine.machine_id === id)?.machine_name || "").filter(Boolean).join(", ");
  const menu = (event: MouseEvent) => {
    const items: MenuItem[] = [];
    if (!gitConflict(conflict.path)) items.push({ label: comparing ? "Hide" : "Compare", on: () => void sync.compare(project, conflict, machines) });
    if (sync.fix && conflict.holder) items.push({ label: "Fix with an agent", on: () => sync.fix?.(project, conflict) });
    if (conflict.resolver && !disabled) {
      items.push({ label: "Keep this copy", warn: true, on: () => confirmSheet({ title: "Keep this copy?", text: `It takes the place of ${conflict.original} on every machine.`, action: "Keep this copy", run: () => sync.resolve(project, conflict, true) }) },
        { label: "Keep the original", warn: true, on: () => confirmSheet({ title: "Keep the original?", text: `${conflict.original} stays and this copy is deleted on every machine.`, action: "Keep the original", run: () => sync.resolve(project, conflict, false) }) });
    }
    if (items.length) openMenu(event, conflict.path, items);
  };
  return <div className={`fs-conflict${comparing ? " open" : ""}`} onContextMenu={event => menu(event.nativeEvent)}><span className="t"><code>{conflict.path}</code><span>{conflictSub(null, conflict, machines)}</span></span><span className="acts">
    {!gitConflict(conflict.path) && <Button small title={`Shows what differs between ${conflict.original} and this copy`} onClick={() => void sync.compare(project, conflict, machines)}>{comparing ? "Hide" : "Compare"}</Button>}
    {sync.fixButton && conflict.holder && <AgentButton item={sync.fixButton(project, conflict)} />}
    {conflict.resolver ? <><Button small disabled={disabled} title={`Puts this copy in place of ${conflict.original} on every machine`} onClick={() => void sync.resolve(project, conflict, true)}>{busy === conflict.path ? "Keeping…" : "Keep this copy"}</Button><Button small disabled={disabled} title={`Keeps ${conflict.original} and deletes this copy on every machine`} onClick={() => void sync.resolve(project, conflict, false)}>Keep the original</Button></> : <span className="dmuted">Update beep-node on a machine that has it to settle it here</span>}</span>
    {comparing && <div className="fs-cmp"><div className="fs-cmph"><span>Kept <b>{conflict.original}</b></span><span>Copy <b>{conflict.path}</b></span><small>{where ? `on ${where}` : ""}</small></div>{shown === null ? <div className="dmuted fs-cmpn">Reading…</div> : typeof shown === "string" ? <div className="dmuted fs-cmpn">{shown}</div> : shown && <DiffHost node={shown} />}</div>}
  </div>;
}

function SyncProject({ sync, project, model, machines }: { sync: Sync; project: string; model: ReturnType<Sync["page"]>; machines: ReactNode }) {
  const { detail, error, busy } = model;
  const syncthing = useBuildCapabilities(can => can.syncthing);
  if (!detail) return <>{error && <div className="cc-err">{error}</div>}{machines}<EmptyPanel text="Loading…" /></>;
  const conflicts = conflictList(detail), waiting = waitingList(detail);
  return <>{error && <div className="cc-err">{error}</div>}<SectionHead title="Machines"><span className="fs-tools"><small>{syncSummary(detail, syncthing)}</small><Button look={detail.paused ? "primary" : "secondary"} disabled={!!busy || detail.pinned || !detail.machines.length} hidden={!detail.paused && detail.machines.every(syncedBySyncthing)} title={detail.paused ? "Sync again on every machine" : "Hold sync on every machine; files stay as they are"} onClick={() => void sync.pause(project, !detail.paused)}>{busy === "pause" ? (detail.paused ? "Resuming…" : "Pausing…") : detail.paused ? "Resume" : "Pause"}</Button></span></SectionHead>
    {machines}
    {!!detail.ignored_folders?.length && <div className="fs-m">File sync for ignored folders: {detail.ignored_folders.join(", ")}</div>}
    {!!conflicts.length && <><SectionHead title="Conflicts"><small>edited on two machines at once</small></SectionHead><div className="cc-panel fs-list">{conflicts.map(conflict => <ConflictRow key={conflict.path} sync={sync} project={project} conflict={conflict} machines={detail.machines} busy={busy} paused={detail.paused} />)}</div></>}
    {!!waiting.length && <><SectionHead title="Waiting" /><div className="cc-panel fs-list">{waiting.map(item => <div className="fs-wait" key={item.path}><code>{item.path}</code><span className="dmuted">{item.machines.join(", ")}</span></div>)}</div></>}
    <div className="dmuted fs-note">{detail.machines.some(machine => machine.git_only) ? detail.ignored_folders?.length ? "Git syncs commits. Selected ignored folders use file sync. Other uncommitted edits stay local." : "Git checkouts sync commits. Uncommitted edits stay on their machine; use Bring work here under Machines for an explicit handoff." : "Builds, ignored files and links stay on each machine."}</div>
  </>;
}

function GitControls({ value, online }: { value: NonNullable<ProjectMachineItem["git"]>; online: boolean }) {
  return <span className="pm-git"><small className={`gs${value.line.error ? " err" : ""}`}>{value.line.branch && <><code>{value.line.branch}</code>{value.line.text && " "}</>}{value.line.text}{value.failed && <><br /><small className="gs err">{value.failed}</small></>}</small><span className="pm-actions">{value.buttons.map(button => <Button key={button.direction} look="quiet" small className="gi" title={button.title} aria-label={button.label} disabled={button.disabled} onClick={button.run}><span className="gi-in">{button.moving ? <Spinner /> : <Icon name={button.direction} />}{button.count}</span></Button>)}{value.handoff && <Button small disabled={!online} onClick={value.handoff}>Bring work here</Button>}{value.fix && <AgentButton item={value.fix} />}</span></span>;
}

/// What holds every copy a machine without one would get.
function HeldElsewhere({ label, on }: { label: string; on: string | null }) {
  const syncthing = useBuildCapabilities(can => can.syncthing);
  return syncthing ? <small title={`Syncthing folder "${label}". Beep does not sync it.`}>Synced by Syncthing</small> : <small>Sync is off on {on}</small>;
}

function Machine({ item, sync, project, detail, available }: { item: ProjectMachineItem; sync: Sync; project: string; detail: MachineDetail | null; available: boolean }) {
  const remove = item.remove && <Button danger small aria-label={`Remove from ${item.name}`} title={item.remove.why ? undefined : `Remove from ${item.name}`} disabled={!!item.remove.why} onClick={item.remove.run}>Remove</Button>;
  return <article className="pm-machine" aria-label={item.name}><div className="pm-head" onContextMenu={item.menu ? event => item.menu?.(event.nativeEvent) : undefined}><span className={`ddot${item.online ? "" : " off"}`} /><b>{item.name}</b>{item.folder ? <code className="pm-folder" title={item.folder}>{item.folder}</code> : item.missing && <span className={`nm${item.missing.action ? "" : " wide"}`}><span className="os" title={item.missing.title}>{item.missing.text}</span>{item.missing.syncthing && <> <HeldElsewhere label={item.missing.syncthing} on={item.missing.holder} /></>}</span>}<span className="pm-actions">{item.change && <Button small aria-label={`Change folder on ${item.name}`} onClick={item.change}>Folder…</Button>}{item.remove?.why ? <span className="rmx-off" title={item.remove.why}>{remove}</span> : remove}{item.missing?.action && <span className="acts"><Button small disabled={item.missing.action.disabled} onClick={item.missing.action.run}>{item.missing.action.label}</Button></span>}</span></div>
    {item.folder && <div className="pm-body">{detail ? <SyncMachine sync={sync} project={project} machine={detail} extra={item.git && <GitControls value={gitFix(sync, project, detail) ? { ...item.git, fix: null } : item.git} online={item.online} />} /> : <div className="fs-row pm-sync"><div className="fs-m">{item.online ? available ? "Reading sync state…" : "Sync details unavailable" : "Machine offline"}</div>{item.git && <GitControls value={item.git} online={item.online} />}</div>}{item.terminals.length > 0 && <><hr /><div className="pm-terminal-head"><span>Terminals</span><small>{item.terminalSummary}</small></div></>}{item.terminals.map(terminal => <div key={terminal.id} className="cc-row cc-line" title={terminal.title} onClick={terminal.open}><span className={`ddot${terminal.running ? "" : " off"}`} /><button type="button" className="t" title={terminal.name}><b>{terminal.name}</b><span>{terminal.sub}</span></button><span className="r">{terminal.note}</span></div>)}</div>}
  </article>;
}

function MachinesSection({ sync, project, items, model, imported, known, count, fresh }: { sync: Sync; project: string; items: ProjectMachineItem[]; model: ReturnType<Sync["page"]> | null; imported: boolean; known: boolean; count: string; fresh: Freshness }) {
  const machines = <div className="pm-list">{items.length ? items.map(item => <Machine key={item.id} item={item} sync={sync} project={project} detail={model?.detail?.machines.find(machine => machine.machine_id === item.id) ?? null} available={model?.detail !== null} />) : <div className="cc-panel cc-empty"><span>No machines have this project.</span></div>}</div>;
  return <>{imported && model ? <SyncProject sync={sync} project={project} model={model} machines={machines} /> : machines}{!known && <small>on {count}</small>}{fresh.spin ? <Spinner className="sw-spin" title="Updating" /> : fresh.text && <small className="sw-age">{fresh.text}</small>}</>;
}

/// The project's custom agents: the named agents its folder defines for
/// each harness on one machine, and the user's own there.
const cags = makeCustomAgents({ redraw: () => projectChanged.notify(), start: startWithAgent, own: false });

/// "Custom agents", read on this Mac's checkout or else the first machine
/// with one. Named apart from "Agents", the ones running now.
/// How many custom agents the project has, as far as read.
export function customAgentsCount(rows: WhereRow[]) { return cags.count(agentsPlace(rows)); }
export function customAgentsSection(rows: WhereRow[]) { return cags.section(agentsPlace(rows)); }

/// Start on a custom agent: the bar on the machine it was read on, with
/// its harness picked and "Use the <name> agent to " to finish.
function startWithAgent(a: CustomAgentRow, place: AgentsPlace) {
  const name = state.picked;
  if (!name) return;
  if (pc.project !== name) drawProjectComp(name);
  pc.machine = place.id;
  pc.picked.agent = a.harness;
  fillBar(name, agentPrompt(a.name), null);
}

/// Each machine's checkout, sync state and terminals in one flat section.
export function whereSection(p: Project, rows: WhereRow[], known: boolean) {
  if (terms.list(p.name) === undefined) void terms.load(p.name);
  terms.follow(p.name);
  const model = p.imported ? fsync.page(p.name) : null;
  const all = terms.list(p.name);
  const items: ProjectMachineItem[] = [];

  for (const m of rows) {
    const host = state.home?.machines?.find(x => x.id === m.id);
    if (host?.can_host === false && !m.folder) continue;
    const detail = model?.detail?.machines.find(s => s.machine_id === m.id);
    const online = host?.online ?? (detail ? detail.status !== "offline" : m.kind !== "offline");
    const change = m.folder && p.imported && online ? () => changeFolder(p.name, m, m.folder ?? "") : null;
    const remove = m.folder && p.imported ? { why: blocked(p.name, rows, m), run: () => confirmRemove(p.name, m) } : null;
    const missing = m.folder ? null : missingMachine(p, m), git = m.folder ? gitControls(p, m, online) : null;
    const menu = m.folder ? (event: MouseEvent) => {
      const from = m.folder;
      if (!from) return;
      showMachineMenu({ id: m.id, name: m.name, online, can_host: host?.can_host }, () => [
        ...checkoutItems(p, m, from), ...(p.imported ? [...changeFolderItems(p.name, m), ...removeMenuItems(p.name, rows, m)] : []),
      ], event);
    } : null;
    const terminals = m.folder ? all?.filter(t => t.machine_id === m.id) ?? [] : [];
    items.push({ id: m.id, name: m.name, online, folder: m.folder ? plainPath(m.folder) : null, change, remove, missing, git, menu,
      terminals: terminals.map(t => ({ id: t.id, name: t.name, title: `${t.machine_name}: ${t.command} in ${t.cwd}`, sub: `${t.machine_name} · ${terminalWhere(t)}`, note: terminalNote(t, ms => formatAgo(ms, "short")), running: t.state === "running", open: () => { go("pane", { draft: { project: p.name, machine: t.machine_id, terminal: t } }); } })),
      terminalSummary: all === undefined ? "Reading…" : !online ? "Machine offline" : terminals.length ? plural(terminals.length, "terminal", "terminals") : "None running" });
  }
  const note = pageFresh("where", p.name, readingWhere.has(p.name));
  return <section key={p.name} className="pm-section"><MachinesSection sync={fsync} project={p.name} items={items} model={model} imported={p.imported} known={known}
    count={whereCount(rows, false)} fresh={note} /></section>;
}

/// The coding agents running in the project's folders now.
export function agentsSection(running: RunningAgent[]) {
  return <div id="sec-project-agents"><ProjectRunning running={running} /></div>;
}
