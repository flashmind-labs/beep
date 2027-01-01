//! Grok's log, `updates.jsonl`: each `turn_completed` update carries what the
//! turn spent by model, its subagents' calls counted in, and what it cost in
//! ticks when xAI priced it.

use super::{Line, Request};
use crate::logs::found::grok;
use crate::logs::prices::Tokens;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io, path::Path};

const TICKS_PER_USD: f64 = 1e10;

#[derive(Deserialize)]
struct Entry {
    timestamp: u64,
    params: Params,
}

#[derive(Deserialize)]
struct Params {
    update: Update,
}

#[derive(Deserialize)]
struct Update {
    prompt_id: String,
    usage: Usage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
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

/// The header of the log at `updates`; `None` for a subagent's, which its
/// parent's turns already count. An error when its summary cannot be read,
/// as while Grok writes it, so the log is read again later.
pub(crate) fn header(updates: &Path) -> io::Result<Option<Line>> {
    let summary = grok::summary(updates)
        .ok_or_else(|| io::Error::other("the session's summary is not readable"))?;

    if summary.is_subagent() {
        return Ok(None);
    }

    Ok(Some(Line::Session {
        forked_at: summary.forked_at(),
        id: summary.info.id,
        cwd: summary.info.cwd,
        provider: None,
    }))
}

/// The requests one line of the log records, one for each model of a turn.
pub(crate) fn lines(text: &str) -> Vec<Line> {
    if !text.contains("\"turn_completed\"") {
        return Vec::new();
    }

    let Ok(entry) = serde_json::from_str::<Entry>(text) else {
        return Vec::new();
    };
    let Entry { timestamp, params } = entry;
    let prompt = params.update.prompt_id;

    params
        .update
        .usage
        .model_usage
        .into_iter()
        .map(|(model, usage)| {
            let digest = Sha256::digest(format!("{prompt}/{model}"));
            let mut key = [0; 8];
            key.copy_from_slice(&digest[..8]);
            Line::Request(Request {
                at: timestamp,
                key: Some(u64::from_le_bytes(key)),
                tokens: Tokens {
                    input: usage
                        .input_tokens
                        .saturating_sub(usage.cached_read_tokens)
                        .saturating_sub(usage.cache_creation_tokens),
                    output: usage.output_tokens,
                    cache_read: usage.cached_read_tokens,
                    cache_write: usage.cache_creation_tokens,
                    cache_write_long: 0,
                },
                cost_usd: usage
                    .cost_usd_ticks
                    .map(|ticks| ticks as f64 / TICKS_PER_USD),
                model: Some(model),
                ..Request::default()
            })
        })
        .collect()
}

/// What session `id` of the sessions folder `sessions` spent, as its
/// `usage.json` totals it; `None` when xAI priced none of it. Blocking.
pub(crate) fn session_cost(sessions: &Path, id: &str) -> Option<f64> {
    #[derive(Deserialize)]
    struct File {
        session: ModelUsage,
    }

    let usage = fs::read_dir(sessions)
        .ok()?
        .flatten()
        .map(|group| group.path().join(id).join("usage.json"))
        .find(|path| path.is_file())?;
    let file: File = serde_json::from_slice(&fs::read(usage).ok()?).ok()?;
    let ticks = file.session.cost_usd_ticks?;
    Some(ticks as f64 / TICKS_PER_USD)
}
