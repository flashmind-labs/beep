import { commandKey } from "../../ui/platform.ts";
import { createRef, Fragment, useLayoutEffect, useState, type ReactNode, type RefObject } from "react";
import { flushSync } from "react-dom";
import { useStore } from "zustand";
import { SyncthingChoice } from "../project/syncthing-choice.tsx";
import { syncthingImportChoice, type SyncthingImportChoice } from "../project/syncthing.ts";
import { invoke } from "../../ui/tauri.ts";
import { Button, Checkbox, NO_AUTO, SheetHead, Spinner } from "../../ui/kit.tsx";
import { openSheet } from "../../ui/parts.tsx";
import { emptyText, IMPORTS_AT_ONCE, eachLimited, foundMatches, importFound, lookingOn, rescanAll, tickable, toImport, toggleAllShown, unreadText, type ImportState } from "../../stores/addproject/addproject-state.ts";
import { agentLabel, foundSessions, lookingText, type FoundRow, type ProjectRow } from "../../stores/project/projects-state.ts";
import { formatAgo, reason } from "../../ui/format.ts";

function AddProjectView(p: {
  found: FoundRow[] | null; shown: FoundRow[]; hosts: HostRepos[] | null; machines: AddProjectOptions["machines"]; query: string; looking: string[]; unread: string[]; error: string | null; importing: string | null; batch: boolean; picked: ReadonlySet<string>; status: ReadonlyMap<string, ImportState>; failed: ReadonlyMap<string, string>; sync: SyncthingImportChoice;
  searchField: RefObject<HTMLInputElement | null>; rowBox: RefObject<HTMLDivElement | null>;
  search(value: string): void; toggle(name: string): void; toggleAll(): void; importPicked(): void; importOne(row: FoundRow): void; choose(): void; clone(repo?: string): void; create(): void;
}) {
  const [browseOpen, setBrowseOpen] = useState(false), syncthing = useStore(p.sync.state).available;
  const still = lookingOn(p.looking), any = !!p.found?.length;
  const remote = !!p.hosts?.some(h => h.repos.length), names = p.shown.map(row => row.name);
  const open = names.filter(name => tickable(p.status.get(name))), ready = toImport(names, p.picked, p.status).length;
  const checked = open.length > 0 && open.every(name => p.picked.has(name));
  const have = new Set((p.found ?? []).map(row => row.name.toLowerCase()));
  const words = p.query.toLowerCase().split(/\s+/).filter(Boolean);
  const sections = (p.hosts ?? []).flatMap(host => {
    const repos = host.repos.filter(repo => !have.has(repo.name.toLowerCase()) && words.every(word => repo.name.toLowerCase().includes(word))).slice(0, 30);
    return host.error || repos.length ? [{ host, repos }] : [];
  });
  const input = p.searchField;
  useLayoutEffect(() => { if ((any || remote) && !document.activeElement?.closest(".ap-sheet")) input.current?.focus(); }, [any, remote, input]);
  const way = (name: string, hint: string, run: () => void) => <Button small aria-label={name} onClick={run}><b>{name}</b><span>{hint}</span></Button>;
  return <><SheetHead title="Add a project" /><div className="ap-ways">{way("Choose folder", "Already on a machine", p.choose)}{way("Clone repository", "From a URL or a host", () => p.clone())}{way("New project", "Start from nothing", p.create)}</div>
    <div className="am-label">On your machines</div><input ref={input} className="ap-q" type="search" placeholder="Filter by repo, folder, machine or agent" {...NO_AUTO} aria-label="Filter found folders" hidden={!any && !remote} value={p.query} onChange={e => p.search(e.currentTarget.value)} />
    <div className="ap-bar" hidden={!any}><label><Checkbox checked={checked} mixed={!checked && open.some(name => p.picked.has(name))} disabled={p.batch || !open.length} change={p.toggleAll} />Select all shown</label><span>{p.query.trim() ? `${p.shown.length} of ${p.found?.length ?? 0} shown` : `${p.found?.length ?? 0} found`}</span><Button look="primary" small disabled={!!p.importing || p.batch || !ready} onClick={p.importPicked}>{p.batch ? "Importing…" : `Import ${ready}`}<kbd>⌘↵</kbd></Button></div>
    <div className="am-wait ap-look" hidden={!still || !any}><Spinner />{still}</div><div className="ap-results"><div className="ap-box" ref={p.rowBox}>{p.found === null ? <div className="am-wait"><Spinner />{lookingText(p.machines)}</div> : !any ? (() => { const empty = emptyText(p.looking, p.unread, p.error); return empty ? <div className="am-sub">{empty}</div> : <div className="am-wait"><Spinner />{still}</div>; })() : !p.shown.length ? <div className="am-sub">Nothing found matches “{p.query.trim()}”.</div> : <div className="ap-list">{p.shown.map(row => {
      const state = p.status.get(row.name), why = state?.state === "failed" ? `Failed: ${state.why}` : p.failed.get(row.name) ?? null;
      const busy = p.importing ?? (p.batch ? "" : null), selected = p.picked.has(row.name), toggle = () => p.toggle(row.name);
      return <div key={row.name} className="ap-row ap-pick" tabIndex={0} data-name={row.name} aria-selected={selected} onClick={toggle}><Checkbox checked={selected} disabled={!tickable(state)} tabIndex={-1} label={`Select ${row.name}`} contained change={toggle} /><span className="n">{row.name}</span>{row.places.map(pl => <span className="m" key={`${pl.machine_name}:${pl.folder}`}><span title={`${pl.machine_name}: ${pl.folder}`}><b>{pl.machine_name}</b> <code>{pl.folder}</code></span></span>)}<span className="m">{row.agents.map((a, i) => <span className="ap-ag" key={i}>{agentLabel(a.agent)} {a.sessions}</span>)}{row.last_activity ? <span>{formatAgo(row.last_activity, "long")}</span> : null}</span>{why && <span className="m bad">{why}</span>}<span className="acts" onClick={e => e.stopPropagation()}>{state?.state === "importing" ? <span className="ap-st"><Spinner />Importing…</span> : state?.state === "done" ? <span className="ap-st ok">Imported</span> : <Button small disabled={busy !== null} title={`Import ${row.name} with ${foundSessions(row)} sessions`} onClick={() => p.importOne(row)}>{busy === row.name ? "Importing…" : state?.state === "failed" ? "Retry" : "Import"}</Button>}</span></div>;
    })}</div>}{any && !!p.unread.length && <div className="am-sub">{p.unread.join(" ")}</div>}</div>
    <div className="ap-remote">{!!sections.length && <details open={!!p.query.trim() || browseOpen} onToggle={e => setBrowseOpen(e.currentTarget.open)}><summary>Browse repositories on connected hosts</summary>{sections.map(({ host, repos }) => <Fragment key={host.host}><div className="am-label">On {host.github ? "GitHub" : host.host}</div>{host.error ? <div className="am-sub">{host.error}</div> : <div className="ap-list">{repos.map(repo => <div className="ap-rm" key={repo.url}><span className="n">{repo.name}</span><span className="m">{formatAgo(repo.updated_at, "long")}</span><Button small onClick={() => p.clone(repo.url)}>Clone</Button></div>)}</div>}</Fragment>)}</details>}</div></div>
    {syncthing && <details className="ap-sync"><summary>Sync options</summary><SyncthingChoice choice={p.sync} /></details>}</>;
}

/// What the window hands the sheet.
export interface AddProjectOptions {
  /// The machines Home lists.
  machines?: readonly { online: boolean }[];
  /// Runs once a found folder is in; after a batch, with the first that landed.
  onImported?: (project: ProjectRow) => void;
  /// Opens the Add a folder sheet.
  onChoose?: () => void;
  /// Opens the Import a project sheet, with `repo` filled in when given.
  onClone?: (repo?: string) => void;
  /// Opens the New project sheet.
  onNew?: () => void;
}

/// One git host's repositories to clone.
export interface HostRepos {
  host: string;
  github: boolean;
  repos: { name: string; url: string; updated_at: number }[];
  error: string | null;
}

let syncthing = syncthingImportChoice();
/// The search field and the box of found rows, while the sheet shows them.
const searchField = createRef<HTMLInputElement>(), rowBox = createRef<HTMLDivElement>();
let root: HTMLDivElement | null = null, opts: AddProjectOptions = {}, close: (() => void) | null = null;
/// null while the machines look, then the rows they found.
let found: FoundRow[] | null = null;
/// null until Beep lists the repositories to clone.
let hosts: HostRepos[] | null = null;
let error: string | null = null;
/// The machines still looking again, and those that could not say, by id.
const looking = new Map<string, string>();
const unread = new Map<string, string>();
/// Counts the opens, so an answer for a sheet since closed is dropped.
let opened = 0;
let view: ((content: ReactNode) => void) | null = null;
/// The row being imported by its own button, by name, and why one failed.
let importing: string | null = null;
const failed = new Map<string, string>();
/// What the search holds, the ticked rows by name, and each batch import.
let query = "";
let picked = new Set<string>();
const status = new Map<string, ImportState>();
/// True while a batch imports.
let batch = false;


/// Opens the sheet.
export function openAddProject(options: AddProjectOptions = {}) {
  if (root) return;
  syncthing = syncthingImportChoice();
  void syncthing.anywhere();
  opts = options;
  found = null;
  hosts = null;
  error = null;
  importing = null;
  failed.clear();
  query = "";
  picked = new Set();
  status.clear();
  batch = false;
  ({ root, close, render: view } = openSheet("Add a project", "am-sheet ap-sheet", { canClose: () => !busy(), onKey, onClose: closed }));
  draw();
  looking.clear();
  unread.clear();
  const open = ++opened;
  const live = () => open === opened && !!root;
  invoke<FoundRow[]>("found_projects")
    .then(rows => { if (live() && found === null) found = rows; })
    .catch(e => { if (live() && found === null) { found = []; error = reason(e); } })
    .finally(() => { if (live()) draw(); });
  rescanAll(invoke, machines => {
    if (!live()) return;
    for (const m of machines) looking.set(m.id, m.name);
    draw();
  }, (machine, after) => {
    if (!live()) return;
    looking.delete(machine.id);
    if (after.rows) found = after.rows;
    if (after.problem) unread.set(machine.id, unreadText(machine.name, after.problem));
    else unread.delete(machine.id);
    draw();
  });
  invoke<HostRepos[]>("host_repos")
    .then(got => { if (live()) hosts = got; }, e => { if (live()) { console.warn("host repos:", e); hosts = []; } })
    .finally(() => { if (live()) draw(); });
}

function closeAddProject() {
  close?.();
}

function closed() {
  syncthing.dispose();
  view = null;
  root = close = null;
}

const busy = () => !!importing || batch;

/// The rows the search shows.
function shownRows() {
  return (found || []).filter(row => foundMatches(row, query));
}

/// The rows' elements, in list order.
function rowEls() {
  return [...rowBox.current?.querySelectorAll<HTMLElement>(".ap-row") ?? []];
}

function onKey(e: KeyboardEvent) {
  const stop = () => { e.preventDefault(); e.stopPropagation(); };
  const search = searchField.current;
  if (e.key === "Escape" || e.isComposing || !search) return;
  if (commandKey(e) && e.key === "Enter") { stop(); importPicked(); return; }
  const at = document.activeElement;
  const row = at instanceof HTMLElement && at.classList.contains("ap-row") ? at : null;
  if (e.key === " " && row) { stop(); toggle(row.dataset.name || ""); return; }

  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    const rows = rowEls();
    if (!rows.length || (!row && at !== search)) return;
    stop();
    const i = row ? rows.indexOf(row) : -1;
    const to = e.key === "ArrowDown" ? Math.min(i + 1, rows.length - 1) : i - 1;
    (to < 0 ? search : rows[to]).focus();
    return;
  }

  // Typing anywhere else in the sheet goes to the search.
  if (e.key.length === 1 && e.key !== " " && !e.metaKey && !e.ctrlKey && !e.altKey && at !== search) search.focus();
}

function toggle(name: string) {
  if (!name || batch || !tickable(status.get(name))) return;
  if (picked.has(name)) picked.delete(name);
  else picked.add(name);
  draw();
}

/// Imports the ticked rows the search shows, a few at a time.
async function importPicked() {
  if (busy() || !found) return;
  const byName = new Map(found.map(row => [row.name, row]));
  const names = toImport(shownRows().map(row => row.name), picked, status);
  if (!names.length) return;
  batch = true;
  const mine = opened, then = opts.onImported;
  const live = () => mine === opened && !!root;
  const syncthingFiles = syncthing.value();

  for (const name of names) {
    status.set(name, { state: "importing" });
    failed.delete(name);
  }

  draw();
  const landed: ProjectRow[] = [];
  await eachLimited(names, IMPORTS_AT_ONCE, async name => {
    const row = byName.get(name);
    if (!row) return;

    try {
      landed.push(await importFound(invoke, row, syncthingFiles));
      if (live()) { status.set(name, { state: "done" }); picked.delete(name); }
    } catch (e) {
      if (live()) status.set(name, { state: "failed", why: reason(e) });
    }

    if (live()) draw();
  });
  if (live()) {
    batch = false;
    if (names.every(name => status.get(name)?.state === "done")) closeAddProject();
    else draw();
  }
  if (landed[0]) then?.(landed[0]);
}

async function doImport(row: FoundRow) {
  if (busy()) return;
  const mine = opened, then = opts.onImported;
  importing = row.name;
  failed.delete(row.name);
  status.delete(row.name);
  draw();

  try {
    const project = await importFound(invoke, row, syncthing.value());
    if (mine === opened && root) { importing = null; closeAddProject(); }
    then?.(project);
  } catch (e) {
    if (mine === opened && root) { importing = null; failed.set(row.name, reason(e)); draw(); }
  }
}

function draw() {
  if (!view) return;
  const current = view;
  const active = document.activeElement instanceof HTMLElement ? document.activeElement.closest<HTMLElement>(".ap-row") : null;
  flushSync(() => current(<AddProjectView
    searchField={searchField} rowBox={rowBox} found={found} shown={shownRows()} hosts={hosts} machines={opts.machines} query={query} looking={[...looking.values()]} unread={[...unread.values()]} error={error} importing={importing} batch={batch} picked={picked} status={status} failed={failed} sync={syncthing}
    search={(value: string) => { query = value; draw(); }} toggle={toggle} toggleAll={() => { picked = toggleAllShown(shownRows().map(row => row.name), picked, status); draw(); }}
    importPicked={() => void importPicked()} importOne={(row: FoundRow) => void doImport(row)}
    choose={() => { const action = opts.onChoose; closeAddProject(); action?.(); }}
    clone={(repo?: string) => { const action = opts.onClone; closeAddProject(); action?.(repo); }}
    create={() => { const action = opts.onNew; closeAddProject(); action?.(); }}
  />));
  if (active && !active.isConnected) {
    const search = searchField.current;
    if (search && !search.hidden) search.focus();
  }
}

