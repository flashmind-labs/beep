//! What the agents' logs say: how far each log and database was read, and
//! what a session spent by hour and model. `store` keeps it.

use super::{Line, billing::Accounts};
use crate::{
    logs::found::Agent,
    logs::prices::{self, Price, Tokens},
};
use beep_proto::SessionId;
use beep_proto::{
    ModelId,
    node::usage::{Billing, HistoricalSpend},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    fs, io,
    path::Path,
    time::UNIX_EPOCH,
};

/// How many message keys of a Claude Code log are kept to drop the copies
/// it writes of one message, one per content block, a few lines apart.
const RECENT_KEYS: usize = 64;
/// The model of a request whose log does not name one.
pub(crate) const UNKNOWN_MODEL: &str = "unknown";
/// One hour of one model, paid for one way.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct BucketKey {
    /// Unix seconds at the start of the hour.
    pub(crate) hour: u64,
    pub(crate) model: ModelId,
    #[serde(default)]
    pub(crate) billing: Billing,
}

/// What was spent in one bucket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Bucket {
    pub(crate) tokens: Tokens,
    pub(crate) cost_usd: f64,
    /// Tokens of requests no price covered.
    pub(crate) unpriced: u64,
}

impl Bucket {
    /// Adds a request: at `cost_usd` when its log said, else at the model's
    /// list price, else unpriced.
    pub(crate) fn add(&mut self, model: &str, tokens: &Tokens, cost_usd: Option<f64>) {
        self.tokens.add(tokens);
        let cost = cost_usd
            .filter(|cost| cost.is_finite() && *cost > 0.0)
            .or_else(|| prices::price(model).map(|price| price.cost(tokens)));
        match cost {
            Some(cost) => self.cost_usd += cost,
            None => self.unpriced = self.unpriced.saturating_add(tokens.total()),
        }
    }

    /// Costs the unpriced tokens at `price`. Only their number is known, so
    /// they are taken to be mixed as the bucket's tokens are.
    pub(crate) fn cost_unpriced(&mut self, price: &Price) {
        let share = self.unpriced as f64 / self.tokens.total().max(1) as f64;
        self.cost_usd += price.cost(&self.tokens) * share;
        self.unpriced = 0;
    }

    pub(crate) fn merge(&mut self, other: &Bucket) {
        self.tokens.add(&other.tokens);
        self.cost_usd += other.cost_usd;
        self.unpriced = self.unpriced.saturating_add(other.unpriced);
    }
}

/// What one session spent in one log or database.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Part {
    #[serde(default)]
    pub(crate) historical: Option<HistoricalSpend>,
    pub(crate) cwd: String,
    /// A list in JSON, whose map keys are strings only.
    #[serde(with = "entries")]
    pub(crate) buckets: BTreeMap<BucketKey, Bucket>,
}

impl Part {
    /// Adds what `other` spent to this.
    pub(crate) fn absorb(&mut self, other: &Part) {
        if self.cwd.is_empty() {
            self.cwd.clone_from(&other.cwd);
        }

        for (key, spent) in &other.buckets {
            self.buckets.entry(key.clone()).or_default().merge(spent);
        }

        match (&mut self.historical, &other.historical) {
            (Some(own), Some(other)) => {
                own.first = own.first.min(other.first);
                own.last = own.last.max(other.last);
                own.tokens = own.tokens.saturating_add(other.tokens);
                own.cost_usd += other.cost_usd;
            }
            (own @ None, other) => own.clone_from(other),
            (Some(_), None) => {}
        }
    }

    /// Bills the buckets whose tokens are those of `before` as they were
    /// then: a database is read again by how the agent signs in now.
    pub(crate) fn keep_billing(&mut self, before: &Part) {
        for (key, spent) in &before.buckets {
            if self.buckets.contains_key(key) {
                continue;
            }

            let now = self
                .buckets
                .iter()
                .find(|(new, bucket)| {
                    new.hour == key.hour
                        && new.model == key.model
                        && !before.buckets.contains_key(new)
                        && bucket.tokens == spent.tokens
                })
                .map(|(new, _)| new.clone());

            if let Some(bucket) = now.and_then(|now| self.buckets.remove(&now)) {
                self.buckets.insert(key.clone(), bucket);
            }
        }
    }
}

/// A file's size and modification time, which tell it changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub(crate) len: u64,
    pub(crate) modified_ns: u128,
}

impl Stamp {
    pub(crate) fn of(path: &Path) -> io::Result<Self> {
        let meta = fs::metadata(path)?;
        let modified_ns = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        Ok(Self {
            len: meta.len(),
            modified_ns,
        })
    }
}

/// How far one JSONL log was read and what it said.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LogFile {
    pub(crate) agent: Option<Agent>,
    pub(crate) stamp: Stamp,
    /// Read up to here: the end of the last whole line.
    pub(crate) read: u64,
    /// The session and folder its header named, for logs whose lines do not.
    pub(crate) session: Option<SessionId>,
    pub(crate) cwd: Option<String>,
    /// The model the next requests run on, for Codex.
    pub(crate) model: Option<String>,
    /// The provider its header named, for Codex.
    pub(crate) provider: Option<String>,
    /// Codex's running total, to drop a count it repeats.
    pub(crate) total: Option<u64>,
    /// The latest message keys, to drop Claude Code's copies.
    pub(crate) recent: VecDeque<u64>,
    /// What was read since it was last saved. Only the old ledger has it
    /// saved.
    #[serde(skip_serializing)]
    pub(crate) parts: BTreeMap<SessionId, Part>,
    /// When it was forked from another session, in Unix seconds, for pi.
    pub(crate) forked_at: Option<u64>,
    /// Whether it came from another machine, which counted what it held then.
    pub(crate) arrived: bool,
}

impl LogFile {
    pub(crate) fn new(agent: Agent) -> Self {
        Self {
            agent: Some(agent),
            ..Self::default()
        }
    }

    /// Takes one line in, telling how its request was paid for by
    /// `accounts`; the session it added to, if any.
    pub(crate) fn take(&mut self, line: Line, accounts: &mut Accounts) -> Option<SessionId> {
        match line {
            Line::Session {
                id,
                cwd,
                provider,
                forked_at,
            } => {
                // A forked subagent's log repeats its parent's header after
                // its own.
                if self.agent == Some(Agent::Codex) && self.session.is_some() {
                    return None;
                }

                self.forked_at = forked_at;
                self.session = Some(id);
                if !cwd.is_empty() {
                    self.cwd = Some(cwd);
                }
                if provider.is_some() {
                    self.provider = provider;
                }
                None
            }
            Line::Model(model) => {
                self.model = Some(model);
                None
            }
            Line::Request(request) => {
                // Copied from the session it was forked from, which has it.
                if self.forked_at.is_some_and(|forked| request.at < forked) {
                    return None;
                }

                if let Some(key) = request.key {
                    if self.recent.contains(&key) {
                        return None;
                    }

                    self.recent.push_back(key);

                    while self.recent.len() > RECENT_KEYS {
                        self.recent.pop_front();
                    }
                }

                if let Some(total) = request.total {
                    if self.total == Some(total) {
                        return None;
                    }

                    self.total = Some(total);
                }

                let session = request.session.or_else(|| self.session.clone())?;
                let model = request
                    .model
                    .or_else(|| self.model.clone())
                    .unwrap_or_else(|| UNKNOWN_MODEL.to_owned());
                let cwd = request.cwd.or_else(|| self.cwd.clone());
                let provider = request.provider.or_else(|| self.provider.clone());
                let billing = self.agent.map_or(Billing::Unknown, |agent| {
                    accounts.resolve(agent, request.billing, provider.as_deref(), cwd.as_deref())
                });
                let part = self.parts.entry(session.clone()).or_default();
                if part.cwd.is_empty() {
                    part.cwd = cwd.unwrap_or_default();
                }

                let hour = request.at - request.at % 3600;
                part.buckets
                    .entry(BucketKey {
                        hour,
                        model: ModelId::new(model.as_str()),
                        billing,
                    })
                    .or_default()
                    .add(&model, &request.tokens, request.cost_usd);
                Some(session)
            }
        }
    }
}

/// How one database stood when it was last read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Database {
    pub(crate) agent: Option<Agent>,
    pub(crate) stamp: Stamp,
    pub(crate) billed_stamp: Option<Stamp>,
    /// For a flsh session file that moved here: what it had spent on the
    /// machine it came from.
    pub(crate) counted: Option<Counted>,
    /// For an Antigravity conversation that moved here: how many of its
    /// model requests were counted on the machine it came from.
    pub(crate) skipped: u64,
    /// What it spent here before it left and came back, which the requests
    /// after `skipped` are added to.
    pub(crate) earlier: BTreeMap<SessionId, Part>,
}

/// What a flsh session spent until it moved here, counted on the machine
/// it ran on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Counted {
    pub(crate) input: u64,
    pub(crate) cached: u64,
    pub(crate) output: u64,
    pub(crate) cost: f64,
}

impl Counted {
    /// What `self` has beyond `before`, and what is left of `before` after it.
    pub(crate) fn beyond(self, before: Self) -> (Self, Self) {
        let sub = |a: Self, b: Self| Self {
            input: a.input.saturating_sub(b.input),
            cached: a.cached.saturating_sub(b.cached),
            output: a.output.saturating_sub(b.output),
            cost: (a.cost - b.cost).max(0.0),
        };
        (sub(self, before), sub(before, self))
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.input += other.input;
        self.cached += other.cached;
        self.output += other.output;
        self.cost += other.cost;
    }
}

/// A map as a list of its entries, for keys JSON cannot take.
mod entries {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub(crate) fn serialize<S, K, V>(map: &BTreeMap<K, V>, to: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        K: Serialize,
        V: Serialize,
    {
        to.collect_seq(map.iter())
    }

    pub(crate) fn deserialize<'de, D, K, V>(from: D) -> Result<BTreeMap<K, V>, D::Error>
    where
        D: Deserializer<'de>,
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
    {
        Vec::<(K, V)>::deserialize(from).map(|entries| entries.into_iter().collect())
    }
}
