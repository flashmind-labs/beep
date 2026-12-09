//! The pi settings every machine shares (`settings/pi/<field>`), merged into pi's own
//! `settings.json`. Only the seven shared keys are touched; every other key passes through.
//! `beep-owned-settings.json` beside it holds what Beep last wrote for each field (the baseline)
//! and the mesh write it came from, so a field the user changed in pi's file since is told apart
//! from one the mesh changed, and offered to a desktop instead of overwritten.

use super::flsh_config::{WRITING, read_capped, read_owned_option};
use crate::{fs::note, lock};
use anyhow::Result;
use beep_mesh::{Mesh, values::decode};
use beep_proto::node::{
    mesh_state::{PiEntry, PiField, PiHeld, PiOffered, PiPackage, PiSettings, PiStamp, PiValue},
    tools::ImportPiSettingsArgs,
};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fs, io, path::Path, time::Duration};

const SETTINGS: &str = "settings.json";
const BASELINE: &str = "beep-owned-settings.json";
/// The folder pi's file lock makes beside the file while it reads and writes.
pub(crate) const LOCK: &str = "settings.json.lock";
/// How long pi's lock may go untouched before it is taken for a crashed pi's.
const LOCK_STALE: Duration = Duration::from_secs(10);

/// The shared fields that are set (absent is unset).
type Fields = BTreeMap<PiField, PiValue>;
/// What the mesh holds, or what Beep last wrote, by field.
pub(crate) type Entries = BTreeMap<PiField, PiHeld>;

/// A field changed in the file that the mesh does not have: its value (`None` is a field cleared
/// there) and the mesh write the change is based on, `None` when the mesh held none.
#[derive(Debug, PartialEq)]
struct Local {
    value: Option<PiValue>,
    base: Option<PiStamp>,
}

/// What the file should hold, the baseline to record, and the changes to offer.
#[derive(Debug, PartialEq)]
struct Plan {
    desired: Fields,
    baseline: Entries,
    local: BTreeMap<PiField, Local>,
}

/// The shared pi settings the mesh holds, by field, each with the stamp of its write, read from
/// one snapshot of the mesh.
pub(crate) fn entries(mesh: &Mesh) -> Entries {
    mesh.scan_stamped("settings/pi/")
        .into_iter()
        .filter_map(|(key, bytes, stamp)| {
            let entry = decode::<PiEntry>(&key, &bytes)?;

            match key {
                beep_mesh::Key::Pi(field) => Some((
                    field,
                    PiHeld {
                        value: entry.value,
                        stamp: stamp.into(),
                    },
                )),
                _ => None,
            }
        })
        .collect()
}

/// pi's key for `field` in `settings.json`.
fn json_key(field: PiField) -> &'static str {
    match field {
        PiField::DefaultProvider => "defaultProvider",
        PiField::DefaultModel => "defaultModel",
        PiField::DefaultThinkingLevel => "defaultThinkingLevel",
        PiField::DefaultTools => "defaultTools",
        PiField::Theme => "theme",
        PiField::HideThinkingBlock => "hideThinkingBlock",
        PiField::Packages => "packages",
        PiField::Unknown => "",
    }
}

/// The settings file as it stands.
struct Seen {
    root: Map<String, Value>,
    file: Fields,
    baseline: Entries,
}

/// Merges what the mesh holds into the `settings.json` in pi's agent folder `dir`. Gives the
/// fields changed in the file that the mesh lacks, to offer a desktop. Blocking. Leaves a folder
/// pi has not made, a file that does not read yet and a file pi holds its lock on for the next
/// change.
pub(crate) fn reconcile(dir: &Path, mesh: &Entries) -> Result<Option<ImportPiSettingsArgs>> {
    if !dir.is_dir() {
        return Ok(None);
    }

    let _writing = lock(&WRITING);
    let Some(seen) = read(dir)? else {
        return Ok(None);
    };
    let plan = plan(&seen.file, &seen.baseline, mesh);

    if plan.desired == seen.file {
        record(dir, &seen.baseline, &plan.baseline)?;

        return Ok(offer(&plan));
    }

    // The file changes: hold pi's lock, so pi does not read or write between ours, and plan again
    // on what is there under it.
    let Some(_pi_lock) = PiLock::take(dir) else {
        log::debug!("pi settings wait for pi's lock; path={}", dir.display());

        return Ok(None);
    };
    let Some(mut seen) = read(dir)? else {
        return Ok(None);
    };
    let plan = self::plan(&seen.file, &seen.baseline, mesh);

    if plan.desired != seen.file {
        for field in PiField::KNOWN {
            match plan.desired.get(&field) {
                Some(value) => seen.root.insert(json_key(field).to_owned(), to_json(value)),
                None => seen.root.remove(json_key(field)),
            };
        }

        let mut out = serde_json::to_vec_pretty(&seen.root)?;
        out.push(b'\n');
        let path = dir.join(SETTINGS);
        note::replace(&path, &out, note::private)?;
        log::info!("pi settings written; path={}", path.display());
    }

    record(dir, &seen.baseline, &plan.baseline)?;

    Ok(offer(&plan))
}

/// Reads the file and the baseline; `None` when the file is not ready to be merged into.
fn read(dir: &Path) -> Result<Option<Seen>> {
    let path = dir.join(SETTINGS);
    let text = read_capped(&path)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let root = if text.trim().is_empty() {
        // Absent is empty; an empty file is pi between its truncate and its write.
        if path.exists() {
            log::debug!("pi settings are empty; path={}", path.display());

            return Ok(None);
        }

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
    let Value::Object(root) = root else {
        log::debug!(
            "pi settings left alone; path={} is not an object",
            path.display()
        );

        return Ok(None);
    };

    Ok(Some(Seen {
        file: from_root(&root),
        baseline: read_owned_option(&dir.join(BASELINE)).unwrap_or_default(),
        root,
    }))
}

fn record(dir: &Path, before: &Entries, after: &Entries) -> Result<()> {
    if before != after {
        note::replace(
            &dir.join(BASELINE),
            &serde_json::to_vec(after)?,
            note::private,
        )?;
    }

    Ok(())
}

/// What to offer a desktop: the changed fields that pass the check. A field that does not is left
/// out and logged by name, so it never blocks the others.
fn offer(plan: &Plan) -> Option<ImportPiSettingsArgs> {
    let mut settings = PiSettings::default();
    let mut fields = Vec::new();

    for (field, local) in &plan.local {
        settings.set(*field, local.value.clone());

        if settings.check_field(*field).is_err() {
            log::warn!("pi setting not shared: {field} is not valid");
            settings.set(*field, None);
            continue;
        }

        fields.push(PiOffered {
            field: *field,
            base: local.base,
        });
    }

    (!fields.is_empty()).then_some(ImportPiSettingsArgs { settings, fields })
}

/// pi's own lock on its settings file, taken the way pi takes it (a folder made beside the file),
/// and removed when dropped.
struct PiLock<'a>(&'a Path);

impl<'a> PiLock<'a> {
    fn take(dir: &'a Path) -> Option<Self> {
        let lock = dir.join(LOCK);

        for _ in 0..2 {
            match fs::create_dir(&lock) {
                Ok(()) => return Some(Self(dir)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && stale(&lock) => {
                    // Not touched for longer than pi's staleness: pi crashed holding it.
                    fs::remove_dir(&lock).ok();
                }
                Err(_) => return None,
            }
        }

        None
    }
}

impl Drop for PiLock<'_> {
    fn drop(&mut self) {
        fs::remove_dir(self.0.join(LOCK)).ok();
    }
}

fn stale(lock: &Path) -> bool {
    fs::metadata(lock)
        .and_then(|meta| meta.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= LOCK_STALE))
}

/// What the file should hold, given what it holds, what Beep last wrote and what the mesh holds,
/// field by field. A field the mesh holds wins when Beep wrote none or the mesh's write of it is a
/// later one than the baseline's (stamps order as the mesh orders its writes). A field only the
/// file moved stays and is offered. A field the mesh does not hold is offered when the file has
/// it, as a first value or after a mesh reset, and its baseline is dropped. A mesh write earlier
/// than the baseline's is a stale view, and is skipped.
fn plan(file: &Fields, baseline: &Entries, mesh: &Entries) -> Plan {
    let mut desired = Fields::new();
    let mut kept = Entries::new();
    let mut local = BTreeMap::new();

    for field in PiField::KNOWN {
        let f = file.get(&field);
        let base = baseline.get(&field);
        let (value, entry) = match (mesh.get(&field), base) {
            (Some(m), None) => (m.value.as_ref(), Some(m)),
            (Some(m), Some(b)) => match m.stamp.cmp(&b.stamp) {
                std::cmp::Ordering::Greater => (m.value.as_ref(), Some(m)),
                std::cmp::Ordering::Less => (f, base),
                // The same write with another value cannot come from the mesh; take its value.
                std::cmp::Ordering::Equal if m.value != b.value => (m.value.as_ref(), Some(m)),
                std::cmp::Ordering::Equal => {
                    if f != b.value.as_ref() {
                        local.insert(
                            field,
                            Local {
                                value: f.cloned(),
                                base: Some(m.stamp),
                            },
                        );
                    }

                    (f, base)
                }
            },
            (None, _) => {
                if let Some(f) = f {
                    local.insert(
                        field,
                        Local {
                            value: Some(f.clone()),
                            base: None,
                        },
                    );
                }

                (f, None)
            }
        };

        if let Some(value) = value {
            desired.insert(field, value.clone());
        }

        if let Some(entry) = entry {
            kept.insert(field, entry.clone());
        }
    }

    Plan {
        desired,
        baseline: kept,
        local,
    }
}

/// The shared fields of a parsed `settings.json`; a key of the wrong type counts as unset.
fn from_root(root: &Map<String, Value>) -> Fields {
    let strings = |value: &Value| -> Option<Vec<String>> {
        value
            .as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect()
    };
    let mut fields = Fields::new();

    for field in PiField::KNOWN {
        let Some(value) = root.get(json_key(field)) else {
            continue;
        };
        let read = match field {
            PiField::DefaultProvider
            | PiField::DefaultModel
            | PiField::DefaultThinkingLevel
            | PiField::Theme => value.as_str().map(|text| PiValue::Text(text.to_owned())),
            PiField::DefaultTools => strings(value).map(PiValue::List),
            PiField::HideThinkingBlock => value.as_bool().map(PiValue::Flag),
            PiField::Packages => value
                .as_array()
                .map(|items| PiValue::Packages(items.iter().filter_map(package_from).collect())),
            PiField::Unknown => None,
        };

        if let Some(read) = read {
            fields.insert(field, read);
        }
    }

    fields
}

fn to_json(value: &PiValue) -> Value {
    match value {
        PiValue::Text(text) => Value::String(text.clone()),
        PiValue::List(items) => items.clone().into(),
        PiValue::Flag(flag) => Value::Bool(*flag),
        PiValue::Packages(packages) => Value::Array(packages.iter().map(package_to).collect()),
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
    let list = |key: &str| -> Option<Vec<String>> {
        Some(
            object
                .get(key)?
                .as_array()?
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect(),
        )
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
        if let Some(list) = list {
            object.insert(key.into(), list.clone().into());
        }
    }

    Value::Object(object)
}

#[cfg(test)]
#[path = "../tests/agents_pi_settings.rs"]
mod tests;
