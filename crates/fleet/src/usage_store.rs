//! What every machine's sessions spent and the plans heard last (`UsageStore`), in SQLite: a
//! machine sends only what changed since the cursor kept here, a machine that is offline still
//! counts, and any period reads without asking one.

use crate::error::FleetError;
use anyhow::{Context, Result, ensure};
use beep_proto::{
    AccountName, AgentSlug, ModelId, PlanLimits, PlanWindow, SessionId,
    node::usage::{Billing, HistoricalSpend, PlanUsage, SessionSpend, SpendCursor},
};
use iroh::EndpointId;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, UNIX_EPOCH},
};
use tokio::task::spawn_blocking;

const SCHEMA: u32 = 1;
const TABLES: &str = "
    -- How far each machine's record was copied.
    CREATE TABLE machine (id TEXT PRIMARY KEY, epoch TEXT NOT NULL, revision INTEGER NOT NULL);
    CREATE TABLE session (
        key INTEGER PRIMARY KEY,
        machine TEXT NOT NULL,
        agent TEXT NOT NULL,
        id TEXT NOT NULL,
        cwd TEXT NOT NULL,
        UNIQUE (machine, agent, id));
    CREATE TABLE spent (
        session INTEGER NOT NULL REFERENCES session(key) ON DELETE CASCADE,
        -- Unix seconds at the start of the hour.
        hour INTEGER NOT NULL,
        model TEXT NOT NULL,
        billing TEXT NOT NULL,
        tokens INTEGER NOT NULL,
        cost_usd REAL NOT NULL,
        PRIMARY KEY (session, hour, model, billing)) WITHOUT ROWID;
    CREATE INDEX spent_hour ON spent(hour);
    -- Session totals with no dated usage.
    CREATE TABLE undated (
        session INTEGER NOT NULL REFERENCES session(key) ON DELETE CASCADE,
        first INTEGER,
        last INTEGER,
        billing TEXT NOT NULL,
        tokens INTEGER NOT NULL,
        cost_usd REAL NOT NULL);
    CREATE INDEX undated_session ON undated(session);
    CREATE TABLE plan (id INTEGER PRIMARY KEY CHECK (id = 1), limits BLOB NOT NULL);";

/// What one session spent in one hour on one model, paid for one way.
pub(crate) struct Spent {
    pub(crate) session: Ran,
    pub(crate) hour: u64,
    pub(crate) model: ModelId,
    pub(crate) billing: Billing,
    pub(crate) tokens: u64,
    pub(crate) cost_usd: f64,
}

/// Where a session ran.
#[derive(Clone)]
pub(crate) struct Ran {
    pub(crate) machine: EndpointId,
    pub(crate) agent: AgentSlug,
    pub(crate) cwd: String,
}

pub(crate) struct UsageStore(Mutex<Connection>);

impl UsageStore {
    /// The store at `path`, or one in memory without a path. A file that cannot be used is left as
    /// it is, and the machines are asked for everything again.
    pub(crate) fn open(path: Option<&Path>) -> Result<Self> {
        let db = path.and_then(|path| {
            Connection::open(path)
                .map_err(Into::into)
                .and_then(prepared)
                .inspect_err(|e| log::warn!("the usage kept on this computer did not open: {e:#}"))
                .ok()
        });
        let db = match db {
            Some(db) => db,
            None => prepared(Connection::open_in_memory()?)?,
        };
        Ok(Self(Mutex::new(db)))
    }

    /// Runs `work` on the store off the async workers.
    pub(crate) async fn run<T, E>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> Result<T, E> + Send + 'static,
    ) -> crate::error::Result<T>
    where
        T: Send + 'static,
        E: Into<FleetError> + Send + 'static,
    {
        let store = self.clone();
        spawn_blocking(move || work(&store))
            .await
            .map_err(anyhow::Error::from)?
            .map_err(Into::into)
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How far `machine`'s record was copied; the start when none of it was.
    pub(crate) fn cursor(&self, machine: EndpointId) -> Result<SpendCursor> {
        let held = self
            .db()
            .query_row(
                "SELECT epoch, revision FROM machine WHERE id = ?1",
                [machine.to_string()],
                |row| Ok((row.get(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?;
        Ok(
            held.map_or_else(SpendCursor::default, |(epoch, revision)| SpendCursor {
                epoch,
                revision: count(revision),
            }),
        )
    }

    /// Takes in a report, which replaces the session's hours from `since` on. Whether it changed
    /// anything: a node from before it kept a record sends all of its reports on every stream.
    /// `members` are the machines of the mesh.
    pub(crate) fn absorb(
        &self,
        machine: EndpointId,
        usage: &SessionSpend,
        at: Option<&SpendCursor>,
        members: &[EndpointId],
    ) -> Result<bool> {
        let machine = machine.to_string();
        let mut db = self.db();
        let tx = db.transaction()?;

        if let Some(at) = at {
            follow_record(&tx, &machine, at)?;
        }

        let key = session_key(&tx, &machine, usage)?;
        let since = signed(usage.since)?;
        let changed = !holds(&tx, key, since, usage)?;

        if changed {
            replace(&tx, key, since, usage)?;
            drop_copies(&tx, usage, members)?;
        }

        tx.commit()?;
        Ok(changed)
    }

    /// What every session spent from the Unix second `from` up to `until`.
    pub(crate) fn spent(&self, from: i64, until: i64) -> Result<Vec<Spent>> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT s.machine, s.agent, s.cwd, p.hour, p.model, p.billing, p.tokens, p.cost_usd
             FROM spent p JOIN session s ON s.key = p.session
             WHERE p.hour >= ?1 AND p.hour < ?2
             ORDER BY p.hour, p.session, p.model, p.billing",
        )?;
        let mut rows = read.query([from, until])?;
        let mut spent = Vec::new();

        while let Some(row) = rows.next()? {
            spent.push(Spent {
                session: ran(row)?,
                hour: count(row.get(3)?),
                model: row.get::<_, String>(4)?.as_str().into(),
                billing: billing(&row.get::<_, String>(5)?),
                tokens: count(row.get(6)?),
                cost_usd: row.get(7)?,
            });
        }

        Ok(spent)
    }

    /// What sessions spent at no known hour.
    pub(crate) fn undated(&self) -> Result<Vec<(Ran, HistoricalSpend)>> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT s.machine, s.agent, s.cwd, u.first, u.last, u.billing, u.tokens, u.cost_usd
             FROM undated u JOIN session s ON s.key = u.session",
        )?;
        let mut rows = read.query([])?;
        let mut undated = Vec::new();

        while let Some(row) = rows.next()? {
            undated.push((
                ran(row)?,
                HistoricalSpend {
                    first: row.get::<_, Option<i64>>(3)?.map(count),
                    last: row.get::<_, Option<i64>>(4)?.map(count),
                    billing: billing(&row.get::<_, String>(5)?),
                    tokens: count(row.get(6)?),
                    cost_usd: row.get(7)?,
                },
            ));
        }

        Ok(undated)
    }

    /// The freshest plan of each agent's account heard so far.
    pub(crate) fn limits(&self) -> Result<Vec<PlanLimits>> {
        read_limits(&self.db())
    }

    /// Keeps `plan`, as `machine` read it, when it is the freshest of its account. Whether what
    /// the plans show changed.
    pub(crate) fn hear(
        &self,
        machine: &str,
        plan: &PlanUsage,
        preferred: Option<&str>,
    ) -> Result<bool> {
        let Some(plan) = plan_limits(machine, plan) else {
            return Ok(false);
        };
        let db = self.db();
        let held = read_limits(&db)?;
        let merged = freshest(held.iter().cloned().chain([plan]), preferred);

        if merged != held {
            db.execute(
                "INSERT INTO plan (id, limits) VALUES (1, ?1)
                 ON CONFLICT (id) DO UPDATE SET limits = ?1",
                [rmp_serde::to_vec_named(&merged)?],
            )?;
        }

        Ok(!same_limits(&held, &merged))
    }
}

fn prepared(mut db: Connection) -> Result<Connection> {
    // A lost last write is sent again: its cursor is lost with it.
    db.execute_batch(
        "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;",
    )?;
    let version: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(version <= SCHEMA, "a newer Beep made it");

    if version < SCHEMA {
        let tx = db.transaction()?;
        tx.execute_batch(TABLES)?;
        tx.pragma_update(None, "user_version", SCHEMA)?;
        tx.commit()?;
    }

    Ok(db)
}

/// Moves `machine`'s cursor to `at`. A record another machine had is the same computer, paired
/// again with a new key: what it spent goes over to the new one, so it counts once.
fn follow_record(tx: &Transaction<'_>, machine: &str, at: &SpendCursor) -> Result<()> {
    let before: Option<String> = tx
        .query_row(
            "SELECT id FROM machine WHERE epoch = ?1 AND id <> ?2",
            [at.epoch.as_str(), machine],
            |row| row.get(0),
        )
        .optional()?;

    if let Some(before) = before {
        tx.execute(
            "UPDATE OR REPLACE session SET machine = ?2 WHERE machine = ?1",
            [before.as_str(), machine],
        )?;
        tx.execute("DELETE FROM machine WHERE id = ?1", [before])?;
    }

    tx.execute(
        "INSERT INTO machine (id, epoch, revision) VALUES (?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE SET epoch = ?2, revision = ?3",
        params![machine, at.epoch, signed(at.revision)?],
    )?;
    Ok(())
}

fn session_key(tx: &Transaction<'_>, machine: &str, usage: &SessionSpend) -> Result<i64> {
    let (agent, id): (&AgentSlug, &SessionId) = (&usage.agent, &usage.session);
    // A report that does not know the folder leaves the one held.
    Ok(tx.query_row(
        "INSERT INTO session (machine, agent, id, cwd) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (machine, agent, id) DO UPDATE SET cwd = iif(?4 = '', cwd, ?4)
         RETURNING key",
        params![machine, agent.as_ref(), id.as_ref(), usage.cwd],
        |row| row.get(0),
    )?)
}

/// Whether the session's hours from `since` on and its undated totals are those of `usage`.
fn holds(tx: &Transaction<'_>, key: i64, since: i64, usage: &SessionSpend) -> Result<bool> {
    let mut hours = tx.prepare(
        "SELECT tokens, cost_usd FROM spent
         WHERE session = ?1 AND hour = ?2 AND model = ?3 AND billing = ?4",
    )?;
    let rows = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let count_held = |sql: &str, params: &[i64]| -> rusqlite::Result<i64> {
        tx.prepare(sql)?
            .query_row(rusqlite::params_from_iter(params), |row| row.get(0))
    };

    if count_held(
        "SELECT count(*) FROM spent WHERE session = ?1 AND hour >= ?2",
        &[key, since],
    )? != rows(usage.hours.len())
        || count_held("SELECT count(*) FROM undated WHERE session = ?1", &[key])?
            != rows(usage.historical.len())
    {
        return Ok(false);
    }

    for hour in &usage.hours {
        let held: Option<(i64, f64)> = hours
            .query_row(
                params![
                    key,
                    signed(hour.hour)?,
                    hour.model.as_ref(),
                    hour.billing.as_ref()
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        if held != Some((signed(hour.tokens())?, hour.cost_usd)) {
            return Ok(false);
        }
    }

    let mut undated = tx.prepare(
        "SELECT 1 FROM undated WHERE session = ?1 AND first IS ?2 AND last IS ?3
             AND billing = ?4 AND tokens = ?5 AND cost_usd = ?6",
    )?;

    for total in &usage.historical {
        if !undated.exists(params![
            key,
            total.first.map(signed).transpose()?,
            total.last.map(signed).transpose()?,
            total.billing.as_ref(),
            signed(total.tokens)?,
            total.cost_usd
        ])? {
            return Ok(false);
        }
    }

    Ok(true)
}

fn replace(tx: &Transaction<'_>, key: i64, since: i64, usage: &SessionSpend) -> Result<()> {
    tx.execute(
        "DELETE FROM spent WHERE session = ?1 AND hour >= ?2",
        [key, since],
    )?;
    tx.execute("DELETE FROM undated WHERE session = ?1", [key])?;
    let mut add = tx.prepare(
        "INSERT OR REPLACE INTO spent (session, hour, model, billing, tokens, cost_usd)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;

    for hour in &usage.hours {
        add.execute(params![
            key,
            signed(hour.hour)?,
            hour.model.as_ref(),
            hour.billing.as_ref(),
            signed(hour.tokens())?,
            hour.cost_usd
        ])?;
    }

    for total in &usage.historical {
        tx.execute(
            "INSERT INTO undated (session, first, last, billing, tokens, cost_usd)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                key,
                total.first.map(signed).transpose()?,
                total.last.map(signed).transpose()?,
                total.billing.as_ref(),
                signed(total.tokens)?,
                total.cost_usd
            ],
        )?;
    }

    Ok(())
}

/// Drops the same session held of a machine that left the mesh when `usage` has all of it: the same
/// computer, paired again with a new key, read its logs again. A session that moved from a machine
/// that left keeps what it spent there, which the report does not have.
fn drop_copies(tx: &Transaction<'_>, usage: &SessionSpend, members: &[EndpointId]) -> Result<()> {
    let held: Vec<(i64, String)> = tx
        .prepare("SELECT key, machine FROM session WHERE agent = ?1 AND id = ?2")?
        .query_map([usage.agent.as_ref(), usage.session.as_ref()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let reported: HashMap<(i64, &str), u64> = usage
        .hours
        .iter()
        .map(|hour| Ok(((signed(hour.hour)?, hour.model.as_ref()), hour.tokens())))
        .collect::<Result<_>>()?;

    for (key, machine) in held {
        if members.iter().any(|member| member.to_string() == machine) {
            continue;
        }

        let hours: Vec<(i64, String, i64)> = tx
            .prepare("SELECT hour, model, tokens FROM spent WHERE session = ?1")?
            .query_map([key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let copied = hours.iter().all(|(hour, model, tokens)| {
            reported
                .get(&(*hour, model.as_str()))
                .is_some_and(|reported| *reported >= count(*tokens))
        });

        if copied {
            tx.execute("DELETE FROM session WHERE key = ?1", [key])?;
        }
    }

    Ok(())
}

/// The first three columns of a row: machine, agent and folder.
fn ran(row: &rusqlite::Row<'_>) -> Result<Ran> {
    Ok(Ran {
        machine: row.get::<_, String>(0)?.parse().context("a machine's id")?,
        agent: row.get::<_, String>(1)?.as_str().into(),
        cwd: row.get(2)?,
    })
}

fn read_limits(db: &Connection) -> Result<Vec<PlanLimits>> {
    let held: Option<Vec<u8>> = db
        .query_row("SELECT limits FROM plan", [], |row| row.get(0))
        .optional()?;
    // Limits another version kept are read again from the machines.
    Ok(held
        .and_then(|bytes| rmp_serde::from_slice(&bytes).ok())
        .unwrap_or_default())
}

/// `plan` as `machine` read it; `None` without windows or balances.
fn plan_limits(machine: &str, plan: &PlanUsage) -> Option<PlanLimits> {
    if plan.windows.is_empty() && plan.credits.is_empty() {
        return None;
    }

    let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
    let mut windows: Vec<PlanWindow> = plan
        .windows
        .iter()
        .map(|window| PlanWindow {
            minutes: window.minutes,
            used_percent: window.used_percent,
            resets_at: window.resets_at.map(at),
            scope: window.scope.clone(),
        })
        .collect();
    windows.sort_by_key(|window| window.minutes);
    Some(PlanLimits {
        agent: plan.agent.clone(),
        plan: plan.plan.clone(),
        machine_name: machine.to_owned(),
        as_of: at(plan.at),
        windows,
        credits: plan.credits.clone(),
        account: plan.account.clone(),
        email: plan.email.clone(),
    })
}

/// The freshest report of each agent's account: Claude Code, then Codex, then the others, each
/// default account before its named ones.
fn freshest(
    plans: impl IntoIterator<Item = PlanLimits>,
    preferred: Option<&str>,
) -> Vec<PlanLimits> {
    let mut by_agent: BTreeMap<(AgentSlug, Option<AccountName>, Option<String>), PlanLimits> =
        BTreeMap::new();

    let priority = |plan: &PlanLimits| (Some(plan.machine_name.as_str()) == preferred, plan.as_of);
    for plan in plans {
        let machine = (plan.agent == AgentSlug::AGY).then(|| plan.machine_name.clone());
        let key = (plan.agent.clone(), plan.account.clone(), machine);

        if by_agent
            .get(&key)
            .is_none_or(|held| priority(&plan) >= priority(held))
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

/// Whether two plan lists carry the same visible values (ignoring read timestamps).
fn same_limits(a: &[PlanLimits], b: &[PlanLimits]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(left, right)| {
            left.agent == right.agent
                && left.account == right.account
                && left.email == right.email
                && left.plan == right.plan
                && left.machine_name == right.machine_name
                && left.windows == right.windows
                && left.credits == right.credits
        })
}

fn billing(text: &str) -> Billing {
    text.parse().unwrap_or_default()
}

/// SQLite's integers are signed.
fn signed(value: u64) -> Result<i64> {
    i64::try_from(value).context("a number too large to keep")
}

fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}
