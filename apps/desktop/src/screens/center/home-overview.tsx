import { Fragment, useEffect, useState, type CSSProperties, type FormEvent, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent, type ReactNode } from "react";
import type { AgentEntry, AgentPage } from "../../stores/agents/agents-state.ts";
import { closeSession, sessionVisible, visibleRunning } from "../../stores/agents/closing.ts";
import { openOf, where } from "../../stores/agents/conversation-state.ts";
import { moveLabel } from "../../stores/agents/move-store.ts";
import { runningLineAt } from "../../stores/agents/place.ts";
import { agentName, byRecent, projectOf, runningActiveSince, runningKey, runningLine, sessionRuns, shortAge, type RunningAgent } from "../../stores/agents/running-state.ts";
import { transcriptKey, transcripts } from "../../stores/agents/transcript-cache-state.ts";
import { Board, Card, CardRow, type BoardCard, type CardAction } from "./lanes-view.tsx";
import { LANES, STRETCHES, byLane, endedToday, laneOf, stretchOf, type Stretch } from "../../stores/center/lanes-state.ts";
import { closeAsking, sessionMenu } from "../../parts/session/sessionmenu.ts";
import { conflictList, conflictSub } from "../../parts/project/filesync.ts";
import { fsync } from "../../parts/project/sections.ts";
import { syncProjects } from "../../parts/project/syncpage.ts";
import { HarnessIcon, Icon, PROJECT_COLORS } from "../../ui/icons.tsx";
import { getItem, setItem } from "../../ui/storage.ts";
import { type HomeView, needsLine } from "../../stores/center/home-state.ts";
import { answerNeed, openAsking } from "./needs.ts";
import { homeSessions } from "./homesessions.ts";
import { itemChips, newestFirst, projectsWithOpen, waitsOnYou } from "../../stores/center/openitems-state.ts";
import { continueButton, reviewAgain, reviewButton, startIssue } from "../../parts/center/openitems.ts";
import { addProject, importFromPage, loadFound } from "../../parts/project/addflow.ts";
import { projectName } from "../../stores/project/projects-state.ts";
import { projectRows } from "../../stores/project/projectrows.ts";
import { projectWindowProps } from "../../parts/project/projectops.ts";
import { useOpenProjectWindows } from "../../stores/project/projectwindow.ts";
import { FoundSection } from "../project/outside-lists.tsx";
import { issueDismissed, setIssueDismissed, state } from "../../stores/center/state.ts";
import { go, openFromMain } from "../../parts/center/nav.ts";
import { formatAgo, linkified, reason } from "../../ui/format.ts";
import { isMobile } from "../../ui/platform.ts";
import { conflicted, invoke, openUrl, hostName } from "../../ui/tauri.ts";
import { machinesReach } from "../../parts/machines/machine-state.ts";
import { Button, ChipToggle, EmptyPanel, IconButton, LineCounts, LineRow, NO_AUTO, onRowKey, ProjectColumns, type ProjectGroup, Section, SectionHead, Spinner, useMobileLayout, WindowMark, workLine } from "../../ui/kit.tsx";
import { useRichHtml } from "../../ui/openui.tsx";
import { Segmented } from "../../ui/aria-kit.tsx";
import { Dropdown } from "../../ui/dropdown.tsx";
import { dialogOpen } from "../../ui/parts.tsx";
import { PaintedEmpty } from "../../ui/painted-art.tsx";
import { runningDoing, RunningStatus } from "../project/split-view.tsx";
import { sessions } from "../../stores/agents/sessions.ts";
import { isManagerChat } from "../../stores/agents/assistant-state.ts";
import { inviteCard, useInvites } from "../project/teamjoin.tsx";
import { RoutineMark } from "../../parts/session/routine-mark.tsx";

/// What a running row says at its end: a move or a close, that it asks, or since when. `doing`
/// puts its step there while it works.
function runningStatus(row: RunningAgent, home: HomeView, doing: boolean) {
  const moving = moveLabel(row);
  // Shown as last seen until its machine answers.
  const waiting = !!home.machines?.some(m => m.id === row.machine_id && m.connecting);
  const note = waiting ? <span className="cc-wait">connecting</span> : null;
  return { foot: note ?? <RunningStatus row={row} doing={doing}/>, end: note ?? <RunningStatus row={row} compact/>,
    doing: doing && !waiting ? runningDoing(row) : null, waiting, why: moving?.why ?? null };
}

/// A project's colour, the same as its dot in the sidebar; null for no listed project.
export function projectColor(project: string | null) {
  const at = project === null ? -1 : (projectRows() || []).findIndex(row => row.name === project);
  return at < 0 ? null : PROJECT_COLORS[at % PROJECT_COLORS.length];
}

/// The project a session works in: the imported one that holds its folder.
const sessionProject = (s: { machine_id: string; cwd: string }, home: HomeView) => projectOf(s, home.projects || [])?.name ?? null;

/// The marks beside a session's title: its routine loop and, for a project manager, its tag.
function sessionMark(machine: string, session: string, managers: ReadonlySet<string>) {
  return <><RoutineMark machine={machine} session={session}/>{managers.has(runningKey({ machine_id: machine, id: session })) && <span className="pm-tag">manager</span>}</>;
}

/// What waits on the user: agents' questions, pull requests, sync conflicts.
function needsCards(home: HomeView, managers: ReadonlySet<string>, openWindows: ReadonlySet<string>, mobile: boolean): BoardCard[] {
  const cards: BoardCard[] = [];

  for (const need of home.needs_you) {
    // A computer shows the command apart from the muted line.
    const command = mobile ? null : need.question.detail;
    const details = needsLine(command === null ? need : { ...need, question: { ...need.question, detail: null } });
    const open = () => openAsking(need);
    const asks = home.running?.find(row => row.machine_id === need.machine_id && row.id === need.session);
    const project = asks ? sessionProject(asks, home) : null;
    cards.push({
      project, color: projectColor(project), otherWindow: !!project && openWindows.has(project),
      key: runningKey({ machine_id: need.machine_id, id: need.session }), lane: "needs", session: true, mark: sessionMark(need.machine_id, need.session, managers),
      lead: <HarnessIcon agent={need.agent} />, title: details.title, sub: [project, details.sub].filter(Boolean).join(" · "), command, foot: null,
      // A question answered in words, with nothing to allow, is answered in its chat.
      action: need.question.options.some(option => option.allow) ? { kind: "answer", question: need.question, answer: reply => answerNeed(need, reply) } : { kind: "run", label: "Answer", primary: true, run: open },
      dim: false, theirs: false, hint: null, open, menu: null,
    });
  }

  const repos = new Map(projectsWithOpen(state.git, projectRows() || []).map(repo => [repo.key, repo]));

  for (const item of (state.git?.items || []).filter(waitsOnYou).sort(newestFirst)) {
    if (item.kind === "issue" && issueDismissed(item.url)) continue;

    const open = () => openUrl(item.url);
    const project = repos.get(`${item.host} ${item.repo}`)?.project ?? null;
    // A review can be read on the host, or in a project handed to an agent,
    // and the user's own PR goes on in a project's agent.
    const machines = home.machines?.filter(m => m.can_host !== false);
    const agent = !project || item.kind !== "pull_request" ? null
      : item.review_requested ? reviewButton(item, project, machines)
      : item.authored ? continueButton(item, project, machines) : null;

    const button: CardAction | null = agent && { kind: "agent", item: agent };
    // A phone's row has no room for both: there it is in the menu of the PRs tab.
    const again = project && item.review_requested && agent?.state.kind === "done" && !isMobile();

    cards.push({ gitKind: item.kind, key: item.url, lane: "needs", project: project?.name ?? item.repo, color: projectColor(project?.name ?? null), session: false, lead: <span style={{ display: "contents" }}><Icon name={item.kind === "pull_request" ? "pr" : "issue"} /></span>,
      title: `#${item.number} ${item.title}`, sub: [item.repo, itemChips(item).map(c => c.text).join(", ")].filter(Boolean).join(" · "), foot: null,
      action: item.kind === "issue"
        ? { kind: "several", actions: [
          project ? { kind: "run", label: "Work on issue", primary: false, run: () => startIssue(project, item) }
            : { kind: "run", label: "Open", primary: false, run: open },
          { kind: "dismiss", run: () => setIssueDismissed(item.url, true) },
        ] }
        : again && button ? { kind: "several", actions: [button, { kind: "run", label: "Review again", primary: false, run: () => reviewAgain(item, project) }] }
        : button ?? { kind: "run", label: "Open", primary: false, run: open }, dim: false, theirs: false, hint: item.url, open, menu: null });
  }

  // A project's conflicts share one card: its Machines section lists them.
  for (const project of syncProjects()) {
    const detail = fsync.detail(project), conflicts = conflictList(detail), first = conflicts[0];
    if (!first) continue;
    const one = conflicts.length === 1, open = () => openFromMain({ view: "projects", arg: { project, tile: "machines" } }, project);
    cards.push({ windowProps: projectWindowProps(project), key: `${project}:conflicts`, lane: "needs", project, color: projectColor(project), otherWindow: openWindows.has(project), session: false, lead: <span style={{ display: "contents" }}><Icon name="sync" /></span>,
      title: one ? first.path : `${conflicts.length} files have two copies`, sub: one ? conflictSub(project, first, detail?.machines ?? []) : project, foot: null,
      action: { kind: "run", label: "Resolve", primary: false, run: open, windowProps: projectWindowProps(project) }, dim: false, theirs: false, hint: conflicts.map(conflict => conflict.path).join("\n"), open, menu: null });
  }

  return cards;
}

/// Home shows the session location. Projects optionally shows the current step or last reply.
function runningCards(home: HomeView, managers: ReadonlySet<string>, view: "home" | "compact" | "previews", openWindows: ReadonlySet<string>, since = 0, now = Date.now()): BoardCard[] {
  const projects = home.projects || [];
  const grouped = view !== "home";
  return byRecent(visibleRunning(home.running).filter(row => runningActiveSince(row, since, now))).map(row => {
    const { title, sub: location } = grouped ? runningLine(row, projects) : runningLineAt(row, projects);
    let sub: ReactNode = grouped ? null : location;
    if (view === "previews") {
      const work = workLine(row);
      sub = work ? <>{row.machine_name} · {work}</> : row.machine_name;
    }

    const status = runningStatus(row, home, !grouped), project = sessionProject(row, home);
    const lane = grouped && sessionRuns(row) ? "working" : laneOf(row.status);
    // A finished turn can be closed from its lane's card, so Ready to review empties.
    const close = () => { closeAsking(row, () => closeSession(row)).catch(error => console.warn("close:", error)); };
    return { key: runningKey(row), lane, project, color: projectColor(project), otherWindow: !!project && openWindows.has(project), session: true, chat: row, mark: sessionMark(row.machine_id, row.id, managers), lead: <HarnessIcon agent={row.agent} />,
      title, sub, foot: status.foot, end: status.end, doing: status.doing, action: lane === "review" && !row.external && !grouped ? { kind: "close", run: close } as const : null, dim: status.waiting, theirs: false, hint: status.why,
      open: () => openFromMain({ view: "pane", arg: { agent: row } }, null),
      menu: event => { void sessionMenu(event, row, s => go("pane", { agent: s })); } };
  });
}

/// Home's board: what waits on the user, then every session once, by its lane.
function boardCards(home: HomeView, needs: BoardCard[], running: BoardCard[], managers: ReadonlySet<string>, openWindows: ReadonlySet<string>): BoardCard[] {
  const projects = home.projects || [];
  const shown = new Set(needs.map(card => card.key));
  const cards = [...needs];

  for (const card of running) {
    if (shown.has(card.key)) continue;
    shown.add(card.key);
    cards.push(card);
  }

  for (const session of endedToday(homeSessions().filter(sessionVisible), Date.now()).slice(0, DONE_SHOWN)) {
    const key = runningKey(session);
    if (shown.has(key)) continue;
    const { title, sub } = runningLine(session, projects);
    const project = sessionProject(session, home);
    cards.push({ key, lane: "done", project, color: projectColor(project), otherWindow: !!project && openWindows.has(project), session: true, chat: session, mark: sessionMark(session.machine_id, session.id, managers), lead: <HarnessIcon agent={session.agent} />, title, sub, foot: formatAgo(session.last_activity, "since"), end: shortAge(session.last_activity),
      action: null, dim: false, theirs: false, hint: null, open: () => openFromMain({ view: "pane", arg: { agent: { kind: "agent", ...session } } }, null), menu: null });
  }

  return cards;
}

/// The Done today lane keeps to its latest sessions; the Sessions list has the rest.
const DONE_SHOWN = 8;

/// Home's lanes below the queue: Needs you is the queue.
const QUEUED_LANES = LANES.filter(({ lane }) => lane !== "needs");

/// Home: what waits on the user as a queue, answered in place, over the lanes
/// of every other session, or over the open sessions for `review`.
export function HomeOverview({ home, review }: { home: HomeView; review: boolean }) {
  // Home has no project manager bar, so project managers show on Home with their tag.
  const managers = new Set(sessions.filter(s => isManagerChat(s, home.projects || [])).map(runningKey));
  const openWindows = useOpenProjectWindows();
  const invites = useInvites();
  const mobile = useMobileLayout();
  const cards = boardCards(home, [...invites.map(inviteCard), ...needsCards(home, managers, openWindows, mobile)], runningCards(home, managers, "home", openWindows), managers, openWindows);
  // The review is of the open sessions: the ended ones are in the lanes.
  const queue = cards.filter(card => card.lane === "needs"), lanes = cards.filter(card => card.lane !== "needs" && !(review && card.lane === "done"));

  return <>
    {!!queue.length && <NeedsQueue cards={queue}/>}
    {!!lanes.length && <div id="sec-running">{review ? <Review cards={lanes} rows={new Map((home.running || []).map(row => [runningKey(row), row]))}/> : <Board cards={lanes} lanes={QUEUED_LANES} spread more={{ working: () => go("pane", "agents"), done: () => go("pane", "agents") }}/>}</div>}
    {!queue.length && !lanes.length && <Empty home={home} />}
  </>;
}

type NeedsFilter = "all" | "agents" | "pull_request" | "issue";

function NeedsQueue({ cards }: { cards: BoardCard[] }) {
  const [filter, setFilter] = useState<NeedsFilter>("all");
  const groups = {
    all: cards,
    agents: cards.filter(card => card.session),
    pull_request: cards.filter(card => card.gitKind === "pull_request"),
    issue: cards.filter(card => card.gitKind === "issue"),
  };
  const options = (["all", "agents", "pull_request", "issue"] as const).map(id => {
    const name = { all: "All", agents: "Agents", pull_request: "PRs", issue: "Issues" }[id];
    return { id, label: `${name} ${groups[id].length}`, disabled: !groups[id].length };
  });
  const selected = groups[filter].length ? filter : "all";

  return <Section id="sec-needs" title="Needs you" count={cards.length}
    action={<Segmented<NeedsFilter> label="Filter Needs you" options={options} value={selected} onChange={setFilter}/>}>
    <div key={selected} className="needs-list">
      {groups[selected].map(card => <CardRow key={card.key} card={card}/>)}
    </div>
  </Section>;
}

/// The open sessions for review: the idle one in hand over those that run, beside every idle
/// session, a line each, by when its turn finished. Next and Back, or the arrow keys, walk
/// the list, and a click picks a row; a second click opens it. A stretch's heading folds
/// it, and stepping into a folded stretch opens it.
function Review({ cards, rows }: { cards: readonly BoardCard[]; rows: ReadonlyMap<string, RunningAgent> }) {
  const [order, setOrder] = useState(readOrder);
  const [project, setProject] = useState(ALL_PROJECTS);
  const [picked, setPicked] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(false);
  // The user's own fold choices, true for open; a stretch without one follows its default.
  const [folds, setFolds] = useState<ReadonlyMap<Stretch, boolean>>(new Map());
  const changeOrder = (next: Order) => { setOrder(next); setItem(ORDER_KEY, next); };

  const lanes = byLane(cards), now = Date.now();
  const projects = [{ id: ALL_PROJECTS, label: "All projects" }, ...[...new Set(lanes.review.flatMap(card => card.project ?? []))].sort().map(name => ({ id: name, label: name }))];
  // A project whose last idle session left shows them all again.
  const filter = projects.some(option => option.id === project) ? project : ALL_PROJECTS;
  const idle = (order === "oldest" ? [...lanes.review].reverse() : lanes.review).filter(card => filter === ALL_PROJECTS || card.project === filter);
  const previewable = (card: BoardCard) => {
    const row = rows.get(card.key);
    return row && (!row.external || row.reply_html || row.changes);
  };
  const previews = idle.filter(previewable);
  const at = Math.max(0, previews.findIndex(card => card.key === picked)), inHand = previews.at(at) ?? null;
  const stretchOfCard = (card: BoardCard) => { const row = rows.get(card.key); return stretchOf(row ? row.last_activity || row.started_at : now, now); };
  const setFold = (stretch: Stretch, open: boolean) => setFolds(choices => new Map(choices).set(stretch, open));
  const step = (by: number) => {
    const next = previews.at((at + by) % previews.length) ?? null;
    if (next) setFold(stretchOfCard(next), true);
    setPicked(next?.key ?? null);
  };
  const toggleExpand = () => setExpanded(on => !on);
  const collapse = () => setExpanded(false);
  useReviewKeys(step, expanded, toggleExpand, collapse);
  const mobile = useMobileLayout();

  const list = (items: BoardCard[]) => <div className="bd-runs">{items.map(card =>
    <Card key={card.key} card={card} mobile={mobile}/>)}</div>;
  const running = !!lanes.working.length && <div><SectionHead title="Running" count={lanes.working.length}/>{list(lanes.working)}</div>;
  if (!idle.length) return running;
  const idleHead = <SectionHead title="Idle" count={idle.length}>
    {lanes.review.length > 1 && <span className="bd-tools">
      {projects.length > 1 && <Dropdown label="Project" options={projects} value={filter} onChange={setProject}/>}
      <Segmented label="Order" options={ORDERS} value={order} onChange={changeOrder}/>
    </span>}
  </SectionHead>;
  if (!inHand) return <div className="bd-side">
    <div>{idleHead}{list(idle)}</div>
    {running}
  </div>;
  const stretches = order === "oldest" ? [...STRETCHES].reverse() : STRETCHES;

  return <div className={`bd-review${expanded ? " expanded" : ""}`}>
    <div className="bd-side">
      <div><SectionHead title={`${at + 1} of ${previews.length}`}/><Deck key={inHand.key} card={inHand} row={rows.get(inHand.key) ?? null} done={(at + 1) / previews.length} expanded={expanded} toggleExpand={toggleExpand} open={inHand.open} step={step}/></div>
      {running}
    </div>
    <div>
      {idleHead}
      <div className="cc-panel"><div className="bd-log">{stretches.map(({ stretch, title }) => {
        const part = idle.filter(card => stretchOfCard(card) === stretch);
        if (!part.length) return null;
        const shown = folds.get(stretch) ?? true;

        return <Fragment key={stretch}><h5><button type="button" className="bd-fold" aria-expanded={shown} onClick={() => setFold(stretch, !shown)}><Icon name="chev"/>{title}<span className="n">{part.length}</span></button></h5>{shown && part.map(card =>
          <LineRow key={card.key} lead={card.lead} title={card.title} mark={card.mark} sub="" dim={card.dim} otherWindow={card.otherWindow} current={card.key === inHand.key} rowTitle={card.hint ?? undefined} onContext={card.menu ?? undefined}
            onOpen={() => !previewable(card) || card.key === inHand.key ? card.open() : setPicked(card.key)} right={<><ProjectTag card={card}/>{card.foot}</>}/>)}</Fragment>;
      })}</div></div>
    </div>
  </div>;
}

/// The last agent message in a session's transcript entries, if any.
function lastAgentEntry(entries: readonly AgentEntry[]): AgentEntry | null {
  for (let i = entries.length - 1; i >= 0; i--) {
    if (entries[i].kind === "agent") return entries[i];
  }
  return null;
}

/// Loads the full last agent reply when the deck card is expanded, reusing any cached transcript first.
function useExpandedReply(row: RunningAgent | null, expanded: boolean): { entry: AgentEntry | null; loading: boolean } {
  const key = row ? transcriptKey(openOf(row)) : null;
  const cached = key ? lastAgentEntry(transcripts.peek(key)?.page.entries ?? []) : null;
  const [loaded, setLoaded] = useState<{ key: string; entry: AgentEntry | null } | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!expanded || !row || !key) { setLoading(false); return; }
    let active = true;
    setLoading(true);
    invoke<AgentPage>("agent_view", { ...where(openOf(row)), last: 12 })
      .then(page => { if (active) setLoaded({ key, entry: lastAgentEntry(page.entries) }); })
      .catch(() => { /* falls back to the card snippet */ })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [expanded, key, row?.last_activity]);

  const entry = loaded && loaded.key === key ? loaded.entry : cached;
  return { entry, loading: expanded && loading && !entry };
}

function ExpandedReply({ entry, fallback }: { entry: AgentEntry | null; fallback: ReactNode }) {
  const html = useRichHtml(entry ? (entry.html || linkified(entry.text)) : "");
  return entry ? <div className="reply-full res md">{html}</div> : <div className="reply-full">{fallback}</div>;
}

/// The idle session in hand, which a click opens: how far down the list it is, its line
/// changes and last reply, Close, expand/collapse, and an inline quick-reply field.
function Deck({ card, row, done, expanded, toggleExpand, open, step }: { card: BoardCard; row: RunningAgent | null; done: number; expanded: boolean; toggleExpand(): void; open(): void; step(by: number): void }) {
  const [reply, setReply] = useState("");
  const [sending, setSending] = useState(false);
  const [replyError, setReplyError] = useState("");
  const fullReply = useExpandedReply(row, expanded);
  // A step or expand stays off the card, which would open the session.
  const stepBy = (by: number) => (event: MouseEvent) => { event.stopPropagation(); step(by); };
  const onToggleExpand = (event: MouseEvent) => { event.stopPropagation(); toggleExpand(); };
  const canManage = !!row && !row.external && row.status !== "ended";

  const close = (event: MouseEvent) => {
    event.stopPropagation();
    if (row) closeAsking(row, () => closeSession(row)).catch(error => console.warn("close:", error));
  };

  const sendReply = () => {
    const text = reply.trim();
    if (!row || !text || sending) return;
    setSending(true);
    setReplyError("");
    invoke("agent_steer", { machineId: row.machine_id, agent: row.agent, session: row.id, steer: { prompt: { text } }, seen: null })
      .then(() => setReply(""))
      .catch(error => { if (!conflicted(error)) setReplyError(reason(error)); else setReply(""); })
      .finally(() => setSending(false));
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    event.stopPropagation();
    sendReply();
  };

  const onReplyKey = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      sendReply();
    }
  };

  const cardInteractive = expanded ? {} : { role: "button" as const, tabIndex: 0, onClick: open, onKeyDown: onRowKey(open) };

  return <div className={`bd-deck${expanded ? " expanded" : ""}`} {...cardInteractive}>
    <div className="acts">
      {canManage && <IconButton icon="close" label="Close" look="quiet" small className="bd-deck-close" onClick={close} />}
      <Button small onClick={stepBy(-1)}>Back<kbd>←</kbd></Button>
      <Button small onClick={stepBy(1)}>Next<kbd>→</kbd></Button>
      <Button look="quiet" small className="ibtn bd-deck-expand" aria-label={expanded ? "Collapse card" : "Expand card"} aria-expanded={expanded} title={expanded ? "Collapse (Esc)" : "Expand (E)"} onClick={onToggleExpand}>
        <Icon name={expanded ? "collapse" : "expand"} size={13}/>
      </Button>
    </div>
    <div className="bar" aria-hidden><i style={{ width: `${done * 100}%` }}/></div>
    <div className="meta"><ProjectTag card={card}/><span className="bd-deck-end">{row && <LineCounts changes={row.changes}/>}<span>{card.foot}</span></span></div>
    <b>{expanded ? <button type="button" className="bd-deck-title" onClick={open}>{card.title}{card.mark}{card.otherWindow && <WindowMark />}</button> : <>{card.title}{card.mark}{card.otherWindow && <WindowMark />}</>}</b>
    {row && (expanded ? <ExpandedReply entry={fullReply.entry} fallback={workLine(row)}/> : <div className="reply">{workLine(row)}</div>)}
    {expanded && <div className="bd-deck-foot">
      <span>{fullReply.loading ? <><Spinner/> Loading full reply…</> : row ? `Last reply · ${agentName(row.agent)}` : null}</span>
      <Button look="quiet" small onClick={open}><Icon name="openWindow" size={12}/>Open session</Button>
    </div>}
    {canManage && <form className="bd-reply" onClick={event => event.stopPropagation()} onKeyDown={event => { if (event.key !== "Escape") event.stopPropagation(); }} onSubmit={submit}>
      {expanded
        ? <textarea className="ip-field bd-reply-area" rows={2} {...NO_AUTO} placeholder={`Reply to ${agentName(row.agent)}…`} aria-label="Quick reply" value={reply} disabled={sending}
            onChange={event => { setReply(event.currentTarget.value); if (replyError) setReplyError(""); }} onKeyDown={onReplyKey} />
        : <input className="ip-field" type="text" autoComplete="off" autoCorrect="off" placeholder={`Reply to ${agentName(row.agent)}…`} aria-label="Quick reply" value={reply} disabled={sending}
            onChange={event => { setReply(event.currentTarget.value); if (replyError) setReplyError(""); }} />}
      <Button look="primary" small type="submit" disabled={sending || !reply.trim()}>Send</Button>
      {replyError && <span className="cc-err">{replyError}</span>}
    </form>}
  </div>;
}

/// A session's project, with its colour.
function ProjectTag({ card }: { card: BoardCard }) {
  return <span className="bd-tag">{card.color !== null && <span className="pj-swatch" style={{ "--c": card.color } as CSSProperties}/>}<span className="bd-tag-name">{card.project}</span></span>;
}

/// Left/Right arrows step back and on, `E` toggles expand, and `Escape` collapses the deck card.
function useReviewKeys(step: (by: number) => void, expanded: boolean, toggleExpand: () => void, collapse: () => void) {
  useEffect(() => {
    const keys = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.metaKey || event.ctrlKey || dialogOpen() || !document.querySelector(".bd-review")?.checkVisibility()) return;
      if (event.key === "Escape" && expanded && !event.shiftKey) {
        event.preventDefault();
        collapse();
        return;
      }
      const target = event.target instanceof HTMLElement ? event.target : null;
      // A field, a menu or a group of options takes its own keys.
      const taken = !!target && (target.isContentEditable || !!target.closest("input, textarea, select, [role=menu], [role=radiogroup], [role=tablist], [role=listbox]"));
      if (taken) return;
      if (!event.shiftKey && (event.key === "e" || event.key === "E")) {
        event.preventDefault();
        toggleExpand();
        return;
      }
      const by = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
      if (!by || event.shiftKey) return;

      event.preventDefault();
      step(by);
    };

    document.addEventListener("keydown", keys);
    return () => document.removeEventListener("keydown", keys);
  });
}

/// The filter that leaves every project in: no project has an empty name.
const ALL_PROJECTS = "";

/// How the idle sessions are ordered.
const ORDERS = [{ id: "latest", label: "Latest" }, { id: "oldest", label: "Oldest" }] as const;
type Order = typeof ORDERS[number]["id"];
const ORDER_KEY = "beep.home.order";
const readOrder = (): Order => ORDERS.find(order => order.id === getItem(ORDER_KEY))?.id ?? "latest";

/// Open sessions active since `since` (milliseconds), for the Projects overview.
export function openProjectSessions(home: HomeView, since = 0, now = Date.now()): RunningAgent[] {
  return visibleRunning(home.running).filter(row => runningActiveSince(row, since, now));
}

const PREVIEWS_KEY = "beep.projects.previews";
function readPreviews() {
  return getItem(PREVIEWS_KEY) === "true";
}

/// Group open sessions by project, with sessions outside projects last.
export function OpenProjects({ home, since }: { home: HomeView; since: number }) {
  const [previews, setPreviews] = useState(readPreviews);
  const togglePreviews = () => {
    setPreviews(!previews);
    setItem(PREVIEWS_KEY, String(!previews));
  };
  const openWindows = useOpenProjectWindows();
  const managers = new Set(sessions.filter(s => isManagerChat(s, home.projects || [])).map(runningKey));
  const cards = runningCards(home, managers, previews ? "previews" : "compact", openWindows, since);
  const [folded, setFolded] = useState(new Set<string | null>());
  const fold = (project: string | null) => {
    const next = new Set(folded);
    if (!next.delete(project)) next.add(project);
    setFolded(next);
  };
  if (!cards.length) return null;

  const groups = new Map<string | null, BoardCard[]>();
  let working = 0;
  for (const card of cards) {
    if (card.lane === "working") working++;
    const group = groups.get(card.project);
    if (group) group.push(card);
    else groups.set(card.project, [card]);
  }

  const names = new Map(projectRows()?.map(row => [row.name, projectName(row)]));
  const projects = [...groups].sort(([a], [b]) => Number(a === null) - Number(b === null));
  const columns = projects.map(([project, rows]): ProjectGroup => {
    const name = project === null ? "Other folders" : names.get(project) ?? project;
    const color = rows[0].color, links = project !== null && color !== null ? projectWindowProps(project) : null;

    return { key: project ?? "", name, title: project ?? name, color, count: rows.length, size: rows.length, note: null, error: null,
      open: !folded.has(project), toggle: () => fold(project), links: links && { ...links.clicks, ...links.menu },
      visit: project !== null && links && <Button look="quiet" small className="pj-visit" title={`Open ${name}`} aria-label={`Open ${name}`}
        {...links.clicks} {...links.menu} onClick={() => openFromMain({ view: "projects", arg: { project } }, project)}>
        {openWindows.has(project) ? <WindowMark/> : <Icon name="folder" size={13}/>}
      </Button>,
      rows: rows.map(card => <CardRow key={card.key} card={{ ...card, color: null }}/>) };
  });

  return <div className="pj-open">
    <SectionHead title="Open sessions">
      {working > 0 && <small>{working} working</small>}
      <ChipToggle label="Previews" icon="layers" selected={previews} onToggle={togglePreviews}/>
    </SectionHead>
    <ProjectColumns groups={columns}/>
  </div>;
}

/// Nothing to show: nothing runs, or no machine has answered yet. Before any
/// project, offer adding a project and show the found projects.
function Empty({ home }: { home: HomeView }) {
  const first = home.projects?.length === 0;
  useEffect(() => { if (first && !state.found) void loadFound(); }, [first]);
  const reach = machinesReach(home.machines ?? []);
  if (reach !== "reached") return <EmptyPanel text={reach === "connecting" ? "Connecting to your machines…" : "No machine is online."} />;
  if (first) {
    return <>
      <PaintedEmpty>
        <b>Add a project</b>
        <span>Import a repository from your machines, or add one to start coding agents.</span>
        <Button look="primary" small onClick={addProject}>Add project</Button>
      </PaintedEmpty>
      {!!state.found?.length && <div id="sec-found"><FoundSection rows={state.found} importing={state.importing} error={state.foundError} importOne={importFromPage} add={addProject} /></div>}
    </>;
  }
  return <PaintedEmpty><b>{state.home ? "Nothing running" : "Start an agent"}</b><span>{state.home ? `Start an agent on ${hostName()}, or add a machine to run it there.` : "Your machines connect in the background."}</span><Button look="primary" small onClick={() => go("projects", { project: null })}>Start an agent</Button></PaintedEmpty>;
}
