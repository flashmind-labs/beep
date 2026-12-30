//! What the coding agents cost and how much of their plans is left, summed over every machine.
//! Each online node reports what its agents' own logs say (`agents/1`, `FollowUsage`) on a stream
//! kept open while a window shows usage; what it says goes in the [`UsageStore`], which the
//! reports are read from.

use crate::{
    alerts::{each_machine, relinked},
    error::{FleetError, Result},
    machines::Machines,
    usage_store::{Ran, Spent, UsageStore},
};
use beep_mesh::{Mesh, MeshError, RETRY};
use beep_projects::imports::records::{ImportRow, imported_project_of};
use beep_proto::{
    AccountName, AgentSlug, AgentTokens, HarnessBill, ModelId, ModelSpend, PlanLimits, ProjectBill,
    SpendCell, SpendHour, SpendPeriod, SpendReport, UsageTableRow,
    node::agent::{SESSIONS_PROTOCOL, SessionsReply, SessionsRequest},
    watched,
};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, TimeZone, Timelike};
use iroh::EndpointId;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap},
    ops::RangeInclusive,
    sync::Arc,
    time::Duration,
};
use tokio::{
    select,
    sync::{Notify, watch},
    time::Instant,
};

/// How long a usage stream stays open before a subsequent error logs again.
const HELD: Duration = Duration::from_secs(30);
/// The most days one period covers: a year and a bit.
const MAX_DAYS: i64 = 400;

/// What one session spent in one hour, in the imported project it ran in; none for any other
/// folder.
struct Row {
    project: Option<String>,
    spent: Spent,
}

/// Keeps one `FollowUsage` stream open to every online code host of `mesh`, absorbing every
/// `PlanUsage` and `SessionSpend` into `store` and waking `dirty` whenever new data arrives.
/// Bumping `refresh` sends `RefreshPlanUsage` on every open stream.
pub(crate) async fn follow_mesh(
    machines: Arc<Machines>,
    mesh: Mesh,
    store: Arc<UsageStore>,
    dirty: Arc<Notify>,
    refresh: watch::Receiver<u64>,
) {
    each_machine(&mesh, |id| {
        tokio::spawn(follow_machine(
            machines.clone(),
            mesh.clone(),
            id,
            store.clone(),
            dirty.clone(),
            refresh.clone(),
        ))
    })
    .await;
}

#[tracing::instrument(skip_all, fields(peer = %id.fmt_short()))]
async fn follow_machine(
    machines: Arc<Machines>,
    mesh: Mesh,
    id: EndpointId,
    store: Arc<UsageStore>,
    dirty: Arc<Notify>,
    mut refresh: watch::Receiver<u64>,
) {
    let mut logged = None;

    loop {
        let started = Instant::now();
        let mut replied = false;
        let link = mesh.peer(id).map(|conn| conn.stable_id());

        match stream_machine(
            &machines,
            &mesh,
            id,
            &store,
            &dirty,
            &mut refresh,
            &mut replied,
        )
        .await
        {
            Ok(()) | Err(FleetError::NotFound) => return,
            Err(e) => {
                let error = e.to_string();

                if logged.as_ref() != Some(&error) {
                    log::debug!("following usage from {}: {error}", mesh.name_of(id));
                    logged = Some(error);
                }
            }
        }

        if replied || started.elapsed() >= HELD {
            logged = None;
        }

        relinked(&mesh, id, link, RETRY).await;
    }
}

async fn stream_machine(
    machines: &Machines,
    mesh: &Mesh,
    id: EndpointId,
    store: &Arc<UsageStore>,
    dirty: &Notify,
    refresh: &mut watch::Receiver<u64>,
    replied: &mut bool,
) -> Result<()> {
    let client = machines.client(id).await?;
    let (mut tx, mut rx) = client
        .open(SESSIONS_PROTOCOL)
        .await
        .map_err(FleetError::from)?;
    let after = store.run(move |store| store.cursor(id)).await?;
    tx.send(&SessionsRequest::FollowUsage {
        history: true,
        after: Some(after),
    })
    .await
    .map_err(MeshError::Link)?;
    // Mark current refresh generation seen; any bump from here on asks the node to reread plans.
    watched::read_and_update(refresh, |_| ());

    loop {
        select! {
            changed = refresh.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                watched::read_and_update(refresh, |_| ());
                tx.send(&SessionsRequest::RefreshPlanUsage {})
                    .await
                    .map_err(MeshError::Link)?;
            }
            reply = rx.recv::<SessionsReply>() => {
                let Some(reply) = reply.map_err(MeshError::Link)? else {
                    return Err(MeshError::Link(anyhow::anyhow!("the machine ended the usage stream")).into());
                };
                *replied = true;

                match reply {
                    SessionsReply::PlanUsage { usage } => {
                        let machine = mesh.name_of(id);

                        if store.run(move |store| store.hear(&machine, &usage)).await? {
                            dirty.notify_one();
                        }
                    }
                    SessionsReply::SessionSpend { usage, at } => {
                        let absorb = move |store: &UsageStore| store.absorb(id, &usage, at.as_ref());

                        if store.run(absorb).await? {
                            dirty.notify_one();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// What the agents spent today, this week and this month, and what they spent at no known time.
/// It reads the store: call it off the async workers.
pub(crate) fn report(store: &UsageStore, imports: &[ImportRow]) -> Result<SpendReport> {
    let (today, week, month) = periods(Local::now().date_naive());
    let rows = rows_of(store, imports, week.min(month)..=today)?;
    let since = |first: NaiveDate| {
        let from = start(first);
        let rows: Vec<&Row> = rows
            .iter()
            .filter(|row| signed(row.spent.hour) >= from)
            .collect();
        bill(&rows, None)
    };
    Ok(SpendReport {
        limits: store.limits()?,
        today: since(today),
        week: since(week),
        month: since(month),
        historical: historical_rows(store, imports)?,
    })
}

/// What the agents spent on `days`, with the hours of each cell. It reads the store: call it off
/// the async workers.
pub(crate) fn period(
    store: &UsageStore,
    imports: &[ImportRow],
    days: RangeInclusive<NaiveDate>,
) -> Result<SpendPeriod> {
    let first = *days.start();

    if days.is_empty() || (*days.end() - first).num_days() >= MAX_DAYS {
        return Err(FleetError::refused("Pick a period of up to 400 days."));
    }

    let rows = rows_of(store, imports, days)?;
    Ok(bill(&rows.iter().collect::<Vec<_>>(), Some(first)))
}

/// The first days of `today`, its week (Monday) and its month.
fn periods(today: NaiveDate) -> (NaiveDate, NaiveDate, NaiveDate) {
    let monday = today - chrono::Days::new(u64::from(today.weekday().num_days_from_monday()));
    let first = today.with_day(1).unwrap_or(today);
    (today, monday, first)
}

fn start(day: NaiveDate) -> i64 {
    let midnight = day.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local.from_local_datetime(&midnight).earliest().map_or_else(
        || midnight.and_utc().timestamp(),
        |at: DateTime<Local>| at.timestamp(),
    )
}

fn signed(at: u64) -> i64 {
    i64::try_from(at).unwrap_or(i64::MAX)
}

/// The imported project of each folder a session ran in, looked up once.
struct Projects<'a> {
    imports: &'a [ImportRow],
    known: HashMap<(EndpointId, String), Option<String>>,
}

impl<'a> Projects<'a> {
    fn of(imports: &'a [ImportRow]) -> Self {
        Self {
            imports,
            known: HashMap::new(),
        }
    }

    fn find(&mut self, ran: &Ran) -> Option<String> {
        self.known
            .entry((ran.machine, ran.cwd.clone()))
            .or_insert_with(|| imported_project_of(&ran.machine, &ran.cwd, self.imports))
            .clone()
    }
}

/// What every session spent on `days`, hour by hour.
fn rows_of(
    store: &UsageStore,
    imports: &[ImportRow],
    days: RangeInclusive<NaiveDate>,
) -> Result<Vec<Row>> {
    let mut projects = Projects::of(imports);
    let until = days
        .end()
        .checked_add_days(Days::new(1))
        .map_or(i64::MAX, start);
    let spent = store.spent(start(*days.start()), until)?;
    Ok(spent
        .into_iter()
        .map(|spent| Row {
            project: projects.find(&spent.session),
            spent,
        })
        .collect())
}

fn local_time(at: u64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(i64::try_from(at).ok()?, 0).map(|time| time.with_timezone(&Local))
}

fn local_date(at: u64) -> Option<NaiveDate> {
    local_time(at).map(|time| time.date_naive())
}

/// Where the hour at `at` is in a period from `first`: 24 to each day, so a day the clock changes
/// on moves no later one.
fn hour_of(first: NaiveDate, at: u64) -> Option<u32> {
    let time = local_time(at)?;
    let days = u32::try_from((time.date_naive() - first).num_days()).ok()?;
    Some(days * 24 + time.hour())
}

fn historical_rows(store: &UsageStore, imports: &[ImportRow]) -> Result<Vec<UsageTableRow>> {
    let mut projects = Projects::of(imports);
    let date = |at: Option<u64>| at.and_then(local_date).map(|date| date.to_string());
    let mut rows: Vec<UsageTableRow> = store
        .undated()?
        .into_iter()
        .map(|(ran, usage)| UsageTableRow {
            first: date(usage.first),
            last: date(usage.last),
            project: projects.find(&ran),
            cost_usd: if usage.billing.on_subscription(&ran.agent) {
                0.0
            } else {
                usage.cost_usd
            },
            tokens: usage.tokens,
            agent: Some(ran.agent),
        })
        .collect();
    rows.sort_by(|a, b| {
        b.last
            .cmp(&a.last)
            .then(b.first.cmp(&a.first))
            .then(a.project.cmp(&b.project))
            .then_with(|| cmp_cost(a.cost_usd, b.cost_usd))
            .then(b.tokens.cmp(&a.tokens))
    });
    Ok(rows)
}

fn daily_rows(rows: &[&Row]) -> Vec<UsageTableRow> {
    let mut days = BTreeMap::new();
    for row in rows {
        let Some(day) = local_date(row.spent.hour) else {
            continue;
        };
        let entry = days
            .entry((std::cmp::Reverse(day), &row.project))
            .or_insert((0.0, 0_u64));
        if metered(row) {
            entry.0 += row.spent.cost_usd;
        }
        entry.1 = entry.1.saturating_add(row.spent.tokens);
    }
    days.into_iter()
        .map(
            |((std::cmp::Reverse(day), project), (cost_usd, tokens))| UsageTableRow {
                first: Some(day.to_string()),
                last: Some(day.to_string()),
                project: project.clone(),
                agent: None,
                cost_usd,
                tokens,
            },
        )
        .collect()
}

/// The freshest report of each agent's account: Claude Code, then Codex, then the others, each
/// default account before its named ones.
pub(crate) fn freshest(plans: impl IntoIterator<Item = PlanLimits>) -> Vec<PlanLimits> {
    let mut by_agent: BTreeMap<(AgentSlug, Option<AccountName>), PlanLimits> = BTreeMap::new();

    for plan in plans {
        let key = (plan.agent.clone(), plan.account.clone());

        if by_agent
            .get(&key)
            .is_none_or(|held| plan.as_of >= held.as_of)
        {
            by_agent.insert(key, plan);
        }
    }

    let rank = |agent: &AgentSlug| match agent {
        a if *a == AgentSlug::CLAUDE => 0,
        a if *a == AgentSlug::CODEX => 1,
        _ => 2,
    };
    let mut plans: Vec<PlanLimits> = by_agent.into_values().collect();
    plans.sort_by(|a, b| {
        rank(&a.agent)
            .cmp(&rank(&b.agent))
            .then_with(|| a.agent.cmp(&b.agent))
            .then_with(|| a.account.cmp(&b.account))
    });
    plans
}

fn cmp_cost(a: f64, b: f64) -> Ordering {
    b.partial_cmp(&a).unwrap_or(Ordering::Equal)
}

/// Tokens by model of `agent`'s rows, the most first.
fn models<'r>(rows: impl Iterator<Item = &'r Row>) -> Vec<ModelSpend> {
    let mut by_model: BTreeMap<&ModelId, u64> = BTreeMap::new();

    for row in rows {
        *by_model.entry(&row.spent.model).or_default() += row.spent.tokens;
    }

    let mut out: Vec<ModelSpend> = by_model
        .into_iter()
        .map(|(model, tokens)| ModelSpend {
            model: model.clone(),
            tokens,
        })
        .collect();
    out.sort_by_key(|model| std::cmp::Reverse(model.tokens));
    out
}

fn by_project<'r>(rows: &[&'r Row]) -> BTreeMap<&'r str, Vec<&'r Row>> {
    let mut by: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    // Only imported projects are listed; the rest count in the totals.
    for row in rows {
        if let Some(project) = &row.project {
            by.entry(project.as_str()).or_default().push(row);
        }
    }

    by
}

fn by_agent<'r>(rows: &[&'r Row]) -> BTreeMap<&'r AgentSlug, Vec<&'r Row>> {
    let mut by: BTreeMap<&AgentSlug, Vec<&Row>> = BTreeMap::new();

    for row in rows {
        by.entry(&row.spent.session.agent).or_default().push(row);
    }

    by
}

fn metered(row: &Row) -> bool {
    !row.spent.billing.on_subscription(&row.spent.session.agent)
}

/// Sums `rows`; with the first day of their period, each cell has its hours too.
fn bill(rows: &[&Row], first: Option<NaiveDate>) -> SpendPeriod {
    let paid = |rows: &[&Row]| -> f64 {
        rows.iter()
            .filter(|row| metered(row))
            .map(|row| row.spent.cost_usd)
            .sum()
    };
    let tokens = |rows: &[&Row], subscription: bool| -> u64 {
        rows.iter()
            .filter(|row| metered(row) != subscription)
            .map(|row| row.spent.tokens)
            .sum()
    };
    let mut projects: Vec<ProjectBill> = by_project(rows)
        .into_iter()
        .map(|(name, rows)| {
            let mut subscription: BTreeMap<&AgentSlug, u64> = BTreeMap::new();

            for row in rows.iter().filter(|row| !metered(row)) {
                *subscription.entry(&row.spent.session.agent).or_default() += row.spent.tokens;
            }
            ProjectBill {
                project: name.to_owned(),
                cost_usd: paid(&rows),
                metered_tokens: tokens(&rows, false),
                subscription: subscription
                    .into_iter()
                    .map(|(agent, tokens)| AgentTokens {
                        agent: agent.clone(),
                        tokens,
                    })
                    .collect(),
            }
        })
        .filter(|bill| {
            bill.cost_usd > 0.0 || bill.metered_tokens > 0 || !bill.subscription.is_empty()
        })
        .collect();
    projects.sort_by(|a, b| {
        cmp_cost(a.cost_usd, b.cost_usd).then(b.metered_tokens.cmp(&a.metered_tokens))
    });
    let mut harnesses = Vec::new();

    for (agent, rows) in by_agent(rows) {
        for subscription in [false, true] {
            let part: Vec<&Row> = rows
                .iter()
                .copied()
                .filter(|row| metered(row) != subscription)
                .collect();
            let spent: u64 = part.iter().map(|row| row.spent.tokens).sum();

            if spent == 0 {
                continue;
            }
            // A subscription bill carries its use at API prices as an estimate,
            // shown apart: it is in no total.
            let cost: f64 = part.iter().map(|row| row.spent.cost_usd).sum();
            harnesses.push(HarnessBill {
                agent: agent.clone(),
                subscription,
                cost_usd: (cost > 0.0).then_some(cost),
                tokens: spent,
                models: models(part.into_iter()),
            });
        }
    }

    let spent = |h: &HarnessBill| {
        if h.subscription {
            0.0
        } else {
            h.cost_usd.unwrap_or(0.0)
        }
    };
    harnesses.sort_by(|a, b| cmp_cost(spent(a), spent(b)).then(b.tokens.cmp(&a.tokens)));
    SpendPeriod {
        cost_usd: paid(rows),
        metered_tokens: tokens(rows, false),
        subscription_tokens: tokens(rows, true),
        projects,
        harnesses,
        daily: daily_rows(rows),
        cells: cells(rows, first),
    }
}

/// The project, harness, model and billing one cell sums.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct CellKey<'r> {
    project: &'r Option<String>,
    agent: &'r AgentSlug,
    model: &'r ModelId,
    subscription: bool,
}

fn cells(rows: &[&Row], first: Option<NaiveDate>) -> Vec<SpendCell> {
    let mut grouped: BTreeMap<CellKey<'_>, SpendCell> = BTreeMap::new();

    for row in rows {
        let subscription = !metered(row);
        let key = CellKey {
            project: &row.project,
            agent: &row.spent.session.agent,
            model: &row.spent.model,
            subscription,
        };
        let cell = grouped.entry(key).or_insert_with(|| SpendCell {
            project: row.project.clone(),
            agent: row.spent.session.agent.clone(),
            model: row.spent.model.clone(),
            subscription,
            cost_usd: 0.0,
            tokens: 0,
            hours: Vec::new(),
        });
        let tokens = row.spent.tokens;
        cell.cost_usd += row.spent.cost_usd;
        cell.tokens = cell.tokens.saturating_add(tokens);

        if let Some(at) = first.and_then(|first| hour_of(first, row.spent.hour)) {
            // The rows come in order of time.
            match cell.hours.last_mut() {
                Some(hour) if hour.at == at => {
                    hour.tokens = hour.tokens.saturating_add(tokens);
                    hour.cost_usd += row.spent.cost_usd;
                }
                _ => cell.hours.push(SpendHour {
                    at,
                    tokens,
                    cost_usd: row.spent.cost_usd,
                }),
            }
        }
    }

    let mut cells: Vec<SpendCell> = grouped
        .into_values()
        .filter(|cell| cell.cost_usd > 0.0 || cell.tokens > 0)
        .collect();
    // A subscription's estimate is in no total, so it ranks as nothing paid.
    let paid = |cell: &SpendCell| {
        if cell.subscription {
            0.0
        } else {
            cell.cost_usd
        }
    };
    cells.sort_by(|a, b| cmp_cost(paid(a), paid(b)).then(b.tokens.cmp(&a.tokens)));
    cells
}
