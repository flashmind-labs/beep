//! What the ElevenLabs account has left, and how long this device dictated
//! through it, for the usage pill.

use crate::App;
use crate::beep::epoch_ms;
use crate::error::{DesktopError, Result};
use crate::fleet::projects::desk;
use crate::fleet::view_signal::{Change, ring};
use crate::store::lock;
use beep_fleet::MeshState;
use beep_mesh::Key;
use beep_proto::{ApiKey, node::events::Topic, watched};
use chrono::{Datelike as _, Local, NaiveDate};
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tokio::{runtime::Handle, sync::broadcast::error::RecvError};
use url::Url;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
pub const ELEVENLABS_BASE: &str = "https://api.elevenlabs.io/";

/// Owns the last balance read, the key it was read with and the dictation
/// counters. Every change rings the `usage` topic.
pub struct VoiceUsage {
    state: Mutex<State>,
    #[cfg_attr(mobile, allow(dead_code))]
    file: PathBuf,
    base: Url,
    /// Where a read starts when a dictation ends outside a runtime.
    #[cfg_attr(mobile, allow(dead_code))]
    runtime: Handle,
}

struct State {
    balance: Balance,
    /// The key saved now, which the next read uses.
    wanted: Option<SecretString>,
    /// The key the balance was read with.
    key: Option<SecretString>,
    dictated: Dictated,
}

#[derive(Debug, Clone, PartialEq)]
enum Balance {
    Unknown,
    /// The key lacks the `user_read` permission.
    NotPermitted,
    Known(Characters),
}

#[derive(Debug, Clone, PartialEq)]
struct Characters {
    used: u64,
    limit: u64,
    resets_at: Option<SystemTime>,
    tier: Option<String>,
    as_of: SystemTime,
}

/// Dictation time on this device, in local days and months.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Dictated {
    /// Days since the Common Era of the day `today_ms` counts.
    day: i32,
    today_ms: u64,
    month: (i32, u32),
    month_ms: u64,
}

#[derive(Deserialize)]
struct Subscription {
    tier: Option<String>,
    character_count: u64,
    character_limit: u64,
    next_character_count_reset_unix: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct VoiceRow {
    provider: &'static str,
    tier: Option<String>,
    characters: Option<CharactersRow>,
    dictated_today_ms: u64,
    dictated_month_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct CharactersRow {
    used: u64,
    limit: u64,
    resets_at: Option<u64>,
    as_of: u64,
}

impl Dictated {
    /// The counters as of `today`: a new day or month starts from zero.
    fn rolled(&self, today: NaiveDate) -> Self {
        let day = today.num_days_from_ce();
        let month = (today.year(), today.month());
        // A clock set back keeps the counts it has.
        let (day, today_ms) = if day > self.day {
            (day, 0)
        } else {
            (self.day, self.today_ms)
        };
        let (month, month_ms) = if month > self.month {
            (month, 0)
        } else {
            (self.month, self.month_ms)
        };

        Self {
            day,
            today_ms,
            month,
            month_ms,
        }
    }

    #[cfg(desktop)]
    fn add(&mut self, today: NaiveDate, ms: u64) {
        let mut rolled = self.rolled(today);
        rolled.today_ms = rolled.today_ms.saturating_add(ms);
        rolled.month_ms = rolled.month_ms.saturating_add(ms);
        *self = rolled;
    }
}

impl VoiceUsage {
    pub fn load(file: PathBuf, runtime: Handle) -> Self {
        let dictated = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();

        Self::with(
            file,
            dictated,
            Url::parse(ELEVENLABS_BASE).expect("static URL is valid"),
            runtime,
        )
    }

    fn with(file: PathBuf, dictated: Dictated, base: Url, runtime: Handle) -> Self {
        Self {
            state: Mutex::new(State {
                balance: Balance::Unknown,
                wanted: None,
                key: None,
                dictated,
            }),
            file,
            base,
            runtime,
        }
    }

    /// Adds `audio` sent to ElevenLabs, saves it and reads the balance again.
    #[cfg(desktop)]
    pub fn dictated(self: &Arc<Self>, app: &App, audio: Duration) {
        let ms = u64::try_from(audio.as_millis()).unwrap_or(u64::MAX);
        let key = {
            let mut state = lock(&self.state);
            state.dictated.add(Local::now().date_naive(), ms);
            // Saved under the lock, so two saves cannot land out of order.
            self.save(&state.dictated);
            state.wanted.clone()
        };

        ring(app, usage());

        if let Some(key) = key {
            let (this, app) = (self.clone(), app.clone());
            self.runtime
                .spawn(async move { this.read(&app, key).await });
        }
    }

    /// Writes the counters to a temporary file and renames it into place.
    #[cfg(desktop)]
    fn save(&self, dictated: &Dictated) {
        let temp = self.file.with_extension("json.tmp");
        let written = serde_json::to_vec(dictated)
            .map_err(std::io::Error::other)
            .and_then(|bytes| fs::write(&temp, bytes))
            .and_then(|()| fs::rename(&temp, &self.file));

        if let Err(e) = written {
            log::warn!("saving dictation time: {e}");
        }
    }

    /// The card, `None` while there is nothing to show.
    pub fn row(&self) -> Option<VoiceRow> {
        let state = lock(&self.state);
        let dictated = state.dictated.rolled(Local::now().date_naive());
        let characters = match &state.balance {
            Balance::Known(c) => Some(c),
            Balance::Unknown | Balance::NotPermitted => None,
        };

        if characters.is_none() && dictated.month_ms == 0 && dictated.today_ms == 0 {
            return None;
        }

        Some(VoiceRow {
            provider: "elevenlabs",
            tier: characters.and_then(|c| c.tier.clone()),
            characters: characters.map(|c| CharactersRow {
                used: c.used,
                limit: c.limit,
                resets_at: c.resets_at.map(epoch_ms),
                as_of: epoch_ms(c.as_of),
            }),
            dictated_today_ms: dictated.today_ms,
            dictated_month_ms: dictated.month_ms,
        })
    }

    /// Reads the balance with `key` and keeps it with the key, unless the saved key
    /// changed meanwhile or the read failed. A failed read leaves the key unread, so
    /// the next sync tries again.
    async fn read(&self, app: &App, key: SecretString) {
        let Some(balance) = fetch(&self.base, &key).await else {
            return;
        };

        {
            let mut state = lock(&self.state);

            if !holds(&state.wanted, &key) {
                return;
            }

            state.balance = balance;
            state.key = Some(key);
        }

        ring(app, usage());
    }

    /// Follows the saved key: starts a read for a new or unread key, clears the
    /// balance of a removed one.
    async fn sync_key(self: &Arc<Self>, app: &App) {
        let session = app.state::<Arc<beep_fleet::Session>>().inner().clone();
        let Ok(desk) = desk(&session).await else {
            return;
        };
        let saved = desk.api_key_secret(ApiKey::ElevenLabs);

        let read = {
            let mut state = lock(&self.state);
            state.wanted = saved.clone();

            match saved {
                Some(key) if holds(&state.key, &key) => None,
                Some(key) => Some(key),
                None => {
                    let cleared = state.key.take().is_some();
                    state.balance = Balance::Unknown;

                    if cleared {
                        ring(app, usage());
                    }

                    None
                }
            }
        };

        if let Some(key) = read {
            let (this, app) = (self.clone(), app.clone());
            tokio::spawn(async move { this.read(&app, key).await });
        }
    }
}

fn holds(held: &Option<SecretString>, key: &SecretString) -> bool {
    held.as_ref()
        .is_some_and(|held| held.expose_secret() == key.expose_secret())
}

/// Reads the balance when the app starts and whenever the saved key changes.
pub async fn follow(app: App) {
    let fleet = app.state::<Arc<crate::fleet::Fleet>>().inner().clone();
    let usage = app.state::<Arc<VoiceUsage>>().inner().clone();
    let mut opened = fleet.reach().opened();

    loop {
        let current = watched::read_and_update(&mut opened, Clone::clone);
        let MeshState::Open(mesh) = current else {
            if opened.changed().await.is_err() {
                return;
            }
            continue;
        };
        let mut changes = mesh.changes();
        usage.sync_key(&app).await;

        loop {
            tokio::select! {
                changed = opened.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    break;
                }
                key = changes.recv() => match key {
                    Ok(Key::Credential(_)) | Err(RecvError::Lagged(_)) => usage.sync_key(&app).await,
                    Ok(_) => {}
                    Err(RecvError::Closed) => {
                        if opened.changed().await.is_err() {
                            return;
                        }
                        break;
                    }
                },
            }
        }
    }
}

/// `None` leaves the held balance as it is: the read failed.
async fn fetch(base: &Url, key: &SecretString) -> Option<Balance> {
    let read = async {
        let url = base.join("v1/user/subscription").ok()?;
        let client = http_client().ok()?;
        let reply = client
            .get(url)
            .header("xi-api-key", key.expose_secret())
            .send()
            .await
            .map_err(|e| log::debug!("reading ElevenLabs balance: {e}"))
            .ok()?;
        let status = reply.status();

        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            log::debug!("ElevenLabs key cannot read the subscription: {status}");
            return Some(Balance::NotPermitted);
        }

        if !status.is_success() {
            log::debug!("reading ElevenLabs balance: {status}");
            return None;
        }

        let plan: Subscription = reply
            .json()
            .await
            .map_err(|e| log::debug!("reading ElevenLabs balance: {e}"))
            .ok()?;

        Some(Balance::Known(Characters {
            used: plan.character_count,
            limit: plan.character_limit,
            resets_at: plan
                .next_character_count_reset_unix
                .and_then(|secs| u64::try_from(secs).ok())
                .map(|secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            tier: plan.tier,
            as_of: SystemTime::now(),
        }))
    };

    read.await
}

pub fn http_client() -> Result<reqwest::Client> {
    beep_proto::https::client()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .map_err(|e| DesktopError::Other(e.into()))
}

fn usage() -> Change {
    Change::Topic(Topic::new("usage"))
}

#[cfg(test)]
#[path = "tests/voice_usage.rs"]
mod tests;
