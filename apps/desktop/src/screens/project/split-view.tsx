import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactElement, type ReactNode } from "react";
import { moveLabel } from "../../stores/agents/move-store.ts";
import { closingNote } from "../../stores/agents/closing.ts";
import { agentName, runningKey, runningWhen, sessionIdle, sessionRuns, type RunningAgent } from "../../stores/agents/running-state.ts";
import { formatAgo } from "../../ui/format.ts";
import type { TerminalRow } from "../../stores/terminals/terminal-state.ts";
import { terminalNote, terminalWhere } from "../../stores/terminals/terminal-list.ts";
import type { Freshness } from "../../ui/pagecache.ts";
import type { TileData } from "./board.ts";
import type { LabelFilter, SplitGroup, SplitItem } from "./split.tsx";
import { Button, EmptyPanel, LineRow, NO_AUTO, Section, SectionHead, Spinner, ProjectLabel } from "../../ui/kit.tsx";
import { HarnessIcon, Icon, PROJECT_COLORS } from "../../ui/icons.tsx";
import { ProjectArt } from "../../ui/painted-art.tsx";
import { SideToggle } from "../../parts/center/side-toggle.tsx";
import { sessionMenu } from "../../parts/session/sessionmenu.ts";
import { sessionDrag } from "../../parts/session/drop-overlay.tsx";
import { sessionOffers } from "../../stores/agents/sessionmenu-state.ts";
import { closeAgentSession } from "../../parts/session/session.tsx";
import type { AgentRow, AgentSession } from "../../stores/agents/agents-state.ts";
import { go } from "../../parts/center/nav.ts";
import type { Nested } from "../../stores/agents/nesting-state.ts";
import { FreshNote } from "./page-view.tsx";
import { ProjectSessions } from "./sessions-view.tsx";
import { PersonaTag } from "../../parts/project/customagents-view.tsx";
import type { SessionRow } from "../../stores/project/projects-state.ts";
import { RoutinesList } from "../../parts/session/routines-view.tsx";
import { useRoutineRows } from "./routines-page.tsx";

export function ProjectNavigation({ groups, picked, openTile }: { groups: readonly SplitGroup[]; picked: string; openTile: (key: string) => void }) {
  return <>{groups.map((group, index) => <Fragment key={`${index}:${group.title}`}>
    {!group.title && index > 0 && <hr/>}
    {group.title && <h4>{group.title}{group.items.length > 0 && <span className="n">{group.items.length}</span>}</h4>}
    {group.note && <div className="note">{group.note}</div>}
    {group.controls}
    {group.labels && group.labels.all.length > 0 && <LabelGroup filter={group.labels}/>}
    {group.items.map(item => <Row key={item.key} item={item} picked={picked} filter={group.labels} nav={!group.title} openTile={openTile}/>)}
  </Fragment>)}</>;
}

export function LabelGroup({ filter }: { filter: LabelFilter }) {
  return <div className="pj-labels">{filter.all.map(label => <Label key={label} label={label} filter={filter} button/>)}</div>;
}

export function Row({ item, picked, filter, nav, openTile, onMiddleClick, depth }: { item: SplitItem; picked: string | null; filter?: LabelFilter; nav: boolean; openTile: (key: string) => void; onMiddleClick?: () => void; depth?: number }) {
  return <button type="button" className={`pj-li${nav ? " nav" : ""}${depth ? " kid" : ""}`} style={depth ? { "--depth": depth } as CSSProperties : undefined} title={item.title} aria-current={item.key === picked ? "true" : undefined} {...(item.chat ? sessionDrag(item.chat) : null)}
    onClick={() => item.open ? item.open() : openTile(item.key)} onContextMenu={item.menu ? e => item.menu?.(e.nativeEvent) : undefined}
    onMouseDown={onMiddleClick && (event => { if (event.button === 1) event.preventDefault(); })}
    onAuxClick={onMiddleClick && (event => {
      if (event.button !== 1) return;
      event.preventDefault();
      onMiddleClick();
    })}>
    {nav ? <><span className="t"><b>{item.title}</b></span><span className="c">{item.sub}</span></> : <>
      {item.lead && <span className="lead">{item.lead}</span>}<span className="t"><b>{item.title}{item.mark}</b><span>{item.sub}{item.tags?.map(label => filter ? <Label key={label} label={label} filter={filter}/> : <i className="pj-tag" key={label}>{label}</i>)}</span></span>
      <span className="r">{item.right}</span>
    </>}
  </button>;
}

function Label({ label, filter, button = false }: { label: string; filter: LabelFilter; button?: boolean }) {
  const cls = `pj-tag lab${label === filter.on ? " on" : ""}`;
  const pick = (event: React.MouseEvent) => { event.stopPropagation(); filter.pick(label); };
  return button ? <button type="button" className={cls} onClick={pick}>{label}</button> : <i className={cls} onClick={pick}>{label}</i>;
}

/// What a working session does now; null while it moves, closes or asks.
export const runningDoing = (row: RunningAgent) => sessionRuns(row) && row.status !== "asking" && !moveLabel(row) && !closingNote(row) ? row.doing : null;

/// `doing` names what a working agent is doing, when it says, in place of the time. `compact` is a
/// card's head: a spinner alone while it works, else the age without "ago".
export function RunningStatus({ row, doing = false, compact = false }: { row: RunningAgent; doing?: boolean; compact?: boolean }) {
  const moving = moveLabel(row), closing = closingNote(row);
  if (moving) return <span className={`chip ${moving.chip === "Moving" ? "run" : "bad"}`}>{moving.chip}</span>;
  if (closing) return closing;
  if (row.status === "asking") return <span className="chip wait">needs you</span>;
  if (sessionRuns(row)) return <span className="cc-running"><Spinner dot label={row.status === "starting" ? "Starting" : "Working"} />{compact ? null : doing && row.doing ? <span className="doing">{row.doing}</span> : runningWhen(row)}</span>;
  return compact ? runningWhen(row).replace(/ ago$/, "") : runningWhen(row);
}

/// A project's sessions in place of the sidebar while one of them shows. Its head mirrors the
/// sidebar's: the project's name, which goes back to its page. The main window adds a way to `all` the
/// projects, the button that hides the column and a new conversation in this project. Then its `RailList`. `current` is the running key of the session on screen. At the foot, over the project's
/// painting, a card with its branch, pull requests, issues and machines.
export function ProjectRail({ project, index, label, running, past, under, hasMore = false, loadingMore = false, loadMore, current, card, back, all }: {
  project: string; index: number; label: string; running: RunningAgent[]; past: SessionRow[]; under: ReadonlyMap<string, readonly Nested[]>;
  hasMore?: boolean; loadingMore?: boolean; loadMore?(): void; current: string | null; card: RailCard | null; back(): void; all: { open(): void; start(): void } | null;
}) {
  return <>
    <ProjectArt project={project} />
    <div className="cc-head" data-tauri-drag-region="" />
    {all && <div className="cc-brand"><Button look="quiet" className="rail-back all" onClick={all.open}><Icon name="back" size={14} />All projects</Button><SideToggle /></div>}
    <div className="cc-brand"><Button look="quiet" className="rail-back" title={`Back to ${label}`} aria-label={label} onClick={back}><ProjectLabel name={label} color={PROJECT_COLORS[index % PROJECT_COLORS.length]}/></Button>{all && <Button look="quiet" className="ibtn" title={`New conversation in ${label}`} aria-label={`New conversation in ${label}`} onClick={all.start}><Icon name="plus" size={14} /></Button>}</div>
    <RailList key={project} running={running} past={past} under={under} hasMore={hasMore} loadingMore={loadingMore} loadMore={loadMore} current={current} more={() => go("projects", { project, tile: "agents" })} />
    {card && <ProjectCard project={project} card={card} />}
  </>;
}

function RailList({ running, past, under, hasMore, loadingMore, loadMore, current, more }: {
  running: readonly RunningAgent[]; past: readonly SessionRow[]; under: ReadonlyMap<string, readonly Nested[]>; hasMore: boolean; loadingMore: boolean; loadMore?(): void; current: string | null; more(): void;
}) {
  const [filter, setFilter] = useState("");
  const [expanded, setExpanded] = useState(false);
  const needle = filter.trim().toLowerCase();
  // The painting shows clearer while no row reaches into it.
  const list = useRef<HTMLDivElement>(null), [clear, setClear] = useState(false);
  const checkClear = useCallback(() => {
    const box = list.current, art = box?.parentElement?.querySelector<HTMLElement>(":scope > .painted-art");
    if (!box || !art) return;
    const end = box.lastElementChild?.getBoundingClientRect().bottom ?? 0, top = art.getBoundingClientRect();
    setClear(box.scrollHeight <= box.clientHeight && end < top.top + top.height * 0.3);
  }, []);
  useEffect(() => {
    const box = list.current;
    if (!box) return;
    const sized = new ResizeObserver(checkClear);
    sized.observe(box);
    return () => sized.disconnect();
  }, [checkClear]);
  const named = (row: AgentRow) => !needle || (row.title || agentName(row.agent)).toLowerCase().includes(needle);
  // A chat stays while one of its subitems matches.
  const matches = (row: RunningAgent | SessionRow) => named(row) || !!under.get(runningKey(row))?.some(n => named(n.row));
  const working: RunningAgent[] = [], idle: RunningAgent[] = [];
  for (const session of running) {
    if (matches(session)) (sessionIdle(session) ? idle : working).push(session);
  }
  const ended = past.filter(matches);
  const shownPast = hasMore || expanded ? ended : ended.slice(0, RAIL_PAST);
  const requestMore = () => {
    if (!loadMore || loadingMore) return;
    setExpanded(true);
    loadMore();
  };
  const onScroll = () => {
    const box = list.current;
    if (!box || !hasMore || loadingMore || !loadMore || needle) return;
    if (box.scrollTop + box.clientHeight >= box.scrollHeight - 80) requestMore();
  };
  const subitemCount = [...under.values()].reduce((sum, rows) => sum + rows.length, 0);
  useLayoutEffect(checkClear, [checkClear, working.length, idle.length, shownPast.length, subitemCount]);
  const startedBy = (chat: RunningAgent | SessionRow) => under.get(runningKey(chat))?.map(({ row, depth }) =>
    <RailLiveRow key={runningKey(row)} session={{ ...row, kind: "agent" }} current={runningKey(row) === current} depth={depth} />);

  const group = (title: string, rows: RunningAgent[]) => rows.length > 0 && <>
    <h4>{title}<span className="n">{rows.length}</span></h4>
    <div className="rail-live">{rows.map(session => <Fragment key={runningKey(session)}>
      <RailLiveRow session={session} current={runningKey(session) === current} />{startedBy(session)}
    </Fragment>)}</div>
  </>;

  return <>
    <input className="ip-field rail-filter" type="search" placeholder="Filter sessions" aria-label="Filter sessions" {...NO_AUTO} value={filter} onChange={e => setFilter(e.currentTarget.value)} />
    <div className="rail-scroll" ref={list} data-clear={clear || undefined} onScroll={onScroll}>
      {group("Working", working)}
      {group("Idle", idle)}
      {!!ended.length && <h4>Past<span className="n">{ended.length}{hasMore && !needle ? "+" : ""}</span></h4>}
      {shownPast.map(session => <Fragment key={runningKey(session)}>
        <RailPastRow session={session} current={runningKey(session) === current} />
        {under.has(runningKey(session)) && <div className="rail-live">{startedBy(session)}</div>}
      </Fragment>)}
      {hasMore && loadMore && <Button look="quiet" className="rail-all" disabled={loadingMore} onClick={requestMore}>{loadingMore ? "Loading…" : "Load more"}</Button>}
      {!hasMore && !expanded && ended.length > RAIL_PAST && <Button look="quiet" className="rail-all" onClick={more}>All {ended.length} sessions</Button>}
    </div>
  </>;
}

const samePersona = (a: AgentRow["persona"], b: AgentRow["persona"]) =>
  a === b || (!!a && !!b && a.name === b.name && a.color === b.color);

const noopTile = () => {};

const RailLiveRow = memo(function RailLiveRow({ session, current, depth }: { session: RunningAgent; current: boolean; depth?: number }) {
  const key = runningKey(session);
  const close = sessionIdle(session) && sessionOffers(session).close ? () => void closeAgentSession(session) : undefined;
  return <Row picked={current ? key : null} nav={false} openTile={noopTile} onMiddleClick={close} depth={depth} item={{
    key, chat: session, lead: <HarnessIcon agent={session.agent} />, title: session.title || agentName(session.agent),
    mark: <PersonaTag persona={session.persona} />, sub: null,
    right: <RunningStatus row={session} />,
    open: () => go("pane", { agent: session }),
    menu: event => void sessionMenu(event, session, picked => go("pane", { agent: picked }), true),
  }} />;
}, (prev, next) => {
  if (prev.current !== next.current || prev.depth !== next.depth) return false;
  const a = prev.session, b = next.session;
  return a === b || (a.machine_id === b.machine_id && a.id === b.id && a.agent === b.agent && a.title === b.title
    && a.status === b.status && (a.subagents ?? 0) === (b.subagents ?? 0) && a.last_activity === b.last_activity
    && a.started_at === b.started_at && a.external === b.external && samePersona(a.persona, b.persona));
});

const RailPastRow = memo(function RailPastRow({ session, current }: { session: AgentRow & Pick<AgentSession, "last_activity">; current: boolean }) {
  const key = runningKey(session);
  return <Row picked={current ? key : null} nav={false} openTile={noopTile} item={{
    key, chat: session, lead: <HarnessIcon agent={session.agent} />, title: session.title || agentName(session.agent),
    mark: <PersonaTag persona={session.persona} />, sub: null,
    right: session.last_activity ? formatAgo(session.last_activity, "short") : "",
    open: () => go("pane", { agent: session }),
    menu: event => void sessionMenu(event, session, picked => go("pane", { agent: picked }), true),
  }} />;
}, (prev, next) => {
  if (prev.current !== next.current) return false;
  const a = prev.session, b = next.session;
  return a === b || (a.machine_id === b.machine_id && a.id === b.id && a.agent === b.agent && a.title === b.title
    && a.last_activity === b.last_activity && samePersona(a.persona, b.persona));
});

/// What the rail's card shows of its project, as its page's rows count it; `null` counts are
/// still being read.
export interface RailCard { prs: number | null; issues: number | null; actions: string; failed: boolean; machines: string }

/// The project's rows that are not sessions, each opening that tab of its page.
const ProjectCard = memo(function ProjectCard({ project, card }: { project: string; card: RailCard }) {
  const open = (tile: string) => () => go("projects", { project, tile });
  const count = (n: number | null) => n === null ? "" : `${n} open`;
  return <div className="rail-card">
    <Button look="quiet" className="rail-card-li" onClick={open("prs")}><Icon name="pr" /><span>Pull requests</span><small>{count(card.prs)}</small></Button>
    <Button look="quiet" className="rail-card-li" onClick={open("issues")}><Icon name="issue" /><span>Issues</span><small>{count(card.issues)}</small></Button>
    <Button look="quiet" className="rail-card-li" onClick={open("actions")}><Icon name="run" /><span>Actions</span><small className={card.failed ? "bad" : undefined}>{card.actions}</small></Button>
    <Button look="quiet" className="rail-card-li" onClick={open("machines")}><Icon name="sync" /><span>Machines</span><small>{card.machines}</small></Button>
  </div>;
}, (prev, next) => prev.project === next.project && prev.card.prs === next.card.prs && prev.card.issues === next.card.issues
  && prev.card.actions === next.card.actions && prev.card.failed === next.card.failed && prev.card.machines === next.card.machines);

/// The past sessions the rail lists; the project's page has them all.
const RAIL_PAST = 40;

export interface RecentSessions {
  rows: SessionRow[] | null;
  empty: string | null;
  count: number;
  freshness: Freshness | null;
  more: boolean;
  loadingMore: boolean;
  loadMore(): void;
}
function RecentSessionsSection({ session }: { session: RecentSessions }) {
  return <div id="sec-sessions"><div className="cc-sec"><h4>Past sessions{!!session.count && <span className="n">{session.count}{session.more ? "+" : ""}</span>}{session.freshness && <FreshNote freshness={session.freshness} className=" ss-updating"/>}</h4></div>{session.rows ? <div style={{ display: "contents" }}><div className="cc-panel"><ProjectSessions rows={session.rows} all={false} hasMore={session.more} loadingMore={session.loadingMore} loadMore={session.loadMore}/></div></div> : <EmptyPanel text={session.empty} />}</div>;
}

export function ProjectFallback({ session, machines, running, agents, routines }: { session: RecentSessions; machines: ReactElement; running: ReactElement; agents: ReactElement; routines: ReactElement }) {
  return <><RecentSessionsSection session={session}/><div className="ca-col">{machines}{running}{routines}{agents}</div></>;
}

/// The first routines of project `project`'s chats, titled to open them all when `openTile` is given; nothing without any.
export function RoutinesBox({ project, sessions, openTile }: { project: string; sessions: readonly SessionRow[]; openTile?: (key: string) => void }) {
  const rows = useRoutineRows(sessions).filter(row => row.project === project);

  return rows.length ? <OverviewBox title="Routines" count={rows.length} open={openTile && (() => openTile("routines"))}><RoutinesList rows={rows.slice(0, 5)}/></OverviewBox> : null;
}

function OverviewRow({ item, openTile }: { item: SplitItem; openTile: (key: string) => void }) {
  return <LineRow lead={item.lead} title={item.title} mark={item.mark} sub={item.sub} right={<>{item.right}{item.tags?.slice(0, 3).map(label => <i className="pj-tag" key={label}>{label}</i>)}</>} onOpen={() => item.open ? item.open() : openTile(item.key)} onContext={item.menu} events={item.chat ? sessionDrag(item.chat) : undefined} />;
}

function OverviewBox({ title, count, open, children }: { title: string; count: number | string; open?: () => void; children: ReactNode }) {
  return <Section id="" title={open ? <Button className="lk" onClick={open}>{title}</Button> : title} count={count}>{children}</Section>;
}

export function ProjectOverview({ run, prs, issues, prNote, issueNote, machines, terminals, session, routines, openTile, openTerminal }: {
  run: SplitItem[]; prs: SplitItem[]; issues: SplitItem[]; prNote: string | undefined; issueNote: string | undefined;
  machines: TileData; terminals: TerminalRow[]; session: RecentSessions; routines: ReactElement;
  openTile: (key: string) => void; openTerminal: (terminal: TerminalRow) => void;
}) {
  const rows = (items: SplitItem[]) => items.map(item => <OverviewRow key={item.key} item={item} openTile={openTile}/>);
  const empty = (title: string, note: string | undefined) => <div id=""><SectionHead title={title} /><EmptyPanel text={note ?? ""} /></div>;
  return <><div>
    {!!run.length && <OverviewBox title="Running" count={run.length} open={() => openTile("running")}>{rows(run.slice(0, 5))}</OverviewBox>}
    <RecentSessionsSection session={session}/>
    {!!machines.rows.length && <OverviewBox title="Machines" count={machines.count} open={() => openTile("machines")}>{machines.rows.slice(0, 5).map((row, index) => <LineRow key={row.id ?? index} lead={<span className={`ddot${row.dot ? " off" : ""}`}/>} title={row.text ?? ""} sub={row.note} rowTitle={row.title || row.text || ""} textTitle={row.text || ""} onOpen={() => openTile("machines")} />)}</OverviewBox>}
    {!!terminals.length && <OverviewBox title="Terminals" count={terminals.length} open={() => openTile("machines")}>{terminals.slice(0, 5).map(terminal => <LineRow key={`${terminal.machine_id}:${terminal.id}`} lead={<span className={`ddot${terminal.state === "running" ? "" : " off"}`}/>} title={terminal.name} sub={<>{terminal.machine_name} · {terminalWhere(terminal)}</>} right={terminalNote(terminal, ms => formatAgo(ms, "short"))} rowTitle={`${terminal.machine_name}: ${terminal.command} in ${terminal.cwd}`} onOpen={() => openTerminal(terminal)} />)}</OverviewBox>}
    {routines}
  </div><div>
    {prs.length ? <OverviewBox title="Pull requests" count={prs.length} open={() => openTile(prs[0].key)}>{rows(prs.slice(0, 5))}</OverviewBox> : empty("Pull requests", prNote)}
    {issues.length ? <div id=""><SectionHead title={<Button className="lk" onClick={() => openTile("issues")}>Issues</Button>} count={issues.length} /><div className="cc-panel pj-scroll pj-ov-issues">{rows(issues)}</div></div> : empty("Issues", issueNote)}
  </div></>;
}

export function ProjectStatus({ cells, openTile }: { cells: readonly { label: string; text: string | null; key: string; bad?: boolean }[]; openTile: (key: string) => void }) {
  return <>{cells.filter(cell => cell.label && cell.text !== null).map(cell => <button type="button" className="m" key={cell.key} onClick={() => openTile(cell.key)}><b>{cell.label}</b>{cell.text && <span className={cell.bad ? "bad" : ""}>{cell.text}</span>}</button>)}</>;
}

export function SessionTabs({ selected, sessions, agents, select }: { selected: "sessions" | "agents"; sessions: number; agents: number; select: (tab: "sessions" | "agents") => void }) {
  return <>{([["sessions", "Sessions", sessions], ["agents", "Agents", agents]] as const).map(([key, label, count]) =>
    <button key={key} type="button" role="tab" aria-selected={key === selected} onClick={() => select(key)}>{label}{count ? <span className="n">{count}</span> : null}</button>)}</>;
}
