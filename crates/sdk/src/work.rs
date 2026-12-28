//! The files and changes of a project or a session: read from its machine by a companion, and
//! made into the text an assistant gets, which Beep web gives for its own reads too.

use crate::client::{Companion, parse_session_id, strip_machine_suffix};
use crate::error::{CompanionError, Result};
use crate::types::MachineInfo;
use beep_mesh::{MeshError, PeerClient};
use beep_proto::node::agent::{DiffAsk, RelPath, SessionsReply, SessionsRequest, WORK_PROTOCOL};
use beep_proto::{
    AgentFileChunk, DiffLeftOut, DiffLineKind, DiffStatus, GitChange, WorkDiff, WorkTree,
};
use std::{fmt::Display, future::Future, time::Duration};

/// The most of a result, and of a file, one call gives.
pub const CAP: u32 = 64 * 1024;
/// The most levels of folders `list_files` reads at once.
pub const MAX_DEPTH: u32 = 3;
/// How long a machine gets to answer one read.
const READ_LIMIT: Duration = Duration::from_secs(45);
/// What a node says of `@` where there is no commit.
const NO_HEAD: &str = "git knows no branch @";
/// How a node from before `WORK_PROTOCOL` refuses it.
const TOO_OLD: &str = "a node may not open";

/// Whose folder a read is in: where the session works when there is one, else the project's.
#[derive(Debug, Clone, Default)]
pub struct WorkTarget {
    pub project: Option<String>,
    /// Needed when more than one online machine has the project.
    pub machine: Option<String>,
    pub session: Option<String>,
}

struct Root {
    machine: MachineInfo,
    folder: String,
}

impl Companion {
    /// The changes of a checkout as a patch: all since `main` or `master`, or only what is
    /// `uncommitted`. With `files`, only those, also when they are left out of the whole.
    pub async fn work_diff(
        &self,
        target: &WorkTarget,
        uncommitted: bool,
        files: &[String],
    ) -> Result<String> {
        let files = relative_all(files)?;
        let root = self.work_root(target).await?;

        let patch = changes(root.folder.clone(), uncommitted, files, |ask| {
            let read = self.read_work(&root.machine, SessionsRequest::Diff { ask });
            async {
                match read.await? {
                    SessionsReply::Diff { diff } => Ok(diff),
                    _ => Err(unexpected()),
                }
            }
        })
        .await?;

        Ok(format!("{} on {}\n{patch}", root.folder, root.machine.name))
    }

    /// The folder `path` and up to `depth` levels under it, one entry a line.
    pub async fn list_files(
        &self,
        target: &WorkTarget,
        path: &str,
        depth: Option<u32>,
        ignored: bool,
    ) -> Result<String> {
        let path = relative(path)?;
        let root = self.work_root(target).await?;
        let request = SessionsRequest::Folder {
            root: root.folder,
            path: path.clone(),
            ignored,
            depth: depth.unwrap_or(1).clamp(1, MAX_DEPTH),
        };

        match self.read_work(&root.machine, request).await? {
            SessionsReply::Tree { tree, .. } => Ok(listing(&tree, "")),
            _ => Err(unexpected()),
        }
    }

    /// The text file `path` from `offset`, at most [`CAP`] bytes.
    pub async fn read_file(&self, target: &WorkTarget, path: &str, offset: u64) -> Result<String> {
        let path = relative(path)?;
        if path.is_empty() {
            return Err(CompanionError::InvalidArgument(
                "give the path of a file".into(),
            ));
        }
        let root = self.work_root(target).await?;
        let request = SessionsRequest::ReadFile {
            root: root.folder,
            path: path.clone(),
            offset,
            len: CAP,
        };

        match self.read_work(&root.machine, request).await? {
            SessionsReply::File { size, mime, data } => {
                Ok(file_text(AgentFileChunk { size, mime, data }, offset))
            }
            SessionsReply::NoFile {} => Err(CompanionError::NodeRefused(format!(
                "there is no file {path}"
            ))),
            _ => Err(unexpected()),
        }
    }

    async fn work_root(&self, target: &WorkTarget) -> Result<Root> {
        let given = |value: &Option<String>| {
            let value = value.as_deref().map(str::trim);
            value.filter(|value| !value.is_empty()).map(str::to_owned)
        };
        let machine = given(&target.machine);
        let project = given(&target.project);

        match (given(&target.session), project) {
            (Some(session), _) => self.session_root(&session, machine.as_deref()).await,
            (None, Some(project)) => self.project_root(&project, machine.as_deref()).await,
            (None, None) => Err(CompanionError::InvalidArgument(
                "give a project or a session".into(),
            )),
        }
    }

    async fn session_root(&self, session: &str, machine: Option<&str>) -> Result<Root> {
        // `agent_status` names a session `id@machine`.
        let on = session.split_once('@').map(|(_, on)| on.trim());
        let asked = machine.or(on.filter(|on| !on.is_empty()));
        let id = match asked {
            Some(asked) => parse_session_id(session, &self.resolve_machine(asked)?)?,
            None => strip_machine_suffix(session),
        };
        let row = self
            .list_sessions(asked, None)
            .await?
            .into_iter()
            .find(|row| row.id.as_ref() == id)
            .ok_or_else(|| {
                CompanionError::InvalidArgument(format!(
                    "no online machine asked has the session {session}: see list_sessions, or \
                     give a project without a session"
                ))
            })?;
        let machine = self.resolve_machine(&row.machine_id.to_string())?;

        if let Some(folder) = row.works_in {
            // A worktree removed after its merge leaves the session in its own folder.
            let there = SessionsRequest::Folder {
                root: folder.clone(),
                path: String::new(),
                ignored: false,
                depth: 1,
            };
            if self.read_work(&machine, there).await.is_ok() {
                return Ok(Root { machine, folder });
            }
        }

        Ok(Root {
            machine,
            folder: row.cwd,
        })
    }

    async fn project_root(&self, project: &str, machine: Option<&str>) -> Result<Root> {
        if self.projects().is_empty() {
            self.wait_online(Duration::from_secs(5)).await;
        }
        let asked = match machine {
            Some(machine) => Some(self.resolve_online_machine(machine).await?.id),
            None => {
                let places = self.resolve_project(project)?.checkouts;
                let ids: Vec<_> = places.iter().map(|place| place.machine_id).collect();
                self.wait_for_fanout(Some(&ids)).await;
                None
            }
        };
        let found = self.resolve_project(project)?;
        let mut places = found.checkouts;
        places.retain(|place| match asked {
            Some(id) => place.machine_id == id,
            None => place.online,
        });

        match places.as_slice() {
            [place] => Ok(Root {
                machine: self.resolve_machine(&place.machine_id.to_string())?,
                folder: place.folder.clone(),
            }),
            [] => Err(CompanionError::InvalidArgument(match machine {
                Some(machine) => format!("{machine} does not have {}", found.name),
                None => format!("no machine with {} is online", found.name),
            })),
            several => {
                let names: Vec<_> = several
                    .iter()
                    .map(|place| place.machine_name.as_str())
                    .collect();
                Err(CompanionError::InvalidArgument(format!(
                    "give the machine: {} is on {}",
                    found.name,
                    names.join(" and ")
                )))
            }
        }
    }

    async fn read_work(
        &self,
        machine: &MachineInfo,
        request: SessionsRequest,
    ) -> Result<SessionsReply> {
        let client = PeerClient::over(self.mesh().clone(), machine.id);
        let reply = client
            .call_within(READ_LIMIT, WORK_PROTOCOL, &request)
            .await;

        match reply {
            Ok(SessionsReply::Error { message }) => Err(CompanionError::NodeRefused(message)),
            Ok(reply) => Ok(reply),
            Err(MeshError::Declined { reason, .. }) if reason.starts_with(TOO_OLD) => {
                Err(CompanionError::NodeRefused(format!(
                    "Beep on {} is too old to show files and changes: update it",
                    machine.name
                )))
            }
            Err(MeshError::Declined { reason, .. }) => Err(CompanionError::NodeRefused(reason)),
            Err(error) => Err(error.into()),
        }
    }
}

fn unexpected() -> CompanionError {
    CompanionError::Other(anyhow::anyhow!("the node answered something else"))
}

/// The changes of the checkout `root` as a patch, each diff read with `read`.
pub async fn changes<E, F>(
    root: String,
    uncommitted: bool,
    files: Vec<String>,
    read: impl Fn(DiffAsk) -> F,
) -> std::result::Result<String, E>
where
    E: Display,
    F: Future<Output = std::result::Result<WorkDiff, E>>,
{
    let ask = DiffAsk {
        root,
        // Against HEAD (`@` to git, which no `origin/` copy shadows), or `main` or `master`.
        base: if uncommitted { "@" } else { "" }.to_owned(),
        head: String::new(),
        only: files,
        lockfiles: false,
        context: 3,
    };

    match read(ask.clone()).await {
        // With no commit git has no HEAD: against nothing, every file is new.
        Err(e) if uncommitted && format!("{e:#}").contains(NO_HEAD) => {
            let base = String::new();
            let diff = read(DiffAsk { base, ..ask }).await?;

            Ok(format!(
                "The project has no commit yet: every file shows as new.\n{}",
                patch(&diff)
            ))
        }
        diff => Ok(patch(&diff?)),
    }
}

/// `path` as names inside a folder: no absolute path, `..`, drive or backslash. Nor `.git`,
/// whose settings can hold a password.
pub fn relative(path: &str) -> Result<String> {
    let inside = RelPath::try_from(path).map_err(|_| {
        CompanionError::InvalidArgument(format!(
            "{path} is outside the project: give a path relative to its folder, with /"
        ))
    })?;
    if inside.parts().any(|part| part.eq_ignore_ascii_case(".git")) {
        return Err(CompanionError::InvalidArgument(format!(
            "{path} is git's own folder, which is not read"
        )));
    }

    Ok(inside.into())
}

pub fn relative_all(paths: &[String]) -> Result<Vec<String>> {
    paths.iter().map(|path| relative(path)).collect()
}

/// One relative path under another, either of them empty for the folder itself.
pub fn joined(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_owned(),
        (_, true) => a.to_owned(),
        _ => format!("{a}/{b}"),
    }
}

/// One line for each entry, its path relative to `top`, which holds the listed folder.
pub fn listing(tree: &WorkTree, top: &str) -> String {
    let mut text = String::new();

    for folder in &tree.folders {
        let under = folder.path.strip_prefix(top).unwrap_or(&folder.path);
        let under = under.trim_start_matches('/');

        for entry in &folder.entries {
            let path = joined(under, &entry.name);
            let change = match entry.change {
                Some(GitChange::Untracked {}) => " [untracked]",
                Some(GitChange::Added {}) => " [added]",
                Some(GitChange::Modified {}) => " [modified]",
                Some(GitChange::Conflicted {}) => " [conflicted]",
                None => "",
            };
            if entry.folder {
                text.push_str(&format!("{path}/{change}\n"));
            } else {
                text.push_str(&format!("{path}  {}{change}\n", entry.size));
            }
        }

        if folder.more > 0 {
            text.push_str(&format!("({} more in {under}/)\n", folder.more));
        }
    }

    if tree.truncated {
        text.push_str("(not all folders were read)\n");
    }

    cut(text, "List a folder further down.")
}

/// The text of a part of a file that starts at `offset`, with how to get the rest.
pub fn file_text(chunk: AgentFileChunk, offset: u64) -> String {
    let mut data = chunk.data;
    if data.contains(&0) {
        return format!("Not a text file: {} bytes of {}.", chunk.size, chunk.mime);
    }
    let read = |data: &[u8]| offset.saturating_add(data.len() as u64);

    // A character the part cuts is left for the next one.
    if read(&data) < chunk.size
        && let Err(e) = std::str::from_utf8(&data)
        && e.error_len().is_none()
        && e.valid_up_to() > 0
    {
        data.truncate(e.valid_up_to());
    }
    let end = read(&data);
    let mut text = String::from_utf8_lossy(&data).into_owned();

    if end < chunk.size {
        text.push_str(&format!(
            "\n[cut: bytes {offset} to {end} of {}. Call read_file again with offset {end}.]",
            chunk.size
        ));
    }

    text
}

/// A diff as a patch.
pub fn patch(diff: &WorkDiff) -> String {
    let mut out = format!(
        "against {}: +{} -{}\n",
        diff.base, diff.additions, diff.deletions
    );

    for file in &diff.files {
        let status = match file.status {
            DiffStatus::Added {} => "added",
            DiffStatus::Modified {} => "modified",
            DiffStatus::Deleted {} => "deleted",
            DiffStatus::Renamed {} => "renamed",
            DiffStatus::Binary {} => "binary",
        };
        let from = file.old_path.as_ref().map(|old| format!("{old} -> "));
        out.push_str(&format!(
            "\n{status} {}{} +{} -{}\n",
            from.unwrap_or_default(),
            file.path,
            file.additions,
            file.deletions
        ));
        if let Some(why) = file.left_out {
            let why = match why {
                DiffLeftOut::TooLarge {} => "too large",
                DiffLeftOut::Lockfile {} => "a lockfile",
                DiffLeftOut::OverTotal {} => "the diff is too long",
            };
            out.push_str(&format!(
                "(not shown: {why}. Ask again with it in files.)\n"
            ));
        }

        for hunk in &file.hunks {
            out.push_str(&format!(
                "@@ -{},{} +{},{} @@ {}\n",
                hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines, hunk.section
            ));
            for line in &hunk.lines {
                out.push(match line.kind {
                    DiffLineKind::Added {} => '+',
                    DiffLineKind::Removed {} => '-',
                    DiffLineKind::Context {} => ' ',
                });
                out.push_str(&line.text);
                out.push('\n');
            }
        }
    }

    if diff.more > 0 {
        out.push_str(&format!("\n({} more files not listed)\n", diff.more));
    }

    let how = match diff.files.as_slice() {
        [_] => "Read the file itself with read_file.",
        _ => "Ask for single files with files.",
    };

    cut(out, how)
}

/// `text` cut to what one call gives, with a note of how to get the rest.
pub fn cut(mut text: String, how: &str) -> String {
    let mut end = CAP as usize;
    if text.len() <= end {
        return text;
    }
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(&format!("\n[cut at 64 KiB. {how}]"));
    text
}
