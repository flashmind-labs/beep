//! Assistants: programs such as Claude that reach this server at `/mcp`. The server is their
//! OAuth server, and the logged-in owner says what each one may do.

mod client;
mod companion;
mod mcp;
mod oauth;
pub(crate) mod store;

pub(crate) use beep_sdk::Access;
pub use client::client_document_allowed;
pub(crate) use companion::CompanionHandle;
pub(crate) use oauth::{Assistants, pages, router};

use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;

/// An assistant that proved itself, for one call.
pub(crate) struct Assistant {
    pub name: String,
    pub access: Access,
    /// Cancelled when the grant is revoked: the call ends then.
    pub revoked: CancellationToken,
    /// One of the calls an assistant may have at once, taken while this is held.
    pub _call: OwnedSemaphorePermit,
}
