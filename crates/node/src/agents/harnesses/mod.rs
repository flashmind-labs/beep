//! The harnesses page of a node: what it finds of each coding agent it
//! knows (version, newest version, where it is, its sign-in), updating
//! one, and the user's settings for each, applied when one starts.

mod install;

use super::{
    AgentKind,
    flsh_config::{
        self, OPENCODE_CONFIG, flsh_dir_in, flsh_dir_of, omp_data_dir_of, omp_dir_in, omp_dir_of,
        opencode_config, pi_dir_in, pi_dir_of,
    },
    kinds::{direct, in_wsl},
    pi_settings,
};
use crate::logs::unix_now;
use crate::{
    AsyncMutex,
    known::{Adapter, KNOWN},
    lock,
    machine::env::{beside, claude_logged_in, grok_logged_in, locate, opencode_logged_in, output},
    process::spawn_env::{self, Scope},
};
use anyhow::{Context, Result, ensure};
use beep_proto::node::harness::{
    AgentSettings, HARNESSES, HarnessConfig, HarnessDriver, HarnessInfo, HarnessReport, harness,
    parse_version,
};
use beep_proto::{AgentSlug, FlshSettings};
use reqwest::Client;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{
    sync::{OnceCell, watch},
    time::timeout,
};

/// How long the newest versions found are kept before being looked up
/// again.
const LATEST_FOR: Duration = Duration::from_secs(55 * 60);
/// How long a full harness probe (versions and sign-ins) is reused when
/// `refresh` is false.
const REPORT_FOR: Duration = Duration::from_secs(5 * 60);
/// How long a registry lookup may take.
const NPM_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a sign-in status command may take.
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
/// How long an install or update may take, every way tried together.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// The user's settings for the harnesses, as the server last sent them.
#[derive(Default)]
pub(super) struct Settings {
    saved: Mutex<Saved>,
    changed: watch::Sender<u64>,
}

#[derive(Default)]
struct Saved {
    /// Each harness's, by agent.
    harnesses: HashMap<String, HarnessConfig>,
    /// flsh's own, written to its config when received and before it starts.
    flsh: Option<FlshSettings>,
    /// The shared pi settings, merged into pi's `settings.json`.
    pi: pi_settings::Entries,
    /// Bumped on every `set`, so cached harness reports re-probe after settings change.
    version: u64,
}

/// What `sync_configs` last wrote to disk, so unrelated agent settings
/// neither rewrite files nor run `pi --list-models`.
#[derive(Default)]
pub(super) struct SyncedConfigs {
    flsh: Option<(AgentKind, Option<FlshSettings>)>,
    omp_routing: Option<(AgentKind, Option<FlshSettings>)>,
    pi_routing: Option<(AgentKind, Option<FlshSettings>)>,
    pi_shared: Option<(AgentKind, pi_settings::Entries)>,
}

impl Settings {
    /// Takes `settings` in place of the ones before.
    pub(super) fn set(&self, settings: AgentSettings) {
        let harnesses: HashMap<String, HarnessConfig> = settings
            .harnesses
            .into_iter()
            .map(|config| (config.agent.clone(), config))
            .collect();
        log::info!(
            "harness settings: {} harnesses, {} off, flsh settings {}",
            harnesses.len(),
            harnesses.values().filter(|config| !config.enabled).count(),
            if settings.flsh.is_some() {
                "set"
            } else {
                "unset"
            },
        );
        let version = {
            let mut saved = lock(&self.saved);
            saved.harnesses = harnesses;
            saved.flsh = settings.flsh;
            saved.pi = settings.pi;
            saved.version = saved.version.wrapping_add(1);
            saved.version
        };
        self.changed.send_replace(version);
    }

    pub(super) fn changed(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn version(&self) -> u64 {
        lock(&self.saved).version
    }

    /// The settings now, as `set` took them.
    pub(super) fn current(&self) -> AgentSettings {
        let saved = lock(&self.saved);
        let mut harnesses: Vec<HarnessConfig> = saved.harnesses.values().cloned().collect();
        harnesses.sort_by(|a, b| a.agent.cmp(&b.agent));
        AgentSettings {
            harnesses,
            flsh: saved.flsh.clone(),
            pi: saved.pi.clone(),
        }
    }

    /// Writes the user's flsh settings into the config `kind` (as
    /// `configured` gives it) reads, before it starts: all of them for
    /// flsh, the routing for pi and omp. flsh gets its default stream
    /// timeout on hosts without saved settings.
    pub(super) async fn prepare(&self, kind: &AgentKind) -> Result<()> {
        let name = &kind.name;
        let config_dir = |dir: Option<PathBuf>| {
            dir.with_context(|| format!("{name}'s config folder is not known"))
        };
        let (settings, shared) = {
            let saved = lock(&self.saved);
            (saved.flsh.clone(), saved.pi.clone())
        };
        let write = if AgentSlug::FLSH == name.as_str() {
            let dir = config_dir(flsh_dir_of(kind))?;
            tokio::task::spawn_blocking(move || flsh_config::apply(&dir, settings.as_ref()))
        } else if AgentSlug::PI == name.as_str() {
            let dir = match pi_dir_of(kind) {
                Some(dir) => dir,
                None if settings.is_none() => return Ok(()),
                None => config_dir(None)?,
            };
            let routing = match settings {
                Some(settings) if flsh_config::pi::has_vendor_wildcards(&settings) => Some((
                    settings,
                    flsh_config::pi::list_openrouter_models(kind, dirs::home_dir().as_deref())
                        .await,
                )),
                Some(settings) => Some((settings, Some(Vec::new()))),
                None => None,
            };
            tokio::task::spawn_blocking(move || {
                // The shared settings are not worth a pi that does not start.
                if let Err(e) = pi_settings::reconcile(&dir, &shared) {
                    log::warn!("pi's shared settings were not written: {e:#}");
                }

                match routing {
                    Some((settings, models)) => {
                        flsh_config::pi::apply(&dir, &settings, models.as_deref())
                    }
                    None => Ok(()),
                }
            })
        } else if AgentSlug::OMP == name.as_str() {
            let dir = match omp_dir_of(kind) {
                Some(dir) => dir,
                None if settings.is_none() => return Ok(()),
                None => config_dir(None)?,
            };
            tokio::task::spawn_blocking(move || flsh_config::omp::apply(&dir, settings.as_ref()))
        } else {
            return Ok(());
        };

        write
            .await
            .context("writing the agent's settings stopped")?
            .with_context(|| format!("Beep's settings could not be written to {name}'s config"))
    }

    /// Writes flsh's `config.toml`, omp's `models.yml` and `.env`, and pi's
    /// `models.json` and `settings.json` under `home` for the runnable
    /// `kinds` whose config inputs changed since `synced`.
    pub(super) async fn sync_configs(
        &self,
        kinds: &[AgentKind],
        home: &Path,
        synced: &mut SyncedConfigs,
    ) {
        let (flsh_settings, pi_entries) = {
            let saved = lock(&self.saved);
            (saved.flsh.clone(), saved.pi.clone())
        };

        let configured_for = |slug: AgentSlug| {
            kinds
                .iter()
                .find(|kind| slug == kind.name.as_str() && !in_wsl(kind))
                .and_then(|kind| self.configured(kind).ok())
        };

        match configured_for(AgentSlug::FLSH) {
            Some(kind) => {
                let target = (kind, flsh_settings.clone());

                if synced.flsh.as_ref() != Some(&target)
                    && let Some(dir) = flsh_dir_in(&target.0, Some(home))
                {
                    let settings = target.1.clone();
                    match tokio::task::spawn_blocking(move || {
                        flsh_config::apply(&dir, settings.as_ref())
                    })
                    .await
                    {
                        Ok(Ok(())) => synced.flsh = Some(target),
                        Ok(Err(e)) => {
                            log::warn!(
                                "Beep's settings could not be written to flsh's config: {e:#}"
                            );
                        }
                        Err(e) => log::warn!("writing flsh's settings stopped: {e}"),
                    }
                }
            }
            None => synced.flsh = None,
        }

        match configured_for(AgentSlug::OMP) {
            Some(kind) => {
                let target = (kind, flsh_settings.clone());

                if synced.omp_routing.as_ref() != Some(&target)
                    && let Some(dir) = omp_dir_in(&target.0, Some(home))
                {
                    let settings = target.1.clone();
                    match tokio::task::spawn_blocking(move || {
                        flsh_config::omp::apply(&dir, settings.as_ref())
                    })
                    .await
                    {
                        Ok(Ok(())) => synced.omp_routing = Some(target),
                        Ok(Err(e)) => {
                            log::warn!(
                                "Beep's settings could not be written to omp's config: {e:#}"
                            );
                        }
                        Err(e) => log::warn!("writing omp's settings stopped: {e}"),
                    }
                }
            }
            None => synced.omp_routing = None,
        }

        match configured_for(AgentSlug::PI) {
            Some(kind) => {
                let Some(dir) = pi_dir_in(&kind, Some(home)) else {
                    return;
                };

                let shared_target = (kind.clone(), pi_entries);
                if synced.pi_shared.as_ref() != Some(&shared_target) {
                    let shared_dir = dir.clone();
                    let entries = shared_target.1.clone();
                    match tokio::task::spawn_blocking(move || {
                        pi_settings::reconcile(&shared_dir, &entries)
                    })
                    .await
                    {
                        Ok(Ok(_)) => synced.pi_shared = Some(shared_target),
                        Ok(Err(e)) => log::warn!("pi's shared settings were not written: {e:#}"),
                        Err(e) => log::warn!("writing pi's shared settings stopped: {e}"),
                    }
                }

                let routing_target = (kind, flsh_settings);
                if synced.pi_routing.as_ref() != Some(&routing_target) {
                    match routing_target.1.clone() {
                        Some(settings) => {
                            let models = if flsh_config::pi::has_vendor_wildcards(&settings) {
                                flsh_config::pi::list_openrouter_models(
                                    &routing_target.0,
                                    Some(home),
                                )
                                .await
                            } else {
                                Some(Vec::new())
                            };
                            match tokio::task::spawn_blocking(move || {
                                flsh_config::pi::apply(&dir, &settings, models.as_deref())
                            })
                            .await
                            {
                                Ok(Ok(())) => synced.pi_routing = Some(routing_target),
                                Ok(Err(e)) => {
                                    log::warn!(
                                        "Beep's settings could not be written to pi's config: {e:#}"
                                    );
                                }
                                Err(e) => log::warn!("writing pi's settings stopped: {e}"),
                            }
                        }
                        None => synced.pi_routing = Some(routing_target),
                    }
                }
            }
            None => {
                synced.pi_routing = None;
                synced.pi_shared = None;
            }
        }
    }

    /// How `kind` starts with the user's settings; an error when they
    /// turned it off. OpenCode gets the OpenRouter routing in its config
    /// variable, unless the user set that variable themselves.
    pub(super) fn configured(&self, kind: &AgentKind) -> Result<AgentKind> {
        let saved = lock(&self.saved);
        let mut kind = match saved.harnesses.get(&kind.name) {
            Some(config) => {
                ensure!(
                    config.enabled,
                    "{} is turned off on this machine",
                    kind.name
                );
                configure(kind, config)
            }
            None => kind.clone(),
        };

        if AgentSlug::OPENCODE == kind.name.as_str()
            && !kind.env.contains_key(OPENCODE_CONFIG)
            && std::env::var_os(OPENCODE_CONFIG).is_none()
            && let Some(config) = saved.flsh.as_ref().and_then(opencode_config)
        {
            kind.env.insert(OPENCODE_CONFIG.to_owned(), config);
        }

        Ok(kind)
    }

    fn get(&self, agent: &str) -> Option<HarnessConfig> {
        lock(&self.saved).harnesses.get(agent).cloned()
    }
}

/// `kind` with `config` applied: its program swapped, its home variable
/// and env vars set, and its arguments added after the node's own. With the
/// `Direct` driver the node's own bridge runs the CLI; the program and
/// arguments set for its adapter do not apply. An agent found without its
/// adapter stays on the bridge unless an adapter program is set.
fn configure(kind: &AgentKind, config: &HarnessConfig) -> AgentKind {
    let direct = match config.driver {
        HarnessDriver::Direct => direct(kind),
        _ if in_wsl(kind) => Some(kind.clone()),
        HarnessDriver::Acp | HarnessDriver::Other => None,
    };
    let adapter = direct.is_none();
    let mut kind = direct.unwrap_or_else(|| kind.clone());

    if adapter {
        let program = config.program.as_deref().map(str::trim);
        if let Some(program) = program
            && !program.is_empty()
        {
            kind.program = program.to_owned();
            kind.bridge = None;
        }

        if kind.bridge.is_none() {
            // Grok takes its options before the `stdio` that ends its line.
            let at = match kind.args.last() {
                Some(last) if kind.name == "grok" && last == "stdio" => kind.args.len() - 1,
                _ => kind.args.len(),
            };
            kind.args.splice(at..at, config.args.iter().cloned());
        }
    }

    // A home set for Windows is no path inside WSL.
    if let (Some(home), Some(known), false) = (
        config.home.as_deref().filter(|h| !h.trim().is_empty()),
        harness(&kind.name),
        in_wsl(&kind),
    ) {
        kind.env
            .insert(known.home_var.to_owned(), expand_home(home.trim()));
    }
    kind.default_model.clone_from(&config.default_model);
    kind.compact = config.compact;
    kind.compact_models.clone_from(&config.compact_models);

    for var in &config.env {
        kind.env
            .insert(var.name.clone(), var.value.expose().to_owned());
    }

    kind
}

/// `path` with a leading `~` for the home folder.
fn expand_home(path: &str) -> String {
    let rest = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') => rest,
        _ => return path.to_owned(),
    };

    match dirs::home_dir() {
        Some(home) => format!("{}{rest}", home.display()),
        None => path.to_owned(),
    }
}

/// The newest versions published, by npm package, kept a while.
#[derive(Default)]
pub(super) struct Latest {
    found: Mutex<LatestFound>,
    /// Last full harness probe, reused while fresh when `refresh` is false.
    report: Mutex<Option<CachedReport>>,
    /// Serializes full harness probes so concurrent callers share one probe.
    probing: AsyncMutex<()>,
    /// flsh publishes releases outside npm.
    flsh: beep_mesh::machine::releases::ToolReleases,
    /// One update at a time: two installs of one package would race.
    updating: AsyncMutex<()>,
    /// npm's global folders, looked up once.
    npm_global: OnceCell<Option<install::NpmGlobal>>,
    /// Counts the lookups of newest versions, so a follower wakes on each.
    checked: watch::Sender<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReportKey {
    settings_version: u64,
    kinds: Vec<(String, String)>,
}

impl ReportKey {
    fn of(kinds: &[AgentKind], settings: &Settings) -> Self {
        Self {
            settings_version: settings.version(),
            kinds: kinds
                .iter()
                .map(|kind| (kind.name.clone(), kind.program.clone()))
                .collect(),
        }
    }
}

struct CachedReport {
    key: ReportKey,
    report: HarnessReport,
    at: Instant,
}

#[derive(Default)]
struct LatestFound {
    versions: HashMap<&'static str, String>,
    at: Option<Instant>,
    /// Unix seconds of `at`.
    checked_at: u64,
}

impl Latest {
    fn cached_report(&self, key: &ReportKey, ttl: Duration) -> Option<HarnessReport> {
        let cached = lock(&self.report);
        let entry = cached.as_ref()?;
        (entry.key == *key && entry.at.elapsed() < ttl).then(|| entry.report.clone())
    }

    fn store_report(&self, key: ReportKey, report: HarnessReport) {
        *lock(&self.report) = Some(CachedReport {
            key,
            report,
            at: Instant::now(),
        });
    }

    /// Drops any cached harness probe so the next report re-probes CLIs and sign-ins.
    pub(super) fn invalidate_report(&self) {
        *lock(&self.report) = None;
    }
    /// What the node knows of npm: whether it is there, and its global
    /// folders.
    async fn npm(&self) -> install::Npm {
        if which::which_in("npm", spawn_env::search_path().as_ref(), "/").is_err() {
            return install::Npm::default();
        }

        let global = self
            .npm_global
            .get_or_init(|| async {
                let prefix = output("npm", &["prefix", "-g"]).await?;
                let prefix = prefix
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())?;
                Some(install::NpmGlobal::from(std::path::Path::new(prefix)))
            })
            .await
            .clone();
        install::Npm {
            found: true,
            global,
        }
    }

    /// The newest version of each of `packages`, looked up again when
    /// `refresh` says so or the last look is old. Gives when that was.
    async fn versions(
        &self,
        packages: &[&'static str],
        refresh: bool,
    ) -> (HashMap<&'static str, String>, u64) {
        {
            let found = lock(&self.found);
            let fresh = found.at.is_some_and(|at| at.elapsed() < LATEST_FOR);
            let all = packages.iter().all(|p| found.versions.contains_key(p));

            if !refresh && fresh && all {
                return (found.versions.clone(), found.checked_at);
            }
        }
        let npm = find("npm");
        let http = beep_proto::https::client()
            .timeout(NPM_TIMEOUT)
            .build()
            .ok();
        let looked = futures::future::join_all(packages.iter().map(|package| {
            let http = http.as_ref();
            let npm = npm.as_deref();
            async move {
                let version = if let Some(npm) = npm {
                    timeout(NPM_TIMEOUT, output(npm, &["view", package, "version"]))
                        .await
                        .ok()
                        .flatten()
                        .as_deref()
                        .and_then(parse_version)
                } else if let Some(http) = http {
                    registry_version(http, package).await
                } else {
                    None
                };
                (*package, version)
            }
        }))
        .await;
        let mut found = lock(&self.found);

        for (package, version) in looked {
            if let Some(version) = version {
                found.versions.insert(package, version);
            }
        }

        found.at = Some(Instant::now());
        found.checked_at = unix_now();
        let result = (found.versions.clone(), found.checked_at);
        drop(found);
        self.checked.send_modify(|count| *count += 1);
        result
    }

    /// Changes each time the newest versions were looked up.
    pub(super) fn checked(&self) -> watch::Receiver<u64> {
        self.checked.subscribe()
    }
}

/// The public npm registry also lists releases when npm is not installed.
async fn registry_version(http: &Client, package: &str) -> Option<String> {
    let package = package.replace('/', "%2F");
    let response = http
        .get(format!("https://registry.npmjs.org/{package}/latest"))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let body = response.text().await.ok()?;
    let metadata: serde_json::Value = serde_json::from_str(&body).ok()?;
    parse_version(metadata.get("version")?.as_str()?)
}

pub(super) use locate::probed as find;

/// What the node knows of how `agent` is installed and runs.
struct Found {
    agent: String,
    cli: Option<PathBuf>,
    /// The node's own way to start it, when it can.
    kind: Option<AgentKind>,
}

/// The harnesses Beep knows, then any other `kinds` holds.
fn found(kinds: &[AgentKind]) -> Vec<Found> {
    found_with(kinds, &find)
}

fn found_with(kinds: &[AgentKind], locate: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<Found> {
    let known = HARNESSES.iter().map(|harness| harness.agent);
    let extra = kinds
        .iter()
        .map(|kind| kind.name.as_str())
        .filter(|name| harness(name).is_none());
    known
        .chain(extra)
        .map(|agent| Found {
            agent: agent.to_owned(),
            cli: locate(agent),
            kind: kinds.iter().find(|kind| kind.name == agent).cloned(),
        })
        .collect()
}

/// The npm package of `agent`'s ACP adapter, when it has one.
fn adapter_package(agent: &str) -> Option<&'static str> {
    KNOWN
        .iter()
        .find(|known| known.name == agent)
        .and_then(|known| match known.adapter {
            Adapter::Npm { package, .. } => Some(package),
            Adapter::Flags(_) => None,
        })
}

/// The commands that install `found` when it is missing and update it
/// after, in the order to try them.
fn update_steps(
    found: &Found,
    npm: &install::Npm,
    locate: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<install::Step> {
    // Its ACP adapter goes along when npm installed that too.
    let npm_adapter = adapter_package(&found.agent).filter(|_| {
        found
            .kind
            .as_ref()
            .filter(|kind| kind.program != "npx")
            .and_then(|kind| locate(&kind.program))
            .is_some_and(|bin| {
                install::method(&found.agent, &bin, npm) == Some(install::Method::Npm)
            })
    });
    let target = install::Target {
        agent: &found.agent,
        cli: found.cli.as_deref(),
        npm_adapter,
    };
    install::plan(&target, npm)
}

/// Refreshes the versions of installed harnesses without probing sign-ins.
pub(super) async fn refresh_versions(kinds: &[AgentKind], latest: &Latest) {
    latest.versions(&npm_packages(&found(kinds)), false).await;
}

/// The npm packages of the installed harnesses that have one.
fn npm_packages(found: &[Found]) -> Vec<&'static str> {
    found
        .iter()
        .filter(|found| found.cli.is_some())
        .filter_map(|found| harness(&found.agent)?.npm)
        .collect()
}

/// An npm agent's installed version beside the newest one found, for the
/// node's own patch updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentVersion {
    pub agent: String,
    pub version: String,
    pub latest: String,
    /// npm installed it, so npm may update it.
    pub npm: bool,
}

/// The installed agents that have an npm package, with their `--version`
/// and the newest version already found. No sign-in is read and nothing is
/// looked up.
pub(super) async fn agent_versions(kinds: &[AgentKind], latest: &Latest) -> Vec<AgentVersion> {
    let found = found(kinds);
    let npm = latest.npm().await;
    let newest = lock(&latest.found).versions.clone();
    let rows = found.iter().filter_map(|item| {
        let cli = item.cli.as_deref()?;
        let latest = newest.get(harness(&item.agent)?.npm?)?.clone();

        Some((item, cli, latest))
    });
    let npm = &npm;

    futures::future::join_all(rows.map(|(item, cli, latest)| async move {
        let text = timeout(STATUS_TIMEOUT, output(cli, &["--version"]))
            .await
            .ok()
            .flatten()?;

        Some(AgentVersion {
            agent: item.agent.clone(),
            version: parse_version(&text)?,
            latest,
            npm: install::method(&item.agent, cli, npm) == Some(install::Method::Npm),
        })
    }))
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// What the node finds of every harness, with the newest versions and
/// sign-in status looked up again when `refresh` says so or the cached
/// report is stale.
pub(super) async fn report_with(
    kinds: &[AgentKind],
    settings: &Settings,
    latest: &Latest,
    refresh: bool,
    locate: impl Fn(&str) -> Option<PathBuf> + Sync,
) -> HarnessReport {
    let key = ReportKey::of(kinds, settings);

    if !refresh && let Some(cached) = latest.cached_report(&key, REPORT_FOR) {
        return cached;
    }

    let _probe = latest.probing.lock().await;

    if !refresh && let Some(cached) = latest.cached_report(&key, REPORT_FOR) {
        return cached;
    }

    let found = found_with(kinds, &locate);
    let npm = latest.npm().await;
    let packages = npm_packages(&found);
    let flsh_installed = found
        .iter()
        .any(|item| AgentSlug::FLSH == item.agent.as_str() && item.cli.is_some());
    let ((newest, checked_at), flsh, harnesses) = tokio::join!(
        latest.versions(&packages, refresh),
        async {
            if flsh_installed {
                latest
                    .flsh
                    .latest(beep_proto::node::tool_update::Tool::Flsh)
                    .await
            } else {
                None
            }
        },
        futures::future::join_all(found.iter().map(|found| info(
            found,
            settings.get(&found.agent),
            &npm,
            &locate,
        )))
    );
    let harnesses = harnesses
        .into_iter()
        .map(|mut info| {
            info.latest = if AgentSlug::FLSH == info.agent.as_str() {
                flsh.clone()
            } else {
                harness(&info.agent)
                    .and_then(|known| known.npm)
                    .and_then(|package| newest.get(package).cloned())
            };
            info
        })
        .collect();
    let report = HarnessReport {
        harnesses,
        checked_at,
    };
    latest.store_report(key, report.clone());
    report
}

/// One harness as the node finds it, its sign-in read with `config`'s
/// home and env vars.
async fn info(
    found: &Found,
    config: Option<HarnessConfig>,
    npm: &install::Npm,
    locate: &(dyn Fn(&str) -> Option<PathBuf> + Sync),
) -> HarnessInfo {
    let install = update_steps(found, npm, locate)
        .first()
        .map(ToString::to_string);
    let Some(cli) = &found.cli else {
        return HarnessInfo {
            agent: found.agent.clone(),
            installed: false,
            runnable: found.kind.is_some(),
            install,
            ..HarnessInfo::default()
        };
    };
    let version = output(cli, &["--version"])
        .await
        .as_deref()
        .and_then(parse_version);
    let program = found.kind.as_ref().map(|kind| {
        locate(&kind.program).map_or_else(|| kind.program.clone(), |p| p.display().to_string())
    });
    let base = found.kind.clone().unwrap_or_else(|| AgentKind {
        name: found.agent.clone(),
        program: cli.display().to_string(),
        args: Vec::new(),
        env: Default::default(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    });
    let kind = match &config {
        Some(config) => configure(&base, config),
        None => base,
    };
    let sign_in = sign_in(&found.agent, cli, &kind).await;
    HarnessInfo {
        agent: found.agent.clone(),
        installed: true,
        runnable: found.kind.is_some(),
        version,
        latest: None,
        cli_path: Some(cli.display().to_string()),
        program,
        signed_in: sign_in.signed_in,
        account: sign_in.account,
        plan: sign_in.plan,
        install,
    }
}

#[derive(Default)]
struct SignIn {
    signed_in: Option<bool>,
    account: Option<String>,
    plan: Option<String>,
}

/// How `agent` signs in, read with its status command where it has one.
async fn sign_in(agent: &str, cli: &std::path::Path, kind: &AgentKind) -> SignIn {
    if agent == "omp" {
        let dir = omp_data_dir_of(kind);
        let stored = match dir {
            Some(dir) => {
                tokio::task::spawn_blocking(move || crate::logs::found::omp::has_credentials(&dir))
                    .await
                    .unwrap_or(false)
            }
            None => false,
        };
        return SignIn {
            signed_in: Some(stored || spawn_env::has_key_for("omp")),
            ..SignIn::default()
        };
    }

    let args: &[&str] = match agent {
        "claude" => &["auth", "status"],
        "codex" => &["login", "status"],
        "opencode" => &["auth", "list"],
        "agy" | "grok" => &["models"],
        _ => return SignIn::default(),
    };
    let mut command = crate::process::command(cli);
    spawn_env::apply(&mut command, Scope::Agent(None));
    beside(&mut command, cli);
    command
        .args(args)
        .envs(&kind.env)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    // `grok models` says it is signed out when its token has expired, then
    // refreshes it: only a second answer counts.
    let tries = if agent == "grok" { 2 } else { 1 };
    let mut found = SignIn::default();

    for _ in 0..tries {
        let Ok(Ok(out)) = timeout(STATUS_TIMEOUT, command.output()).await else {
            return SignIn::default();
        };
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        found = read_sign_in(agent, out.status.success(), &text);

        if found.signed_in == Some(true) {
            break;
        }
    }

    found
}

/// What a status command's exit and output say of the sign-in.
fn read_sign_in(agent: &str, ok: bool, text: &str) -> SignIn {
    match agent {
        "claude" => {
            let signed_in = ok && claude_logged_in(text) != Some(false);
            let json: Option<serde_json::Value> = serde_json::from_str(text).ok();
            let field = |name: &str| {
                json.as_ref()
                    .and_then(|json| json.get(name)?.as_str().map(str::to_owned))
            };
            SignIn {
                signed_in: Some(signed_in),
                account: field("email").filter(|_| signed_in),
                plan: field("subscriptionType").filter(|_| signed_in),
            }
        }
        "codex" => SignIn {
            signed_in: Some(ok && !text.contains("Not logged in")),
            ..SignIn::default()
        },
        "agy" => SignIn {
            signed_in: Some(ok),
            ..SignIn::default()
        },
        "grok" => SignIn {
            signed_in: Some(ok && grok_logged_in(text) != Some(false)),
            ..SignIn::default()
        },
        "opencode" => SignIn {
            signed_in: Some(ok && opencode_logged_in(text) != Some(false)),
            ..SignIn::default()
        },
        _ => SignIn::default(),
    }
}

/// Installs or updates `agent` with the installer it came from, and with
/// its own updater when that fails.
///
/// With `pin`, only that release of its npm package is installed, and only
/// when npm installed the agent: the node's own patch updates.
pub(super) async fn update(
    kinds: &[AgentKind],
    latest: &Latest,
    agent: &str,
    pin: Option<&str>,
) -> Result<()> {
    let _one = latest.updating.lock().await;
    if let Some(version) = pin {
        let package = harness(agent)
            .and_then(|known| known.npm)
            .with_context(|| format!("{agent} is not an npm package"))?;
        let found = found(kinds)
            .into_iter()
            .find(|found| found.agent == agent)
            .with_context(|| format!("this node knows no agent {agent}"))?;
        let npm = latest.npm().await;
        let cli = found
            .cli
            .as_deref()
            .with_context(|| format!("{agent} is not installed"))?;
        ensure!(
            npm.found && install::method(agent, cli, &npm) == Some(install::Method::Npm),
            "{agent} was not installed with npm"
        );
        let step = install::pinned(package, version)?;
        let result = install::run(&install::Processes, agent, &[step], UPDATE_TIMEOUT).await;
        if result.is_ok() {
            update_extensions(agent, Some(cli)).await;
        }
        latest.invalidate_report();
        return result;
    }
    if AgentSlug::FLSH == agent {
        let result = crate::machine::provision::install_flsh().await.map(|_| ());
        latest.invalidate_report();
        return result;
    }
    let found = found(kinds)
        .into_iter()
        .find(|found| found.agent == agent)
        .with_context(|| format!("this node knows no agent {agent}"))?;
    let steps = update_steps(&found, &latest.npm().await, &find);
    let result = install::run(&install::Processes, agent, &steps, UPDATE_TIMEOUT).await;
    if result.is_ok() {
        update_extensions(agent, found.cli.as_deref()).await;
    }
    latest.invalidate_report();
    result
}

/// Brings `agent`'s extensions to the releases that match the one just
/// installed. A failure leaves the update itself done.
async fn update_extensions(agent: &str, cli: Option<&Path>) {
    let Some(step) = cli.and_then(|cli| install::extensions(agent, cli)) else {
        return;
    };

    if let Err(e) = install::run(&install::Processes, agent, &[step], UPDATE_TIMEOUT).await {
        log::warn!("updating {agent}'s extensions failed: {e:#}");
    }
}

#[cfg(test)]
#[path = "../../tests/agents_harnesses.rs"]
mod tests;
