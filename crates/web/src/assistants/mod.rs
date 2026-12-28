//! Assistants: programs such as Claude that reach this server at `/mcp`. The server is their
//! OAuth server, and the logged-in owner says what each one may do.

mod client;
mod companion;
mod mcp;
mod oauth;
pub(crate) mod store;
mod tools;

pub(crate) use beep_sdk::Access;
pub use client::client_document_allowed;
pub(crate) use companion::CompanionHandle;
pub(crate) use oauth::{Assistants, pages, router};

use crate::serve::{Calling, Peer};
use std::sync::OnceLock;
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;

/// An assistant that proved itself, for one call.
pub(crate) struct Assistant {
    pub name: String,
    /// The mesh it was allowed in.
    pub mesh: String,
    pub access: Access,
    /// Cancelled when the grant is revoked: the call ends then.
    pub revoked: CancellationToken,
    /// One of all the calls an assistant may have at once, taken while this is held.
    pub _call: OwnedSemaphorePermit,
    /// Where `permit` takes the call's own kind from.
    calls: store::Calls,
}

/// One call of a kind, and its connection marked as logged in, while this is held.
struct Permit {
    _call: OwnedSemaphorePermit,
    _connection: Calling,
}

impl Assistant {
    /// Takes one of the assistant's calls of a kind, once the call says which it is; none when
    /// it has its most. The connection of `peer` counts as logged in while it is held.
    fn permit(&self, call: store::Call, peer: &Peer) -> Option<Permit> {
        let held = self.calls.of(call).try_acquire_owned().ok()?;

        Some(Permit {
            _call: held,
            _connection: peer.calling(),
        })
    }
}

/// One request of `/mcp`, held until the last byte of its answer is out.
struct Caller {
    assistant: Assistant,
    peer: Peer,
    permit: OnceLock<Permit>,
}

impl Caller {
    fn new(assistant: Assistant, peer: Peer) -> Self {
        Self {
            assistant,
            peer,
            permit: OnceLock::new(),
        }
    }

    /// Takes a permit of `call`'s kind and keeps it with the request; false when the
    /// assistant has its most.
    fn begin(&self, call: store::Call) -> bool {
        let Some(permit) = self.assistant.permit(call, &self.peer) else {
            return false;
        };
        // A request makes one call, so none was kept before.
        let _ = self.permit.set(permit);

        true
    }
}
