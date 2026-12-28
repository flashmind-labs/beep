// What the usage pill reads and how it names it.
import { agentLabel } from "../project/projects-state.ts";
import { providerName, type WrittenCredits } from "../../ui/credits.ts";
import { money, tokenCount } from "../../ui/format.ts";

export interface UsageWindow {
  minutes: number;
  used_percent: number;
  resets_at: number | null;
  scope: string | null;
}

export interface PlanLimits {
  agent: string;
  /// The agent's named account; null for its default one.
  account: string | null;
  plan: string | null;
  machine_name: string;
  as_of: number;
  windows: UsageWindow[];
  credits?: WrittenCredits[];
}

export interface NamedTokens {
  name: string;
  tokens: number;
}

export interface Spend {
  cost_usd: number;
}

export interface HarnessSpend {
  agent: string;
  /// A subscription covered it: tokens only, no dollars.
  subscription?: boolean;
  cost_usd: number | null;
  tokens: number;
  models: NamedTokens[];
}

export interface UsageTableRow {
  first: string | null;
  last: string | null;
  project: string | null;
  agent: string | null;
  tokens: number;
  cost_usd: number;
}

/// What one harness spent on one model in one project, one way.
export interface SpendCell {
  project: string | null;
  agent: string;
  model: string;
  /// A subscription covered it: the cost is an estimate, in no total.
  subscription: boolean;
  cost_usd: number;
  tokens: number;
  /// The tokens of each hour of today, or of each day of a longer period, to the last that used
  /// any; missing in a report an older version kept.
  series?: number[];
}

/// What was spent in one period, by project and by harness.
export interface Period {
  cells?: SpendCell[];
  daily: UsageTableRow[];
  total: Spend;
  tokens: number;
  projects: Spend[];
  harnesses: HarnessSpend[];
}

export interface VoiceCharacters {
  used: number;
  limit: number;
  resets_at: number | null;
  as_of: number;
}

/// The ElevenLabs account: characters left and dictation time on this device.
export interface VoiceUsage {
  provider: string;
  tier: string | null;
  characters: VoiceCharacters | null;
  dictated_today_ms: number;
  dictated_month_ms: number;
}

export interface UsageView {
  historical: UsageTableRow[];
  limits: PlanLimits[];
  today: Period;
  week: Period;
  month: Period;
  voice?: VoiceUsage | null;
  /// The day, such as "2026-01-15", and hour where the periods were split, which can be in another time zone.
  clock: { day: string; hour: number };
}

export type PeriodKey = "today" | "week" | "month";

export const PERIODS: { key: PeriodKey; label: string }[] = [
  { key: "today", label: "Today" },
  { key: "week", label: "This week" },
  { key: "month", label: "This month" },
];

/// Above this much used, a bar turns amber.
export const WARN_USED = 70;

const HOUR = 60;
const DAY = 24 * HOUR;
const WEEK = 7 * DAY;
export const FIVE_HOURS = 5 * HOUR;

/// The share of a window used, 0 to 100, rounded.
export function windowUsed(w: Pick<UsageWindow, "used_percent">) {
  const used = Number.isFinite(w.used_percent) ? w.used_percent : 0;
  return Math.round(Math.min(100, Math.max(0, used)));
}

/// One item in the pill for a harness or one of its model limits.
export interface PillPlan {
  agent: string;
  /// The agent's named account; null for its default one.
  account: string | null;
  /// The model a limit applies to; null for the plan as a whole.
  model: string | null;
  windows: UsageWindow[];
}

/// The highest longer-window usage, followed by the highest five-hour usage.
function pillWindows(windows: UsageWindow[]) {
  let usage: UsageWindow | null = null;
  let fiveHour: UsageWindow | null = null;

  for (const window of windows) {
    if (window.minutes === FIVE_HOURS) {
      if (!Number.isFinite(window.used_percent) || window.used_percent < 1) continue;
      if (!fiveHour || windowUsed(window) > windowUsed(fiveHour)) fiveHour = window;
    } else if (!usage || windowUsed(window) > windowUsed(usage)) {
      usage = window;
    }
  }

  return [usage, fiveHour].filter(window => window !== null);
}

export function pillPlans(limits: PlanLimits[]): PillPlan[] {
  return limits.flatMap(plan => {
    if (!plan.windows.length) return [];

    const { agent, account } = plan;
    const unscoped = plan.windows.filter(window => !window.scope);
    // Plans with only model groups summarize those groups under the harness mark.
    const windows = pillWindows(unscoped.length ? unscoped : plan.windows);
    const items: PillPlan[] = windows.length ? [{ agent, account, model: null, windows }] : [];
    if (!unscoped.length) return items;

    const models = new Map<string, UsageWindow[]>();
    for (const window of plan.windows) {
      if (!window.scope) continue;
      const windows = models.get(window.scope);
      if (windows) windows.push(window);
      else models.set(window.scope, [window]);
    }

    for (const [model, windows] of models) {
      if (windows.some(window => windowUsed(window) > 1)) {
        items.push({ agent, account, model, windows: pillWindows(windows) });
      }
    }

    return items;
  });
}

/// Whether a period's rows show any dollars, so the note on dollars applies.
export function showsDollars(period: Period) {
  return period.total.cost_usd > 0 || period.projects.some(p => p.cost_usd > 0) || period.harnesses.some(h => harnessCost(h) !== "");
}

/// "Claude" and "Codex" in the pill, where space is short.
export function shortName(agent: string) {
  return agent === "claude" ? "Claude" : agentLabel(agent);
}

/// "Max plan" for Claude's `max`, "ChatGPT Pro" for Codex's `pro`.
export function planName(agent: string, plan: string | null) {
  if (!plan) return "";
  const word = plan.replace(/[_-]+/g, " ").replace(/\b\w/g, c => c.toUpperCase());
  return agent === "codex" ? `ChatGPT ${word}` : `${word} plan`;
}

/// The share of the characters used, 0 to 100, rounded.
export function charactersUsed(c: VoiceCharacters) {
  return c.limit > 0 ? Math.round(Math.min(100, Math.max(0, (c.used / c.limit) * 100))) : 0;
}

const compact = new Intl.NumberFormat("en", { notation: "compact", maximumSignificantDigits: 3 });

/// The characters left, short: "118K".
export function charactersLeft(c: VoiceCharacters) {
  return compact.format(Math.max(0, c.limit - c.used));
}

/// "ElevenLabs: 118,372 of 500,000 characters left · resets in 12d".
export function voiceTitle(provider: string, c: VoiceCharacters, now: number) {
  const left = Math.max(0, c.limit - c.used).toLocaleString("en");
  const reset = c.resets_at != null ? ` · resets ${resetName(c.resets_at, now)}` : "";
  return `${providerName(provider)}: ${left} of ${c.limit.toLocaleString("en")} characters left${reset}`;
}

/// "5 hours", "This week", "This week, Opus".
export function windowName(w: Pick<UsageWindow, "minutes" | "scope">) {
  const base = w.minutes === FIVE_HOURS ? "5 hours"
    : w.minutes === WEEK ? "This week"
    : w.minutes % DAY === 0 ? `${w.minutes / DAY} days`
    : w.minutes % HOUR === 0 ? `${w.minutes / HOUR} hours`
    : `${w.minutes} min`;
  if (!w.scope) return base;
  return `${base}, ${w.scope.charAt(0).toUpperCase()}${w.scope.slice(1)}`;
}

/// "14:30" for a reset within a day, else the weekday ("Mon").
export function resetName(at: number, now: number) {
  const min = Math.max(1, Math.ceil((at - now) / 60_000));
  const days = Math.floor(min / DAY), hours = Math.floor((min % DAY) / HOUR), mins = min % HOUR;
  const parts: [number, string][] = days > 0 ? [[days, "d"], [hours, "h"]] : hours > 0 ? [[hours, "h"], [mins, "m"]] : [[mins, "m"]];

  return `in ${parts.filter(([n]) => n > 0).map(([n, unit]) => `${n}${unit}`).join(" ")}`;
}

/// "as of 4 min ago".
export function asOf(at: number, now: number) {
  const min = Math.max(0, Math.floor((now - at) / 60_000));
  if (min < 1) return "as of just now";
  if (min < HOUR) return `as of ${min} min ago`;
  const hours = Math.floor(min / HOUR);
  if (hours < 24) return `as of ${hours} h ago`;
  return `as of ${Math.floor(hours / 24)} d ago`;
}

/// "Claude Code" for metered use, "Claude Code, subscription" for use a
/// plan covered.
export function harnessName(spend: Pick<HarnessSpend, "agent" | "subscription">) {
  return spend.subscription ? `${agentLabel(spend.agent)}, subscription` : agentLabel(spend.agent);
}

/// Metered dollars, or the API estimate for usage covered by a plan.
export function harnessCost(spend: HarnessSpend) {
  if (spend.cost_usd == null || (spend.subscription && spend.cost_usd < 0.5)) return "";
  return spend.subscription ? `~$${Math.round(spend.cost_usd)}` : money(spend.cost_usd);
}

/// Tokens reported for each model across harnesses and billing types.
export function modelTotals(harnesses: HarnessSpend[]): NamedTokens[] {
  const totals = new Map<string, number>();

  for (const harness of harnesses) {
    for (const model of harness.models) {
      if (model.tokens > 0) totals.set(model.name, (totals.get(model.name) ?? 0) + model.tokens);
    }
  }

  return [...totals].map(([name, tokens]) => ({ name, tokens }))
    .sort((a, b) => b.tokens - a.tokens || a.name.localeCompare(b.name));
}

/// What the pill says of today: the dollars paid, else the tokens plans covered.
export function todayLine(today: { total: Pick<Spend, "cost_usd">; tokens: number }) {
  return today.total.cost_usd > 0 || !today.tokens ? money(today.total.cost_usd) : tokenCount(today.tokens);
}

/// Whether there is anything to show: any plan read or any spending.
export function hasUsage(view: UsageView | null): view is UsageView {
  if (!view) return false;
  const spent = (p: Period | null) => !!p && (p.total.cost_usd > 0 || p.tokens > 0 || p.projects.length > 0 || p.harnesses.length > 0);
  return !!view.historical?.length || !!view.voice || view.limits.some(p => p.windows.length || p.credits?.length) || spent(view.today) || spent(view.week) || spent(view.month);
}

/// The harness and project the usage tables are narrowed to; null is all.
export interface UsageFilter {
  agent: string | null;
  project: string | null;
}

export const NO_FILTER: UsageFilter = { agent: null, project: null };

export interface ProjectTotal {
  project: string | null;
  cost_usd: number;
  tokens: number;
}

/// The tables of the cells that pass a filter.
export interface Breakdown {
  harnesses: HarnessSpend[];
  models: NamedTokens[];
  projects: ProjectTotal[];
  total: { cost_usd: number; tokens: number };
}

/// Whether `cell` is in the harness and the project `filter` names.
function passes(cell: SpendCell, filter: UsageFilter) {
  return (filter.agent === null || cell.agent === filter.agent) && (filter.project === null || cell.project === filter.project);
}

/// The harnesses among the cells of the picked project and the projects among the cells of the
/// picked harness, each once, in the order they first appear.
export function filterOptions(cells: SpendCell[], filter: UsageFilter) {
  const agents = [...new Set(cells.filter(cell => passes(cell, { ...filter, agent: null })).map(cell => cell.agent))];
  const projects = [...new Set(cells.filter(cell => passes(cell, { ...filter, project: null })).flatMap(cell => cell.project === null ? [] : [cell.project]))];
  return { agents, projects };
}

/// `filter`, with all for a harness the cells no longer have, or a project the picked harness has none of.
export function settleFilter(cells: SpendCell[], filter: UsageFilter): UsageFilter {
  const agent = filter.agent !== null && cells.some(cell => cell.agent === filter.agent) ? filter.agent : null;
  const project = filter.project !== null && cells.some(cell => cell.project === filter.project && (agent === null || cell.agent === agent)) ? filter.project : null;
  return agent === filter.agent && project === filter.project ? filter : { agent, project };
}

/// Harness, model and project tables of the cells that match `filter`. Subscription
/// cells add tokens, never dollars, and their estimate stays on their own harness row.
export function breakdown(cells: SpendCell[], filter: UsageFilter): Breakdown {
  const harnesses = new Map<string, HarnessSpend & { models: NamedTokens[] }>();
  const projects = new Map<string | null, ProjectTotal>();
  const total = { cost_usd: 0, tokens: 0 };

  for (const cell of cells) {
    if (!passes(cell, filter)) continue;

    const paid = cell.subscription ? 0 : cell.cost_usd;
    const key = `${cell.agent}:${cell.subscription}`;
    const harness = harnesses.get(key) ?? { agent: cell.agent, subscription: cell.subscription, cost_usd: null, tokens: 0, models: [] };
    harness.cost_usd = (harness.cost_usd ?? 0) + cell.cost_usd;
    harness.tokens += cell.tokens;
    harness.models.push({ name: cell.model, tokens: cell.tokens });
    harnesses.set(key, harness);

    const row = projects.get(cell.project) ?? { project: cell.project, cost_usd: 0, tokens: 0 };
    row.cost_usd += paid;
    row.tokens += cell.tokens;
    projects.set(cell.project, row);

    total.cost_usd += paid;
    total.tokens += cell.tokens;
  }

  const rows = [...harnesses.values()].map(h => ({ ...h, cost_usd: h.cost_usd && h.cost_usd > 0 ? h.cost_usd : null }));
  const spent = (h: HarnessSpend) => h.subscription ? 0 : h.cost_usd ?? 0;
  rows.sort((a, b) => spent(b) - spent(a) || b.tokens - a.tokens);

  return {
    harnesses: rows,
    models: modelTotals(rows),
    projects: [...projects.values()].sort((a, b) => b.cost_usd - a.cost_usd || b.tokens - a.tokens),
    total,
  };
}

/// What the Usage page splits a period by.
export type UsageSplit = "project" | "harness" | "model";

/// The use of one project, harness or model over a period.
export interface UsageShare {
  key: string;
  name: string;
  tokens: number;
  /// Metered dollars.
  cost_usd: number;
  /// What the use a plan covered would cost on the API, in no total.
  estimate_usd: number;
  /// The tokens of each point of the period, as `SpendCell.series`.
  points: number[];
}

/// The key of the use outside every listed project.
export const NO_PROJECT = "";

function shareOf(cell: SpendCell, by: UsageSplit): Pick<UsageShare, "key" | "name"> {
  switch (by) {
    case "project": return { key: cell.project ?? NO_PROJECT, name: cell.project ?? "Other projects" };
    case "harness": return { key: cell.agent, name: agentLabel(cell.agent) };
    case "model": return { key: cell.model, name: cell.model };
  }
}

function addPoints(into: number[], points: readonly number[]) {
  points.forEach((tokens, at) => { into[at] = (into[at] ?? 0) + tokens; });
}

/// The cells that pass `filter`, added up by project, harness or model, the most tokens first.
export function shares(cells: SpendCell[], by: UsageSplit, filter: UsageFilter): UsageShare[] {
  const found = new Map<string, UsageShare>();

  for (const cell of cells) {
    if (!passes(cell, filter)) continue;

    const { key, name } = shareOf(cell, by);
    const share = found.get(key) ?? { key, name, tokens: 0, cost_usd: 0, estimate_usd: 0, points: [] };
    share.tokens += cell.tokens;
    if (cell.subscription) share.estimate_usd += cell.cost_usd;
    else share.cost_usd += cell.cost_usd;
    addPoints(share.points, cell.series ?? []);
    found.set(key, share);
  }

  return [...found.values()].sort((a, b) => b.tokens - a.tokens || a.name.localeCompare(b.name));
}

/// How many shares the chart draws on their own; the rest are one line.
export const CHART_LINES = 5;
export const REST = "rest";

/// The lines of the chart: the largest shares, and the rest as one.
export function chartLines(all: UsageShare[]): UsageShare[] {
  if (all.length <= CHART_LINES + 1) return all;

  const rest = all.slice(CHART_LINES), points: number[] = [];
  for (const share of rest) addPoints(points, share.points);
  const sum = (of: (share: UsageShare) => number) => rest.reduce((total, share) => total + of(share), 0);
  return [...all.slice(0, CHART_LINES), { key: REST, name: `${rest.length} more`, points, tokens: sum(s => s.tokens), cost_usd: sum(s => s.cost_usd), estimate_usd: sum(s => s.estimate_usd) }];
}

/// The points along a period: a label for each, and the one now is in.
export interface Points { labels: string[]; now: number }

/// The hours of today, the days of this week from Monday, or the days of this month.
export function periodPoints(period: PeriodKey, clock: UsageView["clock"]): Points {
  const label = (options: Intl.DateTimeFormatOptions, count: number, date: (i: number) => Date) => {
    const format = new Intl.DateTimeFormat(undefined, options);
    return Array.from({ length: count }, (_, i) => format.format(date(i)));
  };
  const [year, monthOfYear, day] = clock.day.split("-").map(Number), month = monthOfYear - 1;
  switch (period) {
    case "today": return { labels: label({ hour: "numeric" }, 24, i => new Date(year, month, day, i)), now: clock.hour };
    case "week": {
      const now = (new Date(year, month, day).getDay() + 6) % 7;
      return { labels: label({ weekday: "short" }, 7, i => new Date(year, month, day - now + i)), now };
    }
    case "month": return { labels: label({ month: "short", day: "numeric" }, new Date(year, month + 1, 0).getDate(), i => new Date(year, month, i + 1)), now: day - 1 };
  }
}

/// The plan window closest to its limit, of every plan.
export function tightest(limits: PlanLimits[]): { plan: PlanLimits; window: UsageWindow } | null {
  return limits.flatMap(plan => plan.windows.map(window => ({ plan, window })))
    .reduce<{ plan: PlanLimits; window: UsageWindow } | null>((top, one) => !top || windowUsed(one.window) > windowUsed(top.window) ? one : top, null);
}
