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
  email?: string | null;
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
}

/// What a cell spent in one hour.
export interface SpendHour {
  /// Hours from the first midnight of the period, 24 to every day.
  at: number;
  tokens: number;
  cost_usd: number;
}

/// A cell of a period read with its hours.
export interface HourlyCell extends SpendCell {
  hours: SpendHour[];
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

/// One plan a harness for the pill: this computer's, then the default account, then the freshest.
export function pillAccounts<T extends PlanLimits & { holdsDefault?: boolean }>(plans: T[], onThisComputer: (plan: T) => boolean): T[] {
  const rank = (plan: T) => (onThisComputer(plan) ? 2 : 0) + (plan.holdsDefault ?? plan.account === null ? 1 : 0);
  const chosen = new Map<string, T>();

  for (const plan of plans) {
    if (!pillPlans([plan]).length) continue;
    const held = chosen.get(plan.agent);
    if (!held || rank(plan) > rank(held) || (rank(plan) === rank(held) && plan.as_of > held.as_of)) chosen.set(plan.agent, plan);
  }

  return [...chosen.values()];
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
  /// The tokens of each hour that used any, by `SpendHour.at`.
  hours: Map<number, number>;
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

function addHours(into: Map<number, number>, hours: Iterable<readonly [number, number]>) {
  for (const [at, tokens] of hours) into.set(at, (into.get(at) ?? 0) + tokens);
}

/// The cells that pass `filter`, added up by project, harness or model, the most tokens first.
export function shares(cells: HourlyCell[], by: UsageSplit, filter: UsageFilter): UsageShare[] {
  const found = new Map<string, UsageShare>();

  for (const cell of cells) {
    if (!passes(cell, filter)) continue;

    const { key, name } = shareOf(cell, by);
    const share = found.get(key) ?? { key, name, tokens: 0, cost_usd: 0, estimate_usd: 0, hours: new Map() };
    share.tokens += cell.tokens;
    if (cell.subscription) share.estimate_usd += cell.cost_usd;
    else share.cost_usd += cell.cost_usd;
    addHours(share.hours, cell.hours.map(hour => [hour.at, hour.tokens]));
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

  const rest = all.slice(CHART_LINES), hours = new Map<number, number>();
  for (const share of rest) addHours(hours, share.hours);
  const sum = (of: (share: UsageShare) => number) => rest.reduce((total, share) => total + of(share), 0);
  return [...all.slice(0, CHART_LINES), { key: REST, name: `${rest.length} more`, hours, tokens: sum(s => s.tokens), cost_usd: sum(s => s.cost_usd), estimate_usd: sum(s => s.estimate_usd) }];
}

/// How long a period of the Usage page is.
export type UsageSpan = "day" | "week" | "month";

/// The first and the last day of a period, such as "2026-01-15".
export interface UsageDays { first: string; last: string }

/// Hours of a period, `from` counted and `to` not, as `SpendHour.at` counts them.
export interface HourRange { from: number; to: number }

// Days and hours are the calendar's of the computer that split them, which can be in another time
// zone: they are worked out in UTC, where every day has 24 hours.
const HOUR_MS = 3_600_000, DAY_MS = 24 * HOUR_MS;
const dayStart = (day: string) => Date.parse(`${day}T00:00:00Z`);
const dayOf = (ms: number) => new Date(ms).toISOString().slice(0, 10);

/// The days of the period `back` periods before the one `today` is in; a week starts on Monday.
export function spanDays(span: UsageSpan, back: number, today: string): UsageDays {
  const now = dayStart(today), date = new Date(now);
  switch (span) {
    case "day": {
      const day = dayOf(now - back * DAY_MS);
      return { first: day, last: day };
    }
    case "week": {
      const monday = now - ((date.getUTCDay() + 6) % 7 + 7 * back) * DAY_MS;
      return { first: dayOf(monday), last: dayOf(monday + 6 * DAY_MS) };
    }
    case "month": {
      const month = (by: number, day: number) => dayOf(Date.UTC(date.getUTCFullYear(), date.getUTCMonth() - back + by, day));
      return { first: month(0, 1), last: month(1, 0) };
    }
  }
}

const dayFormat = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", timeZone: "UTC" });
const weekdayFormat = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone: "UTC" });
const monthFormat = new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric", timeZone: "UTC" });
const hourFormat = new Intl.DateTimeFormat(undefined, { hour: "numeric", timeZone: "UTC" });

/// "Today", "Last week", "Dec 8 to Dec 14" or "October 2026".
export function spanName(span: UsageSpan, back: number, { first, last }: UsageDays) {
  if (span === "day") return back === 0 ? "Today" : back === 1 ? "Yesterday" : weekdayFormat.format(dayStart(first));
  if (back < 2) return `${back ? "Last" : "This"} ${span}`;
  return span === "week" ? `${dayFormat.format(dayStart(first))} to ${dayFormat.format(dayStart(last))}` : monthFormat.format(dayStart(first));
}

/// Every hour of `days`.
export function allHours({ first, last }: UsageDays): HourRange {
  return { from: 0, to: (dayStart(last) - dayStart(first)) / HOUR_MS + 24 };
}

/// The hour now is in, counted from the first of `days`; past their end for days gone by.
export function hourNow({ first }: UsageDays, clock: UsageView["clock"]) {
  return (dayStart(clock.day) - dayStart(first)) / HOUR_MS + clock.hour;
}

/// "Wed, Mar 4", "Wed, Mar 4, 6 AM to 12 PM", or "Mar 4, 6 PM to Mar 6, 6 AM".
export function hoursName({ first }: UsageDays, { from, to }: HourRange) {
  const start = dayStart(first) + from * HOUR_MS, end = dayStart(first) + to * HOUR_MS, lastDay = dayFormat.format(end - HOUR_MS);
  const oneDay = dayOf(start) === dayOf(end - HOUR_MS), day = (oneDay ? weekdayFormat : dayFormat).format(start);
  if (from % 24 === 0 && to % 24 === 0) return oneDay ? day : `${day} to ${lastDay}`;
  const hour = `${day}, ${hourFormat.format(start)}`;
  if (to - from === 1) return hour;
  return `${hour} to ${oneDay ? "" : `${dayFormat.format(end)}, `}${hourFormat.format(end)}`;
}

/// What a tick of the axis says: the day at midnight, else the hour.
export function tickName({ first }: UsageDays, at: number) {
  return (at % 24 === 0 ? dayFormat : hourFormat).format(dayStart(first) + at * HOUR_MS);
}

/// The hours one point can cover. Each divides the next, so points stay on the same edges as the
/// chart zooms in.
const POINT_HOURS = [1, 3, 6, 12, 24];

/// The hours a point covers for `hours` of them to fit in `most` points.
export function pointHours(hours: number, most: number) {
  return POINT_HOURS.find(size => hours / size <= most) ?? 24;
}

/// The tokens of each point of `range`, `size` hours to a point.
export function pointsOf(share: UsageShare, { from, to }: HourRange, size: number) {
  const points = Array.from({ length: Math.ceil((to - from) / size) }, () => 0);
  for (const [at, tokens] of share.hours) if (at >= from && at < to) points[Math.floor((at - from) / size)] += tokens;
  return points;
}

/// "Tokens an hour", "Tokens every 6 hours" or "Tokens a day".
export const pointName = (size: number) => size === 1 ? "Tokens an hour" : size === 24 ? "Tokens a day" : `Tokens every ${size} hours`;

/// What `cells` spent in `range` alone.
export function cellsIn(cells: HourlyCell[], { from, to }: HourRange): HourlyCell[] {
  return cells.flatMap(cell => {
    const hours = cell.hours.filter(hour => hour.at >= from && hour.at < to);
    if (!hours.length) return [];
    return [{ ...cell, hours, tokens: hours.reduce((sum, hour) => sum + hour.tokens, 0), cost_usd: hours.reduce((sum, hour) => sum + hour.cost_usd, 0) }];
  });
}

/// What each project spent on each day, the newest day first, then the most tokens.
export function dailyRows(cells: HourlyCell[], filter: UsageFilter, { first }: UsageDays): UsageTableRow[] {
  const rows = new Map<string, UsageTableRow>();

  for (const cell of cells) {
    if (!passes(cell, filter)) continue;

    for (const hour of cell.hours) {
      const day = dayOf(dayStart(first) + hour.at * HOUR_MS), key = `${day} ${cell.project ?? NO_PROJECT}`;
      const row = rows.get(key) ?? { first: day, last: day, project: cell.project, agent: null, tokens: 0, cost_usd: 0 };
      row.tokens += hour.tokens;
      if (!cell.subscription) row.cost_usd += hour.cost_usd;
      rows.set(key, row);
    }
  }

  return [...rows.values()].sort((a, b) => (b.first ?? "").localeCompare(a.first ?? "") || b.tokens - a.tokens);
}

/// The plan window closest to its limit, of every plan.
export function tightest(limits: PlanLimits[]): { plan: PlanLimits; window: UsageWindow } | null {
  return limits.flatMap(plan => plan.windows.map(window => ({ plan, window })))
    .reduce<{ plan: PlanLimits; window: UsageWindow } | null>((top, one) => !top || windowUsed(one.window) > windowUsed(top.window) ? one : top, null);
}
