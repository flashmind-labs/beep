//! The user's OpenRouter routing, written into omp's `models.yml` (or
//! `models.yaml` when already present) and `.env` before omp starts (`apply`):
//! provider-wide routing (`zdr`, `quantizations`, `sort`, `allow_fallbacks`) in
//! `providers.openrouter.compat.extraBody.provider`, and per-model or
//! vendor-wildcard (`vendor/*`) overrides (`quantizations`, `only`) in
//! `providers.openrouter.modelOverrides."<model>".compat.extraBody.provider`.
//! omp's `mergeCompat` merges `compat.extraBody.provider` recursively and
//! natively evaluates `*` wildcards ahead of exact keys. Because omp defaults
//! OpenRouter to `/responses` (which ignores `compat.extraBody`), Beep also
//! sets `PI_OPENROUTER_RESPONSES=0` in omp's agent `.env` while any
//! `extraBody.provider` routing is active unless the user set it themselves.

use super::{RoutingKey, WRITING, read_capped, read_owned, routing};
use crate::{fs::note, lock};
use anyhow::{Context, Result, bail};
use beep_proto::{FlshModelRule, FlshQuantization, FlshSettings};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};
use strum::VariantArray;

const MODELS_YML: &str = "models.yml";
const MODELS_YAML: &str = "models.yaml";
const DOTENV: &str = ".env";
const OWNED: &str = "beep-owned.json";
const OPENROUTER: [&str; 2] = ["providers", "openrouter"];
const EXTRA_PROVIDER: [&str; 3] = ["compat", "extraBody", "provider"];
const OPENROUTER_RESPONSES: &str = "PI_OPENROUTER_RESPONSES";
const OMP_OPENROUTER_RESPONSES: &str = "OMP_OPENROUTER_RESPONSES";
const OPENROUTER_RESPONSES_LINE: &str = "PI_OPENROUTER_RESPONSES=0";

/// Keys Beep wrote into omp's `models.yml` and `.env`, tracked in
/// `beep-owned.json` so user-authored entries remain untouched.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Owned {
    routing: BTreeSet<RoutingKey>,
    quantizations: BTreeSet<String>,
    only: BTreeSet<String>,
    openrouter_responses_env: bool,
}

impl Owned {
    fn has_extra_body(&self) -> bool {
        !self.routing.is_empty() || !self.quantizations.is_empty() || !self.only.is_empty()
    }
}

/// Resolves omp's active models file inside `dir`: `models.yml` takes
/// precedence, falling back to an existing `models.yaml`.
fn models_path(dir: &Path) -> PathBuf {
    let primary = dir.join(MODELS_YML);
    if primary.exists() {
        return primary;
    }
    let alt = dir.join(MODELS_YAML);
    if alt.exists() {
        return alt;
    }
    primary
}

/// Writes OpenRouter routing in `settings` into omp's `models.yml` and `.env`
/// inside `dir`.
pub(in crate::agents) fn apply(dir: &Path, settings: Option<&FlshSettings>) -> Result<()> {
    let _writing = lock(&WRITING);
    let default = FlshSettings::default();
    let owned_path = dir.join(OWNED);
    let Some(settings) = settings.or_else(|| owned_path.exists().then_some(&default)) else {
        return Ok(());
    };
    let path = models_path(dir);
    let text = read_capped(&path)?;
    let mut doc: Value = match text.trim() {
        "" => Value::Mapping(Mapping::new()),
        trimmed => {
            let parsed: Value = serde_yaml::from_str(trimmed)
                .with_context(|| format!("{} is not valid YAML", path.display()))?;
            match parsed {
                Value::Null => Value::Mapping(Mapping::new()),
                other => other,
            }
        }
    };
    let read = doc.clone();
    let before = read_owned(&owned_path);
    let mut owned = edit(&mut doc, settings, &before)?;

    if doc != read {
        let mut edited = serde_yaml::to_string(&doc)?;
        if !edited.ends_with('\n') {
            edited.push('\n');
        }
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        note::replace(&path, edited.as_bytes(), note::private)?;
        log::info!("omp routing written; path={}", path.display());
    }

    owned.openrouter_responses_env =
        sync_env(dir, owned.has_extra_body(), before.openrouter_responses_env)?;

    if owned != before {
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        note::replace(&owned_path, &serde_json::to_vec(&owned)?, note::private)?;
    }

    Ok(())
}

/// Keeps `PI_OPENROUTER_RESPONSES=0` in `dir/.env` while Beep writes
/// OpenRouter `compat.extraBody` rules, unless the user configured
/// `PI_OPENROUTER_RESPONSES` or `OMP_OPENROUTER_RESPONSES` themselves.
fn sync_env(dir: &Path, want: bool, was_owned: bool) -> Result<bool> {
    let env_path = dir.join(DOTENV);
    let text = read_capped(&env_path)?;

    if want {
        let mut has_omp_override = false;
        let mut pi_lines = Vec::new();
        for raw in text.split_inclusive('\n') {
            let line = raw.trim_end_matches(['\r', '\n']);
            match env_key(line) {
                Some(OMP_OPENROUTER_RESPONSES) => has_omp_override = true,
                Some(OPENROUTER_RESPONSES) => pi_lines.push(line),
                _ => {}
            }
        }
        if has_omp_override {
            if was_owned {
                remove_owned_line(&env_path, &text)?;
            }
            return Ok(false);
        }
        if !pi_lines.is_empty() {
            if was_owned
                && pi_lines
                    .iter()
                    .all(|line| line.trim() == OPENROUTER_RESPONSES_LINE)
            {
                return Ok(true);
            }
            if was_owned {
                remove_owned_line(&env_path, &text)?;
            }
            return Ok(false);
        }

        let mut out = text;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(OPENROUTER_RESPONSES_LINE);
        out.push('\n');
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        note::replace(&env_path, out.as_bytes(), note::private)?;
        return Ok(true);
    }

    if was_owned && !text.is_empty() {
        remove_owned_line(&env_path, &text)?;
    }

    Ok(false)
}

fn remove_owned_line(env_path: &Path, text: &str) -> Result<()> {
    let kept: String = text
        .split_inclusive('\n')
        .filter(|raw| raw.trim_end_matches(['\r', '\n']).trim() != OPENROUTER_RESPONSES_LINE)
        .collect();
    if kept != text {
        if kept.trim().is_empty() {
            match fs::remove_file(env_path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(e).with_context(|| format!("removing {}", env_path.display()));
                }
            }
        } else {
            note::replace(env_path, kept.as_bytes(), note::private)?;
        }
    }
    Ok(())
}

fn env_key(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let rest = trimmed
        .strip_prefix("export")
        .filter(|after| after.starts_with(char::is_whitespace))
        .map_or(trimmed, str::trim_start);
    let (key, _) = rest.split_once('=')?;
    let key = key.trim_end();
    (!key.is_empty()).then_some(key)
}

fn edit(doc: &mut Value, settings: &FlshSettings, before: &Owned) -> Result<Owned> {
    let mut owned = Owned::default();
    let provider_path = [OPENROUTER.as_slice(), EXTRA_PROVIDER.as_slice()].concat();

    for (key, item) in routing(settings) {
        match item {
            Some(item) => {
                mapping(doc, &provider_path)?
                    .insert(Value::String(key.as_ref().to_owned()), json_to_yaml(item));
                owned.routing.insert(key);
            }
            None if before.routing.contains(&key) => remove(doc, &provider_path, key.as_ref()),
            None => {}
        }
    }

    owned.quantizations = write_overrides(
        doc,
        "quantizations",
        settings,
        &before.quantizations,
        |rule| {
            rule.quantizations.as_deref().map(|quantizations| {
                let items = match quantizations {
                    [] => FlshQuantization::VARIANTS,
                    some => some,
                };
                Value::Sequence(
                    items
                        .iter()
                        .map(|q| Value::String(<&str>::from(*q).to_owned()))
                        .collect(),
                )
            })
        },
    )?;

    owned.only = write_overrides(doc, "only", settings, &before.only, |rule| {
        rule.only
            .as_deref()
            .filter(|only| !only.is_empty())
            .map(|only| Value::Sequence(only.iter().cloned().map(Value::String).collect()))
    })?;

    Ok(owned)
}

/// Writes `key` into `modelOverrides`: wildcard rules (`vendor/*`) first so
/// omp's file-order wildcard layering applies exact model overrides on top.
fn write_overrides(
    doc: &mut Value,
    key: &str,
    settings: &FlshSettings,
    before: &BTreeSet<String>,
    pick: impl Fn(&FlshModelRule) -> Option<Value>,
) -> Result<BTreeSet<String>> {
    let mut owned = BTreeSet::new();

    for wildcard_pass in [true, false] {
        for rule in &settings.models {
            let is_wildcard = rule.openrouter_vendor_wildcard().is_some();
            if is_wildcard != wildcard_pass {
                continue;
            }
            let Some(value) = pick(rule) else {
                continue;
            };
            let model_key = match rule.openrouter_vendor_wildcard() {
                Some(vendor) => format!("{vendor}/*"),
                None => rule.model.capability_name().to_owned(),
            };
            mapping(doc, &overridden(&model_key))?.insert(Value::String(key.to_owned()), value);
            owned.insert(model_key);
        }
    }

    for model in before.difference(&owned) {
        remove(doc, &overridden(model), key);
    }

    Ok(owned)
}

fn overridden(model: &str) -> Vec<&str> {
    [
        OPENROUTER.as_slice(),
        &["modelOverrides", model],
        EXTRA_PROVIDER.as_slice(),
    ]
    .concat()
}

fn json_to_yaml(value: serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(b),
        serde_json::Value::Number(n) => serde_yaml::to_value(n).unwrap_or(Value::Null),
        serde_json::Value::String(s) => Value::String(s),
        serde_json::Value::Array(items) => {
            Value::Sequence(items.into_iter().map(json_to_yaml).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = Mapping::new();
            for (k, v) in map {
                out.insert(Value::String(k), json_to_yaml(v));
            }
            Value::Mapping(out)
        }
    }
}

fn mapping<'a>(doc: &'a mut Value, path: &[&str]) -> Result<&'a mut Mapping> {
    let mut at = doc;

    for key in path {
        let Value::Mapping(map) = at else {
            bail!("`{key}` in omp's models.yml is not inside a mapping");
        };
        at = map
            .entry(Value::String((*key).to_owned()))
            .or_insert_with(|| Value::Mapping(Mapping::new()));
    }

    match at {
        Value::Mapping(map) => Ok(map),
        _ => bail!("`{}` in omp's models.yml is not a mapping", path.join(".")),
    }
}

fn get_mapping_mut<'a>(doc: &'a mut Value, path: &[&str]) -> Option<&'a mut Mapping> {
    let mut at = doc;
    for key in path {
        let Value::Mapping(map) = at else {
            return None;
        };
        at = map.get_mut(Value::String((*key).to_owned()))?;
    }
    match at {
        Value::Mapping(map) => Some(map),
        _ => None,
    }
}

fn remove(doc: &mut Value, path: &[&str], key: &str) {
    let Some(map) = get_mapping_mut(doc, path) else {
        return;
    };
    map.remove(Value::String(key.to_owned()));

    for depth in (1..=path.len()).rev() {
        let (last, parent) = (path[depth - 1], &path[..depth - 1]);
        let Some(parent_map) = get_mapping_mut(doc, parent) else {
            return;
        };
        let last_key = Value::String(last.to_owned());
        let empty = parent_map
            .get(&last_key)
            .is_some_and(|v| v.as_mapping().is_some_and(Mapping::is_empty));
        if !empty {
            return;
        }
        parent_map.remove(&last_key);
    }
}

#[cfg(test)]
#[path = "../../tests/agents_omp_config.rs"]
mod tests;
