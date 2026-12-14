//! Errors returned by the Beep companion SDK.

use beep_mesh::{MeshError, TicketError};
use thiserror::Error;

/// Errors produced by [`crate::Companion`] operations.
#[derive(Debug, Error)]
pub enum CompanionError {
    #[error("not paired with a Beep mesh in {0}; run `beep-companion join <ticket>` first")]
    NotPaired(String),
    #[error("invalid join ticket: {0}")]
    InvalidTicket(#[from] TicketError),
    #[error("mesh error: {0}")]
    Mesh(#[from] MeshError),
    #[error("unknown machine {0:?}; check `machines()` for online peers")]
    MachineNotFound(String),
    #[error("machine {0} is offline")]
    MachineOffline(String),
    #[error("node refused request: {0}")]
    NodeRefused(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("timed out waiting for {0}")]
    Timeout(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

pub type Result<T> = std::result::Result<T, CompanionError>;
