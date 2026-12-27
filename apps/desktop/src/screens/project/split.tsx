import type { ChatRef } from "../../stores/agents/mention-state.ts";
import { projectPlaces } from "../../stores/project/projectrows.ts";
import { moveStore } from "../../stores/agents/move-store.ts";
import { MACHINES } from "../../stores/machines/machine-store.ts";
import { Fragment, type ReactNode } from "react";
import { LabelGroup, ProjectNavigation, ProjectOverview, ProjectStatus, Row, RoutinesBox, RunningStatus, SessionTabs } from "./split-view.tsx";
import { projectCards } from "./lanes.tsx";
import { isMobile } from "../../ui/platform.ts";
import { Board } from "../center/lanes-view.tsx";
import { frontLayout } from "../../ui/skin.ts";
import { issueStartPlan, loadStartHosts, startIssues, workOnIssue, startIssue, discussThread, workOnPr, startPrWork, reviewPr, startReview, projectButtons, earlierReview, issueSession, sessionState } from "../../parts/project/composer.tsx";
import { teamNote, teamOf, teamLogins, assign } from "../../parts/project/team.ts";
import { prSession } from "../../stores/project/pr-session.ts";
import type { TaskSession } from "../../stores/project/projectbar.ts";
import type { ProjectPick } from "../../stores/agents/agentmodels.ts";
// A project page's split: the list of PRs, issues and machines on the
// left, the picked row's view on the right.
import { sessionVisible } from "../../stores/agents/closing.ts";
import { formatAgo, plural } from "../../ui/format.ts";
import { agentLabel, projectPastSessions, type Project, type WhereRow } from "../../stores/project/projects-state.ts";
import { projectRef } from "../../stores/project/localid.ts";
import { FreshNote, Parts, hostPart, viewPart, type PagePart } from "./page-view.tsx";
import type { TerminalRow } from "../../stores/terminals/terminal-state.ts";
import { terminalTile } from "../../stores/terminals/terminal-list.ts";
import { fileSyncTile } from "../../parts/project/filesync.ts";
import { machineTile } from "./board.ts";
import { issueMeta, prMeta, sortedPrs, type IssueRow, type PullRequestRow, type RepoActs } from "../../parts/project/threads.ts";
import { arranged, choiceOf, issueSelection, outcomes, setIssueSelection, starting, type Outcome } from "../../stores/project/openlist.ts";
import { OPENED_IN, pickedInOrder, startLabel, type StartEntry, type StartRow } from "../../stores/project/openlist-state.ts";
import { gitOf, sessionsOf, state } from "../../stores/center/state.ts";
import { projectBranch } from "../../stores/project/gitsync-state.ts";
import { go } from "../../parts/center/nav.ts";
import { sessionMenu } from "../../parts/session/sessionmenu.ts";
import { agentsSection, customAgentsCount, customAgentsSection, whereSection } from "./detailsections.tsx";
import { openUrl, useBuildCapabilities } from "../../ui/tauri.ts";
import { fsync, runs } from "../../parts/project/sections.ts";
import { terms, thr, details } from "../../parts/project/stores.ts";
import { threadPane } from "./threaddetail.tsx";
import { gitHistory } from "./tiles.tsx";
import { pa, projectChanged } from "../../stores/project/barstate.ts";
import { openTile, projectShell, renderProjectShell } from "./tiles.tsx";
import { sessionsHost, sessionsList } from "./loads.tsx";
import { hasMoreSessions, loadSessions } from "../../parts/project/sessionsload.ts";
import { sessionsDue } from "../../stores/center/state.ts";
import { byRecent, type RunningAgent, runningKey } from "../../stores/agents/running-state.ts";
import { runningLineAt } from "../../stores/agents/place.ts";
import { HarnessIcon } from "../../ui/icons.tsx";
import { Button, Checkbox, Chip, EmptyPanel, IconButton } from "../../ui/kit.tsx";
import { RoutinesFollow } from "../../parts/session/routines-view.tsx";
import { ProjectRoutines, routineRowsOf } from "./routines-page.tsx";
import { RoutineMark } from "../../parts/session/routine-mark.tsx";
import { routineSnapshot } from "../../parts/session/routines.ts";
import { HorizonArt } from "../../ui/painted-art.tsx";
import { boardFiltered, IssueOwners, IssueOwnersCell, myIssues, TeamFilter, TeamPage, teamIssues } from "./team-view.tsx";

function ProjectIssues({ items, filter, owners, controls, start, selection, pick, openTile: open }: {
  items: readonly SplitItem[]; filter: LabelFilter; owners: ReactNode; controls: ReactNode; start: ReactNode;
  selection: (id: string) => boolean | null; pick: (id: string, checked: boolean) => void; openTile: (key: string) => void;
}) {
  return <>{controls}{owners}<LabelGroup filter={filter}/>
    <div className="pj-rows">{items.map(item => {
      const checked = item.start ? selection(item.key) : null;
      const row = <Row item={item} picked={null} filter={filter} nav={false} openTile={open}/>;
      return checked === null ? <Fragment key={item.key}>{row}</Fragment> :
        <div className="pj-prow" key={item.key}><label className="pick"><Checkbox label="Pick this issue" checked={checked} contained change={value => pick(item.key, value)} /></label>{row}</div>;
    })}</div>{start}</>;
}

function OpenListControls({ list, redraw, issues, loadHosts, flexItem = false }: { list: string; redraw(): void; issues: boolean; loadHosts(): Promise<void>; flexItem?: boolean }) {
  const choice = choiceOf(list);
  return <div className="pj-ctl" style={flexItem ? { flex: "none" } : undefined}><span className="seg">{OPENED_IN.map(window => <Button key={window.id} look="quiet" small className={choice.window === window.id ? "on" : ""} aria-pressed={choice.window === window.id} onClick={() => { choice.window = window.id; redraw(); }}>{window.label}</Button>)}</span><span className="sp" /><Button look="quiet" small onClick={() => { choice.order = choice.order === "newest" ? "oldest" : "newest"; redraw(); }}>{choice.order === "newest" ? "Newest first" : "Oldest first"}</Button>{issues && <Button look="quiet" small className={choice.selecting ? "on" : ""} aria-pressed={choice.selecting} onClick={() => { choice.selecting = !choice.selecting; choice.confirming = false; if (!choice.selecting) choice.picked.clear(); else void loadHosts().then(redraw).catch(error => console.warn("agent hosts:", error)); redraw(); }}>Select</Button>}</div>;
}

function OpenListStart({ list, shown, redraw, plan: planFor, run, flexItem = false }: { list: string; shown: readonly StartEntry[]; redraw(): void; plan(entries: readonly StartEntry[]): StartRow[] | null; run(rows: readonly StartRow[], done: (started: StartRow[]) => void): Promise<Outcome>; flexItem?: boolean }) {
  const choice = choiceOf(list), done = outcomes.get(list), busy = starting.has(list);
  const style = flexItem ? { flex: "none" } : undefined;
  const code = (row: StartRow) => `${row.entry.project ? `${row.entry.project} ` : ""}#${row.entry.number}`;
  const result = done ? (() => {
    const text = [done.started.length ? `Started ${done.started.map(code).join(", ")}.` : "Nothing started."];
    if (done.failed) text.push(`${code(done.failed)} failed: ${done.error}`);
    if (done.left.length) text.push(`Left out: ${done.left.map(row => `${code(row)} (${row.skip})`).join(", ")}.`);
    return <div className={`pj-start${done.error ? " cc-err" : ""}`} style={style}><span>{text.join(" ")}</span><span className="sp" /><IconButton icon="close" label="Dismiss" look="quiet" small onClick={() => { outcomes.delete(list); redraw(); }} /></div>;
  })() : null;
  if (!choice.selecting) return result;
  const picked = pickedInOrder(shown, choice.picked);
  if (!choice.confirming) return <div className="pj-start" style={style}><span>{picked.length} picked</span><span className="sp" /><Button look="primary" small disabled={!picked.length} onClick={() => { choice.confirming = true; redraw(); }}>{startLabel(picked.length)}</Button>{result}</div>;
  const plan = planFor(picked);
  if (!plan) return <div className="pj-start" style={style}><span>Reading machines…</span></div>;
  const runnable = plan.filter(row => !row.skip);
  const start = async () => {
    if (starting.has(list)) return;
    starting.add(list); redraw();
    const outcome = await run(plan, redraw);
    starting.delete(list); outcomes.set(list, outcome);
    choice.picked.clear(); choice.confirming = false; choice.selecting = !!outcome.error; redraw();
  };
  return <div className="pj-start ask" style={style}><b>{startLabel(runnable.length)}?</b><span>One new worktree each, started one after another. Each runs on your plan.</span>{plan.map(row => <span key={row.entry.key} className={row.skip !== null ? "skip" : ""}>{row.entry.project ?? "No project"} #{row.entry.number} {row.entry.title}{row.skip !== null ? ` (${row.skip})` : ` on ${agentLabel(row.agent)}, ${row.machine_name}`}</span>)}<span className="acts"><Button look="primary" small disabled={busy || !runnable.length} onClick={() => { void start(); }}>{busy ? "Starting…" : startLabel(runnable.length)}</Button><Button look="quiet" small disabled={busy} onClick={() => { choice.confirming = false; redraw(); }}>Cancel</Button></span></div>;
}

/// The split shows for every imported project.
export function splitOn(p: Project) {
  return p.imported;
}

/// One row of the split's list: it shows its detail at the right, or with
/// `open` goes somewhere else (a running agent opens in the pane).
export interface SplitItem {
  key: string;
  lead?: ReactNode;
  title: string;
  sub: ReactNode;
  /// Labels, as chips after `sub`.
  tags?: string[];
  /// When it opened, in milliseconds since the Unix epoch; none when unknown.
  opened?: number | null;
  /// What Start N agents takes of an issue.
  start?: StartEntry;
  right?: ReactNode;
  /// Shown after the title.
  mark?: ReactNode;
  open?: () => void;
  /// The chat it opens, which it drags onto a composer as a link.
  chat?: ChatRef;
  /// What right-clicking the row does.
  menu?: (e: MouseEvent) => void;
  detail?: () => PagePart[];
}

/// A list's label filter: the labels its items carry, the one picked, and
/// what picking one does.
export type LabelFilter = { all: string[]; on?: string; pick: (label: string) => void };
/// A group of the list: its title, rows, and a note in place of rows.
/// A group without a title is set off from the one above it by a rule.
export type SplitGroup = { title: string; items: SplitItem[]; note?: string; labels?: LabelFilter; controls?: ReactNode };

/// The label each list is filtered to, by list key.
const listLabel = new Map<string, string>();

/// `items` filtered to the label picked for list `key`, and the chips that
/// pick one; `redraw` runs on a pick. A label gone from every item clears.
function labelFilter<T>(key: string, items: T[], tags: (i: T) => string[] | undefined, redraw: () => void) {
  const all = [...new Set(items.flatMap(i => tags(i) || []))].sort();
  const pick = listLabel.get(key), on = pick && all.includes(pick) ? pick : undefined;
  const labels: LabelFilter = { all, on, pick: l => {
    if (on === l) listLabel.delete(key); else listLabel.set(key, l);
    redraw();
  } };
  return { items: on ? items.filter(i => tags(i)?.includes(on)) : items, labels };
}

/// The note of a code host list: why it could not be read, or that it reads.
function hostNote(list: unknown[] | null | undefined, error: string, none: string) {
  if (error) return error;
  if (list === undefined) return "Reading…";
  return list?.length ? undefined : none;
}

/// The project page: everything going on in one list at the left, the
/// picked row's detail and actions at the right.
export function projectSplit(p: Project, rows: WhereRow[], known: boolean, running: RunningAgent[]): PagePart[] {
  const agent = projectRef(p.name);
  const pid = agent.project_id;
  const asked = pa.run;

  if (asked?.project === p.name) {
    pa.run = null;
    queueMicrotask(() => runs.show(pid, asked.id, asked.host));
  }

  const sessions = sessionsOf(p.name);
  const routineCount = routineRowsOf(routineSnapshot(), sessions ?? []).filter(row => row.project === p.name).length;
  if (sessions === undefined || sessionsDue.has(p.name)) loadSessions(p.name);
  if (terms.list(p.name) === undefined) terms.load(p.name);
  thr.ensure(pid);
  const acts = repoActs(p);
  const sync = state.sync.filter(s => s.project === p.name);
  const syncCount = fileSyncTile(fsync.forTile(p.name), sync, new Map(rows.map(m => [m.id, m.name])), useBuildCapabilities.getState().syncthing).count;
  const groups: SplitGroup[] = [];
  // Overview and Running head the list, each one line.
  const top: SplitItem[] = [];
  const project: SplitItem[] = [
    { key: "actions", title: "Actions", sub: runs.tile(pid).count || "", detail: () => [viewPart("actions", runs.section(agent))] },
    // A machine's terminals sit below it, as on Home.
    { key: "machines", title: "Machines", sub: [syncCount || machineTile(rows, sync).count, terminalTile(terms.list(p.name), ms => formatAgo(ms, "short")).count].filter(Boolean).join(" · "), detail: () => [viewPart("where", whereSection(p, rows, known))] },
  ];
  const runItems: SplitItem[] = byRecent(running).map(r => ({
    key: `run:${runningKey(r)}`, lead: <HarnessIcon agent={r.agent} />, ...runningLineAt(r, state.home?.projects || []), mark: <RoutineMark machine={r.machine_id} session={r.id}/>,
    right: <RunningStatus row={r} />, open: () => go("pane", { agent: r }), chat: r,
    menu: e => void sessionMenu(e, r, s => go("pane", { agent: s }), true),
  }));
  if (runItems.length) top.push({ key: "running", title: "Running", sub: String(runItems.length), detail: () => [viewPart("running", agentsSection(running))] });
  // A phone neither invites nor joins: its board shows the team's cards alone.
  const team = isMobile() ? null : teamNote(p.name);
  if (team !== null) project.unshift({ key: "team", title: "Team", sub: team, detail: () => [viewPart("team", <TeamPage project={p.name} machines={p.machines.map(m => m.name)} running={running.length}/>)] });
  groups.push({ title: "", items: project });
  const past = sessions ? projectPastSessions(sessions, running, [...moveStore.getState().records.values()]).filter(sessionVisible) : [];
  const pastCount = past.length ? `${past.length}${hasMoreSessions(p.name) ? "+" : ""} past` : null;
  groups.push({ title: "", items: [
    // Running agents have their own rows above; this keeps past sessions and the custom agents.
    { key: "agents", title: "Sessions", sub: pastCount ?? "None yet", detail: () => sessionTabs(p, running, rows) },
    { key: "routines", title: "Routines", sub: routineCount ? plural(routineCount, "routine", "routines") : "None", detail: () => [viewPart("routines", <ProjectRoutines project={p.name} sessions={sessions ?? []}/>)] },
    { key: "branches", title: "Git", sub: "History and worktrees", detail: () => [] },
  ] });
  const num = (n: number) => <span className="num">{`#${n}`}</span>;
  const prs = thr.prs(pid), issues = thr.issues(pid);
  // A link to one of the project's open pull requests opens it here.
  const openLink = (url: string) => {
    const pr = prs?.find(open => open.url === url);
    if (pr) openTile(`pr:${pr.number}`); else void openUrl(url);
  };
  const prItems: SplitItem[] = sortedPrs(prs || []).map(pr => ({
    key: `pr:${pr.number}`, opened: pr.created_at, lead: num(pr.number), title: pr.title, sub: prMeta(pr, ms => formatAgo(ms, "short")).join(" · "), tags: pr.labels,
    right: pr.draft ? <Chip kind="" text="draft" /> : undefined,
    menu: e => thr.prMenu(e, agent, acts, pr),
    detail: () => [viewPart("thread", threadPane(details, pid, { ...pr, author: pr.mine ? "you" : pr.author, opened_at: pr.created_at }, thr.prButtons(agent, acts, pr), openLink))],
  }));
  const prKey = `${p.name}:${p.url ?? ""}:prs`;
  const prFilter = labelFilter(prKey, prItems, i => i.tags, () => projectChanged.notify());
  groups.push({ title: "Pull requests", note: hostNote(prs, thr.prsError(pid), "No open pull requests."), controls: <OpenListControls list={prKey} redraw={() => projectChanged.notify()} issues={false} loadHosts={loadStartHosts} />, labels: prFilter.labels, items: arranged(prKey, prFilter.items, i => i.opened) });
  const issueItems: SplitItem[] = teamIssues(p.name, issues || []).map(issue => ({
    key: `issue:${issue.number}`, opened: issue.opened_at, start: { key: `issue:${issue.number}`, project: p.name, number: issue.number, title: issue.title, url: issue.url },
    title: issue.title, sub: <>{num(issue.number)} · {issueMeta(issue, ms => formatAgo(ms, "short"))}</>, tags: issue.labels,
    right: <><IssueOwnersCell project={p.name} issue={issue}/>{issue.linked_pr && <Chip kind="wait" text="PR" title="A pull request is linked to it" />}</>,
    menu: e => thr.issueMenu(e, agent, acts, issue),
    detail: () => [viewPart("thread", threadPane(details, pid, { number: issue.number, title: issue.title, url: issue.url, author: issue.author, opened_at: issue.opened_at }, thr.issueButtons(agent, acts, issue), openLink))],
  }));
  const issueKey = `${p.name}:${p.url ?? ""}:issues`;
  const issueFilter = labelFilter(issueKey, issueItems, i => i.tags, () => projectChanged.notify());
  const issueShown = arranged(issueKey, issueFilter.items, i => i.opened);
  const issueNote = hostNote(issues, thr.issuesError(pid), "No open issues.");
  // Too many to list at the left: the row opens them at the right.
  project.push({ key: "issues", title: "Issues", sub: issueNote || `${issues?.length ?? 0} open`, detail: () => [] });
  // The front page: the board alone, or the Overview beside the list.
  const board = frontLayout("project") === "board";
  const overview = board ? null : projectOverview(p, running, { run: runItems, prs: prItems, issues: issueItems, prNote: hostNote(prs, thr.prsError(pid), "No open pull requests."), issueNote }, machineTile(rows, sync));
  top.unshift({ key: "overview", title: board ? "Board" : "Overview", sub: "", detail: () => overview ? [hostPart(overview)] : [] });
  groups.unshift({ title: "", items: top });
  // An issue opens from Issues, keeping its row lit.
  const all = groups.flatMap(g => g.items);
  const issueDetail = issueItems.find(i => i.key === pa.tile)?.detail;
  // Pull requests open the first one, or say there is none.
  const firstPr = prFilter.items[0] ?? prItems[0];
  const prsPicked = pa.tile !== "prs" ? null : firstPr?.detail ? { key: firstPr.key, detail: firstPr.detail }
    : { key: "prs", detail: () => [viewPart("no-prs", <EmptyPanel text={hostNote(prs, thr.prsError(pid), "No open pull requests.") ?? ""} />)] };
  const picked = prsPicked ?? (issueDetail ? { key: "issues", detail: () => [viewPart("all-issues", <Button look="quiet" small className="pj-back" onClick={() => openTile("issues")}>All issues</Button>), ...issueDetail()] }
    : all.find(i => i.key === pa.tile && i.detail) || all[0]);
  const currentShell = projectShell(p.name);
  currentShell.navView = <ProjectNavigation groups={groups} picked={picked.key} openTile={openTile} />;

  const history = pa.tile === "branches" ? gitHistory.panels(p.name) : null;
  const showIssues = pa.tile === "issues";
  const issuesView = showIssues ? <div className="pj-det"><ProjectIssues
    items={issueShown} filter={issueFilter.labels} owners={<IssueOwners project={p.name} issues={issues || []}/>}
    controls={<OpenListControls list={issueKey} redraw={() => projectChanged.notify()} issues loadHosts={loadStartHosts} flexItem />}
    start={<OpenListStart list={issueKey} shown={issueShown.flatMap(item => item.start ?? [])} redraw={() => projectChanged.notify()} plan={issueStartPlan} run={startIssues} flexItem />}
    selection={(id: string) => issueSelection(issueKey, id)}
    pick={(id: string, checked: boolean) => setIssueSelection(issueKey, id, checked, () => projectChanged.notify())}
    openTile={openTile}
  /></div> : null;
  const det = history ? hostPart(history.detail) : issuesView ? viewPart("issues", issuesView) : viewPart("detail", <Parts className="pj-det" parts={picked.detail?.() ?? []} />);
  const mine = myIssues(p.name, issues || []);
  const cells = [
    { label: projectBranch(gitOf(p.name), MACHINES.mac?.id || null) || "", text: "branch", key: "branches" },
    { label: "Actions", text: runs.tile(pid).count || null, key: "actions", bad: runs.tile(pid).rows[0]?.chip?.text === "failed" },
    { label: plural(running.length, "agent", "agents"), text: "running", key: "running" },
    { label: "Team", text: team, key: "team" },
    { label: "Machines", text: machineTile(rows, sync).count || null, key: "machines" },
    { label: plural(prItems.length, "PR", "PRs"), text: "open", key: "prs" },
    { label: plural(issues?.length ?? 0, "issue", "issues"), text: mine ? `open, ${mine} yours` : "open", key: "issues" },
    { label: "Sessions", text: pastCount, key: "agents" },
    { label: "Routines", text: routineCount ? String(routineCount) : null, key: "routines" },
  ];
  renderProjectShell(currentShell);
  const strip = <div className="cc-mstrip pj-strip"><ProjectStatus cells={cells} openTile={openTile} /><RoutinesFollow changed={() => projectChanged.notify()}/></div>;
  // A picked row a filter hides keeps the list on screen, so the filter can be cleared.
  if (board && (!pa.tile || pa.tile === "overview")) {
    const cards = projectCards({ project: p.name, url: p.url, places: projectPlaces(p), running, past, openTile });
    const view = teamOf(p.name);
    // A phone has no bar to give the page to; a filter that hides every card keeps its chips.
    pa.blank = !cards.length && !boardFiltered(p.name) && !isMobile();
    if (pa.blank) return [viewPart("strip", strip)];
    const active = cards.filter(card => card.lane !== "done").length;
    const density = active === 0 ? "sparse" : active < 4 ? "light" : "busy";
    return [viewPart("horizon", <HorizonArt project={p.name} density={density}/>), viewPart("strip", strip), viewPart("board", <Parts className="pj-board" parts={[
      ...view?.kind === "team" ? [viewPart("team-filter", <TeamFilter project={p.name} view={view}/>)] : [],
      viewPart("lanes", <Board cards={cards} more={{ working: () => openTile("running"), done: () => openTile("agents") }}/>),
    ]} />)];
  }

  return [viewPart("strip", strip), viewPart("split", <Parts className={`${history ? "pj-split gh-layout" : "pj-split"}${pa.tile ? " picked" : ""}`}
    parts={[hostPart(history ? history.navigation : currentShell.navigation), det]} />)];
}

/// The Sessions row's tab on screen.
let sessionTab: "sessions" | "agents" = "sessions";

/// Past sessions and custom agents in two tabs, so each gets the whole height.
function sessionTabs(p: Project, running: RunningAgent[], rows: WhereRow[]): PagePart[] {
  const list = sessionsList(p, running);
  const tabs = viewPart("session-tabs", <div className="cc-tabs pj-tabs" role="tablist"><SessionTabs
    selected={sessionTab} sessions={list.count} agents={customAgentsCount(rows)} select={tab => { sessionTab = tab; projectChanged.notify(); }} /></div>);
  if (sessionTab === "agents") return [tabs, viewPart("custom-agents", customAgentsSection(rows))];

  const note = list.freshness && (list.freshness.spin || list.freshness.text) ? [viewPart("session-note", <FreshNote freshness={list.freshness} className=" ss-updating" />)] : [];
  return [tabs, list.rows ? hostPart(sessionsHost(p.name, list.rows, list.more, list.loadingMore, list.loadMore)) : viewPart("session-empty", <EmptyPanel text={list.empty ?? ""} />), ...note];
}

/// The agent view with terminal `t`, one of project `name`, in a pane tab with the keys.
function openTerminal(name: string, t: TerminalRow) {
  go("pane", { draft: { project: name, machine: t.machine_id, terminal: t } });
}

/// The project's Overview: what runs and ran on the left, the open work on
/// the right, each title opening that row of the list. Issues scroll in their box.
function projectOverview(p: Project, running: RunningAgent[], open: { run: SplitItem[]; prs: SplitItem[]; issues: SplitItem[]; prNote: string | undefined; issueNote: string | undefined }, where: ReturnType<typeof machineTile>) {
  const current = projectShell(p.name);
  current.overviewView = <ProjectOverview {...open} machines={where} terminals={terms.list(p.name) || []}
    session={sessionsList(p, running)} routines={<RoutinesBox project={p.name} sessions={sessionsOf(p.name) ?? []} openTile={openTile}/>} openTile={openTile} openTerminal={terminal => openTerminal(p.name, terminal)} />;
  return current.overview;
}

/// What the Pull requests and Issues sections do on project `p`'s page:
/// Work on it and Work on PR fill the bar.
function repoActs(p: Project): RepoActs {
  return {
    workOn: (issue: IssueRow) => workOnIssue(p.name, issue),
    startIssue: (issue: IssueRow, pick: ProjectPick, machine: string | null) => startIssue(p.name, issue, pick, machine),
    discuss: topic => discussThread(p.name, topic),
    prSession,
    workOnPr: (pr: PullRequestRow) => workOnPr(p.name, pr),
    startPrWork: (pr: PullRequestRow, pick: ProjectPick, machine: string | null) => startPrWork(p.name, pr, pick, machine),
    openSession: (session: TaskSession) => go("pane", { agent: session }),
    reviewPr: (pr: PullRequestRow) => reviewPr(p.name, pr),
    startReview: (pr: PullRequestRow, pick: ProjectPick, machine: string | null) => startReview(p.name, pr, pick, machine),
    button: projectButtons,
    reviewOf: (pr: PullRequestRow) => earlierReview(p.name, pr.number),
    issueSession: (issue: IssueRow) => sessionState(issueSession(p.name, issue), "Working"),
    assignees: () => teamLogins(p.name),
    assign: (issue: IssueRow, login: string) => assign(p.name, issue.number, [login]),
  };
}
