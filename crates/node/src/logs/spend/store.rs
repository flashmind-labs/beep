//! What every session spent, kept for good (`Store`): per log file and
//! database how far it was read and what each session spent by hour and
//! model. A session's change gets the next revision, which callers follow.

use super::ledger::{Bucket, BucketKey, Database, LogFile, Part, Stamp};
use crate::{
    logs::found::Agent,
    logs::prices::{self, Tokens},
};
use anyhow::{Context as _, Result};
use beep_proto::{
    AgentSlug, ModelId, SessionId,
    node::usage::{Billing, HourSpend, MAX_SESSION_HOURS, SessionSpend},
};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, Transaction, params};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const SCHEMA: u32 = 1;
/// The shape of the JSON ledger a new store takes in; 1 marks each bucket's
/// billing.
const OLD_VERSION: u32 = 1;

/// A log file or database read before.
pub(crate) struct Source {
    pub(crate) agent: Agent,
    /// A `LogFile` or `Database`, as JSON.
    pub(crate) state: String,
}

/// One change a pass makes to the store.
pub(crate) enum Write {
    /// A log read: its parts are only what this read gained. `rewritten`
    /// drops what was read of it before.
    Log {
        path: PathBuf,
        agent: Agent,
        log: LogFile,
        rewritten: bool,
    },
    /// A database read whole: replaces the sessions in `parts` and keeps the
    /// others, which it may have deleted since.
    Database {
        path: PathBuf,
        agent: Agent,
        database: Database,
        parts: BTreeMap<SessionId, Part>,
    },
    /// A log found under another path.
    Moved { from: PathBuf, to: PathBuf },
    /// A log or database whose sessions are in other files now: what was read
    /// of it is dropped, or it would count twice.
    Dropped { path: PathBuf },
}

pub(crate) struct Store {
    db: Connection,
    epoch: String,
}

impl Store {
    /// The store at `path`, in memory when there is none. A new one takes in
    /// the JSON ledger at `old_ledger`, which stays: another node on this
    /// computer may have use for it.
    pub(crate) fn open(path: Option<&Path>, old_ledger: Option<&Path>) -> Result<Self> {
        let opened = Self::open_file(path, old_ledger);

        match (opened, path) {
            (Err(e), Some(path)) if unusable(&e) => {
                let aside = path.with_extension("sqlite.unusable");
                log::warn!(
                    "usage record not usable, starting another; aside={} error={e:#}",
                    aside.display()
                );
                fs::rename(path, aside)?;
                Self::open_file(Some(path), old_ledger)
            }
            (opened, _) => opened,
        }
    }

    fn open_file(path: Option<&Path>, old_ledger: Option<&Path>) -> Result<Self> {
        let mut db = match path {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)?;
                }
                Connection::open(path)?
            }
            None => Connection::open_in_memory()?,
        };
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;
        let version: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version > SCHEMA {
            return Err(NewerSchema.into());
        }

        if version == 0 {
            let old = old_ledger.and_then(old_writes);
            let tx = db.transaction()?;
            tx.execute_batch(include_str!("schema.sql"))?;
            tx.execute(
                "INSERT INTO meta(epoch, revision) VALUES (?1, 0)",
                [format!("{:016x}", fastrand::u64(..))],
            )?;

            tx.pragma_update(None, "user_version", SCHEMA)?;
            tx.commit()?;

            if let Some(writes) = old {
                let tx = db.transaction()?;

                match write(&tx, &writes) {
                    Ok(()) => tx.commit()?,
                    Err(e) => log::warn!("the old usage ledger was not taken in: {e:#}"),
                }
            }
        }

        price_unpriced(&mut db)?;
        let epoch = db.query_row("SELECT epoch FROM meta", [], |row| row.get(0))?;
        Ok(Self { db, epoch })
    }

    /// Names this record: a cursor into another means nothing here.
    pub(crate) fn epoch(&self) -> &str {
        &self.epoch
    }

    /// The number the latest change got.
    pub(crate) fn revision(&self) -> Result<u64> {
        Ok(self
            .db
            .query_row("SELECT revision FROM meta", [], |row| count(row, 0))?)
    }

    /// Every log file and database read before.
    pub(crate) fn sources(&self) -> Result<BTreeMap<PathBuf, Source>> {
        let mut statement = self.db.prepare("SELECT path, agent, state FROM sources")?;
        let mut rows = statement.query([])?;
        let mut sources = BTreeMap::new();

        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let agent: String = row.get(1)?;

            // An agent a newer node wrote.
            if let Ok(agent) = agent.parse() {
                let state = row.get(2)?;
                sources.insert(PathBuf::from(path), Source { agent, state });
            }
        }

        Ok(sources)
    }

    /// The state saved of the source at `path`.
    pub(crate) fn state(&self, path: &Path) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT state FROM sources WHERE path = ?1",
                [text(path)?],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// What the source at `path` says each session spent.
    pub(crate) fn parts(&self, path: &Path) -> Result<BTreeMap<SessionId, Part>> {
        let mut statement = self.db.prepare(
            "SELECT s.id, p.source, p.session FROM parts p
             JOIN sources o ON o.key = p.source JOIN sessions s ON s.key = p.session
             WHERE o.path = ?1",
        )?;
        let mut rows = statement.query([text(path)?])?;
        let mut parts = BTreeMap::new();

        while let Some(row) = rows.next()? {
            let session = Into::<SessionId>::into(row.get::<_, String>(0)?);

            if let Some(part) = stored_part(&self.db, row.get(1)?, row.get(2)?)? {
                parts.insert(session, part);
            }
        }

        Ok(parts)
    }

    /// Makes `writes` in one transaction: the revision after it.
    pub(crate) fn apply(&mut self, writes: &[Write]) -> Result<u64> {
        let tx = self.db.transaction()?;
        write(&tx, writes)?;
        tx.commit()?;
        self.revision()
    }

    /// Up to `limit` sessions changed after revision `after`, the oldest
    /// change first, each whole. With `recent_since` (Unix seconds), only
    /// those that spent since then.
    pub(crate) fn reports(
        &self,
        after: u64,
        recent_since: Option<u64>,
        limit: usize,
    ) -> Result<Vec<(u64, SessionSpend)>> {
        let mut sessions = self.db.prepare(
            "SELECT key, agent, id, revision FROM sessions AS s
             WHERE revision > ?1 AND (?2 IS NULL
                 OR EXISTS (SELECT 1 FROM spent WHERE session = s.key AND hour >= ?2)
                 OR EXISTS (SELECT 1 FROM parts
                     WHERE session = s.key AND json_extract(historical, '$.last') >= ?2))
             ORDER BY revision LIMIT ?3",
        )?;
        let mut rows = sessions.query(params![
            signed(after),
            recent_since.map(signed),
            signed(limit as u64)
        ])?;
        let mut reports = Vec::new();

        while let Some(row) = rows.next()? {
            let report = self.report(
                row.get(0)?,
                Into::<AgentSlug>::into(row.get::<_, String>(1)?.as_str()),
                Into::<SessionId>::into(row.get::<_, String>(2)?),
            )?;
            reports.push((count(row, 3)?, report));
        }

        Ok(reports)
    }

    /// The session at `key` as the caller should keep it: every source's
    /// part of it together. Empty once no source has any of it.
    fn report(&self, key: i64, agent: AgentSlug, session: SessionId) -> Result<SessionSpend> {
        let mut cwd = String::new();
        let mut historical = Vec::new();
        let mut parts = self.db.prepare(
            "SELECT p.cwd, p.historical FROM parts p JOIN sources o ON o.key = p.source
             WHERE p.session = ?1 ORDER BY o.path",
        )?;
        let mut rows = parts.query([key])?;

        while let Some(row) = rows.next()? {
            if cwd.is_empty() {
                cwd = row.get(0)?;
            }

            if let Some(json) = row.get::<_, Option<String>>(1)? {
                historical.push(serde_json::from_str(&json)?);
            }
        }

        // The newest hours when there are too many.
        let mut spent = self.db.prepare(
            "SELECT hour, model, billing, SUM(input), SUM(output), SUM(cache_read),
                 SUM(cache_write) + SUM(cache_write_long), SUM(cost_usd), SUM(unpriced)
             FROM spent WHERE session = ?1 GROUP BY hour, model, billing
             ORDER BY hour DESC, model DESC, billing DESC LIMIT ?2",
        )?;
        let mut hours = spent
            .query_map(params![key, signed(MAX_SESSION_HOURS as u64 + 1)], |row| {
                Ok(HourSpend {
                    hour: count(row, 0)?,
                    model: ModelId::new(row.get::<_, String>(1)?.as_str()),
                    billing: billing(row, 2)?,
                    input_tokens: count(row, 3)?,
                    output_tokens: count(row, 4)?,
                    cache_read_tokens: count(row, 5)?,
                    cache_write_tokens: count(row, 6)?,
                    cost_usd: row.get(7)?,
                    unpriced_tokens: count(row, 8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        hours.reverse();
        let mut since = 0;

        // From the first hour that is whole: the caller keeps those before.
        if hours.len() > MAX_SESSION_HOURS {
            since = hours[0].hour + 3600;
            hours.retain(|hour| hour.hour >= since);
        }

        Ok(SessionSpend {
            agent,
            session,
            cwd,
            since,
            hours,
            historical,
        })
    }
}

/// A newer node made the record.
#[derive(Debug, thiserror::Error)]
#[error("the usage record uses a newer schema")]
struct NewerSchema;

/// Whether `error` says no node of this version can ever read the record,
/// rather than that it could not just now.
fn unusable(error: &anyhow::Error) -> bool {
    error.is::<NewerSchema>()
        || matches!(
            error
                .downcast_ref::<rusqlite::Error>()
                .and_then(rusqlite::Error::sqlite_error_code),
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        )
}

/// The JSON file that kept all this before the store.
#[derive(Deserialize)]
struct OldLedger {
    #[serde(default)]
    version: u32,
    logs: BTreeMap<PathBuf, LogFile>,
    databases: BTreeMap<PathBuf, Database>,
}

/// What the store takes of the ledger at `path`, when one of this shape is
/// there. Logs are taken as they were read. Databases were read for the last
/// weeks only, so just the marks of sessions that moved are taken and they
/// are read again in full.
fn old_writes(path: &Path) -> Option<Vec<Write>> {
    let read = fs::read(path)
        .and_then(|bytes| serde_json::from_slice::<OldLedger>(&bytes).map_err(io::Error::other));
    let old = match read {
        Ok(old) if old.version == OLD_VERSION => old,
        Ok(_) => {
            log::info!("old usage ledger from another version; not taken in");
            return None;
        }
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                log::warn!(
                    "old usage ledger not read; path={} error={e}",
                    path.display()
                );
            }

            return None;
        }
    };
    let logs = old.logs.into_iter().filter_map(|(path, log)| {
        Some(Write::Log {
            path,
            agent: log.agent?,
            log,
            rewritten: false,
        })
    });
    let databases = old.databases.into_iter().filter_map(|(path, database)| {
        Some(Write::Database {
            path,
            agent: database.agent?,
            parts: database.earlier.clone(),
            database: Database {
                stamp: Stamp::default(),
                billed_stamp: None,
                ..database
            },
        })
    });
    // A path the store cannot hold would fail the whole import.
    Some(
        logs.chain(databases)
            .filter(|write| match write {
                Write::Log { path, .. } | Write::Database { path, .. } => path.to_str().is_some(),
                Write::Moved { .. } | Write::Dropped { .. } => true,
            })
            .collect(),
    )
}

/// Makes `writes`, then gives each session they changed the next revision.
fn write(tx: &Transaction, writes: &[Write]) -> Result<()> {
    let mut touched = BTreeSet::new();

    for one in writes {
        match one {
            Write::Log {
                path,
                agent,
                log,
                rewritten,
            } => {
                let source = save_source(tx, path, *agent, &serde_json::to_string(log)?)?;

                if *rewritten {
                    clear(tx, source, &mut touched)?;
                }

                for (session, part) in &log.parts {
                    let session = session_key(tx, *agent, session)?;
                    add(tx, source, session, &priced(part))?;
                    touched.insert(session);
                }
            }
            Write::Database {
                path,
                agent,
                database,
                parts,
            } => {
                let source = save_source(tx, path, *agent, &serde_json::to_string(database)?)?;

                for (session, part) in parts {
                    let (session, mut part) = (session_key(tx, *agent, session)?, priced(part));
                    let before = stored_part(tx, source, session)?;

                    if let Some(before) = &before {
                        part.keep_billing(before);
                    }
                    if before.as_ref() == Some(&part) {
                        continue;
                    }

                    for table in ["spent", "parts"] {
                        tx.execute(
                            &format!("DELETE FROM {table} WHERE source = ?1 AND session = ?2"),
                            [source, session],
                        )?;
                    }
                    add(tx, source, session, &part)?;
                    touched.insert(session);
                }
            }
            Write::Moved { from, to } => {
                tx.execute(
                    "UPDATE sources SET path = ?2 WHERE path = ?1",
                    [text(from)?, text(to)?],
                )?;
            }
            Write::Dropped { path } => {
                let source: Option<i64> = tx
                    .query_row(
                        "SELECT key FROM sources WHERE path = ?1",
                        [text(path)?],
                        |row| row.get(0),
                    )
                    .optional()?;

                if let Some(source) = source {
                    clear(tx, source, &mut touched)?;
                    tx.execute("DELETE FROM sources WHERE key = ?1", [source])?;
                }
            }
        }
    }

    revise(tx, touched)
}

/// `part` with the tokens its agent or an older price table left unpriced
/// costed, when their model has a price now.
fn priced(part: &Part) -> Part {
    let mut part = part.clone();

    for (key, spent) in &mut part.buckets {
        if spent.unpriced > 0
            && let Some(price) = prices::price(key.model.as_ref())
        {
            spent.cost_unpriced(&price);
        }
    }

    part
}

/// Costs the tokens kept unpriced whose model the price table has come to
/// know.
fn price_unpriced(db: &mut Connection) -> Result<()> {
    let models = db
        .prepare("SELECT DISTINCT model FROM spent WHERE unpriced > 0")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let known: Vec<_> = models
        .into_iter()
        .filter_map(|model| Some((prices::price(&model)?, model)))
        .collect();

    if known.is_empty() {
        return Ok(());
    }

    let tx = db.transaction()?;
    let mut touched = BTreeSet::new();

    for (price, model) in known {
        let mut rows = tx.prepare(
            "SELECT source, session, hour, billing, input, output, cache_read, cache_write,
                 cache_write_long, unpriced, cost_usd
             FROM spent WHERE unpriced > 0 AND model = ?1",
        )?;
        let priced = rows
            .query_map([&model], |row| {
                let mut spent = Bucket {
                    tokens: Tokens {
                        input: count(row, 4)?,
                        output: count(row, 5)?,
                        cache_read: count(row, 6)?,
                        cache_write: count(row, 7)?,
                        cache_write_long: count(row, 8)?,
                    },
                    unpriced: count(row, 9)?,
                    cost_usd: row.get(10)?,
                };
                spent.cost_unpriced(&price);
                let key: (i64, i64, i64, String) =
                    (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
                Ok((key, spent.cost_usd))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        for ((source, session, hour, billing), cost) in priced {
            tx.execute(
                "UPDATE spent SET cost_usd = ?6, unpriced = 0
                 WHERE source = ?1 AND session = ?2 AND hour = ?3 AND model = ?4
                     AND billing = ?5",
                params![source, session, hour, model, billing, cost],
            )?;
            touched.insert(session);
        }
    }

    revise(&tx, touched)?;
    tx.commit()?;
    Ok(())
}

/// Gives each of `touched` the next revision.
fn revise(tx: &Transaction, touched: BTreeSet<i64>) -> Result<()> {
    // Each its own number, so a batch can end after any of them.
    for session in touched {
        let revision: i64 = tx.query_row(
            "UPDATE meta SET revision = revision + 1 RETURNING revision",
            [],
            |row| row.get(0),
        )?;
        tx.execute(
            "UPDATE sessions SET revision = ?2 WHERE key = ?1",
            [session, revision],
        )?;
    }

    Ok(())
}

fn save_source(tx: &Transaction, path: &Path, agent: Agent, state: &str) -> Result<i64> {
    Ok(tx.query_row(
        "INSERT INTO sources(path, agent, state) VALUES (?1, ?2, ?3)
         ON CONFLICT(path) DO UPDATE SET agent = ?2, state = ?3 RETURNING key",
        [text(path)?, agent.as_ref(), state],
        |row| row.get(0),
    )?)
}

fn session_key(tx: &Transaction, agent: Agent, id: &SessionId) -> Result<i64> {
    let key = [agent.as_ref(), id.as_ref()];
    tx.execute(
        "INSERT OR IGNORE INTO sessions(agent, id) VALUES (?1, ?2)",
        key,
    )?;
    Ok(tx.query_row(
        "SELECT key FROM sessions WHERE agent = ?1 AND id = ?2",
        key,
        |row| row.get(0),
    )?)
}

/// Drops what `source` says, noting the sessions it said it of.
fn clear(tx: &Transaction, source: i64, touched: &mut BTreeSet<i64>) -> Result<()> {
    let mut statement = tx.prepare("SELECT session FROM parts WHERE source = ?1")?;

    for session in statement.query_map([source], |row| row.get(0))? {
        touched.insert(session?);
    }

    tx.execute("DELETE FROM spent WHERE source = ?1", [source])?;
    tx.execute("DELETE FROM parts WHERE source = ?1", [source])?;
    Ok(())
}

/// Adds `part` to what `source` says `session` spent.
fn add(tx: &Transaction, source: i64, session: i64, part: &Part) -> Result<()> {
    let historical = part
        .historical
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    tx.prepare(
        "INSERT INTO parts(source, session, cwd, historical) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT DO UPDATE SET cwd = CASE cwd WHEN '' THEN ?3 ELSE cwd END,
             historical = COALESCE(?4, historical)",
    )?
    .execute(params![source, session, part.cwd, historical])?;
    let mut statement = tx.prepare(
        "INSERT INTO spent VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT DO UPDATE SET input = input + ?6, output = output + ?7,
             cache_read = cache_read + ?8, cache_write = cache_write + ?9,
             cache_write_long = cache_write_long + ?10, cost_usd = cost_usd + ?11,
             unpriced = unpriced + ?12",
    )?;

    for (bucket, spent) in &part.buckets {
        statement.execute(params![
            source,
            session,
            signed(bucket.hour),
            bucket.model.as_ref(),
            bucket.billing.as_ref(),
            signed(spent.tokens.input),
            signed(spent.tokens.output),
            signed(spent.tokens.cache_read),
            signed(spent.tokens.cache_write),
            signed(spent.tokens.cache_write_long),
            spent.cost_usd,
            signed(spent.unpriced),
        ])?;
    }

    Ok(())
}

/// What `source` says `session` spent, when it says anything.
fn stored_part(db: &Connection, source: i64, session: i64) -> Result<Option<Part>> {
    let saved: Option<(String, Option<String>)> = db
        .prepare("SELECT cwd, historical FROM parts WHERE source = ?1 AND session = ?2")?
        .query_row([source, session], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((cwd, historical)) = saved else {
        return Ok(None);
    };
    let mut statement = db.prepare(
        "SELECT hour, model, billing, input, output, cache_read, cache_write,
             cache_write_long, cost_usd, unpriced
         FROM spent WHERE source = ?1 AND session = ?2",
    )?;
    let buckets = statement
        .query_map([source, session], |row| {
            let key = BucketKey {
                hour: count(row, 0)?,
                model: ModelId::new(row.get::<_, String>(1)?.as_str()),
                billing: billing(row, 2)?,
            };
            let spent = Bucket {
                tokens: Tokens {
                    input: count(row, 3)?,
                    output: count(row, 4)?,
                    cache_read: count(row, 5)?,
                    cache_write: count(row, 6)?,
                    cache_write_long: count(row, 7)?,
                },
                cost_usd: row.get(8)?,
                unpriced: count(row, 9)?,
            };
            Ok((key, spent))
        })?
        .collect::<rusqlite::Result<_>>()?;

    Ok(Some(Part {
        historical: historical
            .map(|json| serde_json::from_str(&json))
            .transpose()?,
        cwd,
        buckets,
    }))
}

fn text(path: &Path) -> Result<&str> {
    path.to_str()
        .with_context(|| format!("the path is not UTF-8: {}", path.display()))
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn count(row: &Row, column: usize) -> rusqlite::Result<u64> {
    Ok(u64::try_from(row.get::<_, i64>(column)?).unwrap_or(0))
}

fn billing(row: &Row, column: usize) -> rusqlite::Result<Billing> {
    Ok(row.get::<_, String>(column)?.parse().unwrap_or_default())
}
