//! What the desktop holds for the whole session: one HTTP client, and the last lists, runs and
//! spend of each project. A call for something already read gives it at once, and reads again in
//! the background when it is stale, then tells the page it changed. A project checked out on this
//! Mac is read from this Mac alone, so nothing waits on another machine.

use crate::{
    AsyncMutex,
    changed::{Changed, ProjectRead},
    desk::{Desk, DesktopHosts},
    error::{FleetError, Result},
    machines::{Machines, MeshState},
};
use crate::{usage, usage_store::UsageStore};
use beep_proto::watched;
use beep_proto::{
    HostedRuns, LabeledProjectLists, ProjectRunDetail, SpendPeriod, SpendReport, WorkflowRun,
};
use chrono::NaiveDate;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    ops::RangeInclusive,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    sync::{
        Notify, Semaphore,
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        watch,
    },
    task::JoinSet,
    time::timeout,
};

/// How long a read is fresh; a call after that reads again in the background.
const FRESH: Duration = Duration::from_secs(60);
/// Coalesces bursts of `PlanUsage` and `SessionSpend` messages from persistent usage streams.
const USAGE_DEBOUNCE: Duration = Duration::from_millis(250);
/// How long a call waits for the mesh to open.
const MESH_WAIT: Duration = Duration::from_secs(5);
/// Background reads at once, over every project.
const READS_AT_ONCE: usize = 4;
/// How long a run list with a run still going is fresh, so its progress moves on the page's
/// poll; while the host's rate limit is low it keeps `Options::fresh`.
const GOING_FRESH: Duration = Duration::from_secs(5);
/// How long a running run's details are fresh: under the page's five-second poll, so each poll
/// reads the host.
const RUN_GOING_FRESH: Duration = Duration::from_secs(4);
/// How long a finished run's details are fresh. A run started again shows changed in the list,
/// and that read of the list makes this copy stale.
const RUN_DONE_FRESH: Duration = Duration::from_secs(3600);
/// Runs' details kept, over every project.
const MAX_RUN_DETAILS: usize = 64;

/// Something read, and when; `None` for a read kept from an earlier run, which is stale.
struct Held<T> {
    at: Option<Instant>,
    value: T,
}

/// The last reads, by key, and the keys being read now.
struct Cache<K, T> {
    held: Mutex<HashMap<K, Held<T>>>,
    reading: Mutex<HashSet<K>>,
}

impl<K, T> Default for Cache<K, T> {
    fn default() -> Self {
        Self {
            held: Mutex::default(),
            reading: Mutex::default(),
        }
    }
}

impl<K: Hash + Eq + Clone, T: Clone> Cache<K, T> {
    /// The last read and whether it is older than `fresh`.
    fn get(&self, key: &K, fresh: Duration) -> Option<(T, bool)> {
        self.get_by(key, |_| fresh)
    }

    /// The last read and whether it is older than `fresh` says that read stays fresh.
    fn get_by(&self, key: &K, fresh: impl Fn(&T) -> Duration) -> Option<(T, bool)> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let held = held.get(key)?;
        let stale = held.at.is_none_or(|at| at.elapsed() >= fresh(&held.value));
        Some((held.value.clone(), stale))
    }

    /// Dates the last read now, as a read that failed does, so the next try waits for its age.
    fn touch(&self, key: &K) {
        if let Some(held) = self
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(key)
        {
            held.at = Some(Instant::now());
        }
    }

    /// Makes every read whose key `stale` picks stale, so the next call reads it again.
    fn expire(&self, stale: impl Fn(&K, &T) -> bool) {
        for (key, held) in self
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter_mut()
        {
            if stale(key, &held.value) {
                held.at = None;
            }
        }
    }

    fn clear(&self) {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn put(&self, key: K, value: T) {
        self.hold(key, value, Some(Instant::now()));
    }

    /// Puts `value`, and drops the oldest reads past `max`.
    fn put_within(&self, key: K, value: T, max: usize) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(
            key,
            Held {
                at: Some(Instant::now()),
                value,
            },
        );

        while held.len() > max {
            let Some(oldest) = held
                .iter()
                .min_by_key(|(_, read)| read.at)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            held.remove(&oldest);
        }
    }

    fn hold(&self, key: K, value: T, at: Option<Instant>) {
        let held = Held { at, value };
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, held);
    }

    /// Marks `key` as being read; false when it already is, so one read runs at a time.
    fn begin(&self, key: &K) -> bool {
        self.reading
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone())
    }

    fn end(&self, key: &K) {
        self.reading
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }
}

/// Keeps `read` as the project's lists, and tells the follower when they differ from the ones
/// held, apart from the time they were read.
fn keep_lists(
    lists: &Cache<String, LabeledProjectLists>,
    changes: &UnboundedSender<Changed>,
    project: String,
    read: LabeledProjectLists,
) {
    let same = lists.get(&project, Duration::MAX).is_some_and(|(held, _)| {
        let (mut held, mut now) = (held, read.clone());
        held.lists.synced_at = None;
        now.lists.synced_at = None;
        held == now
    });
    lists.put(project.clone(), read.clone());

    if !same {
        let _ = changes.send(Changed::Project {
            project,
            read: ProjectRead::Lists(read),
        });
    }
}

/// Whether two reads of a run say it is the same run in the same state: the list and the
/// detail may differ in progress and pull requests, which do not mean the run changed.
fn same_run(a: &WorkflowRun, b: &WorkflowRun) -> bool {
    a.state == b.state && a.started_at == b.started_at && a.finished_at == b.finished_at
}

/// What a session is set up with; the default is what the app uses.
#[derive(Debug, Clone)]
pub struct Options {
    /// Whether the first desk names every checkout in its sync, for the projects imported
    /// before that was the rule. Not on a device that joined after it: with no one asking,
    /// it could name a machine that is being removed.
    pub sync_checkouts_at_start: bool,
    /// Where GitHub's API is, when it is not github.com.
    pub github_api: Option<String>,
    /// How long a read stays fresh.
    pub fresh: Duration,
    /// How long a call waits for the mesh to open.
    pub mesh_wait: Duration,
    /// Where the usage of every machine is kept; in memory without one.
    pub usage_file: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            sync_checkouts_at_start: true,
            github_api: None,
            fresh: FRESH,
            mesh_wait: MESH_WAIT,
            usage_file: None,
        }
    }
}

pub struct Session {
    options: Options,
    machines: Arc<Machines>,
    hosts: DesktopHosts,
    changes: UnboundedSender<Changed>,
    /// The feed's one reader, until the follower takes it.
    follower: Mutex<Option<UnboundedReceiver<Changed>>>,
    lists: Cache<String, LabeledProjectLists>,
    runs: Cache<String, HostedRuns>,
    run_reads: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    /// Runs opened, by project, host and run id.
    run_details: Cache<(String, Option<String>, u64), ProjectRunDetail>,
    /// What the machines' sessions spent and the plans heard last.
    usage: Arc<UsageStore>,
    /// Bumped on explicit refresh to send `RefreshPlanUsage` on every open usage stream.
    refresh_plans: watch::Sender<u64>,
    /// Rises when what was read may no longer be what a read would give, so a read that started
    /// before is not kept.
    epoch: AtomicU64,
    /// Bounds the background reads.
    limit: Arc<Semaphore>,
    /// The background reads, owned here: they stop with the session.
    tasks: Mutex<JoinSet<()>>,
    /// Whether the first desk put the projects already imported in sync.
    checkouts_synced: AtomicBool,
}

impl Session {
    /// The feed of background reads that finished, for the one follower: `None` once taken.
    pub fn changes(&self) -> Option<UnboundedReceiver<Changed>> {
        self.follower
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// A session over `machines`. [`Session::changes`] tells of each background read that finished.
    pub fn new(machines: Arc<Machines>, options: Options) -> Result<Arc<Self>> {
        let usage = Arc::new(UsageStore::open(options.usage_file.as_deref())?);
        let (changes, follower) = mpsc::unbounded_channel();
        Ok(Arc::new(Self {
            options,
            machines,
            hosts: DesktopHosts::new(changes.clone())?,
            changes,
            follower: Mutex::new(Some(follower)),
            lists: Cache::default(),
            runs: Cache::default(),
            run_reads: Mutex::default(),
            run_details: Cache::default(),
            usage,
            refresh_plans: watch::channel(0).0,
            epoch: AtomicU64::new(0),
            limit: Arc::new(Semaphore::new(READS_AT_ONCE)),
            tasks: Mutex::default(),
            checkouts_synced: AtomicBool::new(false),
        }))
    }

    /// A desk over the mesh, waiting a few seconds for it to open. The session's first puts
    /// the imported projects in sync, unless its options say not to.
    pub async fn desk(&self) -> Result<Desk> {
        let opened = Desk::with(self.machines.clone(), self.hosts.clone());
        let mut desk = timeout(self.options.mesh_wait, opened)
            .await
            .map_err(|_| FleetError::NoMesh("still opening".into()))??;
        desk.github_api.clone_from(&self.options.github_api);

        if self.options.sync_checkouts_at_start
            && !self.checkouts_synced.swap(true, Ordering::Relaxed)
            && let Err(e) = desk.sync_all_checkouts().await
        {
            // The next session writes them; the desk is good without.
            log::warn!("the imported projects are not all synced: {e}");
        }

        Ok(desk)
    }

    fn spawn(&self, read: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        // Reads that ended are collected here.
        while tasks.try_join_next().is_some() {}
        tasks.spawn(read);
    }

    /// The project's pull requests and issues: the last read at once, and read again behind it
    /// when it is stale. `refresh` reads the host now. A project never read waits for its first
    /// read, which asks this Mac alone when the project is checked out here.
    pub async fn lists(
        self: &Arc<Self>,
        project: &str,
        refresh: bool,
    ) -> Result<LabeledProjectLists> {
        let key = project.to_owned();

        if !refresh && let Some((held, stale)) = self.lists.get(&key, self.options.fresh) {
            if stale {
                self.read_lists_later(key);
            }

            return Ok(held);
        }

        let started = self.epoch.load(Ordering::Relaxed);
        let read = self.project_lists(project).await?;

        if started == self.epoch.load(Ordering::Relaxed) {
            self.lists.put(key, read.clone());
        }

        Ok(read)
    }

    async fn project_lists(&self, project: &str) -> Result<LabeledProjectLists> {
        let desk = self.desk().await?;
        desk.refresh_repository_source(project).await;
        desk.lists(project).await
    }

    fn read_lists_later(self: &Arc<Self>, key: String) {
        if !self.lists.begin(&key) {
            return;
        }

        let this = self.clone();
        self.spawn(async move {
            let _slot = this.limit.acquire().await;
            let started = this.epoch.load(Ordering::Relaxed);
            let read = this.project_lists(&key).await;
            let kept = started == this.epoch.load(Ordering::Relaxed);
            let read = match read {
                Ok(read) => Some(read),
                // The page would read again at once and ask again: it waits for the age.
                Err(e) => {
                    log::info!("a project's lists did not read again: {e}");
                    this.lists.touch(&key);
                    None
                }
            };
            this.lists.end(&key);

            if let Some(read) = read
                && kept
            {
                keep_lists(&this.lists, &this.changes, key, read);
            }
        });
    }

    /// The project's CI runs, kept as [`Session::lists`] keeps its lists, but stale after
    /// [`GOING_FRESH`] while a run goes, so its progress moves on.
    pub async fn runs(self: &Arc<Self>, project: &str, refresh: bool) -> Result<HostedRuns> {
        let key = project.to_owned();
        let fresh = |runs: &HostedRuns| runs_fresh(runs, self.options.fresh, SystemTime::now());

        if !refresh && let Some((held, stale)) = self.runs.get_by(&key, fresh) {
            if stale {
                self.read_runs_later(key);
            }

            return Ok(held);
        }

        let gate = self.run_gate(project);
        let (_reading, waited) = match gate.try_lock() {
            Ok(guard) => (guard, false),
            Err(_) => (gate.lock().await, true),
        };

        if (!refresh || waited)
            && let Some((held, false)) = self.runs.get_by(&key, fresh)
        {
            return Ok(held);
        }

        let started = self.epoch.load(Ordering::Relaxed);
        let mut read = self.desk().await?.runs(project).await?;
        self.preserve_runs(&key, &mut read);

        if started == self.epoch.load(Ordering::Relaxed) {
            self.put_runs(key, &read);
        }

        Ok(read)
    }

    /// Run `id` of the project on `host` (its own host for `None`) with its jobs and the end of
    /// a failed job's log. A finished run is read once and then given from here; a running one
    /// is read again after [`RUN_GOING_FRESH`], or after `Options::fresh` while the host's rate
    /// limit is low. `refresh` reads the host now, for a run the list shows changed.
    pub async fn run(
        &self,
        project: &str,
        host: Option<&str>,
        id: u64,
        refresh: bool,
    ) -> Result<ProjectRunDetail> {
        let key = (project.to_owned(), host.map(str::to_owned), id);
        let fresh =
            |detail: &ProjectRunDetail| run_fresh(detail, self.options.fresh, SystemTime::now());
        if !refresh && let Some((held, false)) = self.run_details.get_by(&key, fresh) {
            return Ok(held);
        }

        let started = self.epoch.load(Ordering::Relaxed);
        let read = match self.desk().await?.run(project, host, id).await {
            Ok(read) => read,
            Err(e) => {
                // The copy held is no longer what the host says: the next call reads again.
                self.run_details.expire(|held, _| held == &key);
                return Err(e);
            }
        };

        if started == self.epoch.load(Ordering::Relaxed) {
            self.run_details
                .put_within(key, read.clone(), MAX_RUN_DETAILS);
        }

        Ok(read)
    }

    /// Keeps `read` as the project's runs. A run opened before whose entry in the list now
    /// differs (a re-run, a new conclusion) has a stale detail, read again on the next call.
    fn put_runs(&self, project: String, read: &HostedRuns) {
        self.run_details.expire(|(name, host, id), held| {
            name == &project
                && read.runs.iter().any(|listed| {
                    listed.run.id == *id
                        && host.as_ref().is_none_or(|h| h == &listed.host)
                        && !same_run(&listed.run, &held.run)
                })
        });
        self.runs.put(project, read.clone());
    }

    fn run_gate(&self, project: &str) -> Arc<AsyncMutex<()>> {
        self.run_reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(project.to_owned())
            .or_default()
            .clone()
    }

    fn preserve_runs(&self, key: &String, read: &mut HostedRuns) {
        if let Some((previous, _)) = self.runs.get(key, FRESH) {
            for host in &mut read.hosts {
                if host.error.is_some() {
                    host.synced_at = previous
                        .hosts
                        .iter()
                        .find(|old| old.host == host.host)
                        .and_then(|old| old.synced_at);
                    read.runs.extend(
                        previous
                            .runs
                            .iter()
                            .filter(|run| run.host == host.host)
                            .cloned(),
                    );
                    read.checks.extend(
                        previous
                            .checks
                            .iter()
                            .filter(|checks| checks.host == host.host)
                            .cloned(),
                    );
                }
            }
        }
    }

    fn read_runs_later(self: &Arc<Self>, key: String) {
        if !self.runs.begin(&key) {
            return;
        }

        let this = self.clone();
        self.spawn(async move {
            let _slot = this.limit.acquire().await;
            let started = this.epoch.load(Ordering::Relaxed);
            let gate = this.run_gate(&key);
            let _reading = gate.lock().await;
            if let Some((_, false)) = this.runs.get_by(&key, |runs| {
                runs_fresh(runs, this.options.fresh, SystemTime::now())
            }) {
                this.runs.end(&key);
                return;
            }

            let read = async { this.desk().await?.runs(&key).await }.await;
            let kept = started == this.epoch.load(Ordering::Relaxed);
            let read = match read {
                Ok(mut read) => {
                    this.preserve_runs(&key, &mut read);
                    Some(read)
                }
                Err(e) => {
                    log::info!("a project's runs did not read again: {e}");
                    this.runs.touch(&key);
                    None
                }
            };
            this.runs.end(&key);

            if let Some(read) = read
                && kept
            {
                this.put_runs(key.clone(), &read);
                let _ = this.changes.send(Changed::Project {
                    project: key,
                    read: ProjectRead::Runs(read),
                });
            }
        });
    }

    /// Follows usage continuously from every online code host while `active` is true, keeping
    /// what they say and emitting [`Changed::Usage`] whenever visible values change.
    pub async fn follow_usage(self: Arc<Self>, mut active: watch::Receiver<bool>) {
        let mut opened = self.machines.opened();

        loop {
            if watched::wait_for(&mut active, |on| *on).await.is_err() {
                return;
            }

            let current = watched::read_and_update(&mut opened, Clone::clone);
            let MeshState::Open(mesh) = current else {
                tokio::select! {
                    changed = opened.changed() => if changed.is_err() { return; },
                    changed = active.changed() => if changed.is_err() { return; },
                }
                continue;
            };

            // A read before the mesh opened failed: what is kept shows now.
            let _ = self.changes.send(Changed::Usage);
            let dirty = Arc::new(Notify::new());
            let follow = usage::follow_mesh(
                self.machines.clone(),
                mesh,
                self.usage.clone(),
                dirty.clone(),
                self.refresh_plans.subscribe(),
            );
            let publish = self.clone().publish_usage(dirty);

            tokio::select! {
                _ = follow => {}
                _ = publish => {}
                changed = opened.changed() => if changed.is_err() { return; },
                changed = watched::wait_for(&mut active, |on| !*on) => if changed.is_err() { return; },
            }
        }
    }

    async fn publish_usage(self: Arc<Self>, dirty: Arc<Notify>) {
        loop {
            dirty.notified().await;
            tokio::time::sleep(USAGE_DEBOUNCE).await;
            let _ = self.changes.send(Changed::Usage);
        }
    }

    /// What the agents cost and how much of their plans is left, as the machines said it last.
    /// While [`Session::follow_usage`] runs, `refresh` has every connected node read its plans
    /// again, and what they answer comes as a change.
    pub async fn spend(&self, refresh: bool) -> Result<SpendReport> {
        if refresh {
            self.refresh_plans.send_modify(|n| *n = n.wrapping_add(1));
        }

        let imports = self.desk().await?.import_rows();
        self.usage
            .run(move |store| usage::report(store, &imports))
            .await
    }

    /// What the agents spent on `days` of this computer's calendar, hour by hour.
    pub async fn spend_on(&self, days: RangeInclusive<NaiveDate>) -> Result<SpendPeriod> {
        let imports = self.desk().await?.import_rows();
        self.usage
            .run(move |store| usage::period(store, &imports, days))
            .await
    }

    /// Drops what was read, for a project that was removed or a credential that changed, so the
    /// next call reads again and no one is given another account's data. A read in flight is not
    /// kept.
    pub fn forget(&self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.lists.clear();
        self.runs.clear();
        self.run_details.clear();
        self.forget_accounts();
    }

    /// Drops the accounts machines' CLIs said they are signed in as, for a credential or a
    /// sign-in that changed.
    pub fn forget_accounts(&self) {
        self.hosts.gates.forget_accounts();
    }

    /// Waits for the background reads that are running.
    pub async fn settled(&self) {
        let mut reads =
            std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner));
        while reads.join_next().await.is_some() {}
    }
}

/// Whether the host's rate limit is low at `now`, by what a read said.
fn low(until: Option<SystemTime>, now: SystemTime) -> bool {
    until.is_some_and(|until| until > now)
}

/// How long a run list stays fresh: [`GOING_FRESH`] while a run goes and no host's rate limit is
/// low, else `fresh`.
fn runs_fresh(runs: &HostedRuns, fresh: Duration, now: SystemTime) -> Duration {
    let going = runs.runs.iter().any(|hosted| hosted.run.state.going());
    let limited = runs
        .hosts
        .iter()
        .any(|host| low(host.rate_limited_until, now));
    if going && !limited {
        GOING_FRESH.min(fresh)
    } else {
        fresh
    }
}

/// How long a run's details stay fresh: a finished run's for [`RUN_DONE_FRESH`], a running
/// one's for [`RUN_GOING_FRESH`], and `fresh` while the rate limit is low or for a read that
/// came back with a problem, such as a log that did not read.
fn run_fresh(detail: &ProjectRunDetail, fresh: Duration, now: SystemTime) -> Duration {
    if detail.error.is_some() {
        fresh
    } else if !detail.run.state.going() {
        RUN_DONE_FRESH
    } else if low(detail.rate_limited_until, now) {
        fresh
    } else {
        RUN_GOING_FRESH.min(fresh)
    }
}
