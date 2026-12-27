//! `sync/1` (see `beep_proto::node::sync`): keeps project folders in step
//! with the same project on the user's other machines.

use crate::{
    files::Folders,
    files::place::open_target,
    files::syncthing::{Managed, Syncthing},
    lock,
    membership::Membership,
    occupancy::Occupancy,
    protocol::{Protocol, Session},
};
use anyhow::{Context, Result, bail, ensure};
use beep_proto::node::{
    LinkRx, LinkTx,
    sync::{
        FOLDER_MISSING, Holding, Keep, PARENT_MISSING, PROTOCOL, Project, ProjectStatus, Refused,
        Reply, Request, Skipped,
    },
};
use futures::future::join_all;
use iroh::{EndpointAddr, EndpointId};
use iroh_blobs::Hash;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::oneshot,
    task::spawn_blocking,
    time::{Instant, sleep},
};
use tokio_util::task::AbortOnDropHandle;

mod actor;
mod disk;
mod gitconfig;
mod gitdir;
mod handoff;
mod ignored;
mod map;
#[cfg(test)]
#[path = "../../tests/files_sync_map_sim.rs"]
mod map_sim;
mod parts;
pub use parts::Pace;
mod peer;
mod progress;
mod project;
mod root;
mod rules;
mod scan;
mod syncthing;
mod watch;

use actor::{Entry, FAILED, Gate, Phase, Projects, Running, STOPPING, Source, halt};
pub(crate) use parts::{MAX_CONCURRENT_SCANS, Parts};
use peer::SyncPool;
pub(crate) use peer::{ALPN, serve::PeerHandler};
use project::Shared;
pub(crate) use rules::Rules;
use watch::{Key, Watcher};

/// How long a node has to be sure of what a project holds, when asked.
const HOLD_WAIT: Duration = Duration::from_secs(20);
/// How long a scan `Request::Rescan` asks for may take.
const RESCAN_LIMIT: Duration = Duration::from_secs(120);
/// The projects the server last named (which, where, with which peers),
/// kept so sync goes on while the server is down.
const CONFIG: &str = "projects.json";
/// There after `mark_restored`, until the next start saved every project as a new copy of
/// its list.
const RESTORED: &str = "restored";
/// The folder of the projects' states, in the one the transfers keep.
pub(crate) const STATES: &str = "sync";
/// How long a project dropped without `Request::DeleteIsSafe` stays listed. A desktop that
/// does not check for another copy before it deletes the folder waits 20 s for the project to
/// go and leaves the folder when it does not. Its 20 s start when its own link is up, and this
/// wait at the drop, so it is far longer.
const LEAVE_WAIT: Duration = Duration::from_secs(120);
/// How long a `Request::DeleteIsSafe` waits for the drop it is for.
const WORD_TTL: Duration = Duration::from_secs(20);

/// The projects as the server last set them.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Config {
    projects: Vec<Project>,
    /// Dropped and still listed: listed again by a start in the meantime.
    #[serde(default)]
    leaving: Vec<Project>,
}

struct Inner {
    /// The projects that opted in to automatic Git recovery.
    recoveries: Mutex<BTreeSet<String>>,
    /// Who works in which folder here, which a recovery asks before it
    /// stashes local edits.
    occupancy: Occupancy,
    parts: Parts,
    folders: Folders,
    /// Where the projects' state is kept.
    dir: PathBuf,
    watcher: Watcher,
    /// Every project's state.
    projects: Projects,
    syncthing: Syncthing,
    /// Checks the folders against Syncthing's every so often.
    checking: Mutex<Option<AbortOnDropHandle<()>>>,
    /// Ends the wait of each leaving project.
    waits: Mutex<BTreeMap<String, AbortOnDropHandle<()>>>,
    /// The projects whose next drop needs no wait, and since when.
    words: Mutex<BTreeMap<String, Instant>>,
    /// The mesh this node is in, once it is in one: it names the projects,
    /// and its device list says who may sync them.
    mesh: Membership,
    /// Shared `beep-sync/7` connection per peer across all synced projects.
    sync_pool: SyncPool,
}

/// What `Syncs::changes` hands out.
pub(crate) struct SyncChanges(tokio::sync::watch::Receiver<actor::Seen>);

impl SyncChanges {
    /// Returns when the projects changed since the last call.
    pub(crate) async fn changed(&mut self) {
        // The projects live as long as the node; a closed watch never wakes.
        if self.0.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// The node's synced projects.
#[derive(Clone)]
pub struct Syncs {
    inner: Arc<Inner>,
}

/// Says that the node whose transfers are kept in `dir` was put back from a backup. Its
/// next start gives every project's list a new name and keeps the list: it has handed out
/// change numbers since the backup that its peers remember, and would hand them out again
/// for other changes, which they would never ask for. `named` is what names the folder for
/// the caller, which the refusal of one with no sync says to check.
pub fn mark_restored(dir: &Path, named: &str) -> Result<()> {
    let dir = dir.join(STATES);
    // Made here, a wrong folder, as `sudo` gives, would pass for the node's.
    anyhow::ensure!(
        dir.is_dir(),
        "There is nothing to mark: {} does not exist, as on a node that never synced. Check {named}.",
        dir.display()
    );
    crate::fs::note::write(&dir.join(RESTORED), b"")
}

/// Does what `mark_restored` asked of the states in `dir`, before any of them syncs. With the
/// list kept the node acts as one that was off since the backup: the others' newer files
/// win and their deletes apply.
fn renew_if_restored(dir: &Path) -> Result<()> {
    let flag = dir.join(RESTORED);

    if !flag
        .try_exists()
        .with_context(|| format!("reading {}", flag.display()))?
    {
        return Ok(());
    }

    for entry in fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
        let file = entry?.path();

        if file
            .extension()
            .is_some_and(|extension| extension == "state")
        {
            project::renew_replica(&file)
                .with_context(|| format!("renewing {}", file.display()))?;
        }
    }

    log::info!("restored from a backup: every synced project is a new copy of its list");
    // Every list is new: a flag that stays only renews them again, which does no harm.
    if let Err(e) = fs::remove_file(&flag) {
        log::warn!("removing {}: {e}", flag.display());
    }

    Ok(())
}

/// Which state a project in `folder` keeps; another folder starts over.
fn key_of(name: &str, folder: &Path) -> Key {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.extend_from_slice(folder.as_os_str().as_encoded_bytes());
    let hash = Hash::new(&bytes);
    let mut key = [0; 8];
    key.copy_from_slice(&hash.as_bytes()[..8]);
    u64::from_be_bytes(key)
}

impl Syncs {
    /// Runs a change as a task of the syncs and waits for its end; says why
    /// when it did not end: the node is stopping, or the change failed.
    pub(super) async fn change<T, Fut>(
        &self,
        label: &'static str,
        change: impl FnOnce(Syncs) -> Fut,
    ) -> Result<T, &'static str>
    where
        T: Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let projects = &self.inner.projects;

        // A node that stops makes no more changes.
        if projects.closing() {
            return Err(STOPPING);
        }

        let (done, reply) = oneshot::channel();
        let work = crate::actor::job("sync", label, change(self.clone()));
        {
            let mut ops = lock(&projects.ops);

            while let Some(ended) = ops.try_join_next() {
                if let Err(e) = ended {
                    log::warn!("a change to the synced projects ended early: {e}");
                }
            }

            ops.spawn(async move {
                done.send(work.await).ok();
            });
        }

        reply
            .await
            .map_err(|_| if projects.closing() { STOPPING } else { FAILED })
    }

    /// Starts the projects saved in `dir`, as the server last set them,
    /// holding those `syncthing` keeps in step.
    pub(crate) async fn start(
        parts: Parts,
        folders: Folders,
        dir: PathBuf,
        syncthing: Syncthing,
        mesh: Membership,
        occupancy: Occupancy,
    ) -> Result<Self> {
        fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        renew_if_restored(&dir)?;
        let config = read_config(&dir)?;
        // Reading the watch budget walks `/proc`, which many test nodes at once cannot afford.
        let watcher = if crate::under_test() {
            Watcher::with_budget(None, None)
        } else {
            spawn_blocking(Watcher::new).await?
        };
        let syncs = Self {
            inner: Arc::new(Inner {
                parts,
                recoveries: Mutex::default(),
                occupancy,
                folders,
                dir,
                watcher,
                projects: Projects::default(),
                syncthing,
                checking: Mutex::default(),
                waits: Mutex::default(),
                words: Mutex::default(),
                mesh,
                sync_pool: SyncPool::default(),
            }),
        };

        // Listed before the saved list is applied, so its save keeps them.
        for project in &config.leaving {
            syncs.wait_out(project, Source::Saved);
        }

        for refused in syncs
            .configure_from(config.projects, Source::Saved, true)
            .await
        {
            log::warn!("not syncing {}: {}", refused.project, refused.message);
        }

        let task = tokio::spawn(check_syncthing(
            Arc::downgrade(&syncs.inner),
            syncs.inner.syncthing.clone(),
        ));
        *lock(&syncs.inner.checking) = Some(AbortOnDropHandle::new(task));
        Ok(syncs)
    }

    /// Whether `peer` may fetch the blob `hash` of a synced project.
    pub(crate) fn may_get(&self, peer: &EndpointId, hash: &Hash) -> bool {
        self.allows(peer)
            && self
                .inner
                .projects
                .seen()
                .values()
                .filter_map(Entry::running)
                .any(|shared| shared.has_peer(peer) && shared.has(hash))
    }

    /// How other nodes reach this one.
    pub fn addr(&self) -> EndpointAddr {
        self.inner.parts.endpoint.addr()
    }

    /// Applies the replicated opt-in. A missing preference always leaves local edits alone.
    /// A project that opted in recovers when local edits block it and the
    /// occupancy holds its checkout.
    pub fn set_git_auto_recovery(&self, projects: BTreeSet<String>) {
        *lock(&self.inner.recoveries) = projects.clone();

        for (name, entry) in self.inner.projects.seen().iter() {
            if let Some(shared) = entry.running() {
                shared.set_recovery(self.recovery_of(name));
            }
        }
    }

    fn recovery_of(&self, project: &str) -> bool {
        lock(&self.inner.recoveries).contains(project)
    }

    /// Syncs exactly `projects`, and says which it refused. A project left
    /// out stops; its files stay and its state is forgotten.
    pub async fn configure(&self, projects: Vec<Project>) -> Vec<Refused> {
        self.configure_from(projects, Source::Direct, false).await
    }

    /// The node left its mesh: the recovery opt-ins it carried go.
    pub(crate) fn forget_recoveries(&self) {
        lock(&self.inner.recoveries).clear();

        for shared in self
            .inner
            .projects
            .seen()
            .values()
            .filter_map(Entry::running)
        {
            shared.set_recovery(false);
        }
    }

    /// Syncs the projects the mesh names.
    pub(crate) async fn configure_from_mesh(&self, projects: Vec<Project>) -> Vec<Refused> {
        self.configure_from(projects, Source::Mesh, true).await
    }

    async fn configure_from(
        &self,
        projects: Vec<Project>,
        from: Source,
        keep: bool,
    ) -> Vec<Refused> {
        let names: Vec<String> = projects.iter().map(|p| p.name.clone()).collect();

        self.change("configure", move |syncs| async move {
            syncs.do_configure(projects, from, keep).await
        })
        .await
        .unwrap_or_else(|why| {
            names
                .into_iter()
                .map(|project| Refused {
                    project,
                    message: why.to_owned(),
                })
                .collect()
        })
    }

    async fn do_configure(&self, projects: Vec<Project>, from: Source, keep: bool) -> Vec<Refused> {
        let state = &self.inner.projects;
        let _list = state.list.lock().await;
        let me = self.inner.parts.endpoint.id();
        let named = |name: &str| projects.iter().any(|project| project.name == name);
        let dropped: Vec<(Project, Source)> = state
            .seen()
            .iter()
            .filter(|(name, entry)| !named(name) && !matches!(entry.phase, Phase::Leaving(_)))
            .map(|(_, entry)| (entry.project.clone(), entry.from))
            .collect();
        let mut leaving = state.leaving();
        leaving.retain(|project| !named(&project.name));
        // The projects halt and load all together.
        let dropping = self.drop_projects(&dropped);
        let loading = join_all(projects.into_iter().map(|mut project| {
            project.peers.retain(|peer| peer.id != me);
            self.load_project(project, from, keep)
        }));
        let (gates, loaded) = futures::join!(dropping, loading);
        let mut refused = Vec::new();
        let mut kept = Vec::new();

        for (project, no) in loaded {
            kept.extend(project);
            refused.extend(no);
        }

        // A node that stops refused the loads: its list stays as it was, the dropped
        // projects with it.
        if state.closing() {
            return refused;
        }

        // A dataset of ignored files goes with its project, which is what a desktop asks for.
        let (waiting, gone): (Vec<_>, Vec<_>) = dropped.into_iter().partition(|(project, _)| {
            let said = self.take_word(&project.name);
            !said && beep_proto::node::sync::ignored_folder(&project.name).is_none()
        });
        leaving.extend(waiting.iter().map(|(project, _)| project.clone()));
        self.save_config(&Config {
            projects: kept,
            leaving,
        });

        // Unlisted last: whoever waits for one to go, to delete its folder, finds nothing
        // of it left.
        let gone: Vec<String> = gone.into_iter().map(|(project, _)| project.name).collect();
        state.remove(&gone);
        for (project, from) in waiting {
            self.wait_out(&project, from);
        }
        drop(gates);

        refused
    }

    fn save_config(&self, config: &Config) {
        let saved = serde_json::to_vec_pretty(config)
            .context("encoding the projects")
            .and_then(|bytes| crate::fs::note::write(&self.inner.dir.join(CONFIG), &bytes));

        if let Err(e) = saved {
            log::warn!("the synced projects are not saved: {e:#}");
        }
    }

    /// Lists the stopped `project` as leaving, for `LEAVE_WAIT` from now.
    fn wait_out(&self, project: &Project, from: Source) {
        let wait = self.inner.projects.leave(project, from);
        let (inner, name) = (Arc::downgrade(&self.inner), project.name.clone());
        let ends = tokio::spawn(async move {
            sleep(LEAVE_WAIT).await;
            let Some(inner) = inner.upgrade() else {
                return;
            };
            let syncs = Syncs { inner };
            syncs
                .change("end_wait", |syncs| async move {
                    let _list = syncs.inner.projects.list.lock().await;
                    syncs.unlist_leaving(&name, Some(wait));
                })
                .await
                .ok();
        });
        lock(&self.inner.waits).insert(project.name.clone(), AbortOnDropHandle::new(ends));
    }

    /// Takes the leaving project `name` off the list, the saved one first: `wait` only when
    /// it is still in that wait. The caller holds the list.
    fn unlist_leaving(&self, name: &str, wait: Option<u64>) {
        let state = &self.inner.projects;
        let is_it = state.seen().get(name).is_some_and(
            |entry| matches!(entry.phase, Phase::Leaving(at) if wait.is_none_or(|wait| wait == at)),
        );

        if !is_it {
            return;
        }

        match read_config(&self.inner.dir) {
            Ok(mut config) => {
                config.leaving.retain(|project| project.name != name);
                self.save_config(&config);
            }
            Err(e) => log::warn!("the synced projects are not saved: {e:#}"),
        }

        state.remove(&[name.to_owned()]);
    }

    /// Whether a `Request::DeleteIsSafe` waits for this drop of `name`; used up by asking.
    fn take_word(&self, name: &str) -> bool {
        lock(&self.inner.words)
            .remove(name)
            .is_some_and(|since| since.elapsed() < WORD_TTL)
    }

    /// `Request::DeleteIsSafe`: ends the wait of `project`, or keeps the word for its drop,
    /// which may not have reached this node yet.
    pub async fn delete_is_safe(&self, project: &str) -> Result<()> {
        let project = project.to_owned();
        self.change("delete_is_safe", |syncs| async move {
            let state = &syncs.inner.projects;
            let _list = state.list.lock().await;

            match state.seen().get(&project).map(|entry| entry.phase.clone()) {
                Some(Phase::Leaving(_)) => syncs.unlist_leaving(&project, None),
                // A word for a project this node does not list would wait for another's drop.
                Some(_) => {
                    lock(&syncs.inner.words).insert(project, Instant::now());
                }
                None => {}
            }
        })
        .await
        .map_err(anyhow::Error::msg)
    }

    /// Stops the projects the list no longer names, and forgets what was seen in their
    /// folders. They stay listed, under the gates given back, until the caller saved a list
    /// without them.
    async fn drop_projects(&self, dropped: &[(Project, Source)]) -> Vec<Gate<'_>> {
        let state = &self.inner.projects;
        let names: Vec<String> = dropped
            .iter()
            .map(|(project, _)| project.name.clone())
            .collect();
        let gates = state.gates(names).await;
        let mut runs: Vec<Running> = Vec::new();
        let mut idle = Vec::new();

        for (project, _) in dropped {
            log::debug!("sync {}: stopping", project.name);
            match state.take(&project.name) {
                Some(running) => runs.push(running),
                None => idle.push(project),
            }
        }
        join_all(runs.into_iter().map(|running| self.stop(running))).await;
        // One that does not run can still have what it saw on disk, which would be taken for
        // what a folder made again holds.
        for project in idle {
            self.forget_dropped(project).await;
        }

        gates
    }

    async fn forget_dropped(&self, project: &Project) {
        let folder = PathBuf::from(&project.folder);
        // The key is of the path with its links followed, which the folder itself need not be
        // there for.
        let root = spawn_blocking(move || {
            crate::fs::paths::canonicalize(&folder)
                .ok()
                .or_else(|| {
                    let above = crate::fs::paths::canonicalize(folder.parent()?).ok()?;
                    Some(above.join(folder.file_name()?))
                })
                .unwrap_or(folder)
        })
        .await;

        match root {
            Ok(root) => {
                let key = key_of(&project.name, &root);
                self.forget_key(&project.name, key, &self.state_file(key))
                    .await;
            }
            Err(e) => log::warn!("the state of {} stays: {e}", project.name),
        }
    }

    /// Brings one project of the list to what the list says: the project
    /// when it stays listed, and why it is refused, if it is.
    async fn load_project(
        &self,
        project: Project,
        from: Source,
        keep: bool,
    ) -> (Option<Project>, Option<Refused>) {
        let state = &self.inner.projects;
        let _gate = state.gate(&project.name).await;

        // Set again after its drop: a word for that drop says nothing of the next one.
        if state.is(&project, |phase| matches!(phase, Phase::Leaving(_))) {
            lock(&self.inner.words).remove(&project.name);
        }

        if let Some(shared) = state.keep(&project, from) {
            log::debug!("sync {}: keeps running, peers and pause set", project.name);
            shared.set_peers(project.peers.clone());
            shared.set_paused(project.paused);

            return (Some(project), None);
        }

        // Asked under the gate: Syncthing may have taken the folder while
        // this waited for it.
        let managed = self.inner.syncthing.check(Path::new(&project.folder)).await;
        // Stopped before its replacement starts: the same folder named
        // another way has the same key, watches and state file.
        let replaced = match state.take(&project.name) {
            Some(old) => {
                log::debug!("sync {}: stopping the run it replaces", project.name);
                Some(halt(old).await)
            }
            None => None,
        };
        let loaded = self.start_listed(project, managed, from, keep).await;

        if let Some(old) = replaced {
            self.forget(&old).await;
        }

        loaded
    }

    async fn start_listed(
        &self,
        project: Project,
        managed: Option<Managed>,
        from: Source,
        keep: bool,
    ) -> (Option<Project>, Option<Refused>) {
        let state = &self.inner.projects;
        log::debug!(
            "sync {}: asking Syncthing about {}",
            project.name,
            project.folder
        );
        let was_held = state.is(&project, Phase::is_held);

        if let Some(managed) = managed {
            if was_held || keep {
                log::info!("not syncing {}: {}", project.name, managed.reason());
                state.put(&project, from, Phase::Held(managed.reason()));

                return (Some(project), None);
            }

            state.remove(std::slice::from_ref(&project.name));
            let refused = Refused {
                project: project.name.clone(),
                message: managed.reason(),
            };

            return (None, Some(refused));
        }

        log::debug!("sync {}: starting", project.name);
        // One that was held or stopped stays listed as it was until it runs.
        if !state
            .seen()
            .get(&project.name)
            .is_some_and(|entry| matches!(entry.phase, Phase::Held(_) | Phase::Stopped(_)))
        {
            state.put(&project, from, Phase::Starting);
        }

        match self.run(&project, from).await {
            Ok(running) => {
                self.started(&project, from, running);

                (Some(project), None)
            }
            Err(e) => {
                let message = format!("{e:#}");
                let refused = Refused {
                    project: project.name.clone(),
                    message: message.clone(),
                };

                if keep {
                    state.put(&project, from, Phase::Stopped(message));

                    (Some(project), Some(refused))
                } else {
                    state.remove(std::slice::from_ref(&project.name));

                    (None, Some(refused))
                }
            }
        }
    }

    /// Lists a run that loaded as running.
    fn started(&self, project: &Project, from: Source, running: Running) {
        let shared = running.shared.clone();
        self.inner.projects.start_run(project, from, running);
        // Again now it is listed: opt-ins that changed while it loaded
        // find a run listed as running, or are read here.
        shared.set_recovery(self.recovery_of(&project.name));
    }

    async fn run(&self, project: &Project, from: Source) -> Result<Running> {
        // A node that stops loads nothing: a run that halts still saves its state.
        if self.inner.projects.closing() {
            bail!(STOPPING);
        }

        let (folders, folder) = (self.inner.folders.clone(), project.folder.clone());
        let ignored = ignored::IgnoredRoot::parse(&project.name, Path::new(&project.folder))?;
        let (root, made) = spawn_blocking(move || {
            let folders = match from {
                Source::Mesh => folders.everywhere(),
                Source::Direct | Source::Saved => folders,
            };
            let made = match &ignored {
                _ if from == Source::Saved => {
                    let gone = !Path::new(&folder).try_exists().unwrap_or(true);
                    ensure!(!gone, "{FOLDER_MISSING}: {folder}");

                    false
                }
                Some(scope) => scope.prepare(&folders)?,
                None => make_missing(&folders, &folder)?,
            };
            let root = open_target(&folders, &folder)
                .with_context(|| format!("the folder {folder} cannot be synced"))?;
            if ignored.is_none() && !root.path().join(".git").exists() && root.path().ancestors().skip(1).any(|parent| parent.join(".git").exists()) {
                bail!("This folder is inside a Git checkout. Import the repository root for Git sync.");
            }

            if root.path().join(".git").is_file() {
                bail!("Linked worktrees and submodules stay on their machine. Import the main checkout for Git sync.");
            }

            anyhow::Ok((root, made))
        })
        .await??;
        let key = key_of(&project.name, root.path());

        if made {
            // A folder made again starts as Add's empty folder does: what was seen in the one
            // that went is forgotten, so it is filled from the peers and deletes nothing.
            log::info!(
                "{}: {} was missing, so it is made again and filled from the other machines",
                project.name,
                root.path().display()
            );
            self.forget_key(&project.name, key, &self.state_file(key))
                .await;
        }

        let (load, file, occupancy) = (
            project.clone(),
            self.state_file(key),
            self.inner.occupancy.clone(),
        );
        let shared =
            spawn_blocking(move || Shared::load(load, key, Arc::new(root), file, occupancy))
                .await??;
        shared.set_recovery(self.recovery_of(&project.name));
        let task = tokio::spawn(project::run(
            shared.clone(),
            self.inner.parts.clone(),
            self.inner.watcher.clone(),
            self.inner.sync_pool.clone(),
            self.inner.mesh.clone(),
        ));
        Ok(Running {
            shared,
            task: AbortOnDropHandle::new(task),
        })
    }

    async fn stop(&self, running: Running) {
        let shared = halt(running).await;
        self.forget(&shared).await;
    }

    fn state_file(&self, key: Key) -> PathBuf {
        self.inner.dir.join(format!("{key:016x}.state"))
    }

    /// Forgets the state of the stopped project `shared`, unless its folder
    /// runs again under the same key.
    async fn forget(&self, shared: &Shared) {
        self.forget_key(shared.name(), shared.key(), shared.file())
            .await;
    }

    /// Forgets the state kept under `key` in `file`, unless a project runs on it.
    async fn forget_key(&self, name: &str, key: Key, file: &Path) {
        // The same folder may have started again under the same key.
        if self.inner.projects.closing()
            || self
                .inner
                .projects
                .seen()
                .values()
                .filter_map(Entry::running)
                .any(|other| other.key() == key)
        {
            return;
        }
        // A project turned off forgets its folder: started again, it scans
        // from nothing, so a folder emptied meanwhile deletes nothing.
        let file = file.to_owned();
        let removed = spawn_blocking(move || match fs::remove_file(&file) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        })
        .await;

        match removed {
            Ok(Ok(())) => {}
            Ok(Err(e)) => log::warn!("the state of {name} stays: {e}"),
            Err(e) => log::warn!("the state of {name} stays: {e}"),
        }

        if let Err(e) = self
            .inner
            .parts
            .store
            .tags()
            .delete(project::tag_name(key))
            .await
        {
            log::warn!("the files of {name} stay in the store: {e}");
        }
    }

    /// Checks the synced folders against Syncthing's now: a project whose
    /// folder Syncthing keeps in step stops, as one turned off does, which
    /// deletes nothing anywhere, and is held; a held one whose folder
    /// Syncthing let go of or paused starts again, from a fresh scan.
    pub async fn check_syncthing(&self) {
        self.change("check_syncthing", |syncs| async move {
            syncs.do_check_syncthing().await;
        })
        .await
        .ok();
    }

    pub(super) async fn do_check_syncthing(&self) {
        let entries = self.entries(|p| p.is_running() || p.is_held());
        if entries.is_empty() {
            return;
        }
        let folders: Vec<PathBuf> = entries
            .iter()
            .map(|entry| PathBuf::from(&entry.project.folder))
            .collect();
        let managed = self.inner.syncthing.check_all(&folders).await;
        for (entry, managed) in entries.into_iter().zip(managed) {
            match (entry.phase.is_running(), managed) {
                (true, Some(managed)) => self.hold(entry, managed).await,
                (false, None) => self.resume(entry).await,
                _ => {}
            }
        }
    }

    /// Stops a running project whose folder Syncthing keeps in step.
    async fn hold(&self, entry: Entry, managed: Managed) {
        let state = &self.inner.projects;
        let Entry { project, from, .. } = entry;
        let _gate = state.gate(&project.name).await;

        // Another change took it while this one waited.
        if !state.is(&project, Phase::is_running) {
            return;
        }

        log::info!("stopped syncing {}: {}", project.name, managed.reason());

        if let Some(stopped) = state.take(&project.name) {
            self.stop(stopped).await;
        }

        state.put(&project, from, Phase::Held(managed.reason()));
    }

    /// Starts a held project whose folder Syncthing let go of or paused.
    async fn resume(&self, entry: Entry) {
        let state = &self.inner.projects;
        let _gate = state.gate(&entry.project.name).await;

        if !state.is(&entry.project, Phase::is_held) {
            return;
        }

        match self.run(&entry.project, entry.from).await {
            Ok(running) => {
                log::info!(
                    "syncing {}: Syncthing let go of it or paused it",
                    entry.project.name
                );
                self.started(&entry.project, entry.from, running);
            }
            Err(e) => log::warn!("{} does not sync yet: {e:#}", entry.project.name),
        }
    }

    /// Checks the projects' folders now: a running project whose folder is gone stops (its scan
    /// already refuses to send deletes) and starts again, which makes the folder and fills it
    /// from the peers; a project that did not start is tried again, so a folder that is back,
    /// or whose rules can be followed now, syncs.
    pub async fn check_folders(&self) {
        self.change("check_folders", |syncs| async move {
            let names: Vec<String> = syncs
                .inner
                .projects
                .seen()
                .iter()
                .filter(|(_, entry)| entry.phase.is_running() || entry.phase.is_stopped())
                .map(|(name, _)| name.clone())
                .collect();
            join_all(names.iter().map(|name| syncs.check_folder(name))).await;
        })
        .await
        .ok();
    }

    async fn check_folder(&self, name: &str) {
        let state = &self.inner.projects;
        let _gate = state.gate(name).await;
        // Read under the gate: the project may have changed while it waited.
        let Some(entry) = state.seen().get(name).cloned() else {
            return;
        };
        let Entry {
            project,
            from,
            phase,
        } = entry;

        if phase.is_running() {
            let folder = PathBuf::from(&project.folder);

            if spawn_blocking(move || folder.exists())
                .await
                .unwrap_or(true)
            {
                return;
            }

            log::info!("{}: its folder {} is gone", project.name, project.folder);

            if let Some(stopped) = state.take(&project.name) {
                self.stop(stopped).await;
            }

            state.put(&project, from, Phase::Starting);
        } else if !phase.is_stopped() {
            return;
        }

        match self.run(&project, from).await {
            Ok(running) => {
                log::info!("syncing {} again", project.name);
                self.started(&project, from, running);
            }
            Err(e) => {
                let message = format!("{e:#}");
                let same = state.seen().get(&project.name).is_some_and(
                    |entry| matches!(&entry.phase, Phase::Stopped(last) if *last == message),
                );

                if !same {
                    log::warn!("not syncing {}: {message}", project.name);
                }

                state.put(&project, from, Phase::Stopped(message));
            }
        }
    }

    /// The projects now in a phase `of` names, by name.
    fn entries(&self, of: fn(&Phase) -> bool) -> Vec<Entry> {
        self.inner
            .projects
            .seen()
            .values()
            .filter(|entry| of(&entry.phase))
            .cloned()
            .collect()
    }

    /// Stops every project, saving its state. The projects halt at once,
    /// not after a change in progress.
    pub(crate) async fn shutdown(&self) {
        let checking = lock(&self.inner.checking).take();
        drop(checking);
        self.inner.projects.shutdown().await;
    }

    /// How each project stands. A project in the middle of a change is
    /// still listed.
    pub fn status(&self) -> Vec<ProjectStatus> {
        self.inner
            .projects
            .seen()
            .values()
            .map(Entry::status)
            .collect()
    }

    /// [`Self::status`] for who takes a missing project for one this node let go: an error
    /// while the node stops, as its list is emptied then.
    pub(crate) fn listed(&self) -> Result<Vec<ProjectStatus>> {
        let projects = self.status();
        // Read after the list: it is emptied only once this is set.
        ensure!(!self.inner.projects.closing(), STOPPING);

        Ok(projects)
    }

    /// Wakes when a project is added, removed or changes phase. A status
    /// change inside a running project rings the `sync` topic instead.
    pub(crate) fn changes(&self) -> SyncChanges {
        SyncChanges(self.inner.projects.subscribe())
    }

    /// A project's Git and selected ignored-folder datasets as one status.
    pub(crate) fn status_for(&self, project: &str) -> Option<ProjectStatus> {
        let all = self.status();
        let main = all.iter().find(|status| status.name == project)?;
        let folders = all
            .iter()
            .filter_map(|status| {
                let (owner, path) = beep_proto::node::sync::ignored_folder(&status.name)?;
                (owner == project).then(|| path.to_owned())
            })
            .collect::<Vec<_>>();
        Some(
            beep_proto::node::sync::IgnoredSync {
                enabled: !folders.is_empty(),
                folders,
            }
            .status(main, &all),
        )
    }

    /// The projects waiting for Syncthing to let go of their folder.
    pub(crate) fn held(&self) -> BTreeSet<String> {
        self.inner
            .projects
            .seen()
            .iter()
            .filter(|(_, entry)| matches!(entry.phase, Phase::Held(_)))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Settles the conflict copy at `path` of `project`, keeping `keep`.
    pub async fn resolve(&self, project: &str, path: &str, keep: Keep) -> Result<()> {
        let Some(shared) = self.project(project) else {
            bail!("{project} is not synced on this machine");
        };
        shared.resolve(path, keep).await
    }

    /// Scans `project` now and brings it in line, then says how it stands.
    pub async fn rescan(&self, project: &str) -> Result<ProjectStatus> {
        let Some(shared) = self.project(project) else {
            bail!("{project} is not synced on this machine");
        };
        let mut datasets = vec![shared];
        datasets.extend(self.inner.projects.seen().values().filter_map(|entry| {
            let (owner, _) = beep_proto::node::sync::ignored_folder(&entry.project.name)?;
            (owner == project).then(|| entry.running().cloned())?
        }));

        for result in join_all(datasets.iter().map(|shared| shared.rescan(RESCAN_LIMIT))).await {
            result?;
        }

        self.status_for(project)
            .with_context(|| format!("{project} stopped syncing"))
    }

    /// What `project` and its ignored folders hold, each once it is sure of it and, when
    /// `expect` names it, holds that.
    pub async fn holdings(&self, project: &str, expect: &[Holding]) -> Vec<Holding> {
        let datasets: Vec<Entry> = self
            .inner
            .projects
            .seen()
            .iter()
            .filter(|(name, _)| {
                name.as_str() == project
                    || beep_proto::node::sync::ignored_folder(name)
                        .is_some_and(|(owner, _)| owner == project)
            })
            .map(|(_, entry)| entry.clone())
            .collect();

        join_all(datasets.into_iter().map(|entry| async move {
            let name = entry.project.name.clone();
            let expected = expect
                .iter()
                .find(|holding| holding.name == name)
                .and_then(|holding| holding.held);
            let said = match entry.running() {
                Some(shared) => shared.holding(expected, crate::pause(HOLD_WAIT)).await,
                None => Err(entry
                    .status()
                    .error
                    .unwrap_or_else(|| "it does not sync there".to_owned())),
            };
            let (held, why) = match said {
                Ok(held) => (Some(held), None),
                Err(why) => (None, Some(why)),
            };

            Holding { name, held, why }
        }))
        .await
    }

    /// What `project`'s rules leave out, at most `limit` paths.
    pub async fn skipped(&self, project: &str, limit: u32) -> Result<Skipped> {
        let Some(shared) = self.project(project) else {
            bail!("{project} is not synced on this machine");
        };
        shared.skipped(limit).await
    }

    /// Starts `project` over in the folder now at its path, with its
    /// ignored-folder datasets: each stops, forgets what it saw, as one
    /// turned off does, and starts again from a fresh scan that fetches what
    /// the folder misses and deletes nothing elsewhere. For a folder that was
    /// replaced, which sync otherwise refuses until the old one is back.
    pub async fn start_over(&self, project: &str) -> Result<()> {
        let project = project.to_owned();
        self.change("start_over", move |syncs| async move {
            let state = &syncs.inner.projects;
            // Before any gate, as every change that takes several: a configure holds some
            // while it waits for others.
            let _list = state.list.lock().await;
            // Listed in any phase: a change that waits may have stopped one.
            let names: Vec<String> = state
                .seen()
                .keys()
                .filter(|name| {
                    name.as_str() == project
                        || beep_proto::node::sync::ignored_folder(name)
                            .is_some_and(|(owner, _)| owner == project)
                })
                .cloned()
                .collect();
            let _gates = state.gates(names.clone()).await;
            let running: Vec<String> = names
                .into_iter()
                .filter(|name| {
                    state
                        .seen()
                        .get(name)
                        .is_some_and(|entry| entry.phase.is_running())
                })
                .collect();

            if !running.iter().any(|name| name == &project) {
                bail!("{project} is not synced on this machine");
            }

            let mut again: Vec<(Project, Source)> = Vec::new();
            let mut stopped = Vec::new();

            for name in &running {
                if let Some(entry) = state.seen().get(name) {
                    again.push((entry.project.clone(), entry.from));
                }

                stopped.extend(state.take(name));
            }

            join_all(stopped.into_iter().map(|running| syncs.stop(running))).await;
            let started = join_all(again.into_iter().map(|(project, from)| {
                let syncs = &syncs;
                async move {
                    state.put(&project, from, Phase::Starting);

                    match syncs.run(&project, from).await {
                        Ok(running) => {
                            log::info!("{}: started over in {}", project.name, project.folder);
                            syncs.started(&project, from, running);
                            None
                        }
                        Err(e) => {
                            let message = format!("{e:#}");
                            log::warn!("{} does not start over: {message}", project.name);
                            state.put(&project, from, Phase::Stopped(message.clone()));
                            Some(message)
                        }
                    }
                }
            }))
            .await;

            match started.into_iter().flatten().next() {
                Some(message) => bail!(message),
                None => Ok(()),
            }
        })
        .await
        .unwrap_or_else(|why| bail!(why))
    }

    fn project(&self, name: &str) -> Option<Arc<Shared>> {
        self.inner
            .projects
            .seen()
            .get(name)
            .and_then(Entry::running)
            .cloned()
    }

    pub(crate) fn is_peer(&self, peer: &EndpointId) -> bool {
        self.allows(peer)
            && self
                .inner
                .projects
                .seen()
                .values()
                .filter_map(Entry::running)
                .any(|shared| shared.has_peer(peer))
    }

    /// Whether `peer` may fetch anything at all: a device the node's mesh
    /// lists as removed may not, whatever is open for it. Asked on every
    /// connection and request, so a removed device is out at once, before
    /// the project's peer list catches up. A device that never joined is no
    /// concern of the mesh: a machine still linked through the server keeps
    /// the grants the server issued it.
    pub(crate) fn allows(&self, peer: &EndpointId) -> bool {
        !self
            .inner
            .mesh
            .get()
            .is_some_and(|mesh| mesh.is_removed(*peer))
    }
}

/// The saved list in `dir`; an empty one when there is none, or it does not read.
fn read_config(dir: &Path) -> Result<Config> {
    Ok(match fs::read(dir.join(CONFIG)) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::warn!("starting with no synced projects: {CONFIG} is unreadable: {e}");
            Config::default()
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Config::default(),
        Err(e) => return Err(e).with_context(|| format!("reading {CONFIG}")),
    })
}

/// Checks the folders against Syncthing's whenever it changes one, and at
/// least every minute, while the syncs live. A folder Syncthing resumes is
/// taken away from Beep's sync at once; Syncthing does not wait for that.
async fn check_syncthing(inner: Weak<Inner>, syncthing: Syncthing) {
    let mut since = 0;

    loop {
        syncthing.changed(&mut since).await;
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let syncs = Syncs { inner };
        syncs.check_syncthing().await;
        syncs.check_folders().await;
    }
}

/// Makes `folder` when it is missing and the folder above it is there, and says whether it did.
/// With the folder above missing too, as when a disk is not mounted, nothing is made.
fn make_missing(folders: &Folders, folder: &str) -> Result<bool> {
    let path = Path::new(folder);

    match fs::symlink_metadata(path) {
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("reading {folder}")),
    }

    if !path.parent().is_some_and(Path::is_dir) {
        bail!("{PARENT_MISSING}: {folder}");
    }

    let resolved = folders
        .resolve(folder)
        .with_context(|| format!("{FOLDER_MISSING}: {folder}"))?;
    fs::create_dir(&resolved).with_context(|| format!("{FOLDER_MISSING}: making {folder}"))?;
    Ok(true)
}

impl Protocol for Syncs {
    fn name(&self) -> &str {
        PROTOCOL
    }

    fn serve(&self, tx: LinkTx, rx: LinkRx) -> Session {
        Box::pin(serve(self.clone(), tx, rx))
    }
}

/// Serves one `sync/1` request.
async fn serve(syncs: Syncs, mut tx: LinkTx, mut rx: LinkRx) -> Result<()> {
    let Some(request) = rx.recv::<Request>().await? else {
        return Ok(());
    };
    let reply = answer(&syncs, request)
        .await
        .unwrap_or_else(|e| Reply::Error {
            message: format!("{e:#}"),
        });

    tx.send(&reply).await
}

async fn answer(syncs: &Syncs, request: Request) -> Result<Reply> {
    Ok(match request {
        Request::Configure { projects } if syncs.inner.mesh.get().is_some() => Reply::Configured {
            refused: projects
                .into_iter()
                .map(|project| Refused {
                    project: project.name,
                    message: "this machine takes its projects from its mesh".to_owned(),
                })
                .collect(),
            addr: syncs.addr(),
        },
        Request::Configure { projects } => Reply::Configured {
            refused: syncs.configure(projects).await,
            addr: syncs.addr(),
        },
        Request::Status {} => Reply::Status {
            projects: syncs.listed()?,
        },
        Request::Resolve {
            project,
            path,
            keep,
        } => {
            syncs.resolve(&project, &path, keep).await?;
            Reply::Resolved {}
        }
        Request::Holdings { project, expect } => Reply::Holdings {
            datasets: syncs.holdings(&project, &expect).await,
        },
        Request::Skipped { project, limit } => Reply::Skipped {
            skipped: syncs.skipped(&project, limit).await?,
        },
        Request::DeleteIsSafe { project } => {
            syncs.delete_is_safe(&project).await?;
            Reply::DeleteNoted {}
        }
        Request::Rescan { project } => Reply::Rescanned {
            status: syncs.rescan(&project).await?,
        },
        Request::HandoffSnapshot { project } => Reply::HandoffSnapshot {
            snapshot: syncs.handoff_snapshot(&project).await?,
        },
        Request::HandoffApply { project, snapshot } => {
            syncs.handoff_apply(&project, snapshot).await?;
            Reply::HandoffApplied {}
        }
        Request::StartOver { project } => {
            syncs.start_over(&project).await?;
            Reply::StartedOver {}
        }
        Request::SyncthingFiles { folder, enabled } => Reply::SyncthingFiles {
            files: syncs.syncthing_files(&folder, enabled).await?,
        },
        other => Reply::Error {
            message: format!("this node cannot do {other:?} yet"),
        },
    })
}

#[cfg(test)]
#[path = "../../tests/files_sync.rs"]
mod tests;
