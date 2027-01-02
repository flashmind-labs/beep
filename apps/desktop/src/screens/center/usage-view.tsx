import { usePlanEmails, useProfileIdentity } from "../../stores/settings/profile-identity.ts";
import { Button } from "../../ui/kit.tsx";
import { Fragment, useLayoutEffect, useRef, useState } from "react";
import { agentLabel } from "../../stores/project/projects-state.ts";
import { creditAmount, creditScope, providerName } from "../../ui/credits.ts";
import { harnessMark, providerMark } from "../../ui/icons.tsx";
import { duration, money, tokenCount } from "../../ui/format.ts";
import { useDialogRef } from "../../ui/parts.tsx";
import { nativeSessions } from "../../ui/tauri.ts";
import { asOf, breakdown, charactersLeft, charactersUsed, filterOptions, FIVE_HOURS, harnessCost, harnessName, modelTotals, PERIODS, pillAccounts, pillPlans, planName, resetName, shortName, showsDollars, todayLine, voiceTitle, WARN_USED, windowName, windowUsed, type PeriodKey, type PlanLimits, type UsageFilter, type UsageTableRow, type UsageView, type VoiceUsage } from "../../stores/center/usage-state.ts";

function Bar({ used }: { used: number }) { return <span className="bar"><i className={used > WARN_USED ? "warn" : ""} style={{ width: `${used}%` }} /></span>; }
/// A harness's mark, else its short name: never a letter tile.
export function Mark({ agent }: { agent: string }) {
  const mark = harnessMark(agent);
  return mark ? <span className="us-mk">{mark}</span> : <span>{shortName(agent)}</span>;
}
function Provider({ provider }: { provider: string }) {
  const mark = providerMark(provider);
  return mark ? <span className="us-mk">{mark}</span> : <span>{providerName(provider)}</span>;
}
type DisplayPlan = PlanLimits & { localProfile?: PlanLimits; holdsDefault?: boolean };
function Limits({ plan, now }: { plan: DisplayPlan; now: number }) {
  const credits = plan.credits ?? [], single = !plan.windows.length && credits.length === 1;
  const profile = plan.localProfile ?? plan;
  const { info, plan: tier } = useProfileIdentity(profile.agent, profile.account, plan.as_of, profile.machine_name);
  const account = plan.email || info?.email || plan.account;
  const sameLogin = !plan.email || plan.email.toLowerCase() === info?.email.toLowerCase();
  const label = planName(plan.agent, plan.plan) || (sameLogin ? tier : null);
  const name = [agentLabel(plan.agent), label, single ? `${providerName(credits[0].provider)} credits` : ""].filter(Boolean).join(" · ");
  return <section className="us-card"><h5 title={`Read on ${plan.machine_name}`}><span>{harnessMark(plan.agent) && <Mark agent={plan.agent} />}{name}{account && <small className="us-email" title={account}>{account}</small>}</span><span>{asOf(plan.as_of, now)}</span></h5>
    {plan.windows.map((window, index) => { const used = windowUsed(window), reset = window.resets_at != null ? ` · resets ${resetName(window.resets_at, now)}` : ""; return <div className="us-lim" key={index}><span>{windowName(window)}</span><small>{used}% used{reset}</small><Bar used={used} /></div>; })}
    {credits.map((credit, index) => <Fragment key={index}><div className="us-row"><span>{single ? creditScope(credit.scope) : `${providerName(credit.provider)} · ${creditScope(credit.scope)}`}</span><span>{credit.remaining_full ?? creditAmount(credit, credit.remaining)} remaining</span></div><div className="us-row"><small>{credit.resets ? `Resets ${credit.resets}` : ""}</small><small>{credit.used_full ?? creditAmount(credit, credit.used)} used · {credit.total_full ?? creditAmount(credit, credit.total)} total</small></div>{credit.provider === "openrouter" && credit.scope === "api_key" && credit.remaining == null && <div className="us-note">Account balance unavailable.</div>}</Fragment>)}
  </section>;
}
function Voice({ voice, now }: { voice: VoiceUsage; now: number }) {
  const c = voice.characters, used = c ? charactersUsed(c) : 0, tier = voice.tier ? voice.tier.charAt(0).toUpperCase() + voice.tier.slice(1) : "";
  const dictated = voice.dictated_today_ms > 0 || voice.dictated_month_ms > 0;
  return <section className="us-card"><h5><span>{[providerName(voice.provider), tier].filter(Boolean).join(" · ")}</span>{c && <span>{asOf(c.as_of, now)}</span>}</h5>
    {c && <div className="us-lim"><span>Characters</span><small>{used}% used{c.resets_at != null ? ` · resets ${resetName(c.resets_at, now)}` : ""}</small><Bar used={used} /></div>}
    {dictated && <><div className="us-row"><span>Dictated today</span><span>{duration(voice.dictated_today_ms)}</span></div><div className="us-row"><span>Dictated this month</span><span>{duration(voice.dictated_month_ms)}</span></div><div className="us-note">Counted on this device</div></>}
  </section>;
}
/// Every plan, balance and voice account, a card each.
export function useAccountLimits(sources: PlanLimits[]) {
  const { here, emailOf } = usePlanEmails(sources);
  const addressOf = (plan: PlanLimits) => (plan.email || emailOf(plan))?.trim().toLowerCase();
  // The fleet keeps one Claude and Codex reading per account name, and only the Mac app keeps its own
  // over a newer one. Elsewhere their machine name says only who reported last.
  const onThisComputer = (plan: DisplayPlan) => (nativeSessions() || plan.agent === "agy") && (plan.localProfile ?? plan).machine_name === here;

  // An account is a login, whichever machines read it. Another machine that sends no email
  // is taken to be on the login of the same-named profile, this computer's first. That is
  // a guess, so its numbers show only when no reading of the account names its email.
  const accounts = new Map<string, PlanLimits[]>();
  for (const plan of sources) {
    const namesakes = sources.filter(other => other.agent === plan.agent && other.account === plan.account);
    const namesake = namesakes.find(other => other.machine_name === here && addressOf(other)) ?? namesakes.find(addressOf);
    const email = addressOf(plan) ?? (namesake && plan.machine_name !== here ? addressOf(namesake) : undefined);
    // One email can hold two plans, such as a personal and a team one.
    const key = JSON.stringify(email ? [plan.agent, "email", email, plan.plan] : [plan.agent, "name", plan.account]);
    const reads = accounts.get(key);
    if (reads) reads.push(plan);
    else accounts.set(key, [plan]);
  }

  // Retain the local profile for plan details while showing the freshest quota.
  const limits = [...accounts.values()].map((reads): DisplayPlan => {
    if (reads.length === 1) return reads[0];
    const local = reads.find(plan => plan.machine_name === here);
    const named = reads.filter(addressOf);
    const recent = (named.length ? named : reads).reduce((held, plan) => plan.as_of > held.as_of || (plan.as_of === held.as_of && plan === local) ? plan : held);
    const mine = reads.filter(plan => plan.machine_name === here);
    const holdsDefault = (mine.length ? mine : reads).some(plan => plan.account === null);
    return { ...recent, email: reads.map(addressOf).find(Boolean), localProfile: local === recent ? undefined : local, holdsDefault };
  });
  return { limits, addressOf, onThisComputer };
}

export function PlanCards({ view, now }: { view: UsageView; now: number }) {
  return <>{view.limits.filter(plan => plan.windows.length || plan.credits?.length).map(plan => <Limits key={JSON.stringify([plan.machine_name, plan.agent, plan.account])} plan={plan} now={now} />)}{view.voice && <Voice voice={view.voice} now={now} />}</>;
}

export function DollarNote() { return <div className="us-note">Dollars are API spend. ~ is what plan use would cost on the API, not in the total.</div>; }

const shortDate = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", timeZone: "UTC" });

function sessionDates(row: UsageTableRow) {
  const first = row.first && new Date(row.first), last = row.last && new Date(row.last);
  if (first && last && first <= last) return row.first === row.last ? shortDate.format(first) : shortDate.formatRange(first, last);
  if (first) return `From ${shortDate.format(first)}`;
  if (last) return `Through ${shortDate.format(last)}`;
  return "Unknown";
}

export function ProjectTable({ rows, historical = false, expanded, toggle }: {
  rows: UsageTableRow[]; historical?: boolean; expanded: boolean; toggle(): void;
}) {
  const shown = expanded ? rows : rows.slice(0, 5);
  return <>
    <table className="us-table">
      <caption>{historical ? "Historical spend (daily split unknown)" : "Daily usage"}</caption>
      <thead><tr>
        <th scope="col">{historical ? "Session dates" : "Date"}</th>
        <th scope="col">Project</th>
        {historical && <th scope="col">Harness</th>}
        <th scope="col" className="num">Spend</th>
        <th scope="col" className="num">Tokens</th>
      </tr></thead>
      <tbody>{shown.map((row, i) => <tr key={i}>
        <td>{sessionDates(row)}</td>
        <td>{row.project ?? "Other projects"}</td>
        {historical && <td>{row.agent && agentLabel(row.agent)}</td>}
        <td className="num">{money(row.cost_usd)}</td>
        <td className="num">{tokenCount(row.tokens)}</td>
      </tr>)}</tbody>
    </table>
    {rows.length > 5 && <Button look="plain" className="us-more" onClick={toggle} aria-expanded={expanded}>
      {expanded ? "Show less" : `Show ${rows.length - 5} more`}
    </Button>}
  </>;
}

function Choices({ label, all, options, value, pick }: { label: string; all: string; options: { id: string; label: string }[]; value: string | null; pick(id: string | null): void }) {
  if (options.length < 2) return null;
  return <div className="us-seg us-filter" role="group" aria-label={label}>
    <Button look="plain" className={value === null ? "on" : ""} aria-pressed={value === null} onClick={() => pick(null)}>{all}</Button>
    {options.map(o => <Button look="plain" key={o.id} title={o.label} className={o.id === value ? "on" : ""} aria-pressed={o.id === value} onClick={() => pick(o.id)}>{o.label}</Button>)}
  </div>;
}

function Period({ view, periodKey, allProjects, filter, narrow, pick, more }: {
  view: UsageView; periodKey: PeriodKey; allProjects: boolean; filter: UsageFilter; narrow(filter: UsageFilter): void; pick(key: PeriodKey): void; more(): void;
}) {
  const period = view[periodKey], cells = period.cells ?? [];
  const filtered = filter.agent !== null || filter.project !== null;
  const shown = filtered ? breakdown(cells, filter) : null;
  const { agents, projects } = filterOptions(cells, filter);
  const harnesses = shown?.harnesses ?? period.harnesses, models = shown?.models ?? modelTotals(harnesses);
  const total = shown?.total ?? { cost_usd: period.total.cost_usd, tokens: period.tokens };
  const all = period.daily ?? [];
  const daily = filter.agent !== null ? [] : filter.project !== null ? all.filter(row => row.project === filter.project) : all;
  const historical = (view.historical ?? []).filter(row => (filter.agent === null || row.agent === filter.agent) && (filter.project === null || row.project === filter.project));
  const [showHistory, setShowHistory] = useState(false);
  const hasSpend = period.tokens > 0 || period.total.cost_usd > 0;

  return <section className="us-card us-spend">
    <div className="us-seg">{PERIODS.map(p =>
      <Button look="plain" key={p.key} className={p.key === periodKey ? "on" : ""} aria-pressed={p.key === periodKey} onClick={() => pick(p.key)}>{p.label}</Button>
    )}</div>
    <Choices label="Harness" all="All harnesses" options={agents.map(id => ({ id, label: shortName(id) }))} value={filter.agent} pick={agent => narrow({ ...filter, agent })} />
    <Choices label="Project" all="All projects" options={projects.map(id => ({ id, label: id }))} value={filter.project} pick={project => narrow({ ...filter, project })} />
    {daily.length > 0
      ? <ProjectTable rows={daily} expanded={allProjects} toggle={more} />
      : periodKey === "today" && !filtered && <div className="us-row"><small>{hasSpend ? "Daily breakdown unavailable" : "Nothing yet today"}</small></div>}
    {(shown ? harnesses.length > 0 : harnesses.length > 0 || hasSpend) && <table className="us-table">
      <caption>By harness</caption>
      <thead><tr><th scope="col">Harness</th><th scope="col" className="num">Spend</th><th scope="col" className="num">Tokens</th></tr></thead>
      <tbody>{harnesses.map(spend => <tr key={`${spend.agent}:${spend.subscription}`}>
        <td>{harnessName(spend)}</td><td className="num">{harnessCost(spend)}</td><td className="num">{tokenCount(spend.tokens)}</td>
      </tr>)}</tbody>
      <tfoot><tr><th scope="row">Total</th><td className="num">{money(total.cost_usd)}</td><td className="num">{tokenCount(total.tokens)}</td></tr></tfoot>
    </table>}
    {models.length > 0 && <table className="us-table">
      <caption>By model</caption>
      <thead><tr><th scope="col">Model</th><th scope="col" className="num">Tokens</th></tr></thead>
      <tbody>{models.map(model => <tr key={model.name}><td>{model.name}</td><td className="num">{tokenCount(model.tokens)}</td></tr>)}</tbody>
    </table>}
    {shown && shown.projects.length > 0 && <table className="us-table">
      <caption>By project</caption>
      <thead><tr><th scope="col">Project</th><th scope="col" className="num">Spend</th><th scope="col" className="num">Tokens</th></tr></thead>
      <tbody>{shown.projects.map(row => <tr key={row.project ?? ""}><td>{row.project ?? "Other projects"}</td><td className="num">{money(row.cost_usd)}</td><td className="num">{tokenCount(row.tokens)}</td></tr>)}</tbody>
    </table>}
    {historical.length > 0 && <ProjectTable rows={historical} historical expanded={showHistory} toggle={() => setShowHistory(!showHistory)} />}
  </section>;
}
export function UsageWidget({ view, open, period, allProjects, filter, narrow, toggle, pick, more, openPage }: { view: UsageView; open: boolean; period: PeriodKey; allProjects: boolean; filter: UsageFilter; narrow(filter: UsageFilter): void; toggle(): void; pick(key: PeriodKey): void; more(): void; openPage: (() => void) | null }) {
  const pop = useRef<HTMLDivElement>(null), dialog = useDialogRef(pop), shown = view[period] ?? view.today;
  const { limits, addressOf, onThisComputer } = useAccountLimits(view.limits);
  const plans = pillAccounts(limits, onThisComputer).flatMap(source => {
    const address = addressOf(source) ?? source.account;
    return pillPlans([source]).map(plan => {
      const name = [agentLabel(plan.agent), address, plan.model].filter(Boolean).join(" ");
      const readings = plan.windows.map(window => `${windowUsed(window)}% used (${windowName(window)})`);
      return { ...plan, label: `${name} ${readings.join(", ")}` };
    });
  });
  const balances = limits.flatMap(plan => plan.credits ?? []).filter(credit => credit.remaining != null).map(credit => ({
    provider: credit.provider, short: credit.remaining_short ?? creditAmount(credit, credit.remaining),
    label: `${providerName(credit.provider)}: ${credit.remaining_full ?? creditAmount(credit, credit.remaining)} remaining`,
  }));
  const label = plans.length ? `Plan usage: ${[...plans, ...balances].map(({ label }) => label).join(" · ")}` : `Cost today: ${todayLine(view.today)}`;
  // The pop moves back inside the window when its edge would leave it, and scrolls when taller than the room below.
  const [place, setPlace] = useState({ shift: 0, maxHeight: 0 });
  useLayoutEffect(() => {
    const el = pop.current;
    if (!el) return;
    const r = el.getBoundingClientRect(), gap = 8, right = r.right - place.shift, left = right - el.offsetWidth;
    const shift = right > innerWidth - gap ? innerWidth - gap - right : left < gap ? gap - left : 0;
    const maxHeight = Math.max(160, innerHeight - r.top - gap);
    if (shift !== place.shift || maxHeight !== place.maxHeight) setPlace({ shift, maxHeight });
  }, [view, open, period, allProjects, filter, place]);
  return <>
    <Button look="plain" className="us-pill" title="Plan usage and cost" aria-label={label} aria-expanded={open} onClick={toggle}><span className="us-track">
      {plans.map(plan => <span className={`us-plan${plan.model ? " scoped" : ""}`} key={JSON.stringify([plan.agent, plan.model])} title={plan.label}>
        {plan.model ?? <Mark agent={plan.agent} />}
        <span className="us-readings">{plan.windows.map(window => {
          const used = windowUsed(window);
          return <span className="us-reading" key={window.minutes}>
            {window.minutes === FIVE_HOURS && <small className="us-window">5h</small>}
            <b className={used > WARN_USED ? "warn" : ""}>{used}%</b>
          </span>;
        })}</span>
      </span>)}
      {balances.map((balance, n) => <span className="us-x" key={n} title={balance.label}><Provider provider={balance.provider} /><span><b>{balance.short}</b> left</span></span>)}
      {/* Without a plan there is no share used to show: the voice account and today's spend stand in. */}
      {!plans.length && <>
        {view.voice?.characters && <span className="us-x" title={voiceTitle(view.voice.provider, view.voice.characters, Date.now())}><Provider provider={view.voice.provider} /><span><b>{charactersLeft(view.voice.characters)}</b> left</span></span>}
        <span className="us-x"><span><b>{todayLine(view.today)}</b> today</span></span>
      </>}
    </span></Button>
    {open && <div ref={dialog} className="us-pop" style={{ transform: place.shift ? `translateX(${place.shift}px)` : undefined, maxHeight: place.maxHeight || undefined }} role="dialog" aria-label="Plan usage and cost">
      <PlanCards view={{ ...view, limits }} now={Date.now()} />
      {openPage
        ? <Button small className="us-visit" onClick={openPage}>Open usage</Button>
        : <><Period view={view} periodKey={period} allProjects={allProjects} filter={filter} narrow={narrow} pick={pick} more={more} />{showsDollars(shown) && <DollarNote />}</>}
    </div>}
  </>;
}
