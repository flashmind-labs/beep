//! Assistants: programs such as Claude that reach this server at `/mcp`. The server is their
//! OAuth server, and the logged-in owner says what each one may do.

mod client;
mod oauth;
pub(crate) mod store;

pub use client::client_document_allowed;
pub(crate) use oauth::{Assistants, pages, router};

use serde::{Deserialize, Serialize};
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;

/// What an assistant may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Access {
    Read,
    /// Read included.
    Control,
}

/// An assistant that proved itself, for one call.
#[allow(dead_code, reason = "`/mcp` reads them once it runs tools")]
pub(crate) struct Assistant {
    pub grant: i64,
    pub name: String,
    pub access: Access,
    /// Cancelled when the grant is revoked: the call ends then.
    pub revoked: CancellationToken,
    /// One of the calls an assistant may have at once, taken while this is held.
    pub call: OwnedSemaphorePermit,
}
