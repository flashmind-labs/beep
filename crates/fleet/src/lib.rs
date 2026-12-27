//! The desktop side of projects, credentials, settings and usage over the mesh.

pub mod alerts;
mod changed;
mod credentials;
mod desk;
mod direct_syncs;
mod error;
mod git_board;
mod issues;
mod last_copy;
mod left_folder;
mod machines;
mod moves;
mod nearest;
mod notice_read;
mod observer;
mod open_items;
mod peer;
mod projects;
mod records;
mod runs;
mod session;
pub mod session_titles;
mod settings;
mod skill_libraries;
mod sync;
mod team;
pub mod temporary;
mod usage;
mod usage_cache;

pub use alerts::{project_at, project_holding};
pub use beep_mesh::machine::sessions::MoveState;
pub use beep_proto::node::skill_library::library_name;
pub use changed::{Changed, ProjectRead};
pub use credentials::Imported;
pub use desk::Desk;
pub use error::{FleetError, Result};
pub use git_board::{GitKept, GitUpdate};
pub use issues::{has_project, places, project_id, project_names};
#[cfg(any(test, feature = "test-util"))]
pub use machines::StandIn;
pub use machines::{Machines, MeshState};
pub use moves::MoveAsk;
pub use nearest::nearest_first;
pub use notice_read::{Read, digest, mark_read, read_marks};
pub use observer::{observe, phone_ticket};
pub use peer::PeerShell;
pub use projects::{
    AddFailed, Added, Candidate, ImportJob, ProjectRemote, ProjectRemotes, PushOutcome,
    RemoteConflict, RemoteMachineOutcome, RemoteOutcomeStatus, RemoteSource,
    RenameRepositoryTarget, RepositoryRename, RepositoryRenameResult, SaveRemoteRequest,
    SaveRemoteResult, SyncHere, Waiting,
};
#[cfg(any(test, feature = "test-util"))]
pub use records::with_a_write_in_between;
pub use session::{Options, Session};
pub use settings::PiImported;

pub(crate) type AsyncMutex<T> = tokio::sync::Mutex<T>;
