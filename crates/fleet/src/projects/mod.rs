//! Projects, checkouts and sidebar organization over the mesh.

mod checkouts;
mod groups;
mod imports;
mod remotes;
mod rename;
mod store;

pub use imports::ImportJob;
pub use remotes::{
    ProjectRemote, ProjectRemotes, PushOutcome, RemoteConflict, RemoteMachineOutcome,
    RemoteOutcomeStatus, RemoteSource, SaveRemoteRequest, SaveRemoteResult,
};
pub use rename::{RenameRepositoryTarget, RepositoryRename, RepositoryRenameResult};
