//! The user's flsh settings, written into flsh's own `config.toml` when
//! settings arrive and before flsh starts (`apply`). flsh reads routing and
//! compaction from that file only: it has no flag, variable or second config
//! file for them. `pi` writes the routing into pi's config, and
//! `opencode_config` gives it to OpenCode in a variable.

pub(super) mod omp;
pub(super) mod pi;

use super::AgentKind;
use crate::{fs::note, lock};
use anyhow::{Context, Result, bail};
use beep_proto::{FlshAutoCompact, FlshModel, FlshQuantization, FlshSettings};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Mutex,
};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, value};

/// flsh's config file in its config folder.
const CONFIG: &str = "config.toml";
const IDLE_TIMEOUT: &str = "stream_idle_timeout_secs";
const DEFAULT_IDLE_TIMEOUT_SECS: i64 = 300;
/// What Beep set in it last time, next to it, so a setting cleared in Beep
/// goes back to flsh's default without touching a key the user set by hand.
const OWNED: &str = "beep-owned.json";
/// The largest config read; flsh's own is a few kilobytes.
const MAX_CONFIG: u64 = 1024 * 1024;

/// One write at a time, so two flsh sessions starting together do not
/// lose each other's record of what Beep owns.
pub(in crate::agents) static WRITING: Mutex<()> = Mutex::new(());

/// The keys of `[openrouter.routing]` Beep sets.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, strum::AsRefStr,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
enum RoutingKey {
    Zdr,
    Quantizations,
    Sort,
    AllowFallbacks,
}

/// What Beep set in flsh's config, as `beep-owned.json` keeps it.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Owned {
    routing: BTreeSet<RoutingKey>,
    autocompact: bool,
    stream_idle_timeout: bool,
    /// The `auto_compact_models` keys, as Beep wrote them.
    models: BTreeSet<String>,
    /// The `openrouter.model_quantizations` keys.
    quantizations: BTreeSet<String>,
    /// The `settings."<model>".routing.only` keys, as Beep wrote them.
    only: BTreeSet<String>,
}

/// Writes `settings` into the `config.toml` in flsh's config folder `dir`,
/// making it when there is none. Blocking.
pub(super) fn apply(dir: &Path, settings: Option<&FlshSettings>) -> Result<()> {
    let _writing = lock(&WRITING);
    let path = dir.join(CONFIG);
    let text = read_capped(&path)?;
    let mut doc: DocumentMut = text
        .parse()
        .with_context(|| format!("{} is not valid TOML", path.display()))?;
    let owned_path = dir.join(OWNED);
    let before: Owned = read_owned(&owned_path);
    let openrouter = table(doc.as_table_mut(), "openrouter")?;
    let timeout = settings.and_then(|s| s.stream_idle_timeout_secs);
    if let Some(seconds) = timeout {
        openrouter.insert(IDLE_TIMEOUT, value(i64::from(seconds.get())));
    } else if !openrouter.contains_key(IDLE_TIMEOUT)
        || (settings.is_some() && before.stream_idle_timeout)
    {
        openrouter.insert(IDLE_TIMEOUT, value(DEFAULT_IDLE_TIMEOUT_SECS));
    }

    let owned = settings.map(|s| edit(&mut doc, s, &before)).transpose()?;
    let edited = doc.to_string();

    if edited != text {
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        note::replace(&path, edited.as_bytes(), note::private)?;
        log::info!("flsh settings written; path={}", path.display());
    }

    if let Some(owned) = owned
        && owned != before
    {
        note::replace(&owned_path, &serde_json::to_vec(&owned)?, note::private)?;
    }

    Ok(())
}

/// `doc` with `settings` set, and Beep's keys from `before` that
/// `settings` no longer sets removed. Gives the keys Beep owns now. Every
/// other key, comment and blank line stays as it was.
fn edit(doc: &mut DocumentMut, settings: &FlshSettings, before: &Owned) -> Result<Owned> {
    let root = doc.as_table_mut();
    let mut owned = Owned {
        stream_idle_timeout: settings.stream_idle_timeout_secs.is_some(),
        ..Owned::default()
    };

    let quantizations =
        (!settings.quantizations.is_empty()).then(|| value(names(&settings.quantizations)));
    let routing = [
        (RoutingKey::Zdr, settings.zdr.map(value)),
        (RoutingKey::Quantizations, quantizations),
        (
            RoutingKey::Sort,
            settings.sort.map(|sort| value(<&str>::from(sort))),
        ),
        (
            RoutingKey::AllowFallbacks,
            settings.allow_fallbacks.map(value),
        ),
    ];

    for (key, item) in routing {
        let name = key.as_ref();

        match item {
            Some(item) => {
                let openrouter = table(root, "openrouter")?;
                table(openrouter, "routing")?.insert(name, item);
                owned.routing.insert(key);
            }
            None if before.routing.contains(&key) => {
                if let Some(routing) = existing(root, &["openrouter", "routing"]) {
                    routing.remove(name);
                }
            }
            None => {}
        }
    }

    match &settings.autocompact {
        // flsh reads `enable`, or `enabled` as another name for it; both
        // at once is an error.
        Some(rule) => {
            set_rule(table(root, "autocompact")?, rule, "enable", "enabled");
            owned.autocompact = true;
        }
        None if before.autocompact => {
            root.remove("autocompact");
        }
        None => {}
    }

    for rule in settings
        .models
        .iter()
        .filter(|rule| !rule.inherits_compaction && rule.openrouter_vendor_wildcard().is_none())
    {
        let key = rule.model.to_string();
        let models = table(root, "auto_compact_models")?;
        // The same model spelled another way would be a second rule for it.
        let others: Vec<String> = models
            .iter()
            .filter(|(name, _)| *name != key && same_model(name, &rule.model))
            .map(|(name, _)| name.to_owned())
            .collect();
        for name in others {
            models.remove(&name);
        }
        // Per model flsh writes `enabled`, and reads `enable` too.
        set_rule(table(models, &key)?, &rule.autocompact, "enabled", "enable");
        owned.models.insert(key);
    }

    drop_unset(
        root,
        &["auto_compact_models"],
        &before.models,
        &owned.models,
    );

    // flsh looks a model up by its OpenRouter name, without the provider.
    for rule in &settings.models {
        let Some(quantizations) = &rule.quantizations else {
            continue;
        };
        let key = rule.model.capability_name();
        let openrouter = table(root, "openrouter")?;
        table(openrouter, "model_quantizations")?.insert(key, value(names(quantizations)));
        owned.quantizations.insert(key.to_owned());
    }

    drop_unset(
        root,
        &["openrouter", "model_quantizations"],
        &before.quantizations,
        &owned.quantizations,
    );

    for rule in &settings.models {
        let Some(only) = rule.only.as_deref().filter(|only| !only.is_empty()) else {
            continue;
        };
        let key = rule.model.to_string();
        let all_settings = table(root, "settings")?;
        let model_table = table(all_settings, &key)?;
        table(model_table, "routing")?.insert("only", value(strings(only)));
        owned.only.insert(key);
    }

    for key in before.only.difference(&owned.only) {
        if let Some(routing) = existing(root, &["settings", key, "routing"]) {
            routing.remove("only");
        }
        if existing(root, &["settings", key, "routing"]).is_some_and(|t| t.is_empty())
            && let Some(model_table) = existing(root, &["settings", key])
        {
            model_table.remove("routing");
        }
        if existing(root, &["settings", key]).is_some_and(|t| t.is_empty())
            && let Some(all_settings) = existing(root, &["settings"])
        {
            all_settings.remove(key);
        }
    }

    Ok(owned)
}

/// Removes from the table at `path` the keys Beep set `before` and no
/// longer sets `now`.
fn drop_unset(
    root: &mut dyn TableLike,
    path: &[&str],
    before: &BTreeSet<String>,
    now: &BTreeSet<String>,
) {
    let dropped: Vec<&String> = before.difference(now).collect();

    if !dropped.is_empty()
        && let Some(table) = existing(root, path)
    {
        for key in dropped {
            table.remove(key);
        }
    }
}

/// Quantizations as flsh spells them.
fn names(quantizations: &[FlshQuantization]) -> Array {
    quantizations.iter().map(<&str>::from).collect()
}

/// Plain string list as a TOML array.
fn strings(items: &[String]) -> Array {
    items.iter().map(String::as_str).collect()
}

/// Sets `rule` in `table` under the key `name`, dropping its other name
/// `alias`.
fn set_rule(table: &mut dyn TableLike, rule: &FlshAutoCompact, name: &str, alias: &str) {
    table.remove(alias);
    table.insert(name, value(rule.enabled));

    match rule.tokens {
        Some(tokens) => {
            table.insert("tokens", value(i64::from(tokens)));
        }
        None => {
            table.remove("tokens");
        }
    }
}

/// Whether the config key `name` names `model`.
fn same_model(name: &str, model: &FlshModel) -> bool {
    name.parse::<FlshModel>()
        .is_ok_and(|parsed| &parsed == model)
}

/// The table `key` in `parent`, made when missing. A table made here has
/// no header of its own until it has keys.
fn table<'a>(parent: &'a mut dyn TableLike, key: &str) -> Result<&'a mut dyn TableLike> {
    if !parent.contains_key(key) {
        let mut table = Table::new();
        table.set_implicit(true);
        parent.insert(key, Item::Table(table));
    }

    match parent.get_mut(key).and_then(Item::as_table_like_mut) {
        Some(table) => Ok(table),
        None => bail!("`{key}` in flsh's config is not a table"),
    }
}

/// The table at `path` under `root`, when there is one.
fn existing<'a>(root: &'a mut dyn TableLike, path: &[&str]) -> Option<&'a mut dyn TableLike> {
    let mut at = root;

    for key in path {
        at = at.get_mut(key)?.as_table_like_mut()?;
    }

    Some(at)
}

/// The file at `path`, empty when there is none.
pub(in crate::agents) fn read_capped(path: &Path) -> Result<String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e).with_context(|| format!("opening {}", path.display())),
    };
    let mut text = String::new();
    file.take(MAX_CONFIG + 1)
        .read_to_string(&mut text)
        .with_context(|| format!("reading {}", path.display()))?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_CONFIG {
        bail!("{} is larger than {MAX_CONFIG} bytes", path.display());
    }

    Ok(text)
}

/// What Beep set last time. A record that does not read counts as none:
/// Beep then leaves every key it does not set now as it is.
pub(in crate::agents) fn read_owned<T: Default + DeserializeOwned>(path: &Path) -> T {
    read_owned_option(path).unwrap_or_default()
}

/// What Beep wrote last time, or `None` when it wrote none or the record does not read.
pub(in crate::agents) fn read_owned_option<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!(
                "agent settings record not read; path={} error={e}",
                path.display()
            );
            return None;
        }
    };

    serde_json::from_slice(&text)
        .map_err(|e| {
            log::warn!(
                "agent settings record not read; path={} error={e}",
                path.display()
            )
        })
        .ok()
}

/// The variable OpenCode reads a config from, laid over its own files.
pub(in crate::agents) const OPENCODE_CONFIG: &str = "OPENCODE_CONFIG_CONTENT";

/// The OpenRouter routing in `settings` as OpenCode takes it in
/// `OPENCODE_CONFIG`: a body every request to its OpenRouter provider
/// carries. A model's own `provider` options in OpenCode's config replace
/// it. The body is the same for every model, so it leaves quantizations out
/// when a model or vendor rule sets its own: the shared list would refuse
/// a model that rule lets through. `None` when `settings` sets no routing.
pub(in crate::agents) fn opencode_config(settings: &FlshSettings) -> Option<String> {
    let own_quantizations = settings
        .models
        .iter()
        .any(|rule| rule.quantizations.is_some());
    let routing: serde_json::Map<String, serde_json::Value> = routing(settings)
        .into_iter()
        .filter(|(key, _)| !(own_quantizations && *key == RoutingKey::Quantizations))
        .filter_map(|(key, item)| Some((key.as_ref().to_owned(), item?)))
        .collect();

    (!routing.is_empty()).then(|| {
        serde_json::json!({
            "provider": {"openrouter": {"options": {"extraBody": {"provider": routing}}}}
        })
        .to_string()
    })
}

/// The routing in `settings` as OpenRouter's `provider` object spells it,
/// by the key Beep sets. `None` leaves a key to OpenRouter.
fn routing(settings: &FlshSettings) -> [(RoutingKey, Option<serde_json::Value>); 4] {
    use serde_json::Value;
    let quantizations = (!settings.quantizations.is_empty()).then(|| {
        settings
            .quantizations
            .iter()
            .map(|q| Value::from(<&str>::from(*q)))
            .collect()
    });

    [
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
    ]
}

/// Where `kind` keeps flsh's `config.toml`: flsh runs with the kind's
/// variables on top of the node's own.
pub(in crate::agents) fn flsh_dir_of(kind: &AgentKind) -> Option<PathBuf> {
    flsh_dir_in(kind, dirs::home_dir().as_deref())
}

pub(in crate::agents) fn flsh_dir_in(kind: &AgentKind, home: Option<&Path>) -> Option<PathBuf> {
    flsh_config_dir(&env_of(kind), home)
}

/// Where `kind` keeps pi's `models.json`.
pub(in crate::agents) fn pi_dir_of(kind: &AgentKind) -> Option<PathBuf> {
    pi_dir_in(kind, dirs::home_dir().as_deref())
}

pub(in crate::agents) fn pi_dir_in(kind: &AgentKind, home: Option<&Path>) -> Option<PathBuf> {
    crate::logs::found::pi::agent_dir_with(&env_of(kind), home)
}

/// Where `kind` keeps omp's `models.yml`.
pub(in crate::agents) fn omp_dir_of(kind: &AgentKind) -> Option<PathBuf> {
    omp_dir_in(kind, dirs::home_dir().as_deref())
}

pub(in crate::agents) fn omp_dir_in(kind: &AgentKind, home: Option<&Path>) -> Option<PathBuf> {
    crate::logs::found::omp::agent_dir_with(&env_of(kind), home)
}

/// Where `kind` keeps omp's `agent.db`.
pub(in crate::agents) fn omp_data_dir_of(kind: &AgentKind) -> Option<PathBuf> {
    crate::logs::found::omp::data_dir_with(&env_of(kind), dirs::home_dir().as_deref())
}

/// The variables `kind` runs with: its own on top of the node's.
fn env_of(kind: &AgentKind) -> impl Fn(&str) -> Option<OsString> + '_ {
    |name: &str| match kind.env.get(name) {
        Some(value) => Some(OsString::from(value)),
        None => std::env::var_os(name),
    }
}

/// Where flsh keeps `config.toml`, as flsh finds it: `$FLASHMIND_HOME`,
/// else `~/.flashmind` when it exists, else the platform's config folder
/// (`$XDG_CONFIG_HOME` or `~/.config` outside Windows) plus `flashmind`.
pub(in crate::agents) fn flsh_config_dir(
    env: &dyn Fn(&str) -> Option<OsString>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(dir) = env("FLASHMIND_HOME")
        && !dir.is_empty()
    {
        let dir = PathBuf::from(dir);
        return dir.is_absolute().then_some(dir);
    }

    if let Some(legacy) = home.map(|home| home.join(".flashmind"))
        && legacy.is_dir()
    {
        return Some(legacy);
    }

    crate::config_home(env, home).map(|dir| dir.join("flashmind"))
}

/// The `model` flsh's `config.toml` at `path` names, when it does.
pub(in crate::agents) fn flsh_default_model(path: &Path) -> Option<String> {
    let text = read_capped(path).ok()?;
    if text.is_empty() {
        return None;
    }
    let config: toml::Table = toml::from_str(&text).ok()?;
    config
        .get("model")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
#[path = "../../tests/agents_flsh_config.rs"]
mod tests;
