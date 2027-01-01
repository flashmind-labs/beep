//! What Grok sessions spent, from each one's `usage.json`: every turn by
//! model, with what xAI priced it at in ticks, read whole again whenever it
//! changes. It counts the subagents a session started, background ones too,
//! which the turns of `updates.jsonl` leave out.

use super::{
    billing::Accounts,
    ledger::{BucketKey, Part},
};
use crate::logs::found::{Agent, grok, unix_seconds};
use crate::logs::prices::Tokens;
use beep_proto::{ModelId, SessionId, node::usage::Billing};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, io, path::Path};

pub(crate) const FILE: &str = "usage.json";
const TICKS_PER_USD: f64 = 1e10;

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    session: ModelUsage,
    #[serde(default)]
    turns: Vec<Turn>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    ended_at: String,
    #[serde(default)]
    model_usage: BTreeMap<String, ModelUsage>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ModelUsage {
    /// The whole prompt, what was read from cache and written to it included.
    input_tokens: u64,
    output_tokens: u64,
    cached_read_tokens: u64,
    cache_creation_tokens: u64,
    cost_usd_ticks: Option<i64>,
}

fn dollars(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_USD
}

fn read(usage: &Path) -> io::Result<File> {
    Ok(serde_json::from_slice(&fs::read(usage)?)?)
}

/// What the session whose `usage.json` is `usage` spent. Nothing for a
/// subagent, which the session that started it counts. An error when its
/// files cannot be read whole, as while Grok writes them.
pub(crate) fn session(
    usage: &Path,
    accounts: &mut Accounts,
) -> io::Result<BTreeMap<SessionId, Part>> {
    let summary = grok::summary(usage)
        .ok_or_else(|| io::Error::other("the session's summary is not readable"))?;

    if summary.is_subagent() {
        return Ok(BTreeMap::new());
    }

    // A fork starts with its parent's turns.
    let forked_at = summary.forked_at().unwrap_or(0);
    let cwd = summary.info.cwd;
    let billing = accounts.resolve(Agent::Grok, Billing::Unknown, None, Some(&cwd));
    let mut part = Part {
        cwd,
        ..Part::default()
    };

    for turn in read(usage)?.turns {
        let Some(at) = unix_seconds(&turn.ended_at).filter(|at| *at >= forked_at) else {
            continue;
        };

        for (model, spent) in turn.model_usage {
            let tokens = Tokens {
                input: spent
                    .input_tokens
                    .saturating_sub(spent.cached_read_tokens)
                    .saturating_sub(spent.cache_creation_tokens),
                output: spent.output_tokens,
                cache_read: spent.cached_read_tokens,
                cache_write: spent.cache_creation_tokens,
                cache_write_long: 0,
            };

            part.buckets
                .entry(BucketKey {
                    hour: at - at % 3600,
                    model: ModelId::new(model.as_str()),
                    billing,
                })
                .or_default()
                .add(&model, &tokens, spent.cost_usd_ticks.map(dollars));
        }
    }

    if part.buckets.is_empty() {
        return Ok(BTreeMap::new());
    }

    Ok(BTreeMap::from([(summary.info.id, part)]))
}

/// What session `id` of the sessions folder `sessions` spent so far; `None`
/// when xAI priced none of it. Blocking.
pub(crate) fn session_cost(sessions: &Path, id: &str) -> Option<f64> {
    let usage = fs::read_dir(sessions)
        .ok()?
        .flatten()
        .map(|group| group.path().join(id).join(FILE))
        // A copy left in another folder by a move is older.
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .max()?
        .1;
    read(&usage).ok()?.session.cost_usd_ticks.map(dollars)
}
