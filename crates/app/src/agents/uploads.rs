//! Files the window uploads to a machine: this app serves them as iroh-blobs
//! and the machine's node fetches them, so a big file moves in one request
//! and a cut link resumes. Only the node an upload names may fetch it, and
//! only that file, for as long as the upload runs. The local node, a node
//! from before this, and one that cannot fetch get the file in parts.

mod gate;

use super::file_cache::FileCache;
use crate::host::App;
use crate::{
    error::{DesktopError, Result},
    fleet::{
        Fleet, alerts,
        asked::{BEFORE_BLOB_UPLOADS, newer_than},
        files,
    },
    store::lock,
};
use anyhow::Context;
use beep_mesh::{PeerClient, RETRY, machine::sessions};
use beep_node::files::grants::Grants;
use beep_proto::{
    AGENT_FILE_CHUNK, SessionId, WriteWorkFile,
    node::agent::{SessionsReply, SessionsRequest},
    watched,
};
use iroh::{
    EndpointId,
    protocol::{AcceptError, ProtocolHandler},
};
use iroh_blobs::{
    BlobFormat,
    api::{
        TempTag,
        blobs::{AddPathOptions, ImportMode},
    },
};
use serde::Serialize;
use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
    sync::watch,
    time::{Instant, sleep, sleep_until},
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
use uuid::Uuid;

/// The largest file an upload takes. The window refuses larger ones too.
pub(crate) const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// How long a node may fetch nothing before the upload asks again; the bytes
/// it fetches reset it.
const UPLOAD_STALL: Duration = Duration::from_secs(60);
/// How often an upload's progress goes to the window, at most.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// How many times an upload asks the node again after the link dropped.
const RETRIES: u32 = 5;
/// The folder of the staged files, in the app's chat files.
const STAGED: &str = "uploads";

/// Where an upload goes, and what the machine names it for.
pub(crate) struct Target {
    pub(crate) machine_id: String,
    pub(crate) machine: EndpointId,
    pub(crate) root: String,
    /// A file name for an attachment, else a path inside `root`.
    pub(crate) path: String,
    /// Empty for a write into `root`.
    pub(crate) agent: String,
    pub(crate) session: SessionId,
}

/// How far an upload has come, as `agent-upload-progress` tells it.
#[derive(Clone, Serialize)]
struct UploadProgress {
    id: Uuid,
    done: u64,
    size: u64,
}

/// What the app keeps of its uploads: the store they are served from, the
/// grants that let a node fetch them and the ones running.
pub struct Uploads {
    dir: PathBuf,
    pub cache: Arc<FileCache>,
    grants: Arc<Grants>,
    running: Mutex<HashMap<Uuid, CancellationToken>>,
}

/// Serves the app's blobs on `UPLOAD_ALPN`.
#[derive(Clone)]
pub struct UploadServer {
    cache: Arc<FileCache>,
}

impl Uploads {
    /// The uploads of an app whose files are kept in `dir`. Runs inside a
    /// Tokio runtime: the gate is a task. Files staged by a run before this
    /// one belong to no upload and go.
    pub fn new(dir: PathBuf) -> Self {
        if let Err(e) = std::fs::remove_dir_all(dir.join(STAGED))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove staged uploads: {e}");
        }

        let grants = Arc::new(Grants::new());
        let cache = Arc::new(FileCache::new(dir.clone(), gate::events(grants.clone())));
        Self {
            dir,
            cache,
            grants,
            running: Mutex::default(),
        }
    }

    pub fn server(&self) -> UploadServer {
        UploadServer {
            cache: self.cache.clone(),
        }
    }

    fn staged(&self, id: Uuid) -> PathBuf {
        self.dir.join(STAGED).join(id.to_string())
    }

    /// Appends `data`, the part of upload `id` at `offset` of a file of `size`
    /// bytes, to its staged file.
    pub(crate) async fn stage(&self, id: Uuid, offset: u64, size: u64, data: &[u8]) -> Result<()> {
        let len = u64::try_from(data.len()).map_err(anyhow::Error::from)?;

        if size > MAX_FILE_BYTES || offset.checked_add(len).is_none_or(|end| end > size) {
            return Err(DesktopError::BadRequest(
                "the file is too large or a part of it is out of place".into(),
            ));
        }

        let path = self.staged(id);
        let mut file = if offset == 0 {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder).await?;
            }

            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .await?
        } else {
            fs::OpenOptions::new().append(true).open(&path).await?
        };

        if file.metadata().await?.len() != offset {
            return Err(DesktopError::BadRequest(
                "a part of the file does not continue the one before".into(),
            ));
        }

        file.write_all(data).await?;
        // A tokio file drops with its write unfinished, and the next part reads the length.
        file.flush().await?;
        Ok(())
    }

    /// Stops upload `id` and removes what it staged.
    pub(crate) async fn cancel(&self, id: Uuid) {
        if let Some(cancel) = lock(&self.running).get(&id) {
            cancel.cancel();
        }

        remove(&self.staged(id)).await;
    }

    /// Uploads the staged file of `id` to `to`; the path it went to.
    pub(crate) async fn send(
        &self,
        app: &App,
        fleet: &Fleet,
        id: Uuid,
        to: &Target,
    ) -> Result<String> {
        let cancel = CancellationToken::new();
        lock(&self.running).insert(id, cancel.clone());
        let staged = self.staged(id);
        let result = tokio::select! {
            result = self.run(app, fleet, id, &staged, to) => result,
            () = cancel.cancelled() => {
                Err(DesktopError::BadRequest("The upload was cancelled.".into()))
            }
        };
        lock(&self.running).remove(&id);
        remove(&staged).await;
        result
    }

    async fn run(
        &self,
        app: &App,
        fleet: &Fleet,
        id: Uuid,
        staged: &Path,
        to: &Target,
    ) -> Result<String> {
        let size = fs::metadata(staged).await?.len();
        // This Mac's own node is the desktop's build, and a loopback pull buys nothing.
        let version = fleet.status().version(to.machine);
        let blobs = to.machine != fleet.me && newer_than(version.as_deref(), &BEFORE_BLOB_UPLOADS);

        if blobs && let Some(path) = self.blob(app, fleet, id, staged, size, to).await? {
            return Ok(path);
        }

        parts(app, fleet, id, staged, size, to).await
    }

    /// Copies the staged file into the store, which keeps its bytes; the
    /// staged file stays for the parts path to read when the node cannot fetch.
    async fn import(&self, staged: &Path) -> Result<TempTag> {
        let store = self.cache.fs_store().await?;
        // Copied, so a second drop of the same file cannot re-point what this
        // one serves.
        Ok(store
            .blobs()
            .add_path_with_opts(AddPathOptions {
                path: staged.to_owned(),
                format: BlobFormat::Raw,
                mode: ImportMode::Copy,
            })
            .temp_tag()
            .await
            .context("reading the file into the store")?)
    }

    /// Has the node fetch the file as a blob; `None` when it cannot, before
    /// it fetched anything.
    async fn blob(
        &self,
        app: &App,
        fleet: &Fleet,
        id: Uuid,
        staged: &Path,
        size: u64,
        to: &Target,
    ) -> Result<Option<String>> {
        let tag = self.import(staged).await?;
        let grant = self.grants.grant(to.machine, tag.hash_and_format());
        let mut sent = grant.sent();
        let _tell =
            AbortOnDropHandle::new(tokio::spawn(progress(app.clone(), id, size, grant.sent())));
        let client = fleet.client(to.machine).await?;
        let request = SessionsRequest::FetchUpload {
            from: fleet.endpoint().addr(),
            hash: *tag.hash().as_bytes(),
            size,
            root: to.root.clone(),
            path: to.path.clone(),
            agent: to.agent.clone(),
            session: to.session.clone(),
        };

        for attempt in 0..=RETRIES {
            let fetched = fetch(&client, &request, size, &mut sent).await;

            match next(fetched, watched::read(&sent, |sent| *sent)) {
                Next::Done(path) => return Ok(Some(path)),
                Next::Parts => {
                    log::info!("{} cannot fetch uploads", fleet.name_of(to.machine));
                    return Ok(None);
                }
                Next::Fail(e) => return Err(e),
                Next::Again => {}
            }

            if attempt < RETRIES {
                alerts::until_online(fleet, to.machine).await;
                sleep(RETRY).await;
            }
        }

        Err(DesktopError::Lost(fleet.name_of(to.machine)))
    }
}

/// How one ask of the node ended.
enum Fetched {
    Written(String),
    /// The node said why it did not write the file.
    Refused(String),
    /// The node closed the stream with no answer, as one from before does.
    Ended,
    /// The link dropped, or the node fetched nothing for `UPLOAD_STALL`.
    Lost,
    Failed(DesktopError),
}

/// What the upload does after `fetched`, when the node had fetched `sent`
/// bytes of it.
enum Next {
    Done(String),
    Parts,
    Again,
    Fail(DesktopError),
}

fn next(fetched: Fetched, sent: u64) -> Next {
    match fetched {
        Fetched::Written(path) => Next::Done(path),
        // A node with no shared folders cannot fetch; one that had begun failed.
        Fetched::Refused(_) | Fetched::Ended if sent == 0 => Next::Parts,
        Fetched::Refused(message) => Next::Fail(DesktopError::BadRequest(message)),
        Fetched::Ended | Fetched::Lost => Next::Again,
        Fetched::Failed(e) => Next::Fail(e),
    }
}

/// Asks the node to fetch the file and waits for its answer. Dropping the
/// stream cancels the node's fetch.
async fn fetch(
    client: &PeerClient,
    request: &SessionsRequest,
    size: u64,
    sent: &mut watch::Receiver<u64>,
) -> Fetched {
    let (_tx, mut rx) = match sessions::fetch_upload(client, request).await {
        Ok(stream) => stream,
        Err(e) if e.is_transport() => return Fetched::Lost,
        Err(e) => return Fetched::Failed(e.into()),
    };
    let mut deadline = Instant::now() + UPLOAD_STALL;

    loop {
        // Once every byte is out the node exports the file, which moves none.
        let all_sent = watched::read(sent, |sent| *sent >= size);
        tokio::select! {
            reply = rx.recv::<SessionsReply>() => {
                return match reply {
                    Ok(Some(SessionsReply::Written { path })) => Fetched::Written(path),
                    Ok(Some(SessionsReply::Error { message })) => Fetched::Refused(message),
                    Ok(Some(_)) => Fetched::Failed(DesktopError::BadRequest(
                        "the machine answered an upload with something else".into(),
                    )),
                    Ok(None) => Fetched::Ended,
                    Err(_) => Fetched::Lost,
                };
            }
            changed = sent.changed() => {
                if changed.is_err() {
                    return Fetched::Lost;
                }

                deadline = Instant::now() + UPLOAD_STALL;
            }
            () = async {
                if all_sent {
                    std::future::pending::<()>().await;
                } else {
                    sleep_until(deadline).await;
                }
            } => return Fetched::Lost,
        }
    }
}

/// Tells the window how far upload `id` has come, as the grant counts the
/// bytes the node fetched, at most every `PROGRESS_EVERY`.
async fn progress(app: App, id: Uuid, size: u64, mut sent: watch::Receiver<u64>) {
    while sent.changed().await.is_ok() {
        let done = watched::read_and_update(&mut sent, |sent| *sent);
        tell(&app, id, done, size);

        if done >= size {
            return;
        }

        sleep(PROGRESS_EVERY).await;
    }
}

fn tell(app: &App, id: Uuid, done: u64, size: u64) {
    if let Err(e) = app.emit("agent-upload-progress", UploadProgress { id, done, size }) {
        log::debug!("could not tell an upload's progress: {e}");
    }
}

/// Writes the staged file to the machine a part at a time, as nodes from
/// before blob uploads read it.
async fn parts(
    app: &App,
    fleet: &Fleet,
    id: Uuid,
    staged: &Path,
    size: u64,
    to: &Target,
) -> Result<String> {
    let mut file = fs::File::open(staged).await?;
    let mut path = to.path.clone();
    let mut offset = 0u64;

    // The machine names an attachment after its first part.
    loop {
        let mut data = Vec::new();
        (&mut file)
            .take(AGENT_FILE_CHUNK as u64)
            .read_to_end(&mut data)
            .await?;
        let len = u64::try_from(data.len()).map_err(anyhow::Error::from)?;
        let write = WriteWorkFile {
            machine_id: to.machine_id.clone(),
            root: to.root.clone(),
            path,
            offset,
            size,
            data,
        };
        path = if to.agent.is_empty() {
            files::write(fleet, to.machine, write).await?
        } else {
            files::upload(
                fleet,
                to.machine,
                to.agent.clone(),
                to.session.clone(),
                write,
            )
            .await?
        };
        offset += len;
        tell(app, id, offset, size);

        if offset >= size || len == 0 {
            return Ok(path);
        }
    }
}

async fn remove(path: &Path) {
    if let Err(e) = fs::remove_file(path).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::debug!("could not remove a staged upload: {e}");
    }
}

impl fmt::Debug for UploadServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadServer").finish_non_exhaustive()
    }
}

impl ProtocolHandler for UploadServer {
    async fn accept(&self, connection: iroh::endpoint::Connection) -> Result<(), AcceptError> {
        // A store that does not open closes the connection.
        let blobs = self
            .cache
            .protocol()
            .await
            .map_err(|e| AcceptError::from_boxed(e.into()))?;
        blobs.accept(connection).await
    }
}

#[cfg(test)]
#[path = "../tests/agents_uploads.rs"]
mod tests;
