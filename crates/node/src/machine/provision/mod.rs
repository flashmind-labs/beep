//! Readies the machine for Beep's agents: `Provision` installs `gh`, `teacli`,
//! `flsh` (in `~/.local/bin`) and Beep's skills, and `Provision::apply` hands the processes the
//! node starts the user's credentials, kept in memory.

mod kache;
mod setup;
mod skills;
mod teacli;
mod tools;

pub use skills::beep_dir as skills_dir;
pub(crate) use skills::{brief as skills_brief, installed_by_beep};
pub(crate) use tools::{curl, listed_sha256, remove_dir, unpack, verify};

use crate::{AsyncMutex, lock, machine::env::locate, process::spawn_env};
use anyhow::{Context, Result};
use beep_proto::node::events::Topic;
use beep_proto::node::{
    ForgejoLogin, LinkRx, LinkTx, MachineCredentials,
    setup::{Need, Reply as SetupReply, Request as SetupRequest},
    tool_update::{Available, Check, Reply, Request, Tool},
};
use beep_proto::watched;
use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    fmt::Display,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Notify, OwnedMutexGuard, watch},
    task::spawn_blocking,
};
use tokio_util::task::AbortOnDropHandle;

/// The topic that says `Provision::updatable` changed.
pub(crate) const UPDATES_TOPIC: &str = "tool-updates";

/// What the node readies on the machine, made once per node process.
pub struct Provision {
    dir: PathBuf,
    /// The Forgejo servers from the last credentials, for when teacli is
    /// installed after they came.
    forgejo: Mutex<Vec<ForgejoLogin>>,
    /// Held while teacli's config is written, so two writes never mix.
    teacli: AsyncMutex<()>,
    /// Held while a tool is installed, so two installs of one tool never share
    /// its download folder. Installs of different tools run together.
    installing: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    updates: watch::Sender<Option<Vec<Available>>>,
    recheck: Notify,
}

impl Provision {
    /// The provisioning for a node whose folder is `dir`. Processes started from
    /// now on find the tools it installs.
    pub fn new(dir: &Path) -> Arc<Self> {
        let provision = Self {
            dir: dir.to_owned(),
            forgejo: Mutex::default(),
            teacli: AsyncMutex::new(()),
            installing: Mutex::default(),
            updates: watch::channel(None).0,
            recheck: Notify::new(),
        };
        spawn_env::set_path(provision.tool_dirs());
        Arc::new(provision)
    }

    /// The lock of `tool`, taken while it is installed.
    async fn installing(&self, tool: impl Display) -> OwnedMutexGuard<()> {
        self.install_lock(tool).lock_owned().await
    }

    fn install_lock(&self, tool: impl Display) -> Arc<AsyncMutex<()>> {
        lock(&self.installing)
            .entry(tool.to_string())
            .or_default()
            .clone()
    }

    /// The node's own folder.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    fn bin(&self) -> PathBuf {
        self.dir.join("bin")
    }

    /// Where flsh goes: the user's `~/.local/bin`, else the node's `bin`
    /// when there is no home folder.
    fn flsh_bin(&self) -> PathBuf {
        dirs::home_dir().map_or_else(|| self.bin(), |home| tools::flsh_bin(&home))
    }

    /// The folder `tool` is installed in.
    fn bin_of(&self, tool: Tool) -> PathBuf {
        match tool {
            Tool::Flsh => self.flsh_bin(),
            Tool::Teacli => self.local_teacli_bin().unwrap_or_else(|| self.bin()),
            Tool::Gh => self.bin(),
        }
    }

    fn local_teacli_bin(&self) -> Option<PathBuf> {
        let bin = self.flsh_bin();
        which::which_in("teacli", Some(&bin), "/").ok()?;
        Some(bin)
    }

    /// Clears stale shared logins, then
    /// installs the skills, then each missing tool in turn, in the
    /// background. A failure is logged and the node goes on without it.
    /// Dropping the handle stops the work.
    pub fn start(self: &Arc<Self>) -> AbortOnDropHandle<()> {
        let provision = self.clone();
        AbortOnDropHandle::new(tokio::spawn(async move {
            let downloads = !crate::under_test();
            let checks = provision.clone();
            let _checks = downloads.then(|| {
                AbortOnDropHandle::new(tokio::spawn(async move { checks.check_loop().await }))
            });
            // Tokens wait for the mesh: a node that stopped while they
            // were revoked must not keep using them.
            provision.configure_teacli().await;
            let (bin, flsh_bin) = (provision.bin(), provision.flsh_bin());

            match spawn_blocking(move || tools::settle_flsh(&bin, &flsh_bin)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => log::warn!("flsh not moved out of the node's folder: {e}"),
                Err(e) => log::warn!("moving flsh failed: {e}"),
            }
            let dir = provision.dir.clone();

            match spawn_blocking(move || install_skills(&dir)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => log::warn!("agent skills not installed: {e:#}"),
                Err(e) => log::warn!("installing agent skills failed: {e}"),
            }

            if downloads && provision.install_tools().await {
                provision.configure_teacli().await;
                provision.notify_changed();
                provision.recheck.notify_one();
            }
            std::future::pending::<()>().await;
        }))
    }

    async fn check_loop(&self) {
        // One lookup table per tool: a table holds its lock across the
        // lookup, so a shared one would run the tools' lookups in turn.
        let releases: Vec<_> = Tool::ALL
            .into_iter()
            .map(|tool| (tool, beep_mesh::machine::releases::ToolReleases::default()))
            .collect();
        let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        interval.tick().await;

        loop {
            let (installed, _) =
                crate::machine::env::probe_tools(crate::machine::env::ToolScope::Updatable).await;
            // Each tool's latest release is looked up together, then published once.
            let lookups = releases.iter().filter_map(|(tool, releases)| {
                let tool = *tool;
                let name: &str = tool.into();
                let version = installed
                    .iter()
                    .find(|item| item.name == name)
                    .and_then(|item| item.version.clone())?;

                Some(async move {
                    let latest = releases.latest(tool).await?;

                    beep_proto::node::harness::is_newer(&latest, &version).then_some(Available {
                        tool,
                        version,
                        latest,
                    })
                })
            });
            let updates: Vec<_> = futures::future::join_all(lookups)
                .await
                .into_iter()
                .flatten()
                .collect();

            self.publish(updates);
            tokio::select! {
                _ = interval.tick() => {},
                _ = self.recheck.notified() => {},
            }
        }
    }

    /// Keeps `updates` as the latest check and says so on the `tool-updates`
    /// topic when it differs from the one before. Returns whether it did.
    fn publish(&self, updates: Vec<Available>) -> bool {
        let changed = self.updates.send_if_modified(|known| {
            let changed = known.as_ref() != Some(&updates);
            *known = Some(updates);
            changed
        });

        if changed {
            crate::events::system().changed(Topic::new(UPDATES_TOPIC));
        }

        changed
    }

    /// The tools with a newer release, once the first check ended.
    pub(crate) fn updatable(&self) -> Option<Vec<Available>> {
        watched::read_sent(&self.updates, Clone::clone)
    }

    /// Whether the node may update `tool` on its own: this machine has a
    /// release of it, and the one the processes find is the node's own copy
    /// in `bin_of(tool)`, not one a package manager put there.
    pub(crate) fn owns(&self, tool: Tool) -> bool {
        let name: &str = tool.into();
        tools::has_release(tool)
            && locate::probed(name)
                .and_then(|path| {
                    Some((
                        path.parent()?.canonicalize().ok()?,
                        self.bin_of(tool).canonicalize().ok()?,
                    ))
                })
                .is_some_and(|(found, own)| found == own)
    }

    /// Changes when the check finds a different set of newer releases.
    pub(crate) fn updates(&self) -> watch::Receiver<Option<Vec<Available>>> {
        self.updates.subscribe()
    }

    pub(crate) async fn serve_tool_checks(&self, mut tx: LinkTx, mut rx: LinkRx) -> Result<()> {
        if rx.recv::<Check>().await?.is_some() {
            let mut updates = self.updates.subscribe();
            let available = tokio::time::timeout(Duration::from_secs(55), async {
                loop {
                    if let Some(available) = watched::read_and_update(&mut updates, Clone::clone) {
                        break available;
                    }

                    if updates.changed().await.is_err() {
                        break Vec::new();
                    }
                }
            })
            .await
            .unwrap_or_default();
            tx.send(&available).await?;
        }

        tx.finish().await
    }

    /// Installs kache separately so it never delays other tools, then sets it
    /// as Cargo's wrapper. Only where Cargo is. A kache the user installed is
    /// used instead. Beep's goes into a versioned folder of the user's own
    /// data, so it outlives this node's folder.
    pub fn start_kache(self: &Arc<Self>) -> AbortOnDropHandle<()> {
        let provision = self.clone();
        AbortOnDropHandle::new(tokio::spawn(async move {
            let home = dirs::home_dir();

            if locate::find("cargo", home.as_deref()).is_none() {
                return;
            }

            let Some(parent) = kache::parent() else {
                return;
            };
            let folder = kache::folder(&parent, tools::KACHE_VERSION);

            // A working kache the user installed is used as it is, not replaced.
            let kache = if kache::complete(&folder) {
                kache::program(&folder)
            } else if let Some(theirs) = user_kache(home.as_deref()).await {
                theirs
            } else {
                log::info!("installing kache");

                if !installed_ok("kache", install_kache(&folder).await) {
                    return;
                }

                provision.notify_changed();
                kache::program(&folder)
            };

            let set = spawn_blocking(move || kache::configure(&kache, &parent)).await;

            if let Err(e) = set.map_err(anyhow::Error::from).and_then(|done| done) {
                log::warn!("kache not set as Cargo's wrapper: {e:#}");
            }
        }))
    }

    /// Whether any tool was installed. The missing tools install together.
    async fn install_tools(&self) -> bool {
        let missing = |name| which::which_in(name, Some(self.tool_path()), "/").is_err();
        let pinned = tools::PINNED.iter().map(|tool| async move {
            let _one = self.installing(tool.name).await;

            if (tool.name == "teacli" && self.local_teacli_bin().is_some()) || !missing(tool.name) {
                return false;
            }

            log::info!("installing {}", tool.name);
            installed_ok(tool.name, tool.install(&self.bin()).await)
        });
        let flsh = async {
            let _one = self.installing(Tool::Flsh).await;

            if !missing("flsh") || tools::flsh_target(env::consts::OS, env::consts::ARCH).is_none()
            {
                return false;
            }

            log::info!("installing flsh");
            let result = tools::install_newest(Tool::Flsh, &self.flsh_bin()).await;
            installed_ok("flsh", result)
        };
        let (pinned, flsh) = futures::future::join(futures::future::join_all(pinned), flsh).await;

        flsh || pinned.into_iter().any(|installed| installed)
    }

    /// Serves one `tool-update/1` stream: installs the release the caller
    /// names, then has the machine probed again.
    pub(crate) async fn serve_updates(&self, mut tx: LinkTx, mut rx: LinkRx) -> Result<()> {
        let Some(Request::Install { tool, version }) = rx.recv::<Request>().await? else {
            return Ok(());
        };
        let reply = match self.update(tool, &version).await {
            Ok(()) => Reply::Installed {},
            Err(e) => {
                log::warn!("{tool} {version} not installed: {e:#}");
                Reply::Failed {
                    reason: format!("{e:#}"),
                }
            }
        };
        tx.send(&reply).await?;
        tx.finish().await
    }

    /// Serves one `setup/1` stream: installs what the desktop asks for,
    /// then has the machine probed again.
    pub(crate) async fn serve_setup(&self, mut tx: LinkTx, mut rx: LinkRx) -> Result<()> {
        let Some(SetupRequest::Install { need }) = rx.recv::<SetupRequest>().await? else {
            return Ok(());
        };
        let reply = self.set_up(need).await.unwrap_or_else(|e| {
            log::warn!("{need} not installed: {e:#}");
            SetupReply::Failed {
                reason: format!("{e:#}"),
            }
        });
        tx.send(&reply).await?;
        tx.finish().await
    }

    async fn set_up(&self, need: Need) -> Result<SetupReply> {
        let reply = {
            let _one = self.installing(need).await;
            log::info!("installing {need}");

            match need {
                Need::Node => {
                    setup::install_node(&self.dir).await?;
                    SetupReply::Installed {}
                }
                Need::Git => setup::install_git().await?,
            }
        };

        // Puts the folders it installed into on processes' PATH.
        self.configure_teacli().await;
        self.notify_changed();
        Ok(reply)
    }

    pub(crate) async fn update(&self, tool: Tool, version: &str) -> Result<()> {
        {
            let _one = self.installing(tool).await;
            log::info!("installing {tool} {version}");
            let path = tools::install_release(tool, version, &self.bin_of(tool)).await?;
            log::info!("installed {tool} {version} at {}", path.display());
        }
        if tool == Tool::Teacli {
            self.configure_teacli().await;
        }

        self.notify_changed();
        self.recheck.notify_one();
        Ok(())
    }

    /// Takes the user's credentials in place of the ones before. teacli gets its logins later
    /// while it is being installed: that takes minutes on a slow connection, and what else the
    /// mesh says, such as the projects to sync, does not wait for it.
    pub async fn apply(self: &Arc<Self>, credentials: MachineCredentials) {
        let MachineCredentials {
            env,
            forgejo,
            agents,
        } = credentials;
        log::info!(
            "credentials: {} env vars, {} Forgejo servers, {} agent accounts",
            env.len(),
            forgejo.len(),
            agents.len()
        );
        spawn_env::set_accounts(agents);
        spawn_env::set_vars(env);
        // A shared API key can change what the Sign-ins row says.
        crate::machine::env::changed();
        *lock(&self.forgejo) = forgejo;

        if let Ok(installing) = self.install_lock(Tool::Teacli).try_lock_owned() {
            self.write_teacli_logins(installing).await;
        } else {
            let provision = self.clone();
            tokio::spawn(async move { provision.configure_teacli().await });
        }
    }

    /// Drops the credentials, from memory and from teacli's config, when
    /// the node stops.
    pub async fn forget(&self) {
        spawn_env::set_accounts(Vec::new());
        spawn_env::set_vars(Vec::new());
        lock(&self.forgejo).clear();
        self.configure_teacli().await;
    }

    /// Wakes the machine's environment probe.
    fn notify_changed(&self) {
        crate::machine::env::changed();
    }

    /// Writes teacli's logins once no install of it runs.
    async fn configure_teacli(&self) {
        let installing = self.installing(Tool::Teacli).await;
        self.write_teacli_logins(installing).await;
    }

    /// Points teacli at the Forgejo servers, or back at the user's own
    /// config when there are none. The one place tokens reach disk: teacli
    /// reads them only from a config file.
    async fn write_teacli_logins(&self, _installing: OwnedMutexGuard<()>) {
        let _writing = self.teacli.lock().await;
        let logins = lock(&self.forgejo).clone();
        let dir = self.dir.clone();
        let local_bin = self.local_teacli_bin();
        let managed_bin = self.bin();
        let preferred_bin = local_bin.clone();
        let config = teacli::config_path(&dir);
        let configured = spawn_blocking(move || {
            if preferred_bin.is_some_and(|bin| bin != managed_bin) {
                let duplicate = managed_bin.join(format!("teacli{}", env::consts::EXE_SUFFIX));
                match fs::remove_file(duplicate) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => log::warn!("could not remove the duplicate node teacli: {err}"),
                }
            }
            teacli::configure(&dir, &config.context("missing teacli home")?, &logins)
        })
        .await
        .context("configuring teacli stopped");
        if let Ok(Err(e)) | Err(e) = configured {
            log::warn!("teacli not configured: {e:#}");
        }
        let mut path = Vec::new();
        path.extend(local_bin);
        path.extend(self.tool_dirs());
        spawn_env::set_path(path);
    }

    /// The node's `bin`, flsh's, then what the setup installed.
    fn tool_dirs(&self) -> Vec<PathBuf> {
        [self.bin(), self.flsh_bin()]
            .into_iter()
            .chain(setup::path_dirs(&self.dir))
            .collect()
    }

    /// The node's `bin`, flsh's, then the inherited `PATH`.
    fn tool_path(&self) -> OsString {
        let inherited = env::var_os("PATH").unwrap_or_default();
        let dirs = [self.bin(), self.flsh_bin()]
            .into_iter()
            .chain(env::split_paths(&inherited));
        env::join_paths(dirs).unwrap_or(inherited)
    }
}

/// The kache the user installed, when its engine is found too and it runs.
/// A version-manager shim with no version set, or a lone `kache`, would
/// break every Cargo build.
async fn user_kache(home: Option<&Path>) -> Option<PathBuf> {
    let kache = locate::find("kache", home)?;
    locate::find("kache-engine", home)?;

    let mut command = tokio::process::Command::new(&kache);
    command.arg("--version");

    if let Some(home) = home {
        command.current_dir(home);
    }

    match setup::run(command, "kache --version").await {
        Ok(()) => Some(kache),
        Err(e) => {
            log::info!("not using the installed kache: {e:#}");
            None
        }
    }
}

/// Installs kache into a `.partial` folder beside `folder` (the engine
/// first), then renames it to `folder`, so `folder` only exists complete.
async fn install_kache(folder: &Path) -> Result<PathBuf> {
    let mut partial = folder.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    remove_dir(&partial).await?;
    tools::KACHE.install(&partial).await?;
    // A folder left incomplete by an older run gives way.
    remove_dir(folder).await?;
    tokio::fs::rename(&partial, folder)
        .await
        .with_context(|| format!("moving kache into {}", folder.display()))?;

    Ok(kache::program(folder))
}

/// Installs the newest verified `flsh` release into `~/.local/bin`.
pub(crate) async fn install_flsh() -> Result<PathBuf> {
    let home = dirs::home_dir().context("no home folder")?;
    let bin = tools::flsh_bin(&home);
    let path = tools::install_newest(Tool::Flsh, &bin).await?;
    log::info!("installed flsh at {}", path.display());
    Ok(path)
}

/// Logs how installing `name` went; whether it was installed.
fn installed_ok(name: &str, result: Result<PathBuf>) -> bool {
    match result {
        Ok(path) => {
            log::info!("installed {name} at {}", path.display());
            true
        }
        Err(e) => {
            log::warn!("{name} not installed: {e:#}");
            false
        }
    }
}

/// Installs every skill into Beep's own skills folder, keeping the record
/// of what it wrote in the node's folder `node_dir`.
fn install_skills(node_dir: &Path) -> Result<()> {
    let beep = skills::beep_dir().context("no config folder")?;
    let mut installed = skills::Installed::load(&node_dir.join("installed-skills"))?;

    for skill in skills::SKILLS {
        let outcome = skills::install(&beep, skill, &mut installed)
            .with_context(|| format!("installing the {} skill", skill.name))?;
        log::debug!("skill {} in {}: {outcome:?}", skill.name, beep.display());
    }

    Ok(())
}

#[cfg(test)]
#[path = "../../tests/machine_provision.rs"]
mod tests;
