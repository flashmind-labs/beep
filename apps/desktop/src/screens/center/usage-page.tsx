import { useEffect, useState } from "react";
import { useStore } from "zustand";
import { projectRows } from "../../stores/project/projectrows.ts";
import { agentLabel } from "../../stores/project/projects-state.ts";
import { allHours, cellsIn, chartLines, dailyRows, filterOptions, hourNow, hoursName, NO_FILTER, NO_PROJECT, planName, resetName, REST, settleFilter, shares, spanDays, spanName, tightest, windowName, windowUsed, WARN_USED, type PlanLimits, type UsageShare, type UsageSpan, type UsageSplit, type UsageView } from "../../stores/center/usage-state.ts";
import { readPeriod, readUsage, usagePage, usagePeriod, usageReport, type UsageTab } from "../../stores/center/usage-store.ts";
import { Segmented } from "../../ui/aria-kit.tsx";
import { Dropdown } from "../../ui/dropdown.tsx";
import { money, plural, tokenCount } from "../../ui/format.ts";
import { harnessMark, Icon, PROJECT_COLORS } from "../../ui/icons.tsx";
import { Button, EmptyPanel, IconButton } from "../../ui/kit.tsx";
import { DollarNote, PlanCards, ProjectTable, useAccountLimits } from "./usage-view.tsx";
import { UsageChart } from "./usage-chart.tsx";
// The Usage page of Settings: what the coding agents used over a period, split by project,
// harness or model, and how much of each plan is left.

const TABS: readonly { id: UsageTab; label: string }[] = [{ id: "usage", label: "Usage" }, { id: "limits", label: "Limits" }];
const SPLITS: readonly { id: UsageSplit; label: string }[] = [{ id: "project", label: "Project" }, { id: "harness", label: "Harness" }, { id: "model", label: "Model" }];
const SPANS: readonly { id: UsageSpan; label: string }[] = [{ id: "day", label: "Day" }, { id: "week", label: "Week" }, { id: "month", label: "Month" }];
/// A plan's estimate smaller than this many dollars is left out.
const LEAST_ESTIMATE = .5;
const ALL = "";

export function UsageTabs() {
  const tab = useStore(usagePage, page => page.tab);
  return <Segmented label="Usage sections" options={TABS} value={tab} onChange={tab => usagePage.setState({ tab })} />;
}

export function UsagePage() {
  const { view: report, loaded, error } = useStore(usageReport), tab = useStore(usagePage, page => page.tab);
  const { limits } = useAccountLimits(report?.limits ?? []);
  const view = report && { ...report, limits };
  useEffect(() => { void readUsage(true); }, []);

  if (!view) return <EmptyPanel spin={!loaded && !error} error={!!error} text={error ? `Could not read the usage: ${error}` : loaded ? "Nothing used yet. What your coding agents use shows here." : "Reading usage…"} />;
  return <div className="us-page">{tab === "limits"
    ? <LimitsTab view={view} />
    : <UsageTabView view={view} />}</div>;
}

function LimitsTab({ view }: { view: UsageView }) {
  const some = !!view.voice || view.limits.some(plan => plan.windows.length || plan.credits?.length);
  return some ? <PlanCards view={view} now={Date.now()} /> : <EmptyPanel text="No plan has said its limits yet." />;
}

/// A colour for each line: a project's own, as its dot shows it, else the chart's, given in the
/// order of the period's use so neither a filter nor a zoom repaints a harness or a model.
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

/// The period shown, with the way to those before it, or the hours of it picked in the chart.
function PeriodPicker({ today }: { today: string }) {
  const { span, back, zoom: held } = useStore(usagePage), days = spanDays(span, back, today), zoom = held?.first === days.first ? held : null;
  const go = (back: number) => usagePage.setState({ back });

  return <div className="us-period">
    <Segmented label="Period" options={SPANS} value={span} onChange={span => usagePage.setState({ span, back: 0, zoom: null })} />
    {zoom
      ? <Button small className="us-zoomed" title={`Show all of ${spanName(span, back, days)}`} onClick={() => usagePage.setState({ zoom: null })}>{hoursName(days, zoom)}<Icon name="close" /></Button>
      : <>
        <span className="us-steps">
          <IconButton look="quiet" small icon="caretLeft" label={`Previous ${span}`} onClick={() => go(back + 1)} />
          <IconButton look="quiet" small icon="caretRight" label={`Next ${span}`} disabled={back === 0} onClick={() => go(back - 1)} />
        </span>
        <b>{spanName(span, back, days)}</b>
      </>}
  </div>;
}

function UsageTabView({ view }: { view: UsageView }) {
  const { span, back, zoom, split, filter: wanted } = useStore(usagePage), { period, error } = useStore(usagePeriod);
  const [allDays, setAllDays] = useState(false), [allPast, setAllPast] = useState(false);
  const { first, last } = spanDays(span, back, view.clock.day);
  // The report changes with every turn of an agent, and the period with it.
  useEffect(() => { void readPeriod({ first, last }); }, [first, last, view]);

  if (!period) return <><div className="us-bar"><PeriodPicker today={view.clock.day} /></div><EmptyPanel spin={!error} error={!!error} text={error ? `Could not read the usage: ${error}` : "Reading usage…"} /></>;

  // While another period is read, the one before it still shows, whole.
  const { days, cells: whole } = period, picked = days.first === first && zoom?.first === first ? zoom : null, range = picked ?? allHours(days);
  const cells = picked ? cellsIn(whole, picked) : whole;
  const filter = settleFilter(whole, wanted), { agents, projects } = filterOptions(whole, filter), narrowed = filter.agent !== null || filter.project !== null;
  const all = shares(cells, split, filter), lines = chartLines(all), order = shares(whole, split, NO_FILTER).map(share => share.key);
  const colorOf = lineColors(lines, split, order);
  const tokens = all.reduce((sum, share) => sum + share.tokens, 0), spend = all.reduce((sum, share) => sum + share.cost_usd, 0), estimate = all.reduce((sum, share) => sum + share.estimate_usd, 0);
  const daily = dailyRows(cells, filter, days);
  const past = (view.historical ?? []).filter(row => (filter.agent === null || row.agent === filter.agent) && (filter.project === null || row.project === filter.project));
  const splitName = SPLITS.find(option => option.id === split)?.label ?? "";

  return <>
    <div className="us-bar">
      <PeriodPicker today={view.clock.day} />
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
        <section>
          <UsageChart lines={lines} days={days} range={range} now={hourNow(days, view.clock)} colorOf={colorOf} by={splitName.toLowerCase()} onZoom={range => usagePage.setState({ zoom: range && { ...range, first: days.first } })} /></section>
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
    {daily.length > 0 && <section><ProjectTable rows={daily} expanded={allDays} toggle={() => setAllDays(!allDays)} /></section>}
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
