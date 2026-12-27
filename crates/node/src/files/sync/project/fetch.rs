//! Fetching blobs from peers, and copying them out of the store.

use super::shared::Shared;
use crate::files::place::Reserved;
use crate::files::sync::{
    map::FileMeta,
    parts::{Parts, STALL},
    scan::MAX_BYTES,
};
use crate::lock;
use anyhow::{Context, Result, anyhow, bail};
use bao_tree::io::BaoContentItem;
use beep_mesh::OPEN_TIMEOUT;
use beep_proto::watched;
use futures::{
    FutureExt as _, StreamExt as _, TryFutureExt as _,
    future::{BoxFuture, Shared as SharedFuture},
};
use iroh::{EndpointAddr, EndpointId, endpoint::Connection};
use iroh_blobs::{
    Hash, HashAndFormat,
    api::{Store, TempTag, remote::GetProgressItem},
    get::request::{GetBlobItem, get_blob},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    io::SeekFrom,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    fs::File as AsyncFile,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    task::JoinSet,
    time::{Instant, timeout},
};
use tokio_util::sync::CancellationToken;

const CHUNK: usize = 1 << 20;
/// How many blobs a round fetches at once over a peer's connection, which
/// takes 100 streams. Each one that is not small holds three files open.
const MAX_FETCHES: usize = 16;

/// The peers to ask for a file, in order. A peer that could not be dialled
/// comes last, and not at all within `retry` of that: each dial of a machine
/// that is off takes `OPEN_TIMEOUT`, which every file would otherwise wait.
pub(super) fn peers_to_ask(
    peers: &[EndpointAddr],
    down: &HashMap<EndpointId, Instant>,
    now: Instant,
    retry: Duration,
) -> Vec<EndpointAddr> {
    let mut ask: Vec<EndpointAddr> = peers
        .iter()
        .filter(|peer| {
            down.get(&peer.id)
                .is_none_or(|at| now.saturating_duration_since(*at) >= retry)
        })
        .cloned()
        .collect();
    ask.sort_by_key(|peer| down.contains_key(&peer.id));
    ask
}

/// A fetched blob, kept and with its disk space held until written.
pub(super) struct Fetched {
    _tag: TempTag,
    _room: Reserved,
}

/// What a fetch gives: nothing to hold when the store had the blob already.
type Got = Result<Option<Fetched>>;

/// What fetches a project's blobs: one connection per peer, any number of
/// fetches at once. Shared with the fetches `Ahead` runs in their own tasks.
pub(super) struct Fetcher {
    pub(super) shared: Arc<Shared>,
    pub(super) parts: Parts,
    /// The connections to the peers, and the dials that make them.
    dials: Dials,
    /// What fetches got so far, from the moment one starts: the tag, without
    /// which the store's collector deletes it between rounds, or after a fetch
    /// dropped on a pause, and the file starts over; and the bytes the running
    /// fetch got, for the file a round waits on.
    unfinished: Mutex<HashMap<Hash, Unfinished>>,
    /// The bytes fetches have received since the node started, for the
    /// progress of a round while one large file comes.
    received: AtomicU64,
}

/// A blob some fetch started and none finished.
struct Unfinished {
    tag: TempTag,
    bytes: u64,
}

impl Fetcher {
    pub(super) fn new(shared: Arc<Shared>, parts: Parts) -> Self {
        Self {
            shared,
            parts,
            dials: Dials::default(),
            unfinished: Mutex::default(),
            received: AtomicU64::new(0),
        }
    }

    /// The bytes fetches have received so far.
    pub(super) fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    /// The bytes of `hash` a running fetch got so far.
    pub(super) fn coming(&self, hash: &Hash) -> u64 {
        lock(&self.unfinished).get(hash).map_or(0, |it| it.bytes)
    }

    /// Forgets what came of the blobs the list no longer wants.
    pub(super) fn keep_only(&self, wanted: &HashSet<Hash>) {
        lock(&self.unfinished).retain(|hash, _| wanted.contains(hash));
    }

    /// Makes sure the store holds `file`'s blob.
    async fn get(&self, path: &str, file: &FileMeta) -> Got {
        let hash = Hash::from_bytes(file.hash);

        if self.parts.store.blobs().has(hash).await? {
            return Ok(None);
        }

        self.fetch(path, file).await.map(Some)
    }

    /// Fetches `file`'s blob from the first peer that has it.
    async fn fetch(&self, path: &str, file: &FileMeta) -> Result<Fetched> {
        if file.size > MAX_BYTES {
            bail!("the file is larger than {} GiB", MAX_BYTES >> 30);
        }

        let room = self
            .parts
            .reserve_space(&self.shared.root, file.size)
            .await?;
        let content = HashAndFormat::raw(Hash::from_bytes(file.hash));

        if !lock(&self.unfinished).contains_key(&content.hash) {
            let tag = self.parts.store.tags().temp_tag(content).await?;
            lock(&self.unfinished).insert(content.hash, Unfinished { tag, bytes: 0 });
        }

        let peers = {
            let (down, now) = (self.dials.failed(), Instant::now());
            watched::read_sent(&self.shared.peers, |peers| {
                peers_to_ask(peers, &down, now, self.parts.pace.retry)
            })
        };
        let mut last = None;

        for peer in peers {
            let connection = match self.blobs_to(&peer).await {
                Ok(connection) => connection,
                Err(e) => {
                    last = Some(e);
                    continue;
                }
            };
            let mut counted = 0;
            let fetched = fetch_within(
                &self.parts.store,
                connection.clone(),
                content,
                STALL,
                &self.shared.stop,
                |bytes| {
                    let more = bytes.saturating_sub(counted);
                    counted = counted.max(bytes);
                    self.received.fetch_add(more, Ordering::Relaxed);
                    if let Some(it) = lock(&self.unfinished).get_mut(&content.hash) {
                        it.bytes = counted;
                    }
                },
            )
            .await;

            match fetched {
                Ok(()) if self.parts.store.blobs().has(content.hash).await? => {
                    let done = lock(&self.unfinished).remove(&content.hash);
                    return Ok(Fetched {
                        _tag: done.context("the file stopped being wanted")?.tag,
                        _room: room,
                    });
                }
                Ok(()) => last = Some(anyhow!("{} sent only part of it", peer.id)),
                Err(e) => {
                    if self.shared.stop.is_cancelled() {
                        return Err(e);
                    }

                    self.dials.drop_connection(&peer.id, &connection);
                    last = Some(e.context(peer.id.to_string()));
                }
            }
        }

        Err(match last {
            Some(e) => e.context(format!("no machine that syncs it could send {path} now")),
            None => anyhow!("no other machine that syncs {path} can be reached now"),
        })
    }

    /// Writes blob `hash` into `out` from the first peer that sends all of
    /// it, verified as it comes, without the store.
    pub(super) async fn copy_from_peers(&self, hash: Hash, out: &mut AsyncFile) -> Result<()> {
        let peers = watched::read_sent(&self.shared.peers, Clone::clone);
        let mut last = anyhow!("no other machine syncs it");

        for peer in peers {
            out.set_len(0).await?;
            out.seek(SeekFrom::Start(0)).await?;
            let copied = match self.blobs_to(&peer).await {
                Ok(connection) => copy_blob(connection, hash, out, &self.shared.stop).await,
                Err(e) => Err(e),
            };

            match copied {
                Ok(copied) if copied == *hash.as_bytes() => return Ok(()),
                Ok(_) => last = anyhow!("{} sent other content", peer.id),
                Err(e) => {
                    self.dials.forget(&peer.id);
                    last = e.context(format!("{}", peer.id));
                }
            }
        }

        Err(last.context("no machine could send it again"))
    }

    /// The blob connection to `peer`, dialled once for every fetch that asks
    /// for it while the dial runs.
    async fn blobs_to(&self, peer: &EndpointAddr) -> Result<Connection> {
        let endpoint = self.parts.endpoint.clone();
        let target = peer.clone();

        self.dials
            .to(peer, self.parts.pace.retry, move || async move {
                let id = target.id;
                timeout(OPEN_TIMEOUT, endpoint.connect(target, iroh_blobs::ALPN))
                    .await
                    .map_err(|_| anyhow!("could not reach {id} in time"))?
                    .map_err(anyhow::Error::from)
            })
            .await
    }
}

/// One peer's connection: open, being dialled by the fetches that wait for
/// it together, or when the last dial failed.
enum Dial {
    Open(Connection),
    Dialing {
        dial: SharedFuture<BoxFuture<'static, Result<Connection, Arc<anyhow::Error>>>>,
        /// When the dial before this one failed, which still counts.
        failed: Option<Instant>,
    },
    Failed(Instant),
}

/// The peers' blob connections, and when a dial to a peer last failed. No
/// lock is held while a dial runs: the fetches that want the same peer wait
/// on one dial, and those that want another go on.
#[derive(Default)]
pub(super) struct Dials(Mutex<HashMap<EndpointId, Dial>>);

impl Dials {
    /// The peers that could not be dialled, and when, until a dial succeeds.
    pub(super) fn failed(&self) -> HashMap<EndpointId, Instant> {
        lock(&self.0)
            .iter()
            .filter_map(|(peer, dial)| match dial {
                Dial::Failed(at)
                | Dial::Dialing {
                    failed: Some(at), ..
                } => Some((*peer, *at)),
                Dial::Open(_) | Dial::Dialing { failed: None, .. } => None,
            })
            .collect()
    }

    /// The connection to `peer`: the open one, the dial `dial` makes, or the
    /// dial another fetch started. Not at all within `retry` of a failed dial.
    pub(super) async fn to<Dialing>(
        &self,
        peer: &EndpointAddr,
        retry: Duration,
        dial: impl FnOnce() -> Dialing,
    ) -> Result<Connection>
    where
        Dialing: Future<Output = Result<Connection>> + Send + 'static,
    {
        let dialing = {
            let mut peers = lock(&self.0);

            match peers.get(&peer.id) {
                Some(Dial::Open(connection)) if connection.close_reason().is_none() => {
                    return Ok(connection.clone());
                }
                Some(Dial::Dialing { dial, .. }) => dial.clone(),
                other => {
                    let failed = match other {
                        Some(Dial::Failed(at)) => Some(*at),
                        _ => None,
                    };

                    if failed.is_some_and(|at| Instant::now().saturating_duration_since(at) < retry)
                    {
                        bail!("{} did not answer a moment ago", peer.id);
                    }

                    let dialing = dial().map_err(Arc::new).boxed().shared();
                    peers.insert(
                        peer.id,
                        Dial::Dialing {
                            dial: dialing.clone(),
                            failed,
                        },
                    );
                    dialing
                }
            }
        };
        let dialled = dialing.await;
        let mut peers = lock(&self.0);
        // The first fetch back settles the dial for all of them.
        let settles = matches!(peers.get(&peer.id), Some(Dial::Dialing { .. }));

        match dialled {
            Ok(connection) => {
                if settles {
                    peers.insert(peer.id, Dial::Open(connection.clone()));
                }

                Ok(connection)
            }
            Err(e) => {
                if settles {
                    peers.insert(peer.id, Dial::Failed(Instant::now()));
                }

                Err(anyhow!("{e:#}"))
            }
        }
    }

    /// Forgets the connection to `peer`, but not that its dial failed.
    pub(super) fn forget(&self, peer: &EndpointId) {
        let mut peers = lock(&self.0);
        let failed = match peers.get(peer) {
            Some(Dial::Failed(_)) => return,
            Some(Dial::Dialing { failed, .. }) => *failed,
            Some(Dial::Open(_)) | None => None,
        };

        peers.remove(peer);

        if let Some(at) = failed {
            peers.insert(*peer, Dial::Failed(at));
        }
    }

    /// Stops using `connection`, and closes it for the fetches still on it.
    pub(super) fn drop_connection(&self, peer: &EndpointId, connection: &Connection) {
        let mut peers = lock(&self.0);

        if matches!(peers.get(peer), Some(Dial::Open(open)) if open.stable_id() == connection.stable_id())
        {
            peers.remove(peer);
        }

        connection.close(0u32.into(), b"fetch failed");
    }
}

/// A file a round will write, whose blob may need fetching.
pub(super) struct Wanted {
    pub(super) path: String,
    pub(super) file: FileMeta,
}

/// The blobs a round needs next, fetched ahead of the files being written,
/// at most `MAX_FETCHES` running or done and not yet taken. They run in their
/// own tasks, to go on while the round writes; dropping this stops them.
pub(super) struct Ahead {
    fetcher: Arc<Fetcher>,
    wanted: VecDeque<Wanted>,
    started: HashSet<Hash>,
    running: JoinSet<(Hash, Got)>,
    done: HashMap<Hash, Got>,
}

impl Ahead {
    pub(super) fn new(fetcher: Arc<Fetcher>, wanted: VecDeque<Wanted>) -> Self {
        Self {
            fetcher,
            wanted,
            started: HashSet::new(),
            running: JoinSet::new(),
            done: HashMap::new(),
        }
    }

    fn fill(&mut self) {
        while self.running.len() + self.done.len() < MAX_FETCHES {
            let Some(next) = self.wanted.pop_front() else {
                return;
            };
            let hash = Hash::from_bytes(next.file.hash);

            if !self.started.insert(hash) {
                continue;
            }

            let fetcher = self.fetcher.clone();
            self.running
                .spawn(async move { (hash, fetcher.get(&next.path, &next.file).await) });
        }
    }

    /// What came of `hash`, if that is known yet. With nothing left running
    /// it is `Ok(None)`: a blob two paths share is fetched once and the later
    /// path finds it in the store, or else `copy_out` asks a peer for it.
    pub(super) fn take(&mut self, hash: &Hash) -> Option<Got> {
        self.fill();

        match self.done.remove(hash) {
            Some(got) => Some(got),
            None if self.running.is_empty() => Some(Ok(None)),
            None => None,
        }
    }

    /// Lets go of what came for a file the round did not write.
    pub(super) fn forget(&mut self, hash: &Hash) {
        self.done.remove(hash);
    }

    /// Waits for one more fetch to finish.
    pub(super) async fn finish_one(&mut self) {
        match self.running.join_next().await {
            Some(Ok((hash, got))) => {
                self.done.insert(hash, got);
            }
            Some(Err(e)) => log::warn!("a fetch task failed: {e}"),
            None => std::future::pending().await,
        }
    }
}

/// Writes blob `hash` into `out` from the store, or with `refetch` when
/// the store's copy cannot be read or is not that content any more: the
/// store reads it from a file in place, which may have changed or gone
/// since. A peer sends it again, checked as it comes.
pub(super) async fn copy_out(
    store: &Store,
    hash: Hash,
    out: &mut AsyncFile,
    stop: &CancellationToken,
    refetch: impl AsyncFnOnce(&mut AsyncFile) -> Result<()>,
) -> Result<()> {
    match copy_store(store, hash, out, stop).await {
        Ok(copied) if copied == *hash.as_bytes() => return Ok(()),
        Ok(_) => {}
        Err(_) if stop.is_cancelled() => bail!("stopped"),
        Err(e) => log::debug!("reading {hash} from the store: {e:#}"),
    }

    refetch(out).await
}

/// Copies blob `hash` from the store into `out`, giving the hash of what
/// was written: another hash when the file the store reads it from was
/// changed in place.
pub(super) async fn copy_store(
    store: &Store,
    hash: Hash,
    out: &mut AsyncFile,
    stop: &CancellationToken,
) -> Result<[u8; 32]> {
    let mut reader = store.blobs().reader(hash);
    let mut buffer = vec![0; CHUNK];
    let mut hasher = blake3::Hasher::new();

    loop {
        if stop.is_cancelled() {
            bail!("stopped");
        }

        let read = reader
            .read(&mut buffer)
            .await
            .context("reading the store")?;
        if read == 0 {
            break;
        }

        hasher.update(&buffer[..read]);
        out.write_all(&buffer[..read]).await?;
    }

    Ok(*hasher.finalize().as_bytes())
}

/// Reads blob `hash` from the store, at most `limit` bytes of it.
pub(super) async fn read_store(store: &Store, hash: Hash, limit: u64) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    store
        .blobs()
        .reader(hash)
        .take(limit + 1)
        .read_to_end(&mut raw)
        .await
        .context("reading the store")?;
    if raw.len() as u64 > limit {
        bail!("the file is larger than {limit} bytes");
    }

    if *blake3::hash(&raw).as_bytes() != *hash.as_bytes() {
        bail!("the copy in the store changed");
    }

    Ok(raw)
}

/// Fetches `content` into `store` over `connection`, failing when no data
/// comes for `stall`. `on_bytes` hears the bytes received so far.
pub(super) async fn fetch_within(
    store: &Store,
    connection: Connection,
    content: HashAndFormat,
    stall: Duration,
    stop: &CancellationToken,
    mut on_bytes: impl FnMut(u64),
) -> Result<()> {
    let items = store.remote().fetch(connection, content).stream();
    let mut items = std::pin::pin!(items);

    loop {
        let item = tokio::select! {
            item = timeout(stall, items.next()) => item
                .map_err(|_| anyhow!("no data came for {} s", stall.as_secs_f32()))?,
            () = stop.cancelled() => bail!("stopped"),
        };

        match item {
            Some(GetProgressItem::Progress(bytes)) => on_bytes(bytes),
            Some(GetProgressItem::Done(_)) => return Ok(()),
            Some(GetProgressItem::Error(e)) => bail!("{e}"),
            None => bail!("the fetch ended early"),
        }
    }
}

/// Copies blob `hash` from a peer into `out`, giving the hash of what was
/// written. The blobs protocol checks every chunk against `hash`.
async fn copy_blob(
    connection: Connection,
    hash: Hash,
    out: &mut AsyncFile,
    stop: &CancellationToken,
) -> Result<[u8; 32]> {
    let mut items = get_blob(connection, hash);
    let mut hasher = blake3::Hasher::new();
    let mut at = 0u64;

    loop {
        let item = tokio::select! {
            item = timeout(STALL, items.next()) => item
                .map_err(|_| anyhow!("no data came for {} s", STALL.as_secs()))?,
            () = stop.cancelled() => bail!("stopped"),
        };

        match item {
            Some(GetBlobItem::Item(BaoContentItem::Leaf(leaf))) => {
                if leaf.offset != at {
                    bail!("the blob came out of order");
                }

                hasher.update(&leaf.data);
                out.write_all(&leaf.data).await?;
                at += leaf.data.len() as u64;
            }
            Some(GetBlobItem::Item(BaoContentItem::Parent(_))) => {}
            Some(GetBlobItem::Done(_)) => return Ok(*hasher.finalize().as_bytes()),
            Some(GetBlobItem::Error(e)) => return Err(e.into()),
            None => bail!("the blob ended early"),
        }
    }
}
