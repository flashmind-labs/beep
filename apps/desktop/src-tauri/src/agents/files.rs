//! The Files tab of a coding agent session: its working folder on the
//! session's machine listed a few levels at a time, a file read to show as
//! text or saved to Downloads, and files dropped on the session uploaded
//! into the folder.

use crate::{
    agents::{
        file_reads::{Tree, tree_of},
        files_live::FilesLive,
        uploads::{Target, Uploads},
    },
    chat::files::{file_name, free_name, gone},
    error::{DesktopError, Result},
    fleet::{Fleet, Machines, files as direct, work_copy},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use beep_mesh::machine::sessions::Reading;
use beep_proto::SessionId;
use beep_proto::{AGENT_FILE_CHUNK, AgentFileChunk, ListWorkTree, ReadWorkFile};
use serde::Serialize;
use std::{fs, path::PathBuf};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use uuid::Uuid;

/// The most of a file the text view shows.
const TEXT_CAP: u32 = 512 * 1024;
/// Maximum payload accepted by `agent_tree_write_bytes`.
const MAX_WRITE_BYTES: usize = 3 * 1024 * 1024;

/// Part of a worktree file read as raw bytes (`agent_tree_read_bytes`).
#[derive(Debug, Serialize)]
pub struct TreeBytesPart {
    size: u64,
    mime: String,
    data: String,
}

/// The start of a file, for the text view: `text` is its first bytes as
/// UTF-8, `cut` when there is more, `binary` when it does not read as text,
/// `editable` when `text` is all of it, unchanged by the reading.
#[derive(Debug, Serialize)]
pub struct TreeText {
    size: u64,
    text: String,
    cut: bool,
    binary: bool,
    editable: bool,
}

/// One `ReadWorkFile`, with a file the machine no longer has as `GONE`.
pub(crate) async fn read_part(fleet: &Fleet, read: ReadWorkFile) -> Result<AgentFileChunk> {
    let full = work_copy::joined(&read.root, &read.path);

    if let Some(part) = work_copy::read(fleet, &read.machine_id, &full, read.offset, read.len).await
    {
        return Ok(part);
    }

    let machine = fleet.machine(&read.machine_id)?;
    gone(direct::read(fleet, machine, &read).await)
}

// The arguments are the fields of the window's invoke call.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn agent_tree(
    window: WebviewWindow,
    fleet: Machines<'_>,
    live: State<'_, FilesLive>,
    machine_id: String,
    root: String,
    path: String,
    ignored: bool,
    deep: bool,
    fresh: Option<bool>,
) -> Result<Tree> {
    // Asking makes the window follow the folder: a change comes as a view.
    if let Some(machine) = fleet.member(&machine_id) {
        live.follow_tree(window.label(), machine, &root, &path, ignored, deep);
    }

    tree_of(
        &fleet,
        &machine_id,
        &root,
        &path,
        ignored,
        deep,
        fresh.unwrap_or(false),
    )
    .await
}

/// The BLAKE3 hash of each of `paths` in `root`, in base64, from the copy
/// reads come from: `None` for a file not there, and `None` in all from a
/// node from before the question, which the pane then checks by size.
#[tauri::command]
pub async fn agent_file_hashes(
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    paths: Vec<String>,
) -> Result<Option<Vec<Option<String>>>> {
    let hashes = match work_copy::hashes(&fleet, &machine_id, &root, paths.clone()).await {
        Some(hashes) => Some(hashes),
        None => {
            let machine = fleet.machine(&machine_id)?;
            direct::hashes(&fleet, machine, &root, paths).await?
        }
    };
    Ok(hashes.map(|hashes| {
        hashes
            .into_iter()
            .map(|hash| hash.map(|hash| STANDARD.encode(hash)))
            .collect()
    }))
}

/// The first `TEXT_CAP` bytes of the file `path` in `root`, for the text view.
#[tauri::command]
pub async fn agent_tree_text(
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    path: String,
) -> Result<TreeText> {
    let part = read_part(
        &fleet,
        ReadWorkFile {
            machine_id,
            root,
            path,
            offset: 0,
            len: TEXT_CAP,
        },
    )
    .await?;
    let have = u64::try_from(part.data.len()).map_err(anyhow::Error::from)?;
    let (cut, binary) = (have < part.size, looks_binary(&part.data));
    let (text, exact) = if binary {
        (String::new(), false)
    } else {
        match String::from_utf8(part.data) {
            Ok(text) => (text, true),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), false),
        }
    };
    Ok(TreeText {
        size: part.size,
        text,
        cut,
        binary,
        editable: exact && !cut,
    })
}

/// A NUL byte near the start says it is not text.
fn looks_binary(data: &[u8]) -> bool {
    data.iter().take(8192).any(|b| *b == 0)
}

/// Saves the file `path` in `root` to Downloads, under a name not taken
/// there yet, and returns where it went.
#[tauri::command]
pub async fn agent_tree_save(
    app: AppHandle,
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    path: String,
) -> Result<PathBuf> {
    let dir = crate::platform::saves_dir(&app.state::<beep_app::App>())?;
    let to = free_name(&dir, &file_name(&path));
    let chunk = u32::try_from(AGENT_FILE_CHUNK).map_err(anyhow::Error::from)?;
    let temporary = super::media::download_file(&dir, |offset| {
        read_part(
            &fleet,
            ReadWorkFile {
                machine_id: machine_id.clone(),
                root: root.clone(),
                path: path.clone(),
                offset,
                len: chunk,
            },
        )
    })
    .await?;
    temporary
        .persist_noclobber(&to)
        .map_err(anyhow::Error::from)?;
    Ok(to)
}

/// Appends `data`, the part of upload `id` at `offset` of a file of `size`
/// bytes, in base64, to the file the app stages for it.
#[tauri::command]
pub async fn agent_upload_stage(
    uploads: State<'_, Uploads>,
    id: Uuid,
    offset: u64,
    size: u64,
    data: String,
) -> Result<()> {
    let data = STANDARD
        .decode(data.as_bytes())
        .map_err(|e| DesktopError::BadRequest(format!("the file's bytes did not read: {e}")))?;
    uploads.stage(id, offset, size, &data).await
}

/// Uploads the staged file of `id`: to `path` in `root` when `agent` is empty,
/// else as an attachment of `session` of that agent, where `path` is a file
/// name. The path it went to. Progress comes as `agent-upload-progress`.
// The arguments are the fields of the window's `invoke` call.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn agent_upload_send(
    app: AppHandle,
    fleet: Machines<'_>,
    uploads: State<'_, Uploads>,
    id: Uuid,
    machine_id: String,
    root: String,
    path: String,
    agent: String,
    session: SessionId,
) -> Result<String> {
    let to = Target {
        machine: fleet.machine(&machine_id)?,
        machine_id,
        root,
        path,
        agent,
        session,
    };
    uploads.send(&app, &fleet, id, &to).await
}

/// Stops upload `id` and removes what it staged.
#[tauri::command]
pub async fn agent_upload_cancel(uploads: State<'_, Uploads>, id: Uuid) -> Result<()> {
    uploads.cancel(id).await;
    Ok(())
}

/// Removes a temporary upload from a new chat's draft.
#[tauri::command]
pub async fn agent_discard_draft_attachment(
    fleet: Machines<'_>,
    machine_id: String,
    draft: SessionId,
    path: String,
) -> Result<()> {
    direct::discard_draft_attachment(&fleet, fleet.machine(&machine_id)?, draft, path).await
}

/// File browser edits require a direct mesh connection to the owning machine.
#[tauri::command]
pub async fn agent_tree_edit(
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    action: beep_proto::node::agent::FileAction,
) -> Result<()> {
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("Connect this machine to the mesh to edit its files".into())
    })?;
    direct::edit_files(&fleet, machine, root, action).await
}

/// Reads up to `AGENT_FILE_CHUNK` bytes of `path` in `root` from `offset`,
/// base64-encoded. Works on any node regardless of `media_mime`.
#[tauri::command]
pub async fn agent_tree_read_bytes(
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    path: String,
    offset: u64,
) -> Result<TreeBytesPart> {
    let chunk = u32::try_from(AGENT_FILE_CHUNK).map_err(anyhow::Error::from)?;
    let part = read_part(
        &fleet,
        ReadWorkFile {
            machine_id,
            root,
            path,
            offset,
            len: chunk,
        },
    )
    .await?;
    Ok(TreeBytesPart {
        size: part.size,
        mime: part.mime,
        data: STANDARD.encode(&part.data),
    })
}

/// Replaces `path` in `root` with the decoded base64 `data`, preserving its permissions.
#[tauri::command]
pub async fn agent_tree_write_bytes(
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    path: String,
    data: String,
) -> Result<()> {
    let rel = beep_proto::node::agent::RelPath::try_from(path)
        .map_err(|e| DesktopError::BadRequest(e.to_string()))?;
    let bytes = STANDARD
        .decode(data.as_bytes())
        .map_err(|e| DesktopError::BadRequest(format!("the file's bytes did not read: {e}")))?;
    if bytes.len() > MAX_WRITE_BYTES {
        return Err(DesktopError::BadRequest(
            "Files over 3 MB cannot be edited here".into(),
        ));
    }
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("Connect this machine to the mesh to edit its files".into())
    })?;
    direct::edit_files(
        &fleet,
        machine,
        root,
        beep_proto::node::agent::FileAction::WriteBytes {
            path: rel,
            data: bytes,
        },
    )
    .await
}

/// Runs a streaming disk-backed CSV/TSV query (`Meta`, `Rows`, or `Search`)
/// on the local copy when present, else over the mesh on the owning node.
#[tauri::command]
pub async fn agent_csv_query(
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    path: String,
    op: beep_proto::node::agent::CsvOp,
) -> Result<beep_proto::node::agent::CsvReply> {
    let rel = beep_proto::node::agent::RelPath::try_from(path)
        .map_err(|e| DesktopError::BadRequest(e.to_string()))?;
    if let Some(reply) = work_copy::csv(&fleet, &machine_id, &root, &rel, &op).await {
        return Ok(reply);
    }
    let machine = fleet.machine(&machine_id)?;
    direct::csv(&fleet, machine, root, rel, op).await
}

/// Resolves code definitions on the owning machine via an installed language server.
#[tauri::command]
pub async fn agent_lsp_definition(
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    path: String,
    line: u32,
    column: u32,
    text: Option<String>,
) -> Result<beep_proto::node::agent::LspDefinitions> {
    let rel = beep_proto::node::agent::RelPath::try_from(path)
        .map_err(|e| DesktopError::BadRequest(e.to_string()))?;
    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("Connect this machine to the mesh to look up definitions".into())
    })?;
    direct::lsp_definition(&fleet, machine, root, rel, line, column, text).await
}

/// Saves a selection, including folders, under one new folder in Downloads.
#[tauri::command]
pub async fn agent_tree_save_many(
    app: AppHandle,
    fleet: Machines<'_>,
    machine_id: String,
    root: String,
    paths: Vec<String>,
) -> Result<PathBuf> {
    use std::{
        collections::{HashMap, HashSet, VecDeque},
        path::{Component, Path},
    };

    if paths.is_empty() || paths.len() > 50_000 {
        return Err(DesktopError::BadRequest(
            "Select between 1 and 50000 items".into(),
        ));
    }

    let machine = fleet.member(&machine_id).ok_or_else(|| {
        DesktopError::BadRequest("Connect this machine to the mesh to download folders".into())
    })?;
    let valid = |path: &str| {
        !path.is_empty()
            && path
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains(['\\', ':']))
            && Path::new(path)
                .components()
                .all(|p| matches!(p, Component::Normal(_)))
    };

    if paths.iter().any(|p| !valid(p)) {
        return Err(DesktopError::BadRequest("Invalid selection path".into()));
    }

    let to = free_name(
        &crate::platform::saves_dir(&app.state::<beep_app::App>())?,
        "Files",
    );
    fs::create_dir(&to).map_err(anyhow::Error::from)?;
    let selected: HashSet<_> = paths.iter().cloned().collect();
    let mut queue: VecDeque<String> = paths
        .into_iter()
        .filter(|path| {
            !Path::new(path)
                .ancestors()
                .skip(1)
                .any(|parent| parent.to_str().is_some_and(|p| selected.contains(p)))
        })
        .collect();
    let mut seen = HashSet::new();
    let mut listings = HashMap::new();
    let mut total = 0u64;
    let (fleet_ref, machine_id_ref, root_ref) = (&fleet, &machine_id, &root);
    let list = |path: String| async move {
        let listing = direct::tree(
            fleet_ref,
            machine,
            &ListWorkTree {
                machine_id: machine_id_ref.clone(),
                root: root_ref.clone(),
                path,
                ignored: true,
                depth: 1,
            },
            Reading::Once,
        )
        .await?;
        let folder = listing
            .folders
            .into_iter()
            .next()
            .ok_or_else(|| DesktopError::BadRequest("The folder could not be read".into()))?;

        if folder.more > 0 {
            return Err(DesktopError::BadRequest(
                "The folder has too many entries to download completely".into(),
            ));
        }

        Ok::<_, DesktopError>(folder)
    };

    while let Some(path) = queue.pop_front() {
        if !seen.insert(path.clone()) {
            continue;
        }

        if seen.len() > 50_000 || path.split('/').count() > 128 {
            return Err(DesktopError::BadRequest(
                "Download at most 50000 items at once".into(),
            ));
        }

        let parent = path.rsplit_once('/').map_or("", |(p, _)| p);

        if !listings.contains_key(parent) {
            listings.insert(parent.to_owned(), list(parent.into()).await?);
        }

        let top = listings
            .get(parent)
            .ok_or_else(|| DesktopError::BadRequest("The folder could not be read".into()))?;

        let entry = top
            .entries
            .iter()
            .find(|e| e.name == path.rsplit('/').next().unwrap_or_default())
            .ok_or_else(|| DesktopError::BadRequest("The item is no longer there".into()))?;
        let dest = to.join(&path);
        if entry.folder {
            fs::create_dir_all(&dest).map_err(anyhow::Error::from)?;
            let folder = list(path.clone()).await?;

            if queue
                .len()
                .saturating_add(seen.len())
                .saturating_add(folder.entries.len())
                > 50_000
            {
                return Err(DesktopError::BadRequest(
                    "Download at most 50000 items at once".into(),
                ));
            }

            for child in &folder.entries {
                if !valid(&child.name) || child.name.contains('/') {
                    return Err(DesktopError::BadRequest("Invalid file name".into()));
                }

                queue.push_back(format!("{path}/{}", child.name));
            }

            listings.insert(path, folder);
        } else {
            let parent = dest
                .parent()
                .ok_or_else(|| DesktopError::BadRequest("Invalid destination".into()))?;
            fs::create_dir_all(parent).map_err(anyhow::Error::from)?;
            let chunk = u32::try_from(AGENT_FILE_CHUNK).map_err(anyhow::Error::from)?;
            let base = total;
            let temporary = super::media::download_file(parent, |offset| {
                let ask = ReadWorkFile {
                    machine_id: machine_id.clone(),
                    root: root.clone(),
                    path: path.clone(),
                    offset,
                    len: chunk,
                };
                let fleet = &fleet;
                async move {
                    let part = direct::read(fleet, machine, &ask).await?;
                    if base.saturating_add(part.size) > 256 * 1024 * 1024 {
                        return Err(DesktopError::BadRequest(
                            "Download at most 256 MB at once".into(),
                        ));
                    }
                    Ok(part)
                }
            })
            .await?;
            total =
                total.saturating_add(fs::metadata(&temporary).map_err(anyhow::Error::from)?.len());
            temporary
                .persist_noclobber(&dest)
                .map_err(anyhow::Error::from)?;
        }
    }

    Ok(to)
}
