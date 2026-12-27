//! What the desktop keeps in the mesh's replicated state: projects, groups, pins, and the
//! saved text of the user's instructions. Sync, credentials and agent settings use the types the
//! nodes read (`beep_proto::node::mesh_state`). Values are compact msgpack, so a field is added
//! only at the end with `#[serde(default)]`.

use crate::AsyncMutex;
use crate::error::Result;
pub(crate) use beep_mesh::values::{decode, read, scan};
use beep_mesh::{Key, Mesh};
pub(crate) use beep_proto::node::mesh_state::Place;
use beep_proto::node::mesh_state::{ProjectSyncSettings, StateValue, SyncSpec};
use chrono::{DateTime, Utc};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Every read-modify-write of a record takes this, so two calls in this process never overwrite
/// each other's change.
pub(crate) static WRITES: AsyncMutex<()> = AsyncMutex::const_new(());

/// `project/<org/repo>`. Where it is checked out is one key per machine,
/// `project/<org/repo>/<machine>`, so two desktops that import it on different machines never
/// overwrite each other.
pub use beep_proto::node::mesh_state::ProjectRecord;

/// `group/<id>`: folders the sidebar lists projects under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRecord {
    pub name: String,
    pub paths: Vec<String>,
    pub created_ms: u64,
}

/// `pin/<project>`: a project pinned to the top of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRecord {
    pub at_ms: u64,
}

pub use beep_proto::node::mesh_state::SavedVersion;

impl StateValue for GroupRecord {}
impl StateValue for PinRecord {}

/// A project as the mesh holds it.
pub(crate) struct Stored {
    pub(crate) name: String,
    pub(crate) record: ProjectRecord,
    pub(crate) places: BTreeMap<EndpointId, Place>,
}

/// Every project, with its places.
pub(crate) fn projects(mesh: &Mesh) -> Vec<Stored> {
    let mut found: BTreeMap<String, Stored> = BTreeMap::new();
    let mut places = Vec::new();

    for (key, bytes) in mesh.scan("project/") {
        let Key::Project(name) = &key else { continue };

        // One `/` in a key's name is a project, two a place of it.
        match name.matches('/').count() {
            1 => {
                if let Some(record) = decode::<ProjectRecord>(&key, &bytes) {
                    found.insert(
                        name.clone(),
                        Stored {
                            name: name.clone(),
                            record,
                            places: BTreeMap::new(),
                        },
                    );
                }
            }
            2 => {
                let Some((project, machine)) = name.rsplit_once('/') else {
                    continue;
                };
                let (Ok(machine), Some(place)) =
                    (machine.parse::<EndpointId>(), decode::<Place>(&key, &bytes))
                else {
                    continue;
                };
                places.push((project.to_owned(), machine, place));
            }
            _ => {}
        }
    }

    for (project, machine, place) in places {
        if let Some(stored) = found.get_mut(&project) {
            stored.places.insert(machine, place);
        }
    }

    found.into_values().collect()
}

/// The project called `name`, in any case.
pub(crate) fn find_project(mesh: &Mesh, name: &str) -> Option<Stored> {
    projects(mesh)
        .into_iter()
        .find(|stored| stored.name.eq_ignore_ascii_case(name.trim()))
}

/// What a project's `sync/` record holds, read for a change.
pub(crate) enum HeldSync {
    Missing,
    /// It may say more than this build knows.
    Unreadable,
    Spec(SyncSpec),
}

/// What a change makes of a `sync/` record.
pub(crate) enum SyncChange {
    Keep,
    Write(SyncSpec),
    Delete,
}

/// Changes `project`'s `sync/` record as `change` says, from what it holds now, and again from
/// a fresh read each time another write arrived between the two: a record is one value, and
/// writing over one not read would undo that write. Says whether it wrote. The caller holds
/// `WRITES`.
pub(crate) async fn change_sync(
    mesh: &Mesh,
    project: &str,
    mut change: impl FnMut(HeldSync) -> Result<SyncChange>,
) -> Result<bool> {
    let key = Key::Sync(project.to_owned());

    loop {
        let held = mesh.held(&key).await?;
        let spec = match &held.value {
            None => HeldSync::Missing,
            Some(bytes) => match decode::<SyncSpec>(&key, bytes) {
                Some(spec) => HeldSync::Spec(spec),
                None => HeldSync::Unreadable,
            },
        };
        let value = match change(spec)? {
            SyncChange::Keep => return Ok(false),
            SyncChange::Write(spec) => Some(spec.to_bytes().map_err(anyhow::Error::from)?),
            SyncChange::Delete => None,
        };

        #[cfg(any(test, feature = "test-util"))]
        arrive().await;

        if mesh.swap(key.clone(), &held, value).await? {
            return Ok(true);
        }
    }
}

#[cfg(any(test, feature = "test-util"))]
type Arriving = std::cell::RefCell<Option<futures::future::BoxFuture<'static, ()>>>;

#[cfg(any(test, feature = "test-util"))]
tokio::task_local! {
    static ARRIVING: Arriving;
}

/// Runs the write a test sets to arrive between a read and its write, once.
#[cfg(any(test, feature = "test-util"))]
async fn arrive() {
    let write = ARRIVING.try_with(|write| write.borrow_mut().take()).ok();

    if let Some(write) = write.flatten() {
        write.await;
    }
}

/// Runs `change`, with `write` arriving in the middle of its first change of a `sync/` record,
/// as another device's write does.
#[cfg(any(test, feature = "test-util"))]
pub async fn with_a_write_in_between<T>(
    write: impl Future<Output = ()> + Send + 'static,
    change: impl Future<Output = T>,
) -> T {
    let write: futures::future::BoxFuture<'static, ()> = Box::pin(write);

    ARRIVING
        .scope(std::cell::RefCell::new(Some(write)), change)
        .await
}

/// Keeps `stored` in step on every machine of the mesh with a checkout: its `sync/` record names
/// them once there are two, and what else the record says stays. A record with no machines is a
/// project pinned to where it is, which never syncs. The caller holds `WRITES`.
pub(crate) async fn sync_checkouts(mesh: &Mesh, stored: &Stored) -> Result<()> {
    change_sync(mesh, &stored.name, |held| {
        // Read with the record: a checkout removed meanwhile is not named again.
        let Some(stored) = find_project(mesh, &stored.name) else {
            return Ok(SyncChange::Keep);
        };
        let places: Vec<(&EndpointId, &Place)> = stored
            .places
            .iter()
            .filter(|(machine, _)| mesh.is_member(**machine))
            .collect();
        if places.len() < 2 {
            return Ok(SyncChange::Keep);
        }

        let (mut spec, before) = match held {
            HeldSync::Missing => (SyncSpec::default(), None),
            HeldSync::Unreadable => return Ok(SyncChange::Keep),
            HeldSync::Spec(spec) if spec.folders.is_empty() => return Ok(SyncChange::Keep),
            HeldSync::Spec(spec) => (spec.clone(), Some(spec)),
        };

        for (machine, place) in places {
            spec.folders.insert(*machine, place.folder.clone());
        }

        if !read::<ProjectSyncSettings>(mesh, &Key::ProjectSync)
            .unwrap_or_default()
            .enabled
        {
            spec.paused = true;
        }

        if before.as_ref() == Some(&spec) {
            return Ok(SyncChange::Keep);
        }

        Ok(SyncChange::Write(spec))
    })
    .await?;

    Ok(())
}

/// Removes `project`'s sync record when it names `machine` and no other: with one machine
/// there is nothing to sync. With `keep_choices`, a record with rules, ignored folders or a
/// pause stays, as the user can set these on one machine. The caller holds `WRITES`.
pub(crate) async fn drop_lone_record(
    mesh: &Mesh,
    project: &str,
    machine: EndpointId,
    keep_choices: bool,
) -> Result<()> {
    change_sync(mesh, project, |held| {
        Ok(match held {
            HeldSync::Spec(spec)
                if spec.folders.len() == 1
                    && spec.folders.contains_key(&machine)
                    && !(keep_choices
                        && spec
                            != SyncSpec {
                                folders: spec.folders.clone(),
                                ..SyncSpec::default()
                            }) =>
            {
                SyncChange::Delete
            }
            _ => SyncChange::Keep,
        })
    })
    .await?;

    Ok(())
}

pub(crate) fn project_key(name: &str) -> Key {
    Key::Project(name.to_owned())
}

/// The machines with a checkout record of `project`, however its name is spelt: accounts moved
/// from the old server can spell it in two ways.
pub(crate) fn placed(mesh: &Mesh, project: &str) -> BTreeMap<EndpointId, Place> {
    mesh.scan("project/")
        .into_iter()
        .filter_map(|(key, bytes)| {
            let Key::Project(name) = &key else {
                return None;
            };
            let (of, machine) = name.rsplit_once('/')?;

            if !of.eq_ignore_ascii_case(project) {
                return None;
            }

            Some((machine.parse().ok()?, decode::<Place>(&key, &bytes)?))
        })
        .collect()
}

pub(crate) fn place_key(name: &str, machine: EndpointId) -> Key {
    Key::Project(format!("{name}/{machine}"))
}

/// Writes `value` at `key`, or deletes the key with `None`.
pub(crate) async fn write<T: StateValue>(mesh: &Mesh, key: Key, value: Option<&T>) -> Result<()> {
    let bytes = value
        .map(StateValue::to_bytes)
        .transpose()
        .map_err(anyhow::Error::from)?;
    mesh.set(key, bytes).await?;
    Ok(())
}

pub(crate) use beep_proto::now_ms;

pub(crate) fn at(ms: u64) -> DateTime<Utc> {
    i64::try_from(ms)
        .ok()
        .and_then(DateTime::from_timestamp_millis)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
}

pub(crate) fn time(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}
