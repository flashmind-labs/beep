//! Projects other devices sync, added to this device with no one choosing a folder. What is
//! written here reaches every machine of the mesh and can move or delete their files, so in
//! doubt nothing is written:
//!
//! - a folder is taken only when it is missing or empty, sync's own mark aside;
//! - a `sync/` record gains or loses this device and no other: `sync_checkouts` names every
//!   checkout again, one that another device is in the middle of removing with them;
//! - no `sync/` record is made or removed, unless a person asked for the project here.

use super::checkouts::{look_at, make_and_leave_syncthing, takes};
use crate::records::sync_checkouts;
use crate::{
    desk::{Desk, Seen},
    error::{FleetError, Result},
    left_folder::{normal, within},
    records::{
        HeldSync, Place, Stored, SyncChange, WRITES, change_sync, find_project, now_ms, place_key,
        projects, read, write,
    },
};
use beep_mesh::Key;
use beep_projects::imports::{ImportError, folder::FolderPath, place::project_folder};
use beep_proto::node::{
    events::{Read, Value},
    mesh_state::SyncSpec,
    sync::{HELD_BY_SYNCTHING, ProjectStatus, Reply},
};
use futures::future::{join_all, select_all};
use iroh::EndpointId;
use std::{
    collections::{BTreeSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    time::Duration,
};

/// What the probe of a folder prints before each line it means.
const MARK: &str = "BEEP_AUTO:";
/// How long the probe may take.
const PROBE_LIMIT: Duration = Duration::from_secs(20);

/// Why a project two other devices sync is not added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waiting {
    /// Its folder here holds something, or cannot be read.
    NeedsFolder,
    /// The disk has too little room.
    LowSpace,
    /// Syncthing holds its folder on every other device, so none sends it.
    SyncOff { machines: Vec<EndpointId> },
    /// No device that has it is linked: what was done there may not be known here yet.
    NoSource,
}

/// A project two other devices sync that could come to this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub project: String,
    /// Where it would go.
    pub folder: String,
    pub waiting: Option<Waiting>,
}

/// What became of an add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    Done,
    /// Nothing was written: it is no project to add, or its records changed meanwhile.
    NotNow,
    NeedsFolder,
    LowSpace,
    /// No device that has it is linked.
    NoSource,
}

/// An add that failed.
#[derive(Debug)]
pub struct AddFailed {
    /// Something of it may be in the mesh.
    pub left: bool,
    pub error: FleetError,
}

/// The folder a person asked for the project in.
#[derive(Debug, Clone, Copy)]
pub enum SyncHere<'a> {
    /// The projects folder of this device, joined with the project's name.
    Default,
    Folder(&'a str),
}

/// What is at a folder of this device.
#[derive(Debug, PartialEq, Eq)]
struct Probe {
    /// Where it is with every link above it followed, and whether it is missing or empty.
    /// `None` for one that no project can take: a link, a file, one that cannot be read, or
    /// one inside a Git checkout.
    folder: Option<(String, bool)>,
    free: u64,
}

/// The script of [`Probe`]: it prints `free <bytes / 1024>` for the disk the folder is on, then
/// `take <path>`, `full <path>` or `keep`.
fn probe_script(folder: &FolderPath) -> String {
    format!(
        "d={word}\n\
         no() {{ echo '{MARK} keep'; exit 0; }}\n\
         p=$d; rest=\n\
         while [ ! -d \"$p\" ]; do\n\
         \x20 rest=/${{p##*/}}$rest; p=${{p%/*}}; [ -n \"$p\" ] || p=/\n\
         done\n\
         top=$(cd -- \"$p\" && pwd -P) || no\n\
         free=$(df -Pk \"$top\" | awk 'NR==2 {{print $4}}')\n\
         echo \"{MARK} free $free\"\n\
         [ ! -L \"$d\" ] || no\n\
         kind=take\n\
         if [ -e \"$d\" ]; then\n\
         \x20 [ -d \"$d\" ] && [ -r \"$d\" ] && [ -x \"$d\" ] || no\n\
         \x20 listed=$(ls -A -- \"$d\") || no\n\
         \x20 if [ -n \"$listed\" ]; then\n\
         \x20   [ \"$listed\" = .beep-sync ] && [ -f \"$d/$listed\" ] && [ ! -L \"$d/$listed\" ] || kind=full\n\
         \x20 fi\n\
         fi\n\
         q=$d\n\
         while [ \"$q\" != \"$p\" ]; do\n\
         \x20 if [ -e \"$q\" ] || [ -L \"$q\" ]; then no; fi\n\
         \x20 q=${{q%/*}}; [ -n \"$q\" ] || q=/\n\
         done\n\
         a=$top\n\
         [ \"$p\" != \"$d\" ] || a=${{top%/*}}\n\
         while :; do\n\
         \x20 [ -n \"$a\" ] || a=/\n\
         \x20 [ ! -e \"$a/.git\" ] || no\n\
         \x20 [ \"$a\" != / ] || break\n\
         \x20 a=${{a%/*}}\n\
         done\n\
         echo \"{MARK} $kind ${{top%/}}$rest\"\n",
        word = folder.shell_word(),
    )
}

/// What the probe printed; `None` when it did not say.
fn read_probe(output: &str) -> Option<Probe> {
    let mut free = None;
    let mut folder = None;

    for line in output.lines() {
        let Some(said) = line.trim_end_matches('\r').strip_prefix(MARK) else {
            continue;
        };
        let said = said.trim_start();
        let (word, rest) = said.split_once(' ').unwrap_or((said, ""));

        match word {
            "free" => free = rest.trim().parse::<u64>().ok(),
            "take" => folder = Some(Some((rest.to_owned(), true))),
            "full" => folder = Some(Some((rest.to_owned(), false))),
            "keep" => folder = Some(None),
            _ => {}
        }
    }

    Some(Probe {
        folder: folder?,
        free: free?.saturating_mul(1024),
    })
}

/// Whether `statuses` say Syncthing holds `project`'s folder.
fn held(statuses: &[ProjectStatus], project: &str) -> bool {
    statuses.iter().any(|status| {
        status.name == project
            && status
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with(HELD_BY_SYNCTHING))
    })
}

/// Whether `name`, as `org/repo`, joined to a folder stays two folders below it.
fn safe_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();

    parts.len() == 2
        && parts.iter().all(|part| {
            !matches!(*part, "" | "." | "..") && !part.chars().any(|c| c == '\\' || c.is_control())
        })
}

impl Desk {
    /// What the mesh calls each of `machines`.
    pub fn machine_names(&self, machines: &[EndpointId]) -> Vec<String> {
        machines.iter().map(|id| self.mesh.name_of(*id)).collect()
    }

    /// The projects with a checkout on this device.
    pub fn here(&self) -> BTreeSet<String> {
        let me = self.local();

        projects(&self.mesh)
            .into_iter()
            .filter(|stored| stored.places.contains_key(&me))
            .map(|stored| stored.name)
            .collect()
    }

    /// Changes when a `project/` or a `sync/` record does, or which devices are linked: a
    /// change made on a device can be on its way while its link comes up.
    pub fn quiet_revision(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.linked().hash(&mut hasher);
        self.records_revision().hash(&mut hasher);

        hasher.finish()
    }

    /// Changes when a `project/` or a `sync/` record does.
    pub fn records_revision(&self) -> u64 {
        let mut hasher = DefaultHasher::new();

        for prefix in ["project/", "sync/"] {
            for (key, value, stamp) in self.mesh.scan_stamped(prefix) {
                (key.to_string(), value, stamp).hash(&mut hasher);
            }
        }

        hasher.finish()
    }

    /// The projects with a checkout on this device that their sync does not take in, as an
    /// add that crossed a removal leaves one.
    pub fn unsynced_here(&self) -> BTreeSet<String> {
        projects(&self.mesh)
            .into_iter()
            .filter(|stored| self.left_unsynced(stored))
            .map(|stored| stored.name)
            .collect()
    }

    fn left_unsynced(&self, stored: &Stored) -> bool {
        let me = self.local();

        if !stored.places.contains_key(&me) {
            return false;
        }

        let sync = Key::Sync(stored.name.clone());

        if self.mesh.get(&sync).is_some() {
            return read::<SyncSpec>(&self.mesh, &sync)
                .is_some_and(|spec| !spec.folders.is_empty() && !spec.folders.contains_key(&me));
        }

        // Two checkouts or more always have a record; one alone needs none.
        stored
            .places
            .keys()
            .filter(|id| self.mesh.is_member(**id))
            .count()
            > 1
    }

    /// Names this device in `project`'s sync again, which left out its checkout, while a
    /// device that has the project is linked.
    async fn take_in(&self, project: &str) -> std::result::Result<Added, AddFailed> {
        let nothing = |error| AddFailed { left: false, error };
        let me = self.local();
        let _write = WRITES.lock().await;
        let Some(stored) = find_project(&self.mesh, project) else {
            return Ok(Added::NotNow);
        };
        let Some(place) = stored.places.get(&me) else {
            return Ok(Added::NotNow);
        };
        let linked = self.linked();

        if !stored.places.keys().any(|id| linked.contains(id)) {
            return Ok(Added::NoSource);
        }

        if self.mesh.get(&Key::Sync(stored.name.clone())).is_none() {
            sync_checkouts(&self.mesh, &stored).await.map_err(nothing)?;
        } else {
            change_sync(&self.mesh, &stored.name, |held| {
                Ok(match held {
                    HeldSync::Spec(mut spec) if !spec.folders.is_empty() => {
                        spec.folders.insert(me, place.folder.clone());
                        SyncChange::Write(spec)
                    }
                    _ => SyncChange::Keep,
                })
            })
            .await
            .map_err(nothing)?;
        }

        Ok(Added::Done)
    }

    /// Whether `project`'s sync record names this device.
    pub fn in_sync(&self, project: &str) -> bool {
        read::<SyncSpec>(&self.mesh, &Key::Sync(project.to_owned()))
            .is_some_and(|spec| spec.folders.contains_key(&self.local()))
    }

    /// The other devices with a live link to this one.
    fn linked(&self) -> BTreeSet<EndpointId> {
        let me = self.local();

        self.mesh
            .code_hosts()
            .into_iter()
            .filter(|status| status.online && status.device.id != me)
            .map(|status| status.device.id)
            .collect()
    }

    /// Whether `spec` names a device that has `stored` and is linked now.
    fn linked_source(&self, stored: &Stored, spec: &SyncSpec) -> bool {
        let linked = self.linked();

        spec.folders
            .keys()
            .any(|id| linked.contains(id) && stored.places.contains_key(id))
    }

    /// Whether a device that syncs `project` with this one is linked.
    pub fn has_source(&self, project: &str) -> bool {
        let online = self.linked();
        let me = self.local();

        read::<SyncSpec>(&self.mesh, &Key::Sync(project.to_owned())).is_some_and(|spec| {
            spec.folders
                .keys()
                .any(|id| *id != me && online.contains(id))
        })
    }

    /// The records of `project` and of its sync, with when each was written.
    fn records_of(&self, project: &str) -> Vec<(Key, Vec<u8>, (u64, EndpointId))> {
        let places = format!("project/{project}/");
        let own = [
            Key::Project(project.to_owned()),
            Key::Sync(project.to_owned()),
        ];

        ["project/", "sync/"]
            .into_iter()
            .flat_map(|prefix| self.mesh.scan_stamped(prefix))
            .filter(|(key, ..)| own.contains(key) || key.to_string().starts_with(&places))
            .collect()
    }

    /// The other devices that sync `stored`, when that makes it one to add here by itself: its
    /// sync runs, does not name this device, and names two or more that are in the mesh now and
    /// have a checkout.
    fn offered(&self, stored: &Stored) -> Option<Vec<EndpointId>> {
        let me = self.local();
        let name = &stored.name;

        if !safe_name(name)
            || !self.mesh.is_member(me)
            || self.mesh.get(&place_key(name, me)).is_some()
            || !self.project_sync_enabled()
        {
            return None;
        }

        let spec = read::<SyncSpec>(&self.mesh, &Key::Sync(name.clone()))?;

        if spec.paused || spec.folders.contains_key(&me) {
            return None;
        }

        let others: Vec<EndpointId> = spec
            .folders
            .keys()
            .filter(|id| self.mesh.is_member(**id) && stored.places.contains_key(*id))
            .copied()
            .collect();

        (others.len() >= 2).then_some(others)
    }

    /// This device's shell and environment.
    async fn this_device(&self) -> Result<Seen> {
        let me = self.local();

        Ok(self.seen_one(me).await.ok_or(ImportError::NoSuchMachine)?)
    }

    /// Where `project` goes on `machine` by default, for a caller that was given no folder.
    pub async fn default_folder_on(&self, project: &str, machine: EndpointId) -> Result<String> {
        let stored = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
        if !safe_name(&stored.name) {
            return Err(ImportError::BadFolder.into());
        }

        let seen = self
            .seen_one(machine)
            .await
            .ok_or(ImportError::NoSuchMachine)?;

        self.default_folder(&seen, &stored.name).await
    }

    /// Where `project` goes on a machine by default.
    async fn default_folder(&self, seen: &Seen, project: &str) -> Result<String> {
        let mut machines = [seen.machine.clone()];
        self.learn_projects_in(&mut machines, None).await;
        // One that did not say is not taken for the home folder; one that says "home" is.
        let parts: Vec<&str> = project.split('/').collect();
        let folder = machines[0]
            .projects_in
            .is_some()
            .then(|| project_folder(machines[0].folders(), &parts))
            .flatten()
            .ok_or_else(|| FleetError::refused("The machine did not say where its projects go."))?;

        // Refused here: a relative path, or one that leads up.
        match FolderPath::parse(&folder)? {
            Some(FolderPath::Absolute(folder)) => Ok(folder),
            _ => Err(ImportError::BadFolder.into()),
        }
    }

    async fn probe(&self, seen: &Seen, folder: &str) -> Result<Probe> {
        // A relative path is refused here: the script walks up until it finds a folder.
        let asked = FolderPath::parse(folder)?.ok_or(ImportError::BadFolder)?;
        let ran = seen
            .machine
            .shell()?
            .run(&probe_script(&asked), PROBE_LIMIT)
            .await
            .map_err(|e| FleetError::refused(format!("{folder} could not be read: {e:#}")))?;

        read_probe(&ran.output)
            .ok_or_else(|| FleetError::refused(format!("{folder} could not be read.")))
    }

    /// Whether `folder` lies in another project's checkout on this device, or holds one.
    fn shares_folder(&self, project: &str, folder: &str) -> bool {
        let me = self.local();
        let folder = normal(folder);

        projects(&self.mesh)
            .iter()
            .filter(|other| other.name != project)
            .filter_map(|other| other.places.get(&me))
            .any(|place| {
                let other = normal(&place.folder);
                within(&other, &folder) || within(&folder, &other)
            })
    }

    /// Whether `probe` of `folder` leaves it free for `project`: missing or empty, and no part
    /// of another project.
    fn free_for(&self, project: &str, folder: &str, probe: &Probe) -> bool {
        matches!(&probe.folder, Some((path, true))
            if !self.shares_folder(project, path) && !self.shares_folder(project, folder))
    }

    /// The projects two other devices sync that could come here, except those in `had`.
    pub async fn synced_elsewhere(&self, had: &BTreeSet<String>) -> Result<Vec<Candidate>> {
        let offered: Vec<(Stored, Vec<EndpointId>)> = projects(&self.mesh)
            .into_iter()
            .filter(|stored| !had.contains(&stored.name))
            .filter_map(|stored| {
                let others = self.offered(&stored)?;
                Some((stored, others))
            })
            .collect();

        if offered.is_empty() {
            return Ok(Vec::new());
        }

        let seen = self.this_device().await?;
        let mut candidates = Vec::new();

        for (stored, others) in offered {
            let project = stored.name;
            let folder = match self.default_folder(&seen, &project).await {
                Ok(folder) => folder,
                Err(e) => {
                    log::info!("{project} is not offered here yet: {e}");
                    continue;
                }
            };
            let linked = self.linked();
            let waiting = if !others.iter().any(|id| linked.contains(id)) {
                Some(Waiting::NoSource)
            } else if self.held_by_syncthing(&project, &others).await {
                Some(Waiting::SyncOff {
                    machines: others.clone(),
                })
            } else {
                match self.probe(&seen, &folder).await {
                    Ok(probe) => {
                        (!self.free_for(&project, &folder, &probe)).then_some(Waiting::NeedsFolder)
                    }
                    Err(e) => {
                        log::info!("{project} is not offered here yet: {e}");
                        continue;
                    }
                }
            };
            candidates.push(Candidate {
                project,
                folder,
                waiting,
            });
        }

        Ok(candidates)
    }

    /// Whether each of `others` says Syncthing holds `project`'s folder there.
    async fn held_by_syncthing(&self, project: &str, others: &[EndpointId]) -> bool {
        let said = join_all(others.iter().map(|id| async {
            self.node_statuses(*id)
                .await
                .is_some_and(|statuses| held(&statuses, project))
        }))
        .await;

        said.into_iter().all(|held| held)
    }

    /// Ends when one of `machines` pushes that Syncthing no longer holds `project` there.
    pub async fn until_syncthing_frees(&self, project: &str, machines: &[EndpointId]) {
        let freed = machines.iter().map(|machine| {
            Box::pin(async move {
                let Ok(client) = self.machines.client(*machine).await else {
                    return std::future::pending().await;
                };
                let free = client.snapshot_until(Read::SyncList, |value| match value {
                    Value::Sync(reply) => match reply.as_ref() {
                        Reply::Status { projects } => (!held(projects, project)).then_some(()),
                        _ => None,
                    },
                    _ => None,
                });

                if free.await.is_err() {
                    std::future::pending::<()>().await;
                }
            })
        });

        if !machines.is_empty() {
            select_all(freed).await;
        }
    }

    /// Adds `project` to this device without anyone asking, when it is one to add: into a
    /// missing or empty folder, with `min_free` bytes of room on its disk.
    pub async fn add_synced(
        &self,
        project: &str,
        min_free: u64,
    ) -> std::result::Result<Added, AddFailed> {
        let nothing = |error| AddFailed { left: false, error };
        let Some(stored) = find_project(&self.mesh, project) else {
            return Ok(Added::NotNow);
        };

        let Some(others) = self.offered(&stored) else {
            return Ok(Added::NotNow);
        };

        if !others.iter().any(|id| self.linked().contains(id)) {
            return Ok(Added::NoSource);
        }

        let records = self.records_of(&stored.name);
        let seen = self.this_device().await.map_err(nothing)?;
        let folder = self
            .default_folder(&seen, &stored.name)
            .await
            .map_err(nothing)?;
        let probe = self.probe(&seen, &folder).await.map_err(nothing)?;

        if probe.free < min_free {
            return Ok(Added::LowSpace);
        }
        if !self.free_for(&stored.name, &folder, &probe) {
            return Ok(Added::NeedsFolder);
        }

        let path = self
            .make_folder(&seen, &stored, &folder)
            .await
            .map_err(nothing)?;
        // Asked again, right before the records name it: making it took a while.
        let probe = self.probe(&seen, &folder).await.map_err(nothing)?;

        if !self.free_for(&stored.name, &folder, &probe) {
            return Ok(Added::NeedsFolder);
        }

        self.join_here(&stored.name, path, &records, |desk, stored| {
            desk.offered(stored)
                .is_some_and(|others| others.iter().any(|id| desk.linked().contains(id)))
        })
        .await
    }

    /// Adds `project` to this device as a person asked: into the folder they chose, which may
    /// be any the desktop would take, or into the default one, which must be missing, empty or
    /// a checkout of the project.
    pub async fn sync_here(
        &self,
        project: &str,
        folder: SyncHere<'_>,
        min_free: u64,
    ) -> std::result::Result<Added, AddFailed> {
        let nothing = |error| AddFailed { left: false, error };
        let me = self.local();
        let stored = find_project(&self.mesh, project)
            .ok_or(FleetError::NotFound)
            .map_err(nothing)?;
        let records = self.records_of(&stored.name);
        let sync = Key::Sync(stored.name.clone());
        let spec = read::<SyncSpec>(&self.mesh, &sync);

        if self.left_unsynced(&stored) {
            return self.take_in(&stored.name).await;
        }

        if stored.places.contains_key(&me) {
            return Err(nothing(FleetError::refused(format!(
                "{} is on this device already.",
                stored.name
            ))));
        }
        if self.mesh.get(&sync).is_some()
            && spec.as_ref().is_none_or(|spec| spec.folders.is_empty())
        {
            return Err(nothing(FleetError::refused(format!(
                "{} is pinned to where it is: it never syncs.",
                stored.name
            ))));
        }

        let seen = self.this_device().await.map_err(nothing)?;
        let chosen = match folder {
            SyncHere::Folder(folder) => folder.to_owned(),
            SyncHere::Default => {
                if !safe_name(&stored.name) {
                    return Err(nothing(ImportError::BadFolder.into()));
                }

                self.default_folder(&seen, &stored.name)
                    .await
                    .map_err(nothing)?
            }
        };
        let probe = self.probe(&seen, &chosen).await.map_err(nothing)?;

        if probe.free < min_free {
            return Ok(Added::LowSpace);
        }

        if matches!(folder, SyncHere::Default) && !self.free_for(&stored.name, &chosen, &probe) {
            let checkout = match &probe.folder {
                Some((path, false)) if !self.shares_folder(&stored.name, path) => {
                    let (_, there) = look_at(&seen, &chosen).await.map_err(nothing)?;
                    there.origin.is_some() && takes(self, &stored, &there).is_ok()
                }
                _ => false,
            };

            if !checkout {
                return Ok(Added::NeedsFolder);
            }
        }

        // No other device syncs it yet, so there is a record to make, as the desktop does.
        if spec.is_none() {
            // Two checkouts and no record is what a removal leaves halfway: a record made
            // now would name the one being removed.
            if stored
                .places
                .keys()
                .filter(|id| self.mesh.is_member(**id))
                .count()
                > 1
            {
                return Err(nothing(FleetError::refused(format!(
                    "{} is changing on other machines. Try again.",
                    stored.name
                ))));
            }

            return match self
                .add_to_machine(&stored.name, &me.to_string(), &chosen)
                .await
            {
                Ok(_) => Ok(Added::Done),
                Err(error) => Err(AddFailed {
                    left: self.mesh.get(&place_key(&stored.name, me)).is_some(),
                    error,
                }),
            };
        }

        let (_, there) = look_at(&seen, &chosen).await.map_err(nothing)?;
        takes(self, &stored, &there).map_err(nothing)?;
        let path = make_and_leave_syncthing(
            self,
            &seen,
            &FolderPath::parse(&chosen)
                .map_err(FleetError::from)
                .map_err(nothing)?
                .ok_or_else(|| nothing(ImportError::BadFolder.into()))?,
            there,
            &stored.record,
        )
        .await
        .map_err(nothing)?;

        self.join_here(&stored.name, path, &records, |_, _| true)
            .await
    }

    /// Makes `folder` for `stored` and gives the path the node there spells it with.
    async fn make_folder(&self, seen: &Seen, stored: &Stored, folder: &str) -> Result<String> {
        let (asked, there) = look_at(seen, folder).await?;

        if there.exists && !there.empty {
            return Err(FleetError::refused(format!(
                "{} has other files. Choose an empty folder.",
                there.path
            )));
        }

        make_and_leave_syncthing(self, seen, &asked, there, &stored.record).await
    }

    /// Records this device's checkout of `project` in `folder`, and names the device in its
    /// sync record, when `records` are still as they were and `still` holds.
    async fn join_here(
        &self,
        project: &str,
        folder: String,
        records: &[(Key, Vec<u8>, (u64, EndpointId))],
        still: impl Fn(&Self, &Stored) -> bool,
    ) -> std::result::Result<Added, AddFailed> {
        let me = self.local();
        let _write = WRITES.lock().await;
        let Some(stored) = find_project(&self.mesh, project) else {
            return Ok(Added::NotNow);
        };
        let nothing = |error| AddFailed { left: false, error };
        // The record first: it says nothing to a node until the checkout is there, and a
        // change that arrived since leaves nothing written.
        let named = change_sync(&self.mesh, &stored.name, |held| {
            let HeldSync::Spec(mut spec) = held else {
                return Ok(SyncChange::Keep);
            };

            if self.records_of(&stored.name) != records || !still(self, &stored) {
                return Ok(SyncChange::Keep);
            }

            spec.folders.insert(me, folder.clone());

            Ok(SyncChange::Write(spec))
        })
        .await
        .map_err(nothing)?;

        if !named {
            return Ok(Added::NotNow);
        }

        let place = Place {
            folder,
            imported_ms: now_ms(),
            // `.git/config` comes from the others, and with it their `origin`.
            fork: stored.places.values().find_map(|place| place.fork.clone()),
        };
        write(&self.mesh, place_key(&stored.name, me), Some(&place))
            .await
            .map_err(|error| AddFailed { left: true, error })?;

        Ok(Added::Done)
    }

    /// `spec`, the record of `project`, with this device as its checkout here says; `None`
    /// when it stands as it is.
    fn with_this_device(&self, project: &str, mut spec: SyncSpec) -> Option<SyncSpec> {
        let me = self.local();

        // A project being forgotten: a write now could outlive the delete of its sync.
        if spec.folders.is_empty() || self.mesh.get(&Key::Project(project.to_owned())).is_none() {
            return None;
        }

        let place_key = place_key(project, me);
        let named = spec.folders.contains_key(&me);

        if self.mesh.get(&place_key).is_none() {
            if !named {
                return None;
            }

            spec.folders.remove(&me);

            return (!spec.folders.is_empty()).then_some(spec);
        }

        if named {
            return None;
        }

        // Put back as added: only while a device that has it says what became of it.
        let stored = find_project(&self.mesh, project)?;

        if !self.linked_source(&stored, &spec) {
            return None;
        }

        let place = read::<Place>(&self.mesh, &place_key)?;
        spec.folders.insert(me, place.folder);

        Some(spec)
    }

    /// Puts this device, and only it, back into the sync records that lost it to another
    /// writer, and takes it out of those whose checkout here is gone. A record is neither made
    /// nor removed, and none is left naming no device, which would pin its project.
    pub async fn keep_in_sync(&self) -> Result<()> {
        let me = self.local();
        let _write = WRITES.lock().await;

        if !self.mesh.is_member(me) {
            return Ok(());
        }

        for (key, _) in self.mesh.scan("sync/") {
            let Key::Sync(name) = &key else {
                continue;
            };

            change_sync(&self.mesh, name, |held| {
                let HeldSync::Spec(spec) = held else {
                    return Ok(SyncChange::Keep);
                };

                Ok(self
                    .with_this_device(name, spec)
                    .map_or(SyncChange::Keep, SyncChange::Write))
            })
            .await?;
        }

        Ok(())
    }
}

#[cfg(all(test, unix))]
#[path = "../tests/auto_add.rs"]
mod tests;
