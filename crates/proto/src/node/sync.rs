//! `sync/1`: keeping a project's folder in step across the user's machines.
//! The mesh says which projects a node syncs, in which folder, and with
//! which other nodes; the nodes then exchange their file lists and the
//! files themselves directly, over iroh. A node offers it only when it shares folders, and a project's
//! folder must lie in them.
//!
//! Each session is one request and its reply.

mod ignored;
pub use ignored::{IGNORED_PREFIX, IgnoredSync, ignored_folder, ignored_project};

use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};
use strum::IntoStaticStr;

pub const PROTOCOL: &str = "sync/1";

/// Offered beside `PROTOCOL` by a node that also pauses a project
/// (`Project::paused`), settles conflicts (`Request::Resolve`) and reports
/// progress. Sessions still open with `PROTOCOL`; an older node refuses
/// what it does not know.
pub const CONTROLS: &str = "sync-controls/1";

/// Offered beside `PROTOCOL` by a node that takes `Request::Rescan`.
pub const RESCAN: &str = "sync-rescan/1";

/// How a node's error starts for a project Syncthing holds there.
pub const HELD_BY_SYNCTHING: &str = "Already synced by Syncthing";

/// How `ProjectStatus::error` starts while the project's folder is not there.
/// The node makes it again and fills it from its peers.
pub const FOLDER_MISSING: &str = "The project's folder is missing";

/// What `ProjectStatus::error` says while the folder at the project's path is
/// not the one synced before, as when it was replaced: nothing is synced
/// until it is back or `Request::StartOver` adopts it.
pub const FOLDER_CHANGED: &str = "the folder changed or is not mounted";

/// How `ProjectStatus::error` starts when the folder above the project's is
/// missing too, as with a disk that is not mounted: nothing is made until it
/// is back.
pub const PARENT_MISSING: &str = "The folder above the project's folder is missing";

/// The most paths `ProjectStatus::waiting` lists.
pub const MAX_WAITING: usize = 50;

/// The most paths one `Skipped` reply lists.
pub const MAX_SKIPPED: u32 = 1000;

/// What the caller sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Request {
    /// Every project this node syncs, replacing the last list. A project
    /// left out stops syncing; its files stay.
    Configure { projects: Vec<Project> },
    /// How each project's sync stands.
    Status {},
    /// The paths a project's sync leaves out, at most `limit`.
    Skipped { project: String, limit: u32 },
    /// Settles the conflict copy at `path`: keeps it in place of the file
    /// it stands beside, or deletes it. Only a node offering `CONTROLS`.
    Resolve {
        project: String,
        path: String,
        keep: Keep,
    },
    /// Scans `project`'s folder now and brings it in line with what the
    /// node has from its peers, then answers `Rescanned`. Only a node
    /// offering `RESCAN`.
    Rescan { project: String },
    /// Reads or changes the project path's exclusion in its Syncthing share.
    SyncthingFiles {
        folder: String,
        enabled: Option<bool>,
    },
    /// Captures uncommitted work without changing the source's index or files.
    HandoffSnapshot { project: String },
    /// Applies an explicit snapshot to a clean checkout at the same commit.
    HandoffApply {
        project: String,
        snapshot: HandoffSnapshot,
    },
    /// Starts `project`'s sync over in the folder now at its path, as for a
    /// folder that was replaced: what was seen before is forgotten, so the
    /// folder is scanned from nothing, fetches what it misses and deletes
    /// nothing on other machines. Answered with `StartedOver`.
    StartOver { project: String },
    /// The sender is taking `project` off this node to delete its folder, and saw that
    /// another machine has every file of it: the node may drop it from its list at once.
    /// Sent after the records are written; it counts for one drop, or not at all after a
    /// short while. Without it a dropped project stays listed for longer than a desktop that
    /// does not check waits for it to go, so that such a desktop leaves the folder. Answered
    /// with `DeleteNoted`; an older node ends the stream instead.
    DeleteIsSafe { project: String },
}

/// Which side of a conflict `Request::Resolve` keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// The file the copy stands beside; the copy is deleted.
    Original,
    /// The copy, which replaces that file.
    Copy,
}

/// One project a node syncs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// The name Beep knows the project by, the same on every machine.
    pub name: String,
    /// Its absolute folder on this node, inside the shared folders.
    pub folder: String,
    /// The other nodes that sync it.
    pub peers: Vec<EndpointAddr>,
    /// Kept on the list but not synced: no scans, fetches or pulls until
    /// it is resumed.
    #[serde(default)]
    pub paused: bool,
    /// The project's sync rules from the mesh, in `.gitignore` syntax.
    #[serde(default)]
    pub rules: String,
}

/// What the node answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Reply {
    /// The projects are set; `addr` is how other nodes reach this one.
    Configured {
        addr: EndpointAddr,
        #[serde(default)]
        refused: Vec<Refused>,
    },
    Status {
        projects: Vec<ProjectStatus>,
    },
    Skipped {
        skipped: Skipped,
    },
    /// The conflict is settled; the next scan syncs the result.
    Resolved {},
    /// The scan `Request::Rescan` asked for is done; `status` is how the
    /// project stands after it.
    Rescanned {
        status: ProjectStatus,
    },
    Error {
        message: String,
    },
    SyncthingFiles {
        files: SyncthingFiles,
    },
    HandoffSnapshot {
        snapshot: HandoffSnapshot,
    },
    HandoffApplied {},
    /// `Request::StartOver` is done; the project syncs again.
    StartedOver {},
    /// `Request::DeleteIsSafe` is noted.
    DeleteNoted {},
}

/// Uncommitted edits against one exact commit. Edits arrive unstaged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoffSnapshot {
    pub base: String,
    #[serde(with = "serde_bytes")]
    pub patch: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncthingFiles {
    pub available: bool,
    pub enabled: bool,
    pub label: Option<String>,
}

/// A project the node will not sync, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refused {
    pub project: String,
    pub message: String,
}

/// How one project's sync stands on a node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectStatus {
    pub name: String,
    pub folder: String,
    pub state: State,
    /// Files kept in step, and their bytes.
    pub files: u64,
    pub bytes: u64,
    /// Files another machine changed that this one does not have yet.
    pub pending: u64,
    /// The copies two machines' edits of one file left, by path.
    pub conflicts: Vec<String>,
    /// Set when the folder is rescanned this often instead of watched.
    pub rescan_secs: Option<u32>,
    /// What raises the watch limit, set while the folder is rescanned.
    pub hint: Option<String>,
    /// Why the last scan or fetch failed.
    pub error: Option<String>,
    /// Paused: nothing moves until it is resumed.
    pub paused: bool,
    /// How far it is through what it brings in line now, while it syncs.
    pub progress: Option<Progress>,
    /// Some paths it still has to bring, or that failed and wait to be
    /// tried again, at most `MAX_WAITING`.
    pub waiting: Vec<String>,
    /// Git owns the working tree; only explicit handoffs carry uncommitted edits.
    #[serde(default)]
    pub git_only: bool,
    /// How far its list and folder have come, for [`Self::has_all_of`]. `None` while it
    /// cannot say so for sure, and from a node from before it.
    #[serde(default)]
    pub versions: Option<Box<Versions>>,
}

/// A node's place in its own file list and in its peers'.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Versions {
    /// The last change of its own list, which covers every file in its folder.
    pub own: ListPosition,
    /// How far into each peer's list its folder holds everything the peer listed.
    pub applied: Vec<ListPosition>,
}

/// A change number in one copy of a project's file list, named by its `replica`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListPosition {
    pub replica: u64,
    pub seq: u64,
}

impl ProjectStatus {
    /// Whether this machine surely has every file of `source`, which is how `source` stood
    /// right after a `Request::Rescan`. Any doubt says no.
    pub fn has_all_of(&self, source: &Self) -> bool {
        let settled =
            |status: &Self| status.state == State::Idle && !status.paused && status.error.is_none();
        let waits = self.pending > 0 || !self.waiting.is_empty() || self.progress.is_some();

        if self.name != source.name || self.git_only != source.git_only {
            return false;
        }

        if !settled(self) || !settled(source) || waits {
            return false;
        }

        let (Some(here), Some(there)) = (&self.versions, &source.versions) else {
            return false;
        };

        // A list with no change holds no file.
        there.own.seq == 0
            || here
                .applied
                .iter()
                .any(|at| at.replica == there.own.replica && at.seq >= there.own.seq)
    }
}

/// How far a node is through one round of bringing files in line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Bytes a second over the last few seconds; 0 before it can tell.
    pub rate: u64,
    /// Seconds left at that rate; `None` before it can tell.
    pub eta_secs: Option<u32>,
    /// The file the round waits on while it comes.
    pub file: Option<FileProgress>,
}

/// How much of one file has come.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileProgress {
    pub path: String,
    pub done: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, IntoStaticStr)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum State {
    /// Looking for changes on disk.
    #[default]
    Scanning,
    /// Fetching or writing what another machine changed.
    Syncing,
    /// Every file is in step with what this node knows.
    Idle,
    /// It stopped; `error` says why.
    Failed,
    /// Paused.
    Paused,
    /// A state a newer node reports.
    #[serde(other)]
    Other,
}

/// What a project's sync leaves out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skipped {
    pub paths: Vec<SkippedPath>,
    /// Files in a git repository that git carries rather than sync.
    pub through_git: u64,
    /// More paths are left out than `paths` lists.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkippedPath {
    /// Relative to the project folder, parts joined with `/`.
    pub path: String,
    pub folder: bool,
    pub rule: Rule,
    /// The marker file a default rule came from, such as `Cargo.toml`.
    #[serde(default)]
    pub marker: Option<String>,
}

/// Why a path is left out, in the order the rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, IntoStaticStr)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Rule {
    /// A `.git` that stays on its machine: one below the project's root, a
    /// linked worktree's or a submodule's.
    Git,
    /// The project's `.gitignore`.
    GitIgnore,
    /// A default picked from a marker file, such as `target/` for
    /// `Cargo.toml`.
    Default,
    /// The project's `.beepignore`.
    BeepIgnore,
    /// A symlink or special file.
    Link,
    /// A rule a newer node applies.
    #[serde(other)]
    Other,
}

#[cfg(test)]
#[path = "../tests/node_sync.rs"]
mod tests;
