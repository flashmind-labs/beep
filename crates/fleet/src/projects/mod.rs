//! Projects, checkouts and sidebar organization over the mesh.

mod auto_add;
mod checkouts;
mod groups;
mod imports;
mod remotes;
mod rename;
mod store;

pub use auto_add::{AddFailed, Added, Candidate, SyncHere, Waiting};
pub use imports::ImportJob;
pub use remotes::{
    ProjectRemote, ProjectRemotes, PushOutcome, RemoteConflict, RemoteMachineOutcome,
    RemoteOutcomeStatus, RemoteSource, SaveRemoteRequest, SaveRemoteResult,
};
pub use rename::{RenameRepositoryTarget, RepositoryRename, RepositoryRenameResult};
