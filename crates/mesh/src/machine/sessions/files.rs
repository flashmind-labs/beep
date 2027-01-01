use super::{
    IMAGE_TIMEOUT, NodeFile, NodeShare, NodeWork, Picture, READ_TIMEOUT, Reading, SHARE_TIMEOUT,
    Sessions, WorkRead, WorkWrite, ask, hinted, once, work_reply,
};
use crate::{MeshError, PeerClient, machine::unexpected};
use beep_proto::{
    CustomAgent, ListWorkTree, SessionId, WorkFolder, WorkTree,
    node::{
        LinkRx, LinkTx,
        agent::{LspDefinitions, RelPath, SESSIONS_PROTOCOL, SessionsReply, SessionsRequest},
    },
};
use std::time::Duration;

/// The picture `key` of `session`'s transcript; `None` when the node no longer has it.
pub async fn image(
    node: &PeerClient,
    session: &SessionId,
    key: &str,
) -> Result<Option<Picture>, MeshError> {
    let request = SessionsRequest::Image {
        session: session.clone(),
        key: key.to_owned(),
    };
    picture(node, request).await
}

/// `image` made small on the node, so only the thumbnail crosses the
/// network. A node from before thumbnails closes the stream: the caller
/// then asks for the whole picture.
pub async fn thumb(
    node: &PeerClient,
    session: &SessionId,
    key: &str,
) -> Result<Option<Picture>, MeshError> {
    let request = SessionsRequest::Thumb {
        session: session.clone(),
        key: key.to_owned(),
    };
    picture(node, request).await
}

async fn picture(
    node: &PeerClient,
    request: SessionsRequest,
) -> Result<Option<Picture>, MeshError> {
    match node.sessions(request, Reading::Once, IMAGE_TIMEOUT).await? {
        SessionsReply::Image { mime, data } => Ok(Some(Picture { mime, data })),
        SessionsReply::Error { .. } => Ok(None),
        other => Err(unexpected(&other)),
    }
}

/// Part of the media file `path` on the node, from `offset`.
pub async fn media(node: &PeerClient, path: &str, offset: u64) -> Result<NodeFile, MeshError> {
    let request = SessionsRequest::File {
        path: path.to_owned(),
        offset,
    };
    file_reply(once(node, request).await?)
}

/// Lets this device fetch the media file `path` on the node over
/// iroh-blobs for a few minutes. The node hashes it first, which for a
/// large file takes longer than an ordinary read.
pub async fn share(node: &PeerClient, path: &str) -> Result<NodeShare, MeshError> {
    let request = SessionsRequest::Share {
        path: path.to_owned(),
    };

    match node.sessions(request, Reading::Once, SHARE_TIMEOUT).await? {
        SessionsReply::Shared { hash, size } => Ok(NodeShare::Shared { hash, size }),
        SessionsReply::NoFile {} => Ok(NodeShare::Missing),
        SessionsReply::Error { message } => Ok(NodeShare::Refused(message)),
        other => Err(unexpected(&other)),
    }
}

/// Part of a file inside a session folder on the node.
pub async fn read_file(node: &PeerClient, read: WorkRead<'_>) -> Result<NodeFile, MeshError> {
    let request = SessionsRequest::ReadFile {
        root: read.root.to_owned(),
        path: read.path.to_owned(),
        offset: read.offset,
        len: read.len,
    };
    file_reply(once(node, request).await?)
}

fn file_reply(reply: SessionsReply) -> Result<NodeFile, MeshError> {
    match reply {
        SessionsReply::File { size, mime, data } => Ok(NodeFile::Chunk { size, mime, data }),
        SessionsReply::NoFile {} => Ok(NodeFile::Missing),
        SessionsReply::Error { message } => Ok(NodeFile::Refused(message)),
        other => Err(unexpected(&other)),
    }
}

/// Whether each of `paths` is on the node, in order; `None` from a node
/// from before the question.
pub async fn present(
    node: &PeerClient,
    paths: Vec<String>,
) -> Result<Option<Vec<bool>>, MeshError> {
    match once(node, SessionsRequest::Present { paths }).await? {
        SessionsReply::Present { present } => Ok(Some(present)),
        SessionsReply::Error { .. } => Ok(None),
        other => Err(unexpected(&other)),
    }
}

/// The BLAKE3 hash of each of `paths` inside the session folder `root` on
/// the node, in order, `None` for one it does not have; `None` in all from a
/// node from before the question, or one that refused it.
pub async fn hashes(
    node: &PeerClient,
    root: &str,
    paths: Vec<String>,
) -> Result<Option<Vec<Option<[u8; 32]>>>, MeshError> {
    let request = SessionsRequest::HashFiles {
        root: root.to_owned(),
        paths,
    };

    match once(node, request).await? {
        SessionsReply::Hashes { hashes } => Ok(Some(
            hashes
                .into_iter()
                .map(|hash| hash.map(serde_bytes::ByteArray::into_array))
                .collect(),
        )),
        SessionsReply::Error { .. } => Ok(None),
        other => Err(unexpected(&other)),
    }
}

/// The folder `path` inside the session folder `root` on the node.
pub async fn folder(
    node: &PeerClient,
    root: &str,
    path: &str,
    ignored: bool,
) -> Result<NodeWork<WorkFolder>, MeshError> {
    let request = SessionsRequest::Folder {
        root: root.to_owned(),
        path: path.to_owned(),
        ignored,
        depth: 0,
    };
    work_reply!(ask(node, request).await?, SessionsReply::Folder { folder } => folder)
}

/// The folder `ask.path` inside `ask.root` and those under it, `ask.depth`
/// levels in all; `ask.path` alone from a node from before trees.
pub async fn tree(
    node: &PeerClient,
    list: &ListWorkTree,
    reading: Reading,
) -> Result<NodeWork<WorkTree>, MeshError> {
    let request = SessionsRequest::Folder {
        root: list.root.clone(),
        path: list.path.clone(),
        ignored: list.ignored,
        depth: list.depth.max(1),
    };

    match node.sessions(request, reading, READ_TIMEOUT).await? {
        SessionsReply::Tree { tree, .. } => Ok(NodeWork::Done(tree)),
        SessionsReply::Folder { folder } => Ok(NodeWork::Done(WorkTree {
            folders: vec![folder],
            truncated: false,
        })),
        SessionsReply::Error { message } => Ok(NodeWork::Refused(message)),
        other => Err(unexpected(&other)),
    }
}

/// Writes one part of a file into a session folder on the node; gives the path it went to.
pub async fn write_file(
    node: &PeerClient,
    write: WorkWrite,
) -> Result<NodeWork<String>, MeshError> {
    let request = SessionsRequest::WriteFile {
        root: write.root,
        path: write.path,
        offset: write.offset,
        size: write.size,
        data: write.data,
    };
    work_reply!(once(node, request).await?, SessionsReply::Written { path } => path)
}

/// Writes a session attachment into the host cache. The returned path is absolute.
pub async fn upload_file(
    node: &PeerClient,
    agent: String,
    session: SessionId,
    write: WorkWrite,
) -> Result<NodeWork<String>, MeshError> {
    let request = SessionsRequest::UploadFile {
        root: write.root,
        agent,
        session,
        path: write.path,
        offset: write.offset,
        size: write.size,
        data: write.data,
    };
    work_reply!(once(node, request).await?, SessionsReply::Written { path } => path)
}

/// Asks the node to fetch the blob the device serves, as the
/// `SessionsRequest::FetchUpload` `request` says. The stream is returned
/// open: the caller reads the one `SessionsReply` (`Written { path }`, or
/// `Error`) from `LinkRx` when the node has the whole file, and dropping
/// `LinkTx` cancels the node's fetch.
pub async fn fetch_upload(
    client: &PeerClient,
    request: &SessionsRequest,
) -> Result<(LinkTx, LinkRx), MeshError> {
    client.open_sending(SESSIONS_PROTOCOL, request).await
}

/// Edits files once. Mutations are never retried after a lost reply.
pub async fn edit_files(
    node: &PeerClient,
    root: String,
    action: beep_proto::node::agent::FileAction,
) -> Result<NodeWork<()>, MeshError> {
    let reply = hinted(
        node.sessions(
            SessionsRequest::EditFiles { root, action },
            Reading::Once,
            Duration::from_secs(300),
        )
        .await,
        "to edit files",
    )?;
    work_reply!(reply, SessionsReply::FilesEdited {} => ())
}

/// Runs a streaming CSV/TSV query on the node without loading the whole file.
pub async fn csv(
    node: &PeerClient,
    root: String,
    path: beep_proto::node::agent::RelPath,
    op: beep_proto::node::agent::CsvOp,
) -> Result<NodeWork<beep_proto::node::agent::CsvReply>, MeshError> {
    let reply = hinted(
        node.sessions(
            SessionsRequest::Csv { root, path, op },
            Reading::Once,
            Duration::from_secs(60),
        )
        .await,
        "to read CSV data",
    )?;
    work_reply!(reply, SessionsReply::Csv { reply } => reply)
}

/// Removes an upload that was taken off a draft.
pub async fn discard_draft_attachment(
    node: &PeerClient,
    draft: SessionId,
    path: String,
) -> Result<NodeWork<()>, MeshError> {
    let request = SessionsRequest::DiscardDraftAttachment { draft, path };
    work_reply!(once(node, request).await?, SessionsReply::FilesEdited {} => ())
}

/// The custom agents the harnesses define for `folder` on the node and in its home.
pub async fn custom_agents(
    node: &PeerClient,
    folder: &str,
) -> Result<NodeWork<Vec<CustomAgent>>, MeshError> {
    let request = SessionsRequest::CustomAgents {
        folder: folder.to_owned(),
        omp: true,
        grok: true,
    };
    work_reply!(once(node, request).await?, SessionsReply::CustomAgents { agents } => agents)
}

/// How long an LSP definition lookup may wait, including cold server startup.
const LSP_TIMEOUT: Duration = Duration::from_secs(35);

/// Looks up the definition at 0-based `line` and UTF-16 `column` of `path`
/// inside `root` on the node.
pub async fn lsp_definition(
    node: &PeerClient,
    root: String,
    path: RelPath,
    line: u32,
    column: u32,
    text: Option<String>,
) -> Result<NodeWork<LspDefinitions>, MeshError> {
    let request = SessionsRequest::LspDefinition {
        root,
        path,
        line,
        column,
        text,
    };
    let reply = hinted(
        node.sessions(request, Reading::Once, LSP_TIMEOUT).await,
        "look up code definitions",
    )?;
    work_reply!(reply, SessionsReply::LspLocations { result } => result)
}
