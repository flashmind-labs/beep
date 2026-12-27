//! Projects the user's other devices sync come to this one with their files, with no one
//! picking a folder. What is safe to write is `beep_fleet`'s to say; this keeps what this
//! device added, and says when a pass runs.
//!
//! Every project ever seen here stays in `had`, so one taken off, by whoever, is never added
//! again on its own.

use anyhow::{Context, Result};
use beep_app::{App, Call, FromCall, Ran, Reply, fleet::Fleet};
use beep_fleet::{Added, Desk, Session, SyncHere, Waiting};
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::to_raw_value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc, oneshot},
    task::spawn_blocking,
    time::{Instant, sleep_until},
};
use tokio_util::task::AbortOnDropHandle;

/// Adding stops while the disk of the projects folder has less room.
pub const MIN_FREE: u64 = 5 * 1024 * 1024 * 1024;
/// How long the projects' and syncs' records stay as they are before a pass. Taking a project
/// off a machine writes its sync first and its checkout second: a pass between the two would
/// put the machine back into the sync while its folder is deleted.
const QUIET: Duration = Duration::from_secs(5);
/// The longest what a person asked for waits for the records to be quiet.
const ASKED_AT_MOST: Duration = Duration::from_secs(30);
const FILE: &str = "auto-add.json";
const EVENT: &str = "web-projects-changed";
type AsyncMutex<T> = tokio::sync::Mutex<T>;
const UNREADABLE: &str = "auto-add.json in the data folder cannot be read. Nothing is added.";

/// What is saved of the automatic adding.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The mesh `had` and the rest are of.
    mesh: Option<String>,
    automatic: bool,
    had: BTreeSet<String>,
    /// Why an add that may have left something behind did not finish.
    failed: BTreeMap<String, String>,
    /// Added while no device that has it was online.
    no_device: BTreeSet<String>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            mesh: None,
            automatic: true,
            had: BTreeSet::new(),
            failed: BTreeMap::new(),
            no_device: BTreeSet::new(),
        }
    }
}

impl Kept {
    /// Starts over on another mesh than what was kept is of, where the same names are other
    /// projects. Says whether that changed anything.
    fn belongs_to(&mut self, mesh: &str) -> bool {
        if self.mesh.as_deref() == Some(mesh) {
            return false;
        }

        if self.mesh.is_some() {
            self.had.clear();
            self.failed.clear();
            self.no_device.clear();
        }
        self.mesh = Some(mesh.to_owned());

        true
    }

    /// Takes `project` out of `had` again: only when the add that asks `put_in` it, and never
    /// while this device has it.
    fn forget(&mut self, project: &str, put_in: bool, here: &BTreeSet<String>) -> bool {
        put_in && !here.contains(project) && self.had.remove(project)
    }
}

/// Why a project is not here, or its files are not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
enum Why {
    NeedsFolder,
    LowSpace,
    SyncOff(String),
    Failed(String),
    NoDevice,
    /// It has a checkout here that its sync does not take in.
    NotSyncing,
}

impl From<Waiting> for Why {
    fn from(waiting: Waiting) -> Self {
        match waiting {
            Waiting::NeedsFolder => Self::NeedsFolder,
            Waiting::LowSpace => Self::LowSpace,
            Waiting::SyncOff { .. } => Self::SyncOff(String::new()),
            Waiting::NoSource => Self::NoDevice,
        }
    }
}

/// What the page shows.
#[derive(Serialize)]
struct Shown {
    automatic: bool,
    adding: Option<String>,
    waiting: BTreeMap<String, Why>,
}

#[derive(Default)]
struct State {
    /// `None` when the file does not read: what was taken off cannot be told, so nothing is
    /// added and nothing is written over it.
    kept: Option<Kept>,
    adding: Option<String>,
    /// What the last pass found waiting.
    waiting: BTreeMap<String, Why>,
    /// Why what a person asked for is not here, kept until it is.
    asked: BTreeMap<String, Why>,
    /// Has a checkout here that its sync leaves out.
    unsynced: BTreeSet<String>,
    /// Listens for Syncthing to let go of what the last pass found held.
    freeing: Option<AbortOnDropHandle<()>>,
}

struct Ask {
    project: String,
    folder: Option<String>,
    done: oneshot::Sender<Result<(), String>>,
}

struct Inner {
    app: App,
    file: PathBuf,
    min_free: u64,
    state: Mutex<State>,
    /// Held while what is saved changes, so no change is lost to another.
    writing: AsyncMutex<()>,
    /// Asks for a pass: the switch was turned on, or Syncthing let a folder go.
    turned_on: Arc<Notify>,
    asks: mpsc::UnboundedSender<Ask>,
}

/// The automatic adding, as the app holds it for the commands.
#[derive(Clone)]
struct AutoAdd(Arc<Inner>);

/// The saved state in `file`; `None` when it is there and does not read.
fn load(file: &Path) -> Option<Kept> {
    match fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| log::error!("{FILE}: {e}"))
            .ok(),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(Kept::default()),
        Err(e) => {
            log::error!("{FILE}: {e}");
            None
        }
    }
}

/// Puts `kept` in `file`, on disk before this returns.
fn save(file: &Path, kept: &Kept) -> Result<()> {
    let next = file.with_extension("next");
    let mut out = fs::File::create(&next).context("making it")?;
    out.write_all(&serde_json::to_vec_pretty(kept)?)?;
    out.sync_all()?;
    fs::rename(&next, file).context("putting it in place")?;
    #[cfg(unix)]
    if let Some(folder) = file.parent() {
        fs::File::open(folder)?.sync_all()?;
    }

    Ok(())
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes what is saved. `change` says whether it did, and nothing is written when not.
    /// Fails, with nothing changed, when it cannot be saved.
    async fn keep(&self, change: impl FnOnce(&mut Kept) -> bool) -> Result<bool> {
        let _one = self.writing.lock().await;
        let mut next = self.state().kept.clone().context(UNREADABLE)?;

        if !change(&mut next) {
            return Ok(false);
        }

        let (file, saved) = (self.file.clone(), next.clone());
        spawn_blocking(move || save(&file, &saved))
            .await
            .context("saving")?
            .with_context(|| format!("saving {FILE}"))?;
        self.state().kept = Some(next);

        Ok(true)
    }

    fn automatic(&self) -> bool {
        self.state()
            .kept
            .as_ref()
            .is_some_and(|kept| kept.automatic)
    }

    fn tell(&self) {
        if let Err(e) = self.app.emit(EVENT, ()) {
            log::debug!("{EVENT}: {e}");
        }
    }

    fn set_adding(&self, project: Option<&str>) {
        self.state().adding = project.map(str::to_owned);
        self.tell();
    }

    fn shown(&self) -> Result<Shown, String> {
        let state = self.state();
        let kept = state.kept.as_ref().ok_or(UNREADABLE)?;
        let mut waiting = state.waiting.clone();
        waiting.extend(state.asked.clone());
        waiting.extend(
            state
                .unsynced
                .iter()
                .map(|project| (project.clone(), Why::NotSyncing)),
        );
        waiting.extend(
            kept.no_device
                .iter()
                .map(|project| (project.clone(), Why::NoDevice)),
        );
        waiting.extend(
            kept.failed
                .iter()
                .map(|(project, why)| (project.clone(), Why::Failed(why.clone()))),
        );

        Ok(Shown {
            automatic: kept.automatic,
            adding: state.adding.clone(),
            waiting,
        })
    }

    async fn records_revision(&self) -> Option<u64> {
        let desk = self.desk().await.ok()?;

        Some(desk.records_revision())
    }

    async fn revision(&self) -> Option<u64> {
        let desk = self.desk().await.ok()?;

        Some(desk.quiet_revision())
    }

    async fn desk(&self) -> Result<Desk> {
        let session = self.app.state::<Arc<Session>>().inner().clone();
        Ok(session.desk().await?)
    }

    /// Notes the projects on this device in `had`, and drops what no longer waits.
    async fn note(&self, desk: &Desk) -> Result<()> {
        let (mesh, here) = (desk.mesh_id().to_string(), desk.here());
        let unsynced = desk.unsynced_here();
        let left_out = {
            let mut state = self.state();
            state.asked.retain(|project, _| !here.contains(project));
            let changed = state.unsynced != unsynced;
            state.unsynced = unsynced;
            changed
        };
        let changed = self
            .keep(|kept| {
                let moved = kept.belongs_to(&mesh);
                let before = (kept.had.len(), kept.no_device.len(), kept.failed.len());
                kept.had.extend(here.iter().cloned());
                kept.no_device
                    .retain(|project| here.contains(project) && !desk.has_source(project));
                kept.failed
                    .retain(|project, _| !here.contains(project) || !desk.in_sync(project));

                moved || before != (kept.had.len(), kept.no_device.len(), kept.failed.len())
            })
            .await?;

        if changed || left_out {
            self.tell();
        }

        Ok(())
    }

    /// Adds what two other devices sync and this one never had, one at a time.
    async fn pass(&self) -> Result<()> {
        let desk = self.desk().await?;
        self.note(&desk).await?;
        desk.keep_in_sync().await?;
        let had = self.state().kept.clone().context(UNREADABLE)?.had;
        let mut waiting = BTreeMap::new();
        let mut held = Vec::new();

        if self.automatic() {
            for candidate in desk.synced_elsewhere(&had).await? {
                let project = candidate.project;

                // Turned off since the pass began: it ends here.
                if !self.automatic() {
                    break;
                }

                match candidate.waiting {
                    Some(Waiting::SyncOff { machines }) => {
                        let names = desk.machine_names(&machines).join(", ");
                        waiting.insert(project.clone(), Why::SyncOff(names));
                        held.push((project, machines));
                    }
                    Some(why) => {
                        waiting.insert(project, Why::from(why));
                    }
                    None => {
                        if let Some(why) = self.add(&desk, &project).await? {
                            waiting.insert(project, why);
                        }
                    }
                }
            }
        }

        let freeing = (!held.is_empty()).then(|| {
            let poke = self.turned_on.clone();

            AbortOnDropHandle::new(tokio::spawn(async move {
                let waits = held.iter().map(|(project, machines)| {
                    Box::pin(desk.until_syncthing_frees(project, machines))
                });
                futures::future::select_all(waits).await;
                poke.notify_one();
            }))
        });
        {
            let mut state = self.state();
            state.freeing = freeing;

            // Turned off, what the pass found is of no use.
            if state.kept.as_ref().is_some_and(|kept| kept.automatic) {
                state.waiting = waiting;
            }
        }
        self.tell();

        Ok(())
    }

    /// Adds `project` on its own, and says why it still waits.
    async fn add(&self, desk: &Desk, project: &str) -> Result<Option<Why>> {
        // Saved first: after a crash in the add, a removal must still hold.
        let put_in = self
            .keep(|kept| kept.had.insert(project.to_owned()))
            .await?;
        self.set_adding(Some(project));
        let said = desk.add_synced(project, self.min_free).await;
        self.set_adding(None);
        let forget = || self.keep(|kept| kept.forget(project, put_in, &desk.here()));

        let why = match said {
            Ok(Added::Done) => {
                self.added(desk, project).await?;
                None
            }
            Ok(Added::NotNow) => {
                forget().await?;
                None
            }
            Ok(Added::NeedsFolder) => {
                forget().await?;
                Some(Why::NeedsFolder)
            }
            Ok(Added::LowSpace) => {
                forget().await?;
                Some(Why::LowSpace)
            }
            Ok(Added::NoSource) => {
                forget().await?;
                Some(Why::NoDevice)
            }
            Err(failed) => {
                log::warn!("{project} was not added: {}", failed.error);
                let why = failed.error.to_string();

                if failed.left {
                    self.keep(|kept| {
                        kept.failed.insert(project.to_owned(), why);
                        true
                    })
                    .await?;
                    None
                } else {
                    forget().await?;
                    Some(Why::Failed(why))
                }
            }
        };

        Ok(why)
    }

    /// `project` came here.
    async fn added(&self, desk: &Desk, project: &str) -> Result<()> {
        let alone = !desk.has_source(project);
        {
            let mut state = self.state();
            state.waiting.remove(project);
            state.asked.remove(project);
        }
        self.keep(|kept| {
            kept.failed.remove(project);

            if alone {
                kept.no_device.insert(project.to_owned());
            }

            true
        })
        .await?;

        Ok(())
    }

    /// A person asked for `project` here.
    async fn sync_here(&self, project: &str, folder: Option<&str>) -> Result<()> {
        let desk = self.desk().await?;
        self.note(&desk).await?;
        let put_in = self
            .keep(|kept| kept.had.insert(project.to_owned()))
            .await?;
        let folder = folder.map_or(SyncHere::Default, SyncHere::Folder);
        self.set_adding(Some(project));
        let said = desk.sync_here(project, folder, self.min_free).await;
        self.set_adding(None);
        let forget = || self.keep(|kept| kept.forget(project, put_in, &desk.here()));
        let why = match said {
            Ok(Added::Done) => {
                self.added(&desk, project).await?;
                self.tell();

                return Ok(());
            }
            Ok(Added::NotNow) => {
                forget().await?;
                anyhow::bail!("{project} changed just now. Try again.");
            }
            Ok(Added::NeedsFolder) => Why::NeedsFolder,
            Ok(Added::LowSpace) => Why::LowSpace,
            Ok(Added::NoSource) => Why::NoDevice,
            Err(failed) => {
                if !failed.left {
                    forget().await?;
                }
                return Err(failed.error.into());
            }
        };
        forget().await?;
        self.state().asked.insert(project.to_owned(), why);
        self.tell();

        Ok(())
    }
}

impl Inner {
    async fn answer(&self, ask: Ask) {
        let said = self.sync_here(&ask.project, ask.folder.as_deref()).await;
        // A page that left hears nothing.
        let _ = ask.done.send(said.map_err(|e| format!("{e:#}")));
    }
}

/// Keeps `had` in step with each change to the mesh, also while a pass or an add runs, so what
/// another device adds here and takes off again is known to have been here.
async fn follow_here(inner: Arc<Inner>) {
    let fleet = inner.app.state::<Arc<Fleet>>().inner().clone();
    let mut changes = fleet.changes();

    loop {
        match inner.desk().await {
            Ok(desk) => {
                if let Err(e) = inner.note(&desk).await {
                    log::warn!("{e:#}");
                }
            }
            Err(e) => log::debug!("no mesh yet: {e:#}"),
        }

        if !changes.changed().await {
            return;
        }
    }
}

/// When the next pass runs: once the records have been as they are for [`QUIET`].
struct Pacing {
    /// The records' revision as last seen; `None` while there is no mesh.
    revision: Option<u64>,
    /// When they last changed.
    changed: Instant,
    due: Option<Instant>,
    /// The records alone, which a person's ask waits on: who is linked is not part of them.
    records: Option<u64>,
    records_changed: Instant,
}

impl Pacing {
    fn new() -> Self {
        Self {
            revision: None,
            changed: Instant::now(),
            due: Some(Instant::now() + QUIET),
            records: None,
            records_changed: Instant::now(),
        }
    }

    fn later(&mut self) {
        self.due = Some(Instant::now() + QUIET);
    }

    /// The mesh changed. A change to the records starts the wait again; anything else only
    /// asks for a pass when none waits.
    fn woke(&mut self, revision: Option<u64>) {
        if revision != self.revision {
            self.changed = Instant::now();
            self.later();
        } else if self.due.is_none() {
            self.later();
        }
        self.revision = revision;
    }

    /// The records as they are now.
    fn records_woke(&mut self, records: Option<u64>) {
        if records != self.records {
            self.records = records;
            self.records_changed = Instant::now();
        }
    }

    /// When what a person asked at `asked` runs: once the records were quiet, and at the
    /// latest `ASKED_AT_MOST` after the ask.
    fn ask_due(&self, asked: Instant) -> Instant {
        (self.records_changed + QUIET).min(asked + ASKED_AT_MOST)
    }

    /// The wait ran out, with the records at `revision`: whether the pass runs now. It waits
    /// again when they changed and nothing woke for it yet.
    fn fire(&mut self, revision: Option<u64>) -> bool {
        if revision != self.revision {
            self.revision = revision;
            self.changed = Instant::now();
            self.later();

            return false;
        }

        self.due = None;

        true
    }
}

/// The one task that adds: a pass once the records were quiet, and what a person asks for.
async fn run_passes(inner: Arc<Inner>, mut asks: mpsc::UnboundedReceiver<Ask>) {
    let fleet = inner.app.state::<Arc<Fleet>>().inner().clone();
    let mut changes = fleet.changes();
    let mut pacing = Pacing::new();
    // What a person asked for while the records moved, and when.
    let mut queued: Vec<(Ask, Instant)> = Vec::new();

    loop {
        let asked_due = queued.iter().map(|(_, at)| pacing.ask_due(*at)).min();

        tokio::select! {
            // A change that waits is seen before the pass it puts off.
            biased;
            changed = changes.changed() => {
                if !changed {
                    return;
                }

                pacing.woke(inner.revision().await);
                pacing.records_woke(inner.records_revision().await);
            }
            () = inner.turned_on.notified() => pacing.later(),
            ask = asks.recv() => {
                let Some(ask) = ask else {
                    return;
                };

                let now = Instant::now();
                pacing.records_woke(inner.records_revision().await);

                if pacing.ask_due(now) <= now {
                    inner.answer(ask).await;
                } else {
                    inner.set_adding(Some(&ask.project));
                    queued.push((ask, now));
                }
            }
            () = sleep_until(asked_due.unwrap_or_else(Instant::now)), if asked_due.is_some() => {
                // A change nothing woke for yet starts the quiet again.
                pacing.records_woke(inner.records_revision().await);
                let now = Instant::now();
                let (ready, waiting): (Vec<_>, Vec<_>) = queued
                    .into_iter()
                    .partition(|(_, at)| pacing.ask_due(*at) <= now);
                queued = waiting;

                for (ask, _) in ready {
                    inner.answer(ask).await;
                }
            }
            () = sleep_until(pacing.due.unwrap_or_else(Instant::now)), if pacing.due.is_some() => {
                if !pacing.fire(inner.revision().await) {
                    continue;
                }

                if let Err(e) = inner.pass().await {
                    log::warn!("the synced projects were not added: {e:#}");
                }
            }
        }
    }
}

/// What a test sets to have the disk count as full.
fn min_free() -> u64 {
    #[cfg(feature = "test-support")]
    if let Ok(said) = std::env::var("BEEP_TEST_MIN_FREE")
        && let Ok(bytes) = said.parse()
    {
        return bytes;
    }

    MIN_FREE
}

/// Starts the automatic adding of the started `app`, which keeps its state in `data`.
pub(crate) fn start(app: &App, data: &Path) {
    let file = data.join(FILE);
    let (asks, asked) = mpsc::unbounded_channel();
    let state = State {
        kept: load(&file),
        ..State::default()
    };
    let inner = Arc::new(Inner {
        app: app.clone(),
        file,
        min_free: min_free(),
        state: Mutex::new(state),
        writing: AsyncMutex::new(()),
        turned_on: Arc::default(),
        asks,
    });
    app.manage(AutoAdd(inner.clone()));
    tokio::spawn(follow_here(inner.clone()));
    tokio::spawn(run_passes(inner, asked));
}

fn answer(value: Result<impl Serialize, String>) -> Result<Reply, Value> {
    let value = value.map_err(Value::String)?;

    to_raw_value(&value)
        .map(Reply::Json)
        .map_err(|e| Value::String(e.to_string()))
}

/// Runs `name` when it is one of the commands of the automatic adding.
pub(crate) fn run(name: &str, call: &Call) -> Option<Ran> {
    if !matches!(name, "web_projects" | "web_projects_set" | "web_sync_here") {
        return None;
    }

    // Not managed, the host answers as for any command it does not know.
    let auto = call.app.try_state::<AutoAdd>()?;
    let inner = auto.0.clone();
    let refused = |e: beep_app::error::DesktopError| Ran::Now(Err(Value::String(e.to_string())));
    let ran = match name {
        "web_projects" => Ran::Now(answer(inner.shown())),
        "web_projects_set" => {
            let automatic = match bool::from_call(call, "automatic") {
                Ok(automatic) => automatic,
                Err(e) => return Some(refused(e)),
            };

            Ran::Later(Box::pin(async move {
                let saved = inner
                    .keep(|kept| {
                        kept.automatic = automatic;
                        true
                    })
                    .await;

                // What waits goes from the page only once the switch is saved.
                if saved.is_ok() {
                    if automatic {
                        inner.turned_on.notify_one();
                    } else {
                        inner.state().waiting.clear();
                    }
                    inner.tell();
                }

                answer(saved.map(|_| ()).map_err(|e| format!("{e:#}")))
            }))
        }
        _ => {
            let project = match String::from_call(call, "project") {
                Ok(project) => project,
                Err(e) => return Some(refused(e)),
            };
            let folder = match Option::<String>::from_call(call, "folder") {
                Ok(folder) => folder,
                Err(e) => return Some(refused(e)),
            };
            let (done, said) = oneshot::channel();
            let _ = inner.asks.send(Ask {
                project,
                folder,
                done,
            });

            Ran::Later(Box::pin(async move {
                let said = said
                    .await
                    .unwrap_or_else(|_| Err("The app is closing.".to_owned()));
                answer(said)
            }))
        }
    };

    Some(ran)
}

#[cfg(test)]
#[path = "tests/auto_add.rs"]
mod tests;
