//! The password, the sessions and the known browsers, in `login.sqlite`, and the rules of a
//! login. One thread owns it (`Login`), so attempts are counted and hashed one at a time.

use super::{
    code::{self, Enrollment},
    limit::Limit,
};
use anyhow::{Context, Result, anyhow};
use argon2::{Argon2, PasswordHasher, PasswordVerifier, password_hash::phc::PasswordHash};
use rusqlite::{Connection, OptionalExtension, params};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;

pub const SESSION_LIFE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
pub const DEVICE_LIFE: Duration = Duration::from_secs(365 * 24 * 60 * 60);
pub const MIN_PASSWORD: usize = 12;
const MAX_PASSWORD_BYTES: usize = 1024;
/// Known browsers kept: the oldest go first.
const MAX_DEVICES: i64 = 100;
const SETUP_CODE_LENGTH: usize = 10;
/// Thirty-two characters that do not look like each other.
const SETUP_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct SessionId(pub i64);

type Hash = [u8; 32];

pub enum Refusal {
    /// Too many wrong attempts: nothing was checked.
    Wait {
        left: Duration,
    },
    Wrong,
    AlreadySetUp,
    ShortPassword,
    /// The password is right, but was set up with no authenticator, which this address needs.
    NeedsReset,
    /// The authenticator secret of this setup is gone with a restart.
    SetupRestarted,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Refusal {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}

impl From<rusqlite::Error> for Refusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Failed(e.into())
    }
}

/// What a request to log in or set up brings.
pub struct Attempt {
    pub password: SecretString,
    /// The authenticator code.
    pub code: Option<SecretString>,
    /// The `beep_device` cookie.
    pub device: Option<SecretString>,
    /// The browser's `User-Agent`, shown in the list of sessions.
    pub agent: String,
}

/// The two cookies of a login.
pub struct Granted {
    pub session: SecretString,
    pub device: SecretString,
}

pub enum SetupStep {
    /// Add this to an authenticator app, then set up again with a code from it.
    Enroll(Enrollment),
    Done(Granted),
}

#[derive(Serialize)]
pub struct SessionRow {
    pub id: SessionId,
    pub created: u64,
    pub used: u64,
    pub agent: String,
}

pub struct Store {
    db: Connection,
    public: bool,
    setup_code: Option<SecretString>,
    /// The authenticator secret of a setup not finished: nothing of it is on disk.
    pending: Option<SecretSlice<u8>>,
    strangers: Limit,
    devices: HashMap<Hash, Limit>,
    /// The wrong approvals of each session.
    approvals: HashMap<SessionId, Limit>,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    /// The wall clock and `clock` when `clock` was set.
    opened: (u64, Instant),
}

/// Whose wrong attempts are counted.
#[derive(Clone, Copy)]
enum Counter {
    Strangers,
    Browser(Hash),
    /// A session that approves, apart from every login.
    Approval(SessionId),
}

struct Account {
    password: String,
    totp: Option<SecretSlice<u8>>,
    step: u64,
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Makes `path` if it is missing, for its owner alone.
fn private_file(path: &Path) -> Result<()> {
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .with_context(|| format!("closing {} to others", path.display()))?;
    #[cfg(not(unix))]
    drop(file);

    Ok(())
}

fn hashed(token: &str) -> Hash {
    Sha256::digest(token.as_bytes()).into()
}

fn new_token() -> SecretString {
    hex::encode(rand::random::<[u8; 32]>()).into()
}

fn new_setup_code() -> SecretString {
    let code: String = rand::random::<[u8; SETUP_CODE_LENGTH]>()
        .iter()
        .map(|byte| char::from(SETUP_ALPHABET[usize::from(byte % 32)]))
        .collect();
    code.into()
}

impl Store {
    /// Opens `path`; `public` when a login needs an authenticator code.
    pub fn open(path: &Path, public: bool) -> Result<Self> {
        private_file(path)?;
        let db = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS account (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 password TEXT NOT NULL,
                 totp BLOB,
                 step INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS session (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 hash BLOB NOT NULL UNIQUE,
                 created INTEGER NOT NULL,
                 used INTEGER NOT NULL,
                 agent TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS device (hash BLOB PRIMARY KEY, created INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS used_step (step INTEGER PRIMARY KEY);",
        )?;
        let mut store = Self {
            db,
            public,
            setup_code: None,
            pending: None,
            strangers: Limit::default(),
            devices: HashMap::new(),
            approvals: HashMap::new(),
            clock: Arc::new(Instant::now),
            opened: (now(), Instant::now()),
        };

        if store.account()?.is_none() {
            store.setup_code = Some(new_setup_code());
        }

        Ok(store)
    }

    /// Counts the waits after wrong attempts by `clock`.
    pub(super) fn count_time_by(&mut self, clock: Arc<dyn Fn() -> Instant + Send + Sync>) {
        self.opened = (now(), clock());
        self.clock = clock;
    }

    /// Makes a setup code when there is no password and none, as after a `reset-login` that
    /// did not reach this server.
    fn ensure_setup_code(&mut self) -> Result<()> {
        if self.setup_code.is_none() && self.account()?.is_none() {
            let code = new_setup_code();
            eprintln!("No password now. Setup code: {}", code.expose_secret());
            self.setup_code = Some(code);
        }

        Ok(())
    }

    /// The code `/api/setup` needs, while there is no password.
    pub fn setup_code(&self) -> Option<SecretString> {
        self.setup_code.clone()
    }

    fn account(&self) -> Result<Option<Account>> {
        let account = self
            .db
            .query_row(
                "SELECT password, totp, step FROM account WHERE id = 1",
                [],
                |row| {
                    Ok(Account {
                        password: row.get(0)?,
                        totp: row.get::<_, Option<Vec<u8>>>(1)?.map(SecretSlice::from),
                        step: row.get::<_, i64>(2)?.cast_unsigned(),
                    })
                },
            )
            .optional()?;

        Ok(account)
    }

    /// Whether there is no password yet, and whether a login takes a code.
    pub fn state(&mut self) -> Result<(bool, bool)> {
        self.ensure_setup_code()?;
        Ok(match self.account()? {
            Some(account) => (false, self.public || account.totp.is_some()),
            None => (true, self.public),
        })
    }

    /// Sets the password. A wrong code is not counted: the code has 50 bits, and the caller
    /// answers it late. So a stranger cannot make the owner wait.
    pub fn setup(&mut self, code: &SecretString, attempt: Attempt) -> Result<SetupStep, Refusal> {
        if self.account()?.is_some() {
            return Err(Refusal::AlreadySetUp);
        }
        if self.public && attempt.code.is_some() && self.pending.is_none() {
            return Err(Refusal::SetupRestarted);
        }

        self.ensure_setup_code()?;
        let Some(own) = &self.setup_code else {
            return Err(Refusal::Wrong);
        };
        let given = code.expose_secret().trim().to_ascii_uppercase();
        if !bool::from(own.expose_secret().as_bytes().ct_eq(given.as_bytes())) {
            return Err(Refusal::Wrong);
        }

        let password = attempt.password.expose_secret();
        if password.chars().count() < MIN_PASSWORD || password.len() > MAX_PASSWORD_BYTES {
            return Err(Refusal::ShortPassword);
        }

        let mut totp = None;
        let mut step = None;
        if self.public {
            let secret = self.pending.get_or_insert_with(code::new_secret).clone();
            let Some(given) = &attempt.code else {
                return Ok(SetupStep::Enroll(code::enrollment(&secret)?));
            };
            let Some(matched) = code::step(&secret, given.expose_secret(), self::now())? else {
                return Err(Refusal::Wrong);
            };
            step = Some(matched);
            totp = Some(secret);
        }

        let hash = Argon2::default()
            .hash_password(password.as_bytes())
            .map_err(|e| anyhow!("hashing the password: {e}"))?
            .to_string();
        let inserted = self.db.execute(
            "INSERT OR IGNORE INTO account (id, password, totp, step) VALUES (1, ?1, ?2, ?3)",
            params![
                hash,
                totp.as_ref().map(|secret| secret.expose_secret()),
                step.unwrap_or(0).cast_signed()
            ],
        )?;
        if inserted == 0 {
            return Err(Refusal::AlreadySetUp);
        }
        if let Some(step) = step {
            self.spend(step)?;
        }

        self.setup_code = None;
        self.pending = None;
        Ok(SetupStep::Done(self.grant(&attempt)?))
    }

    pub fn login(&mut self, attempt: Attempt) -> Result<Granted, Refusal> {
        let counter = self
            .known(attempt.device.as_ref())?
            .map_or(Counter::Strangers, Counter::Browser);
        self.confirm(&attempt, counter)?;

        Ok(self.grant(&attempt)?)
    }

    /// Checks what `session` gives to approve something, under a limit of its own. A code is
    /// spent.
    pub(crate) fn confirm_approval(
        &mut self,
        session: SessionId,
        attempt: &Attempt,
    ) -> Result<(), Refusal> {
        self.confirm(attempt, Counter::Approval(session))
    }

    /// Checks a password, and a code where a login takes one, under the limit of `counter`.
    /// A code is spent. No session is made.
    fn confirm(&mut self, attempt: &Attempt, counter: Counter) -> Result<(), Refusal> {
        // With no password there is nothing to guess, so nothing to count.
        let Some(account) = self.account()? else {
            return Err(Refusal::Wrong);
        };
        let now = (self.clock)();
        let limit = self.limit(counter);
        if let Some(left) = limit.wait(now) {
            return Err(Refusal::Wait { left });
        }

        let password = attempt.password.expose_secret();
        if password.len() > MAX_PASSWORD_BYTES {
            self.limit(counter).failed(now);
            return Err(Refusal::Wrong);
        }

        let hash = PasswordHash::new(&account.password)
            .map_err(|e| anyhow!("reading the password hash: {e}"))?;
        let right = Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok();

        if self.public && account.totp.is_none() && right {
            return Err(Refusal::NeedsReset);
        }

        let step = match (&account.totp, &attempt.code) {
            (Some(secret), Some(code)) => code::step(secret, code.expose_secret(), self::now())?,
            _ => None,
        };
        // A code is taken once, and none older than the last. A last one far ahead of this
        // clock is from a clock that was wrong, and holds no new code back.
        let code_right = match (account.totp, step) {
            (Some(_), Some(step)) => {
                (step > account.step || code::ahead(account.step, self::now()))
                    && !self.spent(step)?
            }
            (Some(_), None) => false,
            (None, _) => !self.public,
        };

        if !(right && code_right) {
            self.limit(counter).failed(now);
            return Err(Refusal::Wrong);
        }

        if let Some(step) = step {
            self.spend(step)?;
        }
        *self.limit(counter) = Limit::default();

        Ok(())
    }

    pub(crate) fn db(&self) -> &Connection {
        &self.db
    }

    /// The seconds since 1970, moved on by the clock a test moves.
    pub(crate) fn time(&self) -> u64 {
        let (at, since) = self.opened;

        at + (self.clock)().saturating_duration_since(since).as_secs()
    }

    fn spent(&self, step: u64) -> Result<bool> {
        let spent = self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM used_step WHERE step = ?1)",
            [step.cast_signed()],
            |row| row.get(0),
        )?;

        Ok(spent)
    }

    /// Keeps that the code of `step` was taken.
    fn spend(&self, step: u64) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO used_step (step) VALUES (?1)",
            [step.cast_signed()],
        )?;
        self.db.execute(
            "UPDATE account SET step = ?1 WHERE id = 1",
            [step.cast_signed()],
        )?;

        Ok(())
    }

    fn limit(&mut self, counter: Counter) -> &mut Limit {
        match counter {
            Counter::Strangers => &mut self.strangers,
            Counter::Browser(device) => self.devices.entry(device).or_default(),
            Counter::Approval(session) => self.approvals.entry(session).or_default(),
        }
    }

    /// The browser `cookie` names, if it logged in before.
    fn known(&self, cookie: Option<&SecretString>) -> Result<Option<Hash>> {
        let Some(cookie) = cookie else {
            return Ok(None);
        };
        let hash = hashed(cookie.expose_secret());
        let oldest = now().saturating_sub(DEVICE_LIFE.as_secs());
        let found = self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM device WHERE hash = ?1 AND created > ?2)",
            params![hash, oldest.cast_signed()],
            |row| row.get::<_, bool>(0),
        )?;

        Ok(found.then_some(hash))
    }

    fn grant(&mut self, attempt: &Attempt) -> Result<Granted> {
        let session = new_token();
        let at = now().cast_signed();
        let agent: String = attempt.agent.chars().take(200).collect();
        self.db.execute(
            "INSERT INTO session (hash, created, used, agent) VALUES (?1, ?2, ?2, ?3)",
            params![hashed(session.expose_secret()), at, agent],
        )?;

        let device = match &attempt.device {
            Some(device) if self.known(Some(device))?.is_some() => device.clone(),
            _ => new_token(),
        };
        self.db.execute(
            "INSERT OR REPLACE INTO device (hash, created) VALUES (?1, ?2)",
            params![hashed(device.expose_secret()), at],
        )?;
        self.db.execute(
            "DELETE FROM device WHERE hash NOT IN
                 (SELECT hash FROM device ORDER BY created DESC, rowid DESC LIMIT ?1)",
            [MAX_DEVICES],
        )?;

        Ok(Granted { session, device })
    }

    /// The session `token` names, noted as used now. A note that fails leaves it standing.
    pub fn check(&mut self, token: &SecretString) -> Result<Option<SessionId>> {
        let oldest = now().saturating_sub(SESSION_LIFE.as_secs());
        let found = self
            .db
            .query_row(
                "SELECT id FROM session WHERE hash = ?1 AND used > ?2",
                params![hashed(token.expose_secret()), oldest.cast_signed()],
                |row| row.get(0).map(SessionId),
            )
            .optional()?;

        if let Some(id) = found
            && let Err(e) = self.touch(id)
        {
            log::warn!("noting a session's use: {e:#}");
        }

        Ok(found)
    }

    /// Whether session `id` is in the store: a `reset-login` removes it.
    pub fn holds(&self, id: SessionId) -> Result<bool> {
        let held = self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM session WHERE id = ?1)",
            [id.0],
            |row| row.get(0),
        )?;

        Ok(held)
    }

    /// Notes that session `id` was used now; false when it has ended or is too old.
    pub fn touch(&mut self, id: SessionId) -> Result<bool> {
        self.expire()?;
        let changed = self.db.execute(
            "UPDATE session SET used = ?1 WHERE id = ?2",
            params![now().cast_signed(), id.0],
        )?;

        Ok(changed > 0)
    }

    fn expire(&mut self) -> Result<()> {
        let oldest = now().saturating_sub(SESSION_LIFE.as_secs());
        let mut over = self
            .db
            .prepare("DELETE FROM session WHERE used <= ?1 RETURNING id")?;
        for id in over.query_map([oldest.cast_signed()], |row| row.get(0).map(SessionId))? {
            self.approvals.remove(&id?);
        }

        Ok(())
    }

    pub fn sessions(&mut self) -> Result<Vec<SessionRow>> {
        self.expire()?;
        let mut rows = self
            .db
            .prepare("SELECT id, created, used, agent FROM session ORDER BY used DESC, id DESC")?;
        let rows = rows
            .query_map([], |row| {
                Ok(SessionRow {
                    id: SessionId(row.get(0)?),
                    created: row.get::<_, i64>(1)?.cast_unsigned(),
                    used: row.get::<_, i64>(2)?.cast_unsigned(),
                    agent: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        Ok(rows)
    }

    pub fn end(&mut self, id: SessionId) -> Result<bool> {
        self.approvals.remove(&id);

        Ok(self
            .db
            .execute("DELETE FROM session WHERE id = ?1", [id.0])?
            > 0)
    }

    /// Clears the password, the known browsers and every session, and answers with the
    /// sessions that ended.
    pub fn reset(&mut self) -> Result<Vec<SessionId>> {
        let ended = self.sessions()?.into_iter().map(|row| row.id).collect();
        self.db.execute_batch(
            "BEGIN; DELETE FROM account; DELETE FROM session; DELETE FROM device;
             DELETE FROM used_step; COMMIT;",
        )?;
        self.setup_code = Some(new_setup_code());
        self.pending = None;
        self.strangers = Limit::default();
        self.devices.clear();
        self.approvals.clear();

        Ok(ended)
    }
}
