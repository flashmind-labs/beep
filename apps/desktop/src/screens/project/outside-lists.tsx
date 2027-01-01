import { useOpenProjectWindows, useOpensInOtherWindow, type ProjectWindowProps } from "../../stores/project/projectwindow.ts";
import { useState, type MouseEvent, type ReactNode } from "react";
import { formatAgo, plural } from "../../ui/format.ts";
import { Icon } from "../../ui/icons.tsx";
import { AgentButton, type AgentButtonItem } from "../../parts/review/feedback-view.tsx";
import { issueDismissed, setIssueDismissed } from "../../stores/center/state.ts";
import { Button, IconButton, ProjectColumns, ProjectLabel, Spinner, WindowMark, useLazyCount, type ProjectGroup } from "../../ui/kit.tsx";
import { openMenu, type MenuItem } from "../../ui/menu.tsx";
import { isMobile } from "../../ui/platform.ts";
import { itemChips, itemTime, itemsShown, type GitItemRow, type GitSort } from "../../stores/center/openitems-state.ts";
import { agentLabel, foundSessions, type FoundRow } from "../../stores/project/projects-state.ts";

/// The folders the Found list shows before "All".
const FOUND_SHOWN = 5;

/// Open or closed, kept for the window's lifetime. A key not set yet takes its default.
const toggled = new Map<string, boolean>();
function useFolds() {
  const [, redraw] = useState(0);
  return (key: string, initial: boolean) => {
    const open = toggled.get(key) ?? initial;
    return [open, () => { toggled.set(key, !open); redraw(n => n + 1); }] as const;
  };
}
const useFold = (key: string, initial: boolean) => useFolds()(key, initial);

/// A click on a button inside a row does its own work and leaves the row alone.
const act = (event: MouseEvent, run: () => void) => { event.stopPropagation(); run(); };

function Fold({ id, title, count, note, children }: { id: string; title: string; count: string; note: string; children: ReactNode }) {
  const [open, toggle] = useFold(id, true);
  return <section className="cc-panel pl"><button type="button" className="pl-head" aria-expanded={open} onClick={toggle}><span className="twist"><Icon name="twist" /></span><span className="lbl">{title}</span><span className="n">{count}</span>{note && <span className="note">{note}</span>}</button>{open && <div className="pl-body">{children}</div>}</section>;
}

/// A repository's line: `open` unfolds its items at first, `action` is its one button.
/// `start` starts an agent on an item; only a project's items have it.
export interface RepoLine { key: string; name: string; failed: string | null; last: number; open: boolean; items: GitItemRow[]; action: { project?: string; windowProps?: ProjectWindowProps; label: string; primary?: boolean; disabled?: boolean; run(): void }; start: ItemStart | null }
/// Continue and Review, agent buttons that start at once, and the item's menu.
interface ItemStart { continue(item: GitItemRow): AgentButtonItem; review(item: GitItemRow): AgentButtonItem; menu(item: GitItemRow): MenuItem[] }

function counts(items: GitItemRow[]) {
  const prs = items.filter(item => item.kind === "pull_request").length;
  return [prs && plural(prs, "PR", "PRs"), items.length > prs && plural(items.length - prs, "issue", "issues")].filter(Boolean).join(" · ");
}

function RepoLines({ repo, open }: { repo: RepoLine; open(url: string): void }) {
  const [shown, toggle] = useFold(`repo:${repo.key}`, repo.open);
  const otherWindow = useOpensInOtherWindow(repo.action.project);
  return <>
    <div className="pl-row repo" onClick={toggle}>
      <button type="button" className="t" aria-expanded={shown} title={repo.name}><span className="twist"><Icon name="twist" /></span><b>{repo.name}</b><span className="dim">{repo.failed ?? counts(repo.items)}</span></button>
      <span className="r"><span className="age">{formatAgo(repo.last, "short")}</span><span className="acts"><Button {...repo.action.windowProps?.clicks} {...repo.action.windowProps?.menu} look={repo.action.primary ? "primary" : "secondary"} small disabled={repo.action.disabled} onClick={event => act(event, repo.action.run)}>{repo.action.label}{otherWindow && <WindowMark />}</Button></span></span>
    </div>
    {shown && repo.items.map(item => <ItemLine key={item.url} item={item} repo={null} at={item.updated_at} start={repo.start} open={open} />)}
  </>;
}

/// The labels a row shows before "+N".
const LABELS_SHOWN = 1;

function Labels({ labels }: { labels: string[] }) {
  const rest = labels.slice(LABELS_SHOWN);
  return <>{labels.slice(0, LABELS_SHOWN).map(label => <i key={label} className="pj-tag" title={label}>{label}</i>)}{rest.length > 0 && <i className="pj-tag" title={rest.join(", ")}>+{rest.length}</i>}</>;
}

/// An open PR or issue, with its age from `at`. `repo` is its repository when the list mixes them.
function ItemLine({ item, repo, at, start, open }: { item: GitItemRow; repo: Pick<HomeRepo, "name" | "color"> | null; at: number; start: ItemStart | null; open(url: string): void }) {
  // Desktop hides a row's actions until hover or focus; mounting them on first interaction
  // avoids launching PR session lookups and review scans for hundreds of untouched rows.
  const [activated, setActivated] = useState(false);
  const showActs = start && !activated ? () => setActivated(true) : undefined;
  const renderActs = !!start && (activated || isMobile()), id = `repo-${item.url}`;

  return <div className={repo ? "pl-row it flat" : "pl-row it"} onClick={() => open(item.url)} onPointerEnter={showActs} onMouseEnter={showActs} onFocus={showActs}>
    <span className="ic"><Icon name={item.kind === "pull_request" ? "pr" : "issue"} /></span>
    {repo && <span className="in" id={id} title={repo.name}><ProjectLabel name={repo.name} color={repo.color} /></span>}
    <button type="button" className="t" title={item.url} aria-describedby={repo ? id : undefined}><span className="num">#{item.number}</span><b>{item.title}</b><Labels labels={item.labels ?? []} /></button>
    <span className="r">{itemChips(item).map((chip, index) => <span className={chip.cls ? `chip ${chip.cls}` : "chip"} key={`${chip.text}:${index}`}>{chip.text}</span>)}<span className="age">{at ? formatAgo(at, "short") : ""}</span>
      {item.kind === "issue" && issueDismissed(item.url) && <IconButton icon="undo" small look="quiet" label={`Restore #${item.number} to Needs you`} title="Restore to Needs you" onClick={event => act(event, () => setIssueDismissed(item.url, false))} />}
      {renderActs && <span className="acts">{item.kind === "pull_request" && <span style={{ display: "contents" }} onClick={event => event.stopPropagation()}>{item.authored && <AgentButton item={start.continue(item)} />}<AgentButton item={start.review(item)} /></span>}<Button look="quiet" small aria-label={`More for #${item.number}`} aria-haspopup="menu" onClick={event => act(event, () => openMenu(event.nativeEvent, `#${item.number}`, start.menu(item)))}>&#8943;</Button></span>}</span>
  </div>;
}

/// Open PRs and issues by repository: a line per repository, which unfolds to its items.
export function RepoSection({ id, title, note, repos, open }: { id: string; title: string; note: string; repos: RepoLine[]; open(url: string): void }) {
  const total = repos.reduce((sum, repo) => sum + repo.items.length, 0);
  return <Fold id={id} title={title} count={`${plural(repos.length, "repo", "repos")} · ${total} open`} note={note}>
    {repos.map(repo => <RepoLines key={repo.key} repo={repo} open={open} />)}
  </Fold>;
}

/// A repository on Home: `waiting` counts the items that need you, `color` is its project's.
export interface HomeRepo extends RepoLine { waiting: number; color: string | null }

/// Home's open PRs or issues in one list, the latest by `sort` first, each beside its repository.
export function ItemRun({ repos, sort, open }: { repos: HomeRepo[]; sort: GitSort; open(url: string): void }) {
  const items = repos.flatMap(repo => repo.items.map(item => ({ item, repo, at: itemTime(sort, item) }))).sort((a, b) => b.at - a.at);
  const { count, height, end, first } = useLazyCount<HTMLDivElement>(items.length, 60, 60, run => run.firstElementChild);

  return <div className="pl-run">
    <div ref={first} style={{ display: "contents" }}>{items.slice(0, count).map(({ item, repo, at }) => <ItemLine key={item.url} item={item} repo={repo} at={at} start={repo.start} open={open} />)}</div>
    {count < items.length && <div ref={end} style={{ height: height ? `${(items.length - count) * height}px` : undefined }} />}
  </div>;
}

/// Home's open PRs or issues, a group per repository as Projects lists its open sessions.
/// Those that start folded share one line at the end. `filter` names what narrows the
/// list, so what is folded in one search stays out of the next.
export function RepoGroups({ repos, filter, open }: { repos: HomeRepo[]; filter: string; open(url: string): void }) {
  const fold = useFolds(), openWindows = useOpenProjectWindows(), limit = itemsShown(repos.length);
  const quiet = repos.filter(repo => !repo.open), [quietShown, toggleQuiet] = fold(`home:${filter}:quiet`, false);

  const group = (repo: HomeRepo): ProjectGroup => {
    const { action, name } = repo, key = `home:${filter}:${repo.key}`, hidden = repo.items.length - limit;
    const [shown, toggle] = fold(key, repo.open), [all, toggleAll] = fold(`${key}:all`, false);
    const { items } = repo;
    const links = action.windowProps ? { ...action.windowProps.clicks, ...action.windowProps.menu } : null;
    const label = action.project ? `Open ${name}` : `Import ${name}`;

    return { key: repo.key, name, title: name, color: repo.color, count: items.length, size: Math.min(items.length, limit + 1),
      note: repo.waiting ? `${repo.waiting} need${repo.waiting === 1 ? "s" : ""} you` : null, error: repo.failed, open: shown, toggle, links,
      visit: <Button {...links} look="quiet" small className="pj-visit" title={label} aria-label={label} disabled={action.disabled} onClick={action.run}>
        {action.disabled ? <Spinner/> : action.project && openWindows.has(action.project) ? <WindowMark/> : <Icon name={action.project ? "folder" : "plus"} size={13}/>}
      </Button>,
      rows: <>
        {(all ? items : items.slice(0, limit)).map(item => <ItemLine key={item.url} item={item} repo={null} at={item.updated_at} start={repo.start} open={open} />)}
        {hidden > 0 && <Button className="pl-more" look="quiet" small aria-label={`${all ? "Show fewer" : `Show ${hidden} more`} in ${name}`} onClick={toggleAll}>{all ? "Show fewer" : `Show ${hidden} more`}</Button>}
      </> };
  };

  return <div className="pj-open">
    <ProjectColumns groups={repos.filter(repo => repo.open).map(group)}/>
    {quiet.length > 0 && <Button look="plain" className="pj-fold rp-quiet" aria-expanded={quietShown} onClick={toggleQuiet}>
      <span className={quietShown ? "twist open" : "twist"}><Icon name="chev"/></span>{plural(quiet.length, "quiet repository", "quiet repositories")}<small>{counts(quiet.flatMap(repo => repo.items))} · no activity in 30 days</small>
    </Button>}
    {quietShown && <ProjectColumns groups={quiet.map(group)}/>}
  </div>;
}

export function FoundSection({ rows, importing, error, importOne, add }: { rows: FoundRow[]; importing: string | null; error: { name: string; message: string } | null; importOne(row: FoundRow): void; add(): void }) {
  return <Fold id="section:found" title="Found on your machines" count={plural(rows.length, "folder", "folders")} note="not projects yet">
    {rows.slice(0, FOUND_SHOWN).map(row => <div key={row.name}>
      <div className="pl-row found">
        <b className="n" title={row.name}>{row.name}</b>
        <span className="where">{row.places.map(place => <span className="chip" key={`${place.machine_name}:${place.folder}`} title={`${place.machine_name}: ${place.folder}`}>{place.machine_name}</span>)}</span>
        <span className="r"><span className="dim">{[...row.agents.map(agent => `${agentLabel(agent.agent)} ${agent.sessions}`), row.last_activity ? formatAgo(row.last_activity, "long") : ""].filter(Boolean).join(" · ")}</span><span className="acts"><Button small disabled={importing !== null} title={`Import ${row.name} with ${foundSessions(row)} sessions`} onClick={() => importOne(row)}>{importing === row.name ? "Importing…" : "Import"}</Button></span></span>
      </div>
      {error?.name === row.name && <div className="pl-bad">{error.message}</div>}
    </div>)}
    {rows.length > FOUND_SHOWN && <Button look="quiet" small onClick={add}>All {rows.length}</Button>}
  </Fold>;
}
