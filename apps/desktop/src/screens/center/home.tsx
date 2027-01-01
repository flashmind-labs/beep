// Home: its tabs and the board.
import { useState } from "react";
import { MACHINES } from "../../stores/machines/machine-store.ts";
import { getItem, onStorageChange, setItem } from "../../ui/storage.ts";
import { invoke, openUrl, hostName, nativeSessions } from "../../ui/tauri.ts";
import { isMobile } from "../../ui/platform.ts";
import { Dropdown } from "../../ui/dropdown.tsx";
import { Button, ChipToggle } from "../../ui/kit.tsx";
import { FindField, Segmented } from "../../ui/aria-kit.tsx";
import { Icon } from "../../ui/icons.tsx";
import { homeForDisplay, type HomeView } from "../../stores/center/home-state.ts";
import { GIT_SORTS, dayLabel, inPeriod, matchesQuery, parseGitSort, projectsWithOpen, startsFolded, waitsOnYou, type GitItemRow, type GitItemsView, type GitPeriod, type GitSort } from "../../stores/center/openitems-state.ts";
import { ProjectLibrary } from "../project/library.tsx";
import { type CenterView, OFFLINE_NOTE_MS, homeDataChanged, state, stuck, syncChanged } from "../../stores/center/state.ts";
import { useThisMac, showMachineMenu, readSyncDetails } from "../machines/table.ts";
import { continueButton, itemMenu, quickImport, refreshGit, reviewButton, rowImports } from "../../parts/center/openitems.ts";
import { currentLocation, go, openFromMain } from "../../parts/center/nav.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import { projectWindowProps } from "../../parts/project/projectops.ts";
import { ensureHome, refresh } from "../../parts/center/refresh.ts";
import { UNWATCHED_MS } from "../../ui/pagecache.ts";
import { ensureAllTerms, termsChanged } from "../../parts/center/allterms.ts";
import { lowDisks, thisMacRow } from "../../parts/machines/machine-state.ts";
import { onPlaces } from "../../stores/agents/place.ts";
import { sessionsRead } from "../../stores/agents/sessions.ts";
import { readHomeSessionsIfStale } from "./homesessions.ts";
import { onMoves } from "../../stores/agents/move-store.ts";
import { onClosing } from "../../stores/agents/closing.ts";
import { placeWindowParts } from "../../parts/center/window-root.tsx";
import { windowHost } from "../../parts/center/window-shell.tsx";
import { glide, glideTo } from "../../ui/motion.ts";
import { ItemRun, RepoGroups, type HomeRepo } from "../project/outside-lists.tsx";
import { HomeShell, type HomeTab } from "./home-shell.tsx";
import { HomeOverview, projectColor } from "./home-overview.tsx";
import { openJoinTicket, unlinkedServer } from "../machines/jointicket.tsx";
import { HomeMachines } from "../machines/home-machines-view.tsx";

const SORT_KEY = "beep.git.sort";
let keptPeriod: GitPeriod = { kind: "all" };

function ConnectingView({ stuck: isStuck, text, retry, log }: { stuck: boolean; text: string; retry(): void; log(): void }) {
  const pulse = <div className="cc-pulse"><i /><i /><i /></div>;
  if (!isStuck) return <div className="cc-conn">{pulse}<b>Connecting to your machines…</b></div>;
  return <div className="cc-conn stuck">{pulse}<b>Still connecting to your machines</b><span className="why">{text}</span><div className="acts"><Button look="primary" onClick={retry}>Retry now</Button><Button onClick={log}>Show log</Button></div></div>;
}

/// A host that could not be read, on one line until clicked.
function HostError({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  return <button type="button" className="cc-note git-err" aria-expanded={open} title={open ? undefined : text} onClick={() => setOpen(!open)}><span className="ddot bad" /><span>{text}</span></button>;
}

function HomeGit({ kind, items: allItems, hosts }: { kind: GitItemRow["kind"]; items: GitItemRow[]; hosts: GitItemsView["hosts"] }) {
  const [sort, setSort] = useState(() => parseGitSort(getItem(SORT_KEY)));
  const changeSort = (value: GitSort) => { setSort(value); setItem(SORT_KEY, value); };
  const [period, setPeriod] = useState(keptPeriod);
  const changePeriod = (next: GitPeriod) => { keptPeriod = next; setPeriod(next); };
  const [search, setSearch] = useState("");
  const [waiting, setWaiting] = useState(false);

  const now = Date.now(), back = period.kind === "day" ? period.back : 0, query = search.trim();
  const periods = [{ id: "all", label: "All" }, { id: "week", label: "This week" }, { id: "day", label: dayLabel(back, now) }] as const;
  const waitingCount = allItems.filter(waitsOnYou).length;
  const items = inPeriod(allItems, period, sort, now).filter(item => (!waiting || waitsOnYou(item)) && matchesQuery(item, query));
  const narrowed = !!query || waiting || period.kind !== "all", repos = repoLines({ items }, narrowed, now);
  const filter = [kind, period.kind, back, waiting, query].join(":");

  const isPr = kind === "pull_request", noun = isPr ? "pull request" : "issue";
  const empty = query || waiting ? `No ${noun}s match.` : period.kind === "all" ? `No open ${noun}s.` : `No ${noun} changed in that time.`;
  const showAll = () => { setSearch(""); setWaiting(false); changePeriod({ kind: "all" }); };

  return <div className="cc-git" id={isPr ? "sec-prs" : "sec-issues"}>{[state.gitError, ...hosts.map(host => host.error)].filter(error => error !== null).map((error, index) => <HostError key={index} text={error} />)}
    <div className="pj-toolbar">
      <FindField label={`Search ${noun}s`} value={search} onChange={setSearch}/>
      <div className="pj-tools">
        {(waitingCount > 0 || waiting) && <ChipToggle label={`Needs you ${waitingCount}`} selected={waiting} onToggle={() => setWaiting(!waiting)}/>}
        <Segmented label="Period" options={periods} value={period.kind} onChange={periodKind => changePeriod(periodKind === "day" ? { kind: periodKind, back } : { kind: periodKind })}/>
        {period.kind === "day" && <>
          <Button look="quiet" small aria-label="Previous day" onClick={() => changePeriod({ kind: "day", back: back + 1 })}><Icon name="back" size={12}/></Button>
          <Button look="quiet" small aria-label="Next day" disabled={back === 0} onClick={() => changePeriod({ kind: "day", back: back - 1 })}><Icon name="chev" size={12}/></Button>
        </>}
        <Dropdown label={isPr ? "Sort PRs" : "Sort issues"} options={GIT_SORTS} value={sort} onChange={changeSort} icon={<Icon name="sort"/>}/>
      </div>
    </div>
    {items.length > 0 && (sort === "repository" ? <RepoGroups repos={repos} filter={filter} open={openUrl} /> : <ItemRun repos={repos} sort={sort} open={openUrl} />)}
    {!items.length && <div className="cc-empty"><span>{empty}</span>{narrowed && allItems.length > 0 && <Button look="quiet" small onClick={showAll}>Show all</Button>}</div>}
  </div>;
}

/// A line per repository. A `narrowed` list opens them all, so every match shows.
function repoLines(view: Pick<GitItemsView, "items">, narrowed: boolean, now: number): HomeRepo[] {
  const machines = state.home?.machines?.filter(m => m.can_host !== false);
  const rows = projectsWithOpen(view, projectRows() || []);

  return rows.map(row => {
    const importing = rowImports.get(row.key), project = row.project;
    const start = project && { continue: (item: GitItemRow) => continueButton(item, project, machines), review: (item: GitItemRow) => reviewButton(item, project, machines), menu: (item: GitItemRow) => itemMenu(item, project, machines) };
    return { key: row.key, name: row.repo, failed: importing && importing !== "busy" ? importing.error : null, last: row.last, waiting: row.waiting, color: projectColor(project?.name ?? null), open: narrowed || !startsFolded(row, rows.length, now), items: row.items, start: start || null,
      action: project ? { label: "Open project", project: project.name, windowProps: projectWindowProps(project.name), run: () => openFromMain({ view: "projects", arg: { project: project.name } }, project.name) } : { label: importing === "busy" ? "Importing…" : "Import project", disabled: importing === "busy", run: () => { void quickImport(row); } } };
  });
}

// ---------- Home ----------

/// The Home tab on screen.
export let homeTab: HomeTab = "overview";
/// The tab each section Home can jump to sits on.
const TAB_OF: Record<string, HomeTab> = {
  "sec-needs": "overview", "sec-running": "overview",
  "sec-prs": "prs", "sec-issues": "issues", "sec-machines": "machines",
};

/// The phone's tab bar lights Machines for Home's Machines tab. An event, since the bar's
/// module imports this one.
export const HOME_TAB_EVENT = "beep:home-tab";
const homeTabChanged = () => document.dispatchEvent(new Event(HOME_TAB_EVENT));

/// How the board lays its sessions out: for review, or by lane.
const GROUPINGS = [{ id: "review", label: "Review" }, { id: "lanes", label: "Lanes" }] as const;
type Grouping = typeof GROUPINGS[number]["id"];
const GROUPING_KEY = "beep.home.grouping";
const readGrouping = (): Grouping => GROUPINGS.find(grouping => grouping.id === getItem(GROUPING_KEY))?.id ?? "review";
let grouping = readGrouping();
onStorageChange(key => { if (key === null || key === GROUPING_KEY) grouping = readGrouping(); });

function changeGrouping(next: Grouping) {
  grouping = next;
  setItem(GROUPING_KEY, next);
  draw();
}

export function openHomeTab(tab: HomeTab) {
  homeTab = tab;
  homeTabChanged();
  draw();
  windowHost("view").scrollTop = 0;
}

/// The machines last drawn with a low disk, for the alert's gap between 5 and 10 GB.
let lowDiskIds: ReadonlySet<string> = new Set();

/// Home: the machines strip, then one tab at a time. A tab with nothing in
/// it is left out; Overview and Machines stay.
function page(home: HomeView) {
  const { machines, running } = home;
  const projects = projectRows() || [], git = state.git;
  const gitOn = !!git?.hosts?.length || projects.length > 0 || !!state.gitError;
  const prs = git?.items.filter(item => item.kind === "pull_request") ?? [];
  const issues = git?.items.filter(item => item.kind === "issue") ?? [];
  const tabs: { key: HomeTab; label: string; count: number | null; on: boolean }[] = [
    { key: "overview", label: "Board", count: null, on: true },
    { key: "projects", label: "Projects", count: null, on: nativeSessions() && !isMobile() },
    { key: "prs", label: "PRs", count: prs.length, on: gitOn },
    { key: "issues", label: "Issues", count: issues.length, on: gitOn },
    { key: "machines", label: "Machines", count: null, on: !!machines },
  ];
  const shownTabs = tabs.filter(t => t.on);
  const tab = shownTabs.find(t => t.key === homeTab) || shownTabs[0];
  if (homeTab === "machines" && machines) readSyncDetails();
  const offline = machines?.filter(m => m.can_host !== false && !m.online && !m.connecting && Date.now() - m.seen_at < OFFLINE_NOTE_MS).map(m => m.name) ?? [];

  const low = lowDisks(machines ?? [], lowDiskIds);
  lowDiskIds = new Set(low.map(disk => disk.id));

  return { machines, mac: machines ? thisMacRow(MACHINES.mac, machines, hostName() === "this server" ? "This server" : "This computer") : null, jump,
    menu: (machine: NonNullable<typeof machines>[number], event: MouseEvent) => showMachineMenu(machine, () => [], event),
    useMac: () => { void useThisMac(); }, error: state.error, unavailable: !machines && !running, offline, lowDisk: low, link: unlinkedServer(machines) ? () => openJoinTicket() : null,
    // The board's switch shows while a session is open: without one there is nothing to review.
    tools: tab.key === "overview" && running?.length ? <Segmented label="Lay out sessions" options={GROUPINGS} value={grouping} onChange={changeGrouping}/> : null,
    content: tab.key === "prs" ? <HomeGit kind="pull_request" items={prs} hosts={git?.hosts ?? []} />
      : tab.key === "issues" ? <HomeGit kind="issue" items={issues} hosts={git?.hosts ?? []} />
      : tab.key === "overview" ? <HomeOverview home={home} review={!!running?.length && grouping === "review"} />
      : tab.key === "projects" ? <ProjectLibrary machines={machines ?? []} />
      : machines ? <HomeMachines machines={machines} /> : null,
    tabs: shownTabs, selected: tab.key, open: openHomeTab };
}

/// Before Home first loads: the dots, then Retry and Show log once the wait is long.
function drawConnecting() {
  const secs = Math.round((Date.now() - state.since) / 1000);
  placeWindowParts({ home: <ConnectingView stuck={stuck()} text={`No answer from your machines for ${secs} seconds. Still trying.`}
    retry={() => { void refresh(); drawConnecting(); }}
    log={() => { void invoke("open_log").catch(e => console.warn("opening the log:", e)); }} /> });
}

export function draw() {
  // A hidden Home draws when it is shown: its mount refreshes.
  if (currentLocation()?.view && currentLocation()?.view !== "home") return;
  if (!state.home) return drawConnecting();
  const home = homeForDisplay(state.home), view = windowHost("view");
  const top = view.scrollTop;
  placeWindowParts({ home: <HomeShell {...page(home)} /> });
  view.scrollTop = top;
  applyScroll();
  scrollTarget = null;
}

homeDataChanged.follow(draw);
termsChanged.follow(() => { if (currentLocation()?.view === "home") draw(); });
syncChanged.follow(() => { if (currentLocation()?.view === "home") draw(); });

sessionsRead.add(() => draw());
onPlaces(() => draw());
onMoves(() => draw());
onClosing(() => draw());

/// When Home last asked for the open items; null before the first ask.
let gitReadAt: number | null = null;

export const homeView: CenterView<"home"> = {
  title: () => ({ title: "Home", sub: new Date().toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" }) }),
  mount() {
    draw();
    ensureHome();
    ensureAllTerms();
    readHomeSessionsIfStale();

    // Forge changes reach Home only while it shows, so the open items read
    // again on opening once they are old or failed.
    if (gitReadAt === null || state.gitError !== null || Date.now() - gitReadAt >= UNWATCHED_MS) {
      gitReadAt = Date.now();
      void refreshGit();
    }
  },
};


/// Element Home scrolls to once it has drawn.
let scrollTarget: string | null = null;

export function jump(id?: string) {
  if (!go("home")) return;
  const tab = !id ? "overview" : id.startsWith("m-") ? "machines" : TAB_OF[id];

  if (tab && tab !== homeTab) {
    homeTab = tab;
    homeTabChanged();
    if (state.home) draw();
  }

  if (!id) return glide(windowHost("view"), 0, "snap", { landed: null, done: null });
  scrollTarget = id;
  // Home redraws when it mounts, so the target is also applied after that draw.
  applyScroll();
}

function applyScroll() {
  if (!scrollTarget) return;
  const el = document.getElementById(scrollTarget);
  if (!el) return;
  scrollTarget = null;
  // A section snaps under the tabs and lights its title; a machine lights its card.
  glideTo(windowHost("view"), el, "snap", { landed: el.querySelector<HTMLElement>(".cc-sec h4") ?? el, done: null });
}
