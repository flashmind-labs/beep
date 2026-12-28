import { useEffect, useMemo, useState } from "react";
import { useStore } from "zustand";
import { projectRows } from "../../stores/project/projectrows.ts";
import { agentLabel } from "../../stores/project/projects-state.ts";
import { chartLines, filterOptions, hasUsage, NO_FILTER, NO_PROJECT, periodPoints, PERIODS, planName, resetName, REST, settleFilter, shares, tightest, windowName, windowUsed, WARN_USED, type PlanLimits, type UsageShare, type UsageSplit, type UsageView } from "../../stores/center/usage-state.ts";
import { readUsage, usagePage, usageReport, type UsageTab } from "../../stores/center/usage-store.ts";
import { Segmented } from "../../ui/aria-kit.tsx";
import { Dropdown } from "../../ui/dropdown.tsx";
import { money, plural, tokenCount } from "../../ui/format.ts";
import { harnessMark, PROJECT_COLORS } from "../../ui/icons.tsx";
import { EmptyPanel } from "../../ui/kit.tsx";
import { DollarNote, PlanCards, ProjectTable } from "./usage-view.tsx";
import { UsageChart } from "./usage-chart.tsx";
// The Usage page of Settings: what the coding agents used over a period, split by project,
// harness or model, and how much of each plan is left.

const TABS: readonly { id: UsageTab; label: string }[] = [{ id: "usage", label: "Usage" }, { id: "limits", label: "Limits" }];
const SPLITS: readonly { id: UsageSplit; label: string }[] = [{ id: "project", label: "Project" }, { id: "harness", label: "Harness" }, { id: "model", label: "Model" }];
const PERIOD_OPTIONS = PERIODS.map(({ key, label }) => ({ id: key, label }));
/// A plan's estimate smaller than this many dollars is left out.
const LEAST_ESTIMATE = .5;
const ALL = "";

export function UsageTabs() {
  const tab = useStore(usagePage, page => page.tab);
  return <Segmented label="Usage sections" options={TABS} value={tab} onChange={tab => usagePage.setState({ tab })} />;
}

export function UsagePage() {
  const { view, loaded, error } = useStore(usageReport), tab = useStore(usagePage, page => page.tab);
  useEffect(() => { void readUsage(true); }, []);

  if (!hasUsage(view)) return <EmptyPanel spin={!loaded && !error} error={!!error} text={error ? `Could not read the usage: ${error}` : loaded ? "Nothing used yet. What your coding agents use shows here." : "Reading usage…"} />;
  return <div className="us-page">{tab === "limits"
    ? <LimitsTab view={view} />
    : <UsageTabView view={view} />}</div>;
}

function LimitsTab({ view }: { view: UsageView }) {
  const some = !!view.voice || view.limits.some(plan => plan.windows.length || plan.credits?.length);
  return some ? <PlanCards view={view} now={Date.now()} /> : <EmptyPanel text="No plan has said its limits yet." />;
}

/// A colour for each line: a project's own, as its dot shows it, else the chart's, given in the
/// order of the month's use so a filter never repaints a harness or a model.
function lineColors(lines: UsageShare[], by: UsageSplit, order: readonly string[]) {
  const free = [1, 2, 3, 4, 5].map(n => `var(--chart-${n})`), rows = projectRows() ?? [], colors = new Map<string, string>();
  const wanted = (key: string) => {
    const at = by === "project" ? rows.findIndex(row => row.name === key) : order.indexOf(key);
    if (at < 0) return null;
    return by === "project" ? PROJECT_COLORS[at % PROJECT_COLORS.length] : free[at % free.length];
  };

  for (const { key } of lines) {
    if (key === NO_PROJECT || key === REST) continue;
    const taken = [...colors.values()], own = wanted(key);
    const color = own && !taken.includes(own) ? own : free.find(color => !taken.includes(color));
    if (color) colors.set(key, color);
  }

  return (share: UsageShare) => colors.get(share.key) ?? "var(--dim)";
}

function UsageTabView({ view }: { view: UsageView }) {
  const { period: key, split, filter: wanted } = useStore(usagePage), [allDays, setAllDays] = useState(false), [allPast, setAllPast] = useState(false);
  const period = view[key], cells = useMemo(() => period.cells ?? [], [period]);
  const filter = settleFilter(cells, wanted), { agents, projects } = filterOptions(cells, filter), narrowed = filter.agent !== null || filter.project !== null;
  const all = shares(cells, split, filter), lines = chartLines(all), order = shares(view.month.cells ?? [], split, NO_FILTER).map(share => share.key);
  const colorOf = lineColors(lines, split, order), points = periodPoints(key, view.clock);
  const tokens = all.reduce((sum, share) => sum + share.tokens, 0), spend = all.reduce((sum, share) => sum + share.cost_usd, 0), estimate = all.reduce((sum, share) => sum + share.estimate_usd, 0);
  const ofFilter = (row: { project: string | null; agent: string | null }) => (filter.agent === null || row.agent === filter.agent) && (filter.project === null || row.project === filter.project);
  const days = (period.daily ?? []).filter(ofFilter), past = (view.historical ?? []).filter(ofFilter);
  const splitName = SPLITS.find(option => option.id === split)?.label ?? "";
  const each = key === "today" ? "Tokens an hour" : "Tokens a day";

  return <>
    <div className="us-bar">
      <Segmented label="Period" options={PERIOD_OPTIONS} value={key} onChange={period => usagePage.setState({ period })} />
      <span className="us-picks">
        {agents.length > 1 && <Dropdown label="Harness" options={[{ id: ALL, label: "All harnesses" }, ...agents.map(id => ({ id, label: agentLabel(id) }))]} value={filter.agent ?? ALL} onChange={agent => usagePage.setState({ filter: { ...filter, agent: agent || null } })} />}
        {projects.length > 1 && <Dropdown label="Project" options={[{ id: ALL, label: "All projects" }, ...projects.map(id => ({ id, label: id }))]} value={filter.project ?? ALL} onChange={project => usagePage.setState({ filter: { ...filter, project: project || null } })} />}
      </span>
      <Segmented label="Split by" options={SPLITS} value={split} onChange={split => usagePage.setState({ split })} />
    </div>
    <div className="us-tiles">
      <div><small>Tokens</small><strong>{tokenCount(tokens)}</strong><small>{plural(all.length, splitName.toLowerCase(), split === "harness" ? "harnesses" : `${split}s`)}</small></div>
      <div><small>Spend</small><strong>{money(spend)}</strong><small>{estimate >= LEAST_ESTIMATE ? `plan use would cost ~$${Math.round(estimate)}` : "on the API"}</small></div>
      <TightestTile limits={view.limits} />
    </div>
    {all.length === 0
      ? <EmptyPanel text={narrowed ? "Nothing used with this filter." : "Nothing used in this period."} />
      : <>
        {lines.some(line => line.points.length > 0) && <section><h5>{each}</h5>
          {lines.length > 1 && <div className="us-legend">{lines.map(line => <span key={line.key}><i style={{ background: colorOf(line) }} />{line.name}</span>)}</div>}
          <UsageChart lines={lines} points={points} colorOf={colorOf} label={`${each}, by ${splitName.toLowerCase()}`} /></section>}
        <section><h5>By {splitName.toLowerCase()}</h5>
          <table className="us-table us-shares" aria-label={`By ${splitName.toLowerCase()}`}>
            <thead><tr><th scope="col">{splitName}</th><th scope="col" className="num">Share</th><th scope="col" className="num">Spend</th><th scope="col" className="num">Tokens</th></tr></thead>
            <tbody>{all.map(share => <tr key={share.key}>
              <td><ShareName share={share} by={split} color={colorOf(share)} of={all[0].tokens} /></td>
              <td className="num">{percent(share.tokens, tokens)}</td>
              <td className="num">{share.cost_usd > 0 && money(share.cost_usd)}{share.estimate_usd >= LEAST_ESTIMATE && <small>~${Math.round(share.estimate_usd)}</small>}</td>
              <td className="num">{tokenCount(share.tokens)}</td>
            </tr>)}</tbody>
            <tfoot><tr><th scope="row">Total</th><td /><td className="num">{money(spend)}</td><td className="num">{tokenCount(tokens)}</td></tr></tfoot>
          </table>
          {(spend > 0 || estimate >= LEAST_ESTIMATE) && <DollarNote />}</section>
      </>}
    {days.length > 0 && <section><ProjectTable rows={days} expanded={allDays} toggle={() => setAllDays(!allDays)} /></section>}
    {past.length > 0 && <section><ProjectTable rows={past} historical expanded={allPast} toggle={() => setAllPast(!allPast)} /></section>}
  </>;
}

/// "64%", or "<1%" for a share that rounds to none.
function percent(part: number, whole: number) {
  const share = whole > 0 ? part / whole * 100 : 0;
  return share > 0 && share < 1 ? "<1%" : `${Math.round(share)}%`;
}

function ShareName({ share, by, color, of }: { share: UsageShare; by: UsageSplit; color: string; of: number }) {
  const mark = by === "harness" ? harnessMark(share.key) : null;
  return <div className="us-share">
    <span className="us-tile">{mark ?? <i style={{ background: color }} />}</span>
    <span className="us-of"><b title={share.name}>{share.name}</b><i style={{ width: `${of > 0 ? share.tokens / of * 100 : 0}%`, background: color }} /></span>
  </div>;
}

function TightestTile({ limits }: { limits: PlanLimits[] }) {
  const top = tightest(limits);
  if (!top) return null;

  const { plan, window } = top, used = windowUsed(window);
  const name = [agentLabel(plan.agent), plan.account, planName(plan.agent, plan.plan)].filter(Boolean).join(" · ");
  const reset = window.resets_at === null ? "" : `, resets ${resetName(window.resets_at, Date.now())}`;
  return <div title={name + reset}><small>Tightest limit</small><strong className={used > WARN_USED ? "warn" : undefined}>{used}%</strong>
    <small>{agentLabel(plan.agent)}, {windowName(window).replace(/^T/, "t")}</small></div>;
}
