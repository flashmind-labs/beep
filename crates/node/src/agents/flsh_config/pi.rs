//! The user's OpenRouter routing, written into pi's `models.json` before pi
//! starts (`apply`): the routing for all OpenRouter models in
//! `providers.openrouter.compat.openRouterRouting`, and a model's own
//! quantizations in `providers.openrouter.modelOverrides."<model>"`, which pi
//! lays over the first key by key. Compaction stays flsh's: pi sizes its own
//! by the tokens it keeps free, not by a threshold.

use super::{AgentKind, RoutingKey, WRITING, read_capped, read_owned, write_atomic};
use crate::{
    lock,
    process::{
        command,
        spawn_env::{self, Scope},
    },
};
use anyhow::{Context, Result, bail};
use beep_proto::{FlshQuantization, FlshSettings};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeSet, ffi::OsString, fs, path::Path, process::Stdio, time::Duration};
use strum::VariantArray;
use tokio::io::AsyncReadExt;

/// pi's models file in its agent folder.
const MODELS: &str = "models.json";
/// What Beep set in it last time, next to it.
const OWNED: &str = "beep-owned.json";
/// The provider pi routes OpenRouter models through.
const OPENROUTER: [&str; 2] = ["providers", "openrouter"];
/// Where pi reads routing in a provider or a model override.
const ROUTING: [&str; 2] = ["compat", "openRouterRouting"];
/// Environment variable that overrides the standalone `pi` executable.
const PI_COMMAND: &str = "PI_ACP_PI_COMMAND";
/// How long `pi --list-models openrouter` has to answer when expanding wildcards.
const LIST_TIMEOUT: Duration = Duration::from_secs(15);
/// Maximum output read from `pi --list-models openrouter`.
const MAX_LIST_OUTPUT: u64 = 1024 * 1024;

/// What Beep set in pi's models file, as `beep-owned.json` keeps it.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Owned {
    routing: BTreeSet<RoutingKey>,
    /// The `modelOverrides` keys whose quantizations Beep set.
    quantizations: BTreeSet<String>,
    /// The `modelOverrides` keys whose `only` provider whitelist Beep set.
    only: BTreeSet<String>,
}

/// Whether `settings` has any OpenRouter vendor wildcard (`openrouter:vendor/*`)
/// that must be expanded into concrete `modelOverrides` keys for pi.
pub(in crate::agents) fn has_vendor_wildcards(settings: &FlshSettings) -> bool {
    settings.models.iter().any(|rule| {
        (rule.quantizations.is_some() || rule.only.as_deref().is_some_and(|only| !only.is_empty()))
            && rule.openrouter_vendor_wildcard().is_some()
    })
}

/// Lists pi's OpenRouter model ids via `pi --list-models openrouter`.
/// Returns `None` if listing fails or times out so callers can keep prior
/// wildcard overrides intact instead of dropping them.
pub(in crate::agents) async fn list_openrouter_models(kind: &AgentKind) -> Option<Vec<String>> {
    match tokio::time::timeout(LIST_TIMEOUT, run_list_models(kind)).await {
        Ok(Ok(models)) => Some(models),
        Ok(Err(error)) => {
            log::warn!("pi did not list OpenRouter models for wildcard routing: {error:#}");
            None
        }
        Err(_) => {
            log::warn!("pi did not list OpenRouter models in time for wildcard routing");
            None
        }
    }
}

async fn run_list_models(kind: &AgentKind) -> Result<Vec<String>> {
    let launcher = if cfg!(windows) { "pi.cmd" } else { "pi" };
    let program = kind
        .env
        .get(PI_COMMAND)
        .filter(|value| !value.is_empty())
        .map(OsString::from)
        .or_else(|| std::env::var_os(PI_COMMAND).filter(|value| !value.is_empty()))
        .or_else(|| {
            crate::machine::env::locate::find(launcher, dirs::home_dir().as_deref())
                .map(OsString::from)
        })
        .unwrap_or_else(|| OsString::from(launcher));

    let mut process = command(&program);
    spawn_env::apply(&mut process, Scope::for_agent("pi", None));
    process
        .args(["--list-models", "openrouter"])
        .envs(&kind.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let mut child = process.spawn().with_context(|| {
        format!(
            "starting {} --list-models openrouter",
            program.to_string_lossy()
        )
    })?;
    let stdout = child.stdout.take().context("pi has no stdout")?;
    let mut output = Vec::new();
    stdout
        .take(MAX_LIST_OUTPUT)
        .read_to_end(&mut output)
        .await
        .context("reading pi's OpenRouter models")?;
    let status = child.wait().await.context("waiting for pi")?;
    anyhow::ensure!(
        status.success(),
        "pi --list-models openrouter exited with {status}"
    );

    Ok(parse_openrouter_models(&String::from_utf8_lossy(&output)))
}

/// Parses OpenRouter model ids from `pi --list-models openrouter` output.
fn parse_openrouter_models(output: &str) -> Vec<String> {
    let mut models = Vec::new();
    let mut seen = BTreeSet::new();

    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(provider) = parts.next() else {
            continue;
        };
        let Some(model) = parts.next() else {
            continue;
        };
        if provider == "openrouter" && !model.is_empty() && seen.insert(model.to_owned()) {
            models.push(model.to_owned());
        }
    }

    models
}

/// Writes the routing in `settings` into the `models.json` in pi's agent
/// folder `dir`, making it when there is none. Blocking. A file with
/// comments, which pi allows, is not plain JSON and is left alone with an
/// error.
pub(in crate::agents) fn apply(
    dir: &Path,
    settings: &FlshSettings,
    openrouter_models: Option<&[String]>,
) -> Result<()> {
    let _writing = lock(&WRITING);
    let path = dir.join(CONFIG_MODELS);
    let text = read_capped(&path)?;
    let mut doc: Value = match text.trim() {
        "" => Value::Object(Map::new()),
        text => serde_json::from_str(text).with_context(|| {
            format!(
                "{} is not plain JSON (comments?), so Beep cannot write its routing",
                path.display()
            )
        })?,
    };
    let read = doc.clone();
    let owned_path = dir.join(OWNED);
    let before = read_owned(&owned_path);
    let owned = edit(&mut doc, settings, &before, openrouter_models)?;

    if doc != read {
        let mut edited = serde_json::to_string_pretty(&doc)?;
        edited.push('\n');
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        write_atomic(&path, edited.as_bytes())?;
        log::info!("pi routing written; path={}", path.display());
    }

    if owned != before {
        write_atomic(&owned_path, &serde_json::to_vec(&owned)?)?;
    }

    Ok(())
}

const CONFIG_MODELS: &str = MODELS;

/// `doc` with the routing in `settings` set, and Beep's keys from `before`
/// that `settings` no longer sets removed. Gives the keys Beep owns now.
fn edit(
    doc: &mut Value,
    settings: &FlshSettings,
    before: &Owned,
    openrouter_models: Option<&[String]>,
) -> Result<Owned> {
    let mut owned = Owned::default();
    let provider = [OPENROUTER.as_slice(), &ROUTING].concat();

    let quantizations =
        (!settings.quantizations.is_empty()).then(|| names(&settings.quantizations));
    let routing = [
        (RoutingKey::Zdr, settings.zdr.map(Value::Bool)),
        (RoutingKey::Quantizations, quantizations),
        (
            RoutingKey::Sort,
            settings.sort.map(|sort| Value::from(<&str>::from(sort))),
        ),
        (
            RoutingKey::AllowFallbacks,
            settings.allow_fallbacks.map(Value::Bool),
        ),
    ];

    for (key, item) in routing {
        match item {
            Some(item) => {
                object(doc, &provider)?.insert(key.as_ref().to_owned(), item);
                owned.routing.insert(key);
            }
            None if before.routing.contains(&key) => remove(doc, &provider, key.as_ref()),
            None => {}
        }
    }

    let wildcards: Vec<(&str, &[FlshQuantization])> = settings
        .models
        .iter()
        .filter_map(|rule| {
            let vendor = rule.openrouter_vendor_wildcard()?;
            let quantizations = rule.quantizations.as_deref()?;
            Some((vendor, quantizations))
        })
        .collect();

    if !wildcards.is_empty() {
        match openrouter_models {
            Some(models) => {
                for model in models {
                    let Some(vendor) = openrouter_vendor(model) else {
                        continue;
                    };
                    let Some((_, quantizations)) = wildcards
                        .iter()
                        .find(|(rule_vendor, _)| rule_vendor.eq_ignore_ascii_case(vendor))
                    else {
                        continue;
                    };
                    write_model_quantizations(doc, &mut owned, model, quantizations)?;
                }
            }
            None => {
                // Keep previously expanded wildcard overrides when listing pi's
                // models fails transiently.
                for model in &before.quantizations {
                    let Some(vendor) = openrouter_vendor(model) else {
                        continue;
                    };
                    if wildcards
                        .iter()
                        .any(|(rule_vendor, _)| rule_vendor.eq_ignore_ascii_case(vendor))
                    {
                        owned.quantizations.insert(model.clone());
                    }
                }
            }
        }
    }

    // Exact model rules run after wildcards so they always take precedence.
    for rule in &settings.models {
        if rule.openrouter_vendor_wildcard().is_some() {
            continue;
        }
        let Some(quantizations) = &rule.quantizations else {
            continue;
        };
        write_model_quantizations(doc, &mut owned, rule.model.capability_name(), quantizations)?;
    }

    for model in before.quantizations.difference(&owned.quantizations) {
        remove(doc, &overridden(model), "quantizations");
    }

    let only_wildcards: Vec<(&str, &[String])> = settings
        .models
        .iter()
        .filter_map(|rule| {
            let vendor = rule.openrouter_vendor_wildcard()?;
            let only = rule.only.as_deref().filter(|only| !only.is_empty())?;
            Some((vendor, only))
        })
        .collect();

    if !only_wildcards.is_empty() {
        match openrouter_models {
            Some(models) => {
                for model in models {
                    let Some(vendor) = openrouter_vendor(model) else {
                        continue;
                    };
                    let Some((_, only)) = only_wildcards
                        .iter()
                        .find(|(rule_vendor, _)| rule_vendor.eq_ignore_ascii_case(vendor))
                    else {
                        continue;
                    };
                    write_model_only(doc, &mut owned, model, only)?;
                }
            }
            None => {
                for model in &before.only {
                    let Some(vendor) = openrouter_vendor(model) else {
                        continue;
                    };
                    if only_wildcards
                        .iter()
                        .any(|(rule_vendor, _)| rule_vendor.eq_ignore_ascii_case(vendor))
                    {
                        owned.only.insert(model.clone());
                    }
                }
            }
        }
    }

    for rule in &settings.models {
        if rule.openrouter_vendor_wildcard().is_some() {
            continue;
        }
        let Some(only) = rule.only.as_deref().filter(|only| !only.is_empty()) else {
            continue;
        };
        write_model_only(doc, &mut owned, rule.model.capability_name(), only)?;
    }

    for model in before.only.difference(&owned.only) {
        remove(doc, &overridden(model), "only");
    }

    Ok(owned)
}

fn write_model_only(
    doc: &mut Value,
    owned: &mut Owned,
    model: &str,
    only: &[String],
) -> Result<()> {
    let list = Value::Array(only.iter().cloned().map(Value::String).collect());
    object(doc, &overridden(model))?.insert("only".to_owned(), list);
    owned.only.insert(model.to_owned());
    Ok(())
}

fn write_model_quantizations(
    doc: &mut Value,
    owned: &mut Owned,
    model: &str,
    quantizations: &[FlshQuantization],
) -> Result<()> {
    // pi passes the list to OpenRouter as it is, so any precision is
    // every one OpenRouter names.
    let allowed = match quantizations {
        [] => FlshQuantization::VARIANTS,
        some => some,
    };
    object(doc, &overridden(model))?.insert("quantizations".to_owned(), names(allowed));
    owned.quantizations.insert(model.to_owned());
    Ok(())
}

/// The vendor prefix of an OpenRouter model id, ignoring a leading `~` alias
/// prefix (such as `~openai/gpt-astra-latest`).
fn openrouter_vendor(model: &str) -> Option<&str> {
    let (vendor, _) = model.trim_start_matches('~').split_once('/')?;
    (!vendor.is_empty()).then_some(vendor)
}

/// The path of `model`'s own routing.
fn overridden(model: &str) -> Vec<&str> {
    [OPENROUTER.as_slice(), &["modelOverrides", model], &ROUTING].concat()
}

/// Quantizations as OpenRouter spells them.
fn names(quantizations: &[FlshQuantization]) -> Value {
    quantizations
        .iter()
        .map(|q| Value::from(<&str>::from(*q)))
        .collect()
}

/// The object at `path` in `doc`, made when missing.
fn object<'a>(doc: &'a mut Value, path: &[&str]) -> Result<&'a mut Map<String, Value>> {
    let mut at = doc;

    for key in path {
        let Value::Object(map) = at else {
            bail!("`{key}` in pi's models.json is not inside an object");
        };
        at = map.entry(*key).or_insert_with(|| Value::Object(Map::new()));
    }

    match at {
        Value::Object(map) => Ok(map),
        _ => bail!("`{}` in pi's models.json is not an object", path.join(".")),
    }
}

/// Removes `key` from the object at `path`, then each object on the way
/// that it leaves empty: pi refuses a provider with nothing in it.
fn remove(doc: &mut Value, path: &[&str], key: &str) {
    let Some(Value::Object(map)) = path.iter().try_fold(&mut *doc, |at, key| at.get_mut(*key))
    else {
        return;
    };
    map.remove(key);

    for depth in (1..=path.len()).rev() {
        let (last, parent) = (path[depth - 1], &path[..depth - 1]);
        let Some(Value::Object(map)) = parent
            .iter()
            .try_fold(&mut *doc, |at, key| at.get_mut(*key))
        else {
            return;
        };
        let empty = map
            .get(last)
            .is_some_and(|v| v.as_object().is_some_and(Map::is_empty));

        if !empty {
            return;
        }

        map.remove(last);
    }
}

#[cfg(test)]
#[path = "../../tests/agents_pi_config.rs"]
mod tests;
