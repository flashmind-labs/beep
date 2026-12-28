//! The grants in `login.sqlite`, and the codes that become them. Every change runs as one job
//! on the login's thread, so a code is spent and its grant written with nothing between.

use crate::login::{Attempt, Login, Refusal, SessionId, Store};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use beep_sdk::Access;
use rusqlite::{OptionalExtension, params};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub(crate) const ACCESS_LIFE: Duration = Duration::from_secs(60 * 60);
const REFRESH_LIFE: Duration = Duration::from_secs(90 * 24 * 60 * 60);
const CODE_LIFE: u64 = 60;
/// How long a lost answer to a refresh may be asked for again, and how long a spent refresh
/// token is refused without ending its grant.
const AGAIN: u64 = 60;
/// The least time between two writes of when a grant was last used.
const NOTE_EVERY: u64 = 60;
/// Calls of one kind one assistant may have at once.
const CALLS: usize = 16;

const TABLES: &str = "CREATE TABLE IF NOT EXISTS assistant (
         id INTEGER PRIMARY KEY AUTOINCREMENT,
         client TEXT NOT NULL,
         name TEXT NOT NULL,
         control INTEGER NOT NULL,
         resource TEXT NOT NULL,
         mesh TEXT NOT NULL,
         created INTEGER NOT NULL,
         used INTEGER NOT NULL,
         access_hash BLOB NOT NULL UNIQUE,
         access_until INTEGER NOT NULL,
         refresh_hash BLOB NOT NULL UNIQUE,
         refresh_until INTEGER NOT NULL,
         -- The refresh token this pair replaced, while it may be given again, and when.
         previous BLOB,
         rotated INTEGER NOT NULL,
         -- Neither token of this pair was used.
         unused INTEGER NOT NULL);
     CREATE TABLE IF NOT EXISTS assistant_spent (
         hash BLOB PRIMARY KEY, assistant INTEGER NOT NULL, at INTEGER NOT NULL);
     CREATE TABLE IF NOT EXISTS assistant_key (
         id INTEGER PRIMARY KEY CHECK (id = 1), key BLOB NOT NULL);";

type Hash = [u8; 32];

/// What the owner approved, kept with its code.
pub(super) struct Approval {
    pub client: String,
    pub name: String,
    pub redirect: String,
    /// The PKCE S256 challenge.
    pub challenge: String,
    pub resource: String,
    pub access: Access,
    /// The mesh the server was in, empty when none.
    pub mesh: String,
}

/// What a client brings to change a code into tokens.
pub(super) struct Exchange {
    pub code: SecretString,
    pub client: String,
    pub redirect: String,
    pub verifier: SecretString,
    pub resource: String,
}

/// What a client brings for a new pair of tokens.
pub(super) struct Refresh {
    pub token: SecretString,
    pub client: String,
    pub resource: String,
    pub wants_control: bool,
}

pub(super) struct Tokens {
    pub access_token: SecretString,
    pub refresh_token: SecretString,
    pub access: Access,
}

/// Why no tokens are given.
pub(super) enum Denied {
    Grant,
    Target,
    Scope,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Denied {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}

impl From<rusqlite::Error> for Denied {
    fn from(e: rusqlite::Error) -> Self {
        Self::Failed(e.into())
    }
}

/// An assistant, as Settings lists it.
#[derive(Serialize)]
pub(super) struct Listed {
    id: i64,
    name: String,
    access: Access,
    created: u64,
    used: u64,
}

/// The grant an access token proves.
pub(super) struct Proven {
    pub name: String,
    /// The mesh the grant was given in.
    pub mesh: String,
    pub access: Access,
    pub revoked: CancellationToken,
    pub calls: Calls,
}

/// What a call does, as far as its limit goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Call {
    Work,
    /// Waits for something to happen.
    Wait,
}

/// The calls a grant may have at once: of each kind, and of both, which is what can be
/// refused before a call says its kind.
#[derive(Clone)]
pub(super) struct Calls {
    pub all: Arc<Semaphore>,
    work: Arc<Semaphore>,
    wait: Arc<Semaphore>,
}

impl Calls {
    fn new() -> Self {
        let of = |calls| Arc::new(Semaphore::new(calls));

        Self {
            all: of(2 * CALLS),
            work: of(CALLS),
            wait: of(CALLS),
        }
    }

    pub(super) fn of(&self, call: Call) -> Arc<Semaphore> {
        match call {
            Call::Work => self.work.clone(),
            Call::Wait => self.wait.clone(),
        }
    }
}

enum Spent {
    No,
    /// Presented, and refused.
    Burnt,
    Gave(i64),
}

struct Code {
    approval: Approval,
    /// Of the signing key at the approval: a `reset-login` drops that key.
    key: Hash,
    issued: u64,
    spent: Spent,
}

/// What a running grant's calls share.
struct Live {
    revoked: CancellationToken,
    calls: Calls,
}

#[derive(Default)]
struct Memory {
    codes: HashMap<Hash, Code>,
    live: HashMap<i64, Live>,
}

impl Memory {
    fn end(&mut self, grant: i64) {
        if let Some(live) = self.live.remove(&grant) {
            live.revoked.cancel();
        }
    }
}

fn digest(key: &SecretSlice<u8>) -> Hash {
    Sha256::digest(key.expose_secret()).into()
}

fn hashed(token: &str) -> Hash {
    Sha256::digest(token.as_bytes()).into()
}

fn new_token() -> SecretString {
    hex::encode(rand::random::<[u8; 32]>()).into()
}

fn access_of(control: bool) -> Access {
    if control {
        Access::Control
    } else {
        Access::Read
    }
}

fn seconds(at: u64) -> i64 {
    at.cast_signed()
}

/// Removes every grant and client of `store`, and the key that signs clients.
pub(crate) fn forget(store: &Store) -> Result<()> {
    store.db().execute_batch(TABLES)?;
    store.db().execute_batch(
        "BEGIN; DELETE FROM assistant; DELETE FROM assistant_spent; DELETE FROM assistant_key;
         COMMIT;",
    )?;

    Ok(())
}

/// The grants, cheap to clone. Its memory is touched on the login's thread only.
#[derive(Clone)]
pub(crate) struct Grants {
    login: Login,
    memory: Arc<Mutex<Memory>>,
}

impl Grants {
    pub(super) async fn open(login: Login) -> Result<Self> {
        login
            .with(|store| store.db().execute_batch(TABLES))
            .await?
            .context("making the tables of the assistants")?;

        Ok(Self {
            login,
            memory: Arc::default(),
        })
    }

    async fn job<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store, &mut Memory) -> T + Send + 'static,
    ) -> Result<T> {
        let memory = self.memory.clone();
        self.login
            .with(move |store| job(store, &mut lock(&memory)))
            .await
    }

    /// The key that signs registered clients, made at its first use.
    pub(super) async fn client_key(&self) -> Result<SecretSlice<u8>> {
        self.job(|store, _| signing_key(store)).await?
    }

    /// Keeps `approval` and gives its code. With `attempt`, the password is checked first,
    /// under the limit of `session`.
    pub(super) async fn approve(
        &self,
        approval: Approval,
        session: SessionId,
        attempt: Option<Attempt>,
    ) -> Result<Result<SecretString, Refusal>> {
        self.job(move |store, memory| {
            if let Some(attempt) = attempt {
                store.confirm_approval(session, &attempt)?;
            }
            let key = digest(&signing_key(store)?);
            let now = store.time();
            // A code that gave a grant stays while the first token lasts, to see a second use.
            memory.codes.retain(|_, code| {
                let life = match code.spent {
                    Spent::Gave(_) => ACCESS_LIFE.as_secs(),
                    Spent::No | Spent::Burnt => CODE_LIFE,
                };
                now <= code.issued + life
            });
            let code = new_token();
            memory.codes.insert(
                hashed(code.expose_secret()),
                Code {
                    approval,
                    key,
                    issued: now,
                    spent: Spent::No,
                },
            );

            Ok(code)
        })
        .await
    }

    /// Spends a code. It works once: a second use ends what the first gave.
    pub(super) async fn exchange(&self, exchange: Exchange) -> Result<Result<Tokens, Denied>> {
        self.job(move |store, memory| {
            let now = store.time();
            let hash = hashed(exchange.code.expose_secret());
            let code = memory.codes.get_mut(&hash).ok_or(Denied::Grant)?;
            match std::mem::replace(&mut code.spent, Spent::Burnt) {
                Spent::No => {}
                Spent::Burnt => return Err(Denied::Grant),
                Spent::Gave(grant) => {
                    remove(store, grant)?;
                    memory.end(grant);
                    log::warn!("a code of an assistant was used twice: it is revoked");
                    return Err(Denied::Grant);
                }
            }
            if now > code.issued + CODE_LIFE {
                return Err(Denied::Grant);
            }

            let approval = &code.approval;
            let challenge =
                URL_SAFE_NO_PAD.encode(hashed(exchange.verifier.expose_secret()).as_slice());
            let proven = bool::from(challenge.as_bytes().ct_eq(approval.challenge.as_bytes()));
            // With no password left, or another signing key, the login was reset since the
            // owner approved.
            let reset =
                store.state()?.0 || held_key(store)?.map(|key| digest(&key)) != Some(code.key);
            if !proven
                || reset
                || exchange.client != approval.client
                || exchange.redirect != approval.redirect
            {
                return Err(Denied::Grant);
            }
            if exchange.resource != approval.resource {
                return Err(Denied::Target);
            }

            let (access_token, refresh_token) = (new_token(), new_token());
            store.db().execute(
                "INSERT INTO assistant (client, name, control, resource, mesh, created, used,
                     access_hash, access_until, refresh_hash, refresh_until, previous, rotated,
                     unused)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9, ?10, NULL, ?6, 1)",
                params![
                    approval.client,
                    approval.name,
                    approval.access == Access::Control,
                    approval.resource,
                    approval.mesh,
                    seconds(now),
                    hashed(access_token.expose_secret()),
                    seconds(now + ACCESS_LIFE.as_secs()),
                    hashed(refresh_token.expose_secret()),
                    seconds(now + REFRESH_LIFE.as_secs()),
                ],
            )?;
            let access = approval.access;
            code.spent = Spent::Gave(store.db().last_insert_rowid());
            log::info!("an assistant was added");

            Ok(Tokens {
                access_token,
                refresh_token,
                access,
            })
        })
        .await
    }

    /// Replaces both tokens of a grant. The refresh token before the last one is taken once
    /// more, soon after, while the pair that replaced it was never used. Any other use of an
    /// old one is refused while it is fresh, as when two processes refresh at once, and ends
    /// the grant later.
    pub(super) async fn refresh(&self, asked: Refresh) -> Result<Result<Tokens, Denied>> {
        self.job(move |store, memory| {
            let now = store.time();
            let hash = hashed(asked.token.expose_secret());
            let found = store
                .db()
                .query_row(
                    "SELECT id, client, resource, control, refresh_hash FROM assistant
                     WHERE (refresh_hash = ?1 AND refresh_until > ?2)
                        OR (previous = ?1 AND unused = 1 AND rotated >= ?3)",
                    params![hash, seconds(now), seconds(now.saturating_sub(AGAIN))],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, bool>(3)?,
                            row.get::<_, Hash>(4)?,
                        ))
                    },
                )
                .optional()?;

            let Some((grant, client, resource, control, current)) = found else {
                let reused = store
                    .db()
                    .query_row(
                        "SELECT assistant, at FROM assistant_spent WHERE hash = ?1",
                        [hash],
                        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?.cast_unsigned())),
                    )
                    .optional()?;
                match reused {
                    Some((_, at)) if now < at + AGAIN => {
                        log::warn!("a token of an assistant that was just replaced was used");
                    }
                    Some((grant, _)) => {
                        remove(store, grant)?;
                        memory.end(grant);
                        log::warn!("an old token of an assistant was used: it is revoked");
                    }
                    None => {}
                }
                return Err(Denied::Grant);
            };
            if asked.client != client {
                return Err(Denied::Grant);
            }
            if asked.resource != resource {
                return Err(Denied::Target);
            }
            if asked.wants_control && !control {
                return Err(Denied::Scope);
            }

            // The current token becomes the previous one. A retry has no previous one left,
            // and ends the pair whose answer was lost.
            let previous = (current == hash).then_some(hash);
            let (access_token, refresh_token) = (new_token(), new_token());
            let db = store.db().unchecked_transaction()?;
            db.execute(
                "DELETE FROM assistant_spent WHERE at <= ?1",
                [seconds(now.saturating_sub(REFRESH_LIFE.as_secs()))],
            )?;
            db.execute(
                "INSERT OR IGNORE INTO assistant_spent (hash, assistant, at) VALUES (?1, ?2, ?3)",
                params![current, grant, seconds(now)],
            )?;
            db.execute(
                "UPDATE assistant SET used = ?2, access_hash = ?3, access_until = ?4,
                     refresh_hash = ?5, refresh_until = ?6, previous = ?7, rotated = ?2,
                     unused = 1
                 WHERE id = ?1",
                params![
                    grant,
                    seconds(now),
                    hashed(access_token.expose_secret()),
                    seconds(now + ACCESS_LIFE.as_secs()),
                    hashed(refresh_token.expose_secret()),
                    seconds(now + REFRESH_LIFE.as_secs()),
                    previous,
                ],
            )?;
            db.commit()?;

            Ok(Tokens {
                access_token,
                refresh_token,
                access: access_of(control),
            })
        })
        .await
    }

    /// The grant `token` proves for `resource`, noted as used.
    pub(super) async fn prove(
        &self,
        token: SecretString,
        resource: String,
    ) -> Result<Option<Proven>> {
        self.job(move |store, memory| {
            let now = store.time();
            let found = store
                .db()
                .query_row(
                    "SELECT id, name, control, used, unused, mesh FROM assistant
                     WHERE access_hash = ?1 AND access_until > ?2 AND resource = ?3",
                    params![hashed(token.expose_secret()), seconds(now), resource],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, bool>(2)?,
                            row.get::<_, i64>(3)?.cast_unsigned(),
                            row.get::<_, bool>(4)?,
                            row.get::<_, String>(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((grant, name, control, used, unused, mesh)) = found else {
                return Ok(None);
            };
            if unused || now >= used + NOTE_EVERY {
                store.db().execute(
                    "UPDATE assistant SET used = ?2, unused = 0 WHERE id = ?1",
                    params![grant, seconds(now)],
                )?;
            }
            let live = memory.live.entry(grant).or_insert_with(|| Live {
                revoked: CancellationToken::new(),
                calls: Calls::new(),
            });

            Ok(Some(Proven {
                name,
                mesh,
                access: access_of(control),
                revoked: live.revoked.clone(),
                calls: live.calls.clone(),
            }))
        })
        .await?
    }

    /// Every assistant that can still come back.
    pub(super) async fn list(&self) -> Result<Vec<Listed>> {
        self.job(|store, memory| {
            let now = seconds(store.time());
            let mut over = store
                .db()
                .prepare("DELETE FROM assistant WHERE refresh_until <= ?1 RETURNING id")?;
            for grant in over.query_map([now], |row| row.get(0))? {
                memory.end(grant?);
            }
            let mut rows = store.db().prepare(
                "SELECT id, name, control, created, used FROM assistant ORDER BY id DESC",
            )?;
            let rows = rows
                .query_map([], |row| {
                    Ok(Listed {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        access: access_of(row.get(2)?),
                        created: row.get::<_, i64>(3)?.cast_unsigned(),
                        used: row.get::<_, i64>(4)?.cast_unsigned(),
                    })
                })?
                .collect::<Result<_, _>>()?;

            Ok(rows)
        })
        .await?
    }

    /// Ends grant `id` and its running calls; false when there is none.
    pub(super) async fn revoke(&self, id: i64) -> Result<bool> {
        self.job(move |store, memory| {
            let held = remove(store, id)?;
            memory.end(id);

            Ok(held)
        })
        .await?
    }

    /// The mesh each grant was given in.
    pub(super) async fn meshes(&self) -> Result<Vec<String>> {
        self.job(|store, _| {
            let mut rows = store.db().prepare("SELECT mesh FROM assistant")?;
            let meshes = rows
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;

            Ok(meshes)
        })
        .await?
    }

    /// Ends every grant, every code and every running call. The clients stay registered.
    pub(crate) async fn revoke_all(&self) -> Result<()> {
        self.job(|store, memory| {
            store.db().execute("DELETE FROM assistant", [])?;
            store.db().execute("DELETE FROM assistant_spent", [])?;
            memory.clear();

            Ok(())
        })
        .await?
    }

    /// `reset-login`: the grants, the codes, the running calls, the clients and their key.
    pub(crate) fn reset(&self, store: &Store) -> Result<()> {
        forget(store)?;
        lock(&self.memory).clear();

        Ok(())
    }
}

impl Memory {
    fn clear(&mut self) {
        self.codes.clear();
        for (_, live) in self.live.drain() {
            live.revoked.cancel();
        }
    }
}

/// The key that signs clients, `None` while there is none.
fn held_key(store: &Store) -> Result<Option<SecretSlice<u8>>> {
    let key = store
        .db()
        .query_row("SELECT key FROM assistant_key WHERE id = 1", [], |row| {
            row.get::<_, Vec<u8>>(0).map(Into::<SecretSlice<u8>>::into)
        })
        .optional()?;

    Ok(key)
}

/// The key that signs clients, made when it is missing.
fn signing_key(store: &Store) -> Result<SecretSlice<u8>> {
    if let Some(key) = held_key(store)? {
        return Ok(key);
    }
    let fresh: SecretSlice<u8> = rand::random::<[u8; 32]>().to_vec().into();
    store.db().execute(
        "INSERT INTO assistant_key (id, key) VALUES (1, ?1)",
        [fresh.expose_secret()],
    )?;

    Ok(fresh)
}

fn lock(memory: &Mutex<Memory>) -> MutexGuard<'_, Memory> {
    memory.lock().unwrap_or_else(PoisonError::into_inner)
}

fn remove(store: &Store, grant: i64) -> Result<bool> {
    let removed = store
        .db()
        .execute("DELETE FROM assistant WHERE id = ?1", [grant])?;
    store
        .db()
        .execute("DELETE FROM assistant_spent WHERE assistant = ?1", [grant])?;

    Ok(removed > 0)
}
