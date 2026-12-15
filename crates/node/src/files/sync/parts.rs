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

/// What sync shares with transfers.
#[derive(Clone)]
pub(crate) struct Parts {
    pub(crate) endpoint: Endpoint,
    pub(crate) store: FsStore,
    pub(crate) store_dir: PathBuf,
    pub(crate) journal: Journal,
    pub(crate) room: Arc<Room>,
    pub(crate) scans: Arc<Semaphore>,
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
