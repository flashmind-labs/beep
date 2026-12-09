//! The pi settings every machine shares (`settings/pi`), merged into pi's own `settings.json`.
//! Only the seven shared keys are touched; every other key passes through. `beep-owned-settings.json`
//! beside it holds what Beep last wrote (the baseline), so a field the user changed in pi's file
//! since is told apart from one the mesh changed, and offered to a desktop instead of overwritten.

use super::flsh_config::{WRITING, read_capped, read_owned_option};
use crate::{fs::note, lock};
use anyhow::{Context, Result};
use beep_proto::node::mesh_state::{PiPackage, PiSettings};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};

const SETTINGS: &str = "settings.json";
const BASELINE: &str = "beep-owned-settings.json";
/// The folder pi's file lock makes beside the file while it reads and writes.
const LOCK: &str = "settings.json.lock";
/// How long pi's lock may go untouched before it is taken for a crashed pi's.
const LOCK_STALE: Duration = Duration::from_secs(10);

const PROVIDER: &str = "defaultProvider";
const MODEL: &str = "defaultModel";
const THINKING: &str = "defaultThinkingLevel";
const TOOLS: &str = "defaultTools";
const THEME: &str = "theme";
const HIDE_THINKING: &str = "hideThinkingBlock";
const PACKAGES: &str = "packages";
const KEYS: [&str; 7] = [
    PROVIDER,
    MODEL,
    THINKING,
    TOOLS,
    THEME,
    HIDE_THINKING,
    PACKAGES,
];

/// The shared fields that are set, by pi's key.
type Fields = BTreeMap<&'static str, Value>;

/// What the file should hold, the baseline to record, and the record to offer a desktop.
#[derive(Debug, PartialEq)]
struct Plan {
    desired: Fields,
    baseline: Option<PiSettings>,
    offer: Option<PiSettings>,
}

/// Merges the mesh's `settings` into the `settings.json` in pi's agent folder `dir`. Gives the
/// record to offer a desktop when the file holds changes the mesh lacks. Blocking.
pub(crate) fn reconcile(dir: &Path, mesh: Option<&PiSettings>) -> Result<Option<PiSettings>> {
    let _writing = lock(&WRITING);
    let path = dir.join(SETTINGS);
    let text = read_capped(&path)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let root = if text.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        match serde_json::from_str::<Value>(text) {
            Ok(root) => root,
            Err(e) => {
                // pi writes in place, so a half-written file is possible: the next change retries.
                log::debug!("pi settings not read; path={} error={e}", path.display());

                return Ok(None);
            }
        }
    };
    let Value::Object(mut root) = root else {
        log::debug!(
            "pi settings left alone; path={} is not an object",
            path.display()
        );

        return Ok(None);
    };

    if locked(dir) {
        log::debug!("pi settings wait for pi's lock; path={}", path.display());

        return Ok(None);
    }

    let baseline_path = dir.join(BASELINE);
    let baseline: Option<PiSettings> = read_owned_option(&baseline_path);
    let file = from_root(&root);
    let plan = plan(&file, baseline.as_ref(), mesh);

    if plan.desired != to_fields(&file) {
        for key in KEYS {
            match plan.desired.get(key) {
                Some(value) => root.insert(key.to_owned(), value.clone()),
                None => root.remove(key),
            };
        }

        let mut out = serde_json::to_vec_pretty(&root)?;
        out.push(b'\n');
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        note::replace(&path, &out, note::private)?;
        log::info!("pi settings written; path={}", path.display());
    }

    if plan.baseline != baseline
        && let Some(record) = &plan.baseline
    {
        note::replace(&baseline_path, &serde_json::to_vec(record)?, note::private)?;
    }

    Ok(plan.offer)
}

/// Whether pi holds its lock on the file now.
fn locked(dir: &Path) -> bool {
    fs::metadata(dir.join(LOCK))
        .and_then(|meta| meta.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < LOCK_STALE))
}

/// What the file should hold, given what it holds, what Beep last wrote and what the mesh says.
/// For each field: the mesh wins where it moved since the baseline; a field only the file moved
/// stays and is offered; the rest is as it was. With no baseline the mesh wins everywhere.
fn plan(file: &PiSettings, baseline: Option<&PiSettings>, mesh: Option<&PiSettings>) -> Plan {
    let file_f = to_fields(file);

    let Some(mesh) = mesh else {
        // Nothing to follow: offer the file as the first record.
        let offer = (!file_f.is_empty()).then(|| from_fields(&file_f, 0));

        return Plan {
            desired: file_f,
            baseline: baseline.cloned(),
            offer,
        };
    };
    let mesh_f = to_fields(mesh);

    let Some(baseline) = baseline else {
        return Plan {
            desired: mesh_f,
            baseline: Some(mesh.clone()),
            offer: None,
        };
    };
    let base_f = to_fields(baseline);
    let mut desired = Fields::new();
    let mut kept = Fields::new();
    let mut offered = mesh_f.clone();
    let mut local = false;

    for key in KEYS {
        let (f, b, m) = (file_f.get(key), base_f.get(key), mesh_f.get(key));
        let (now, then) = if m != b {
            (m, m)
        } else if f != b {
            local = true;

            match f {
                Some(value) => offered.insert(key, value.clone()),
                None => offered.remove(key),
            };

            (f, b)
        } else {
            (f, b)
        };

        if let Some(value) = now {
            desired.insert(key, value.clone());
        }

        if let Some(value) = then {
            kept.insert(key, value.clone());
        }
    }

    Plan {
        desired,
        baseline: Some(from_fields(&kept, mesh.revision)),
        offer: local.then(|| from_fields(&offered, mesh.revision)),
    }
}

/// The shared fields of a parsed `settings.json`; a key of the wrong type counts as unset.
fn from_root(root: &Map<String, Value>) -> PiSettings {
    let text = |key: &str| root.get(key).and_then(Value::as_str).map(str::to_owned);
    let strings = |value: &Value| -> Option<Vec<String>> {
        value
            .as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect()
    };

    PiSettings {
        default_provider: text(PROVIDER),
        default_model: text(MODEL),
        default_thinking_level: text(THINKING),
        default_tools: root.get(TOOLS).and_then(strings),
        theme: text(THEME),
        hide_thinking_block: root.get(HIDE_THINKING).and_then(Value::as_bool),
        packages: root
            .get(PACKAGES)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(package_from).collect()),
        revision: 0,
    }
}

fn package_from(value: &Value) -> Option<PiPackage> {
    if let Some(source) = value.as_str() {
        return Some(PiPackage {
            source: source.to_owned(),
            ..PiPackage::default()
        });
    }

    let object = value.as_object()?;
    let list = |key: &str| -> Vec<String> {
        object
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };

    Some(PiPackage {
        source: object.get("source")?.as_str()?.to_owned(),
        autoload: object.get("autoload").and_then(Value::as_bool),
        extensions: list("extensions"),
        skills: list("skills"),
        prompts: list("prompts"),
        themes: list("themes"),
    })
}

/// pi's form of a package: the string when no filter is set, else the object.
fn package_to(package: &PiPackage) -> Value {
    if package.is_plain() {
        return Value::String(package.source.clone());
    }

    let mut object = Map::new();
    object.insert("source".into(), package.source.clone().into());

    if let Some(autoload) = package.autoload {
        object.insert("autoload".into(), autoload.into());
    }

    for (key, list) in [
        ("extensions", &package.extensions),
        ("skills", &package.skills),
        ("prompts", &package.prompts),
        ("themes", &package.themes),
    ] {
        if !list.is_empty() {
            object.insert(key.into(), list.clone().into());
        }
    }

    Value::Object(object)
}

fn to_fields(settings: &PiSettings) -> Fields {
    let mut fields = Fields::new();
    let mut put = |key, value: Option<Value>| {
        if let Some(value) = value {
            fields.insert(key, value);
        }
    };

    put(PROVIDER, settings.default_provider.clone().map(Into::into));
    put(MODEL, settings.default_model.clone().map(Into::into));
    put(
        THINKING,
        settings.default_thinking_level.clone().map(Into::into),
    );
    put(TOOLS, settings.default_tools.clone().map(Into::into));
    put(THEME, settings.theme.clone().map(Into::into));
    put(HIDE_THINKING, settings.hide_thinking_block.map(Into::into));
    put(
        PACKAGES,
        settings
            .packages
            .as_ref()
            .map(|packages| Value::Array(packages.iter().map(package_to).collect())),
    );

    fields
}

fn from_fields(fields: &Fields, revision: u64) -> PiSettings {
    let mut root = Map::new();

    for (key, value) in fields {
        root.insert((*key).to_owned(), value.clone());
    }

    PiSettings {
        revision,
        ..from_root(&root)
    }
}

#[cfg(test)]
#[path = "../tests/agents_pi_settings.rs"]
mod tests;
