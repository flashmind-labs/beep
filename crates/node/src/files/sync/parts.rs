//! What sync hands its transfers.

use crate::files::place::{Folder, Journal, Reserved, Room, space_at};
use anyhow::Result;
use iroh::Endpoint;
use iroh_blobs::store::fs::FsStore;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{sync::Semaphore, task::spawn_blocking};

/// How long a transfer may wait for its next data before it gives up. A
/// connection can stay open on a path that no longer carries data (a NAT
/// mapping gone, with the relay keeping the connection alive); without a
/// limit such a transfer waits forever. The next round tries again over a
/// new connection and keeps what came.
pub(crate) const STALL: Duration = Duration::from_secs(30);
/// What every disk keeps free beyond a transfer or sync fetch.
const SPACE_MARGIN: u64 = 64 << 20;
/// Maximum number of project scans running concurrently so startup with dozens
/// of synced repositories does not spike CPU, disk I/O, or peak memory.
pub(crate) const MAX_CONCURRENT_SCANS: usize = 2;

/// How long sync waits for a folder or a peer to calm down.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// How long the folder must be quiet after a change before it is scanned.
    pub(crate) settle: Duration,
    pub(crate) max_settle: Duration,
    /// How long the folder must be quiet before files a scan found missing are
    /// sent as deletes. Deleting the whole folder (`rm -rf`, Finder) removes
    /// its files first, and the folder itself last; the watcher reports each
    /// removal as it happens, so the window only has to outlast a pause in
    /// that stream (a slow disk, a descheduled `rm`), not the whole deletion.
    /// Five seconds is well past such pauses and still sends an ordinary
    /// delete within seconds.
    pub(crate) delete_settle: Duration,
    /// How often a changing state is saved; it is saved on stop as well.
    pub(crate) save_every: Duration,
    /// How soon files that could not be fetched are tried again.
    pub(crate) retry: Duration,
    /// How soon a pull that ended is made again, doubling up to `max_pull_retry`.
    pub(crate) pull_retry: Duration,
    pub(crate) max_pull_retry: Duration,
}

impl Pace {
    pub(crate) const REAL: Self = Self {
        settle: Duration::from_secs(10),
        max_settle: Duration::from_secs(30),
        delete_settle: Duration::from_secs(5),
        save_every: Duration::from_secs(2),
        retry: Duration::from_secs(30),
        pull_retry: beep_mesh::RETRY,
        max_pull_retry: Duration::from_secs(60),
    };
    /// Short enough for a test to wait on, in the same order as `REAL`.
    pub const TEST: Self = Self {
        settle: Duration::from_millis(200),
        max_settle: Duration::from_millis(600),
        delete_settle: Duration::from_millis(300),
        save_every: Duration::from_millis(50),
        retry: Duration::from_millis(500),
        pull_retry: Duration::from_millis(200),
        max_pull_retry: Duration::from_secs(1),
    };

    pub(crate) fn of_this_process() -> Self {
        if crate::under_test() {
            Self::TEST
        } else {
            Self::REAL
        }
    }
}

/// What sync shares with transfers.
#[derive(Clone)]
pub(crate) struct Parts {
    pub(crate) endpoint: Endpoint,
    pub(crate) store: FsStore,
    pub(crate) store_dir: PathBuf,
    pub(crate) journal: Journal,
    pub(crate) room: Arc<Room>,
    pub(crate) scans: Arc<Semaphore>,
    pub(crate) pace: Pace,
}

impl Parts {
    pub(crate) async fn reserve_space(&self, folder: &Arc<Folder>, need: u64) -> Result<Reserved> {
        let (store_dir, folder, room) = (self.store_dir.clone(), folder.clone(), self.room.clone());
        spawn_blocking(move || {
            room.reserve(need, space_at(&store_dir)?, folder.space()?, SPACE_MARGIN)
        })
        .await?
    }
}
