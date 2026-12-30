//! The mesh: a signed list of the devices that belong together, the tickets
//! a desktop mints to bring a new one in, and the service that keeps every
//! device's list and state current over iroh.

mod client;
mod devices;
mod error;
mod inner;
mod join;
mod link;
pub mod machine;
mod mesh;
mod snapshots;
mod state;
mod store;
mod team;
mod ticket;
mod timeouts {
    use std::time::Duration;
    pub const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
    pub const RETRY: Duration = Duration::from_secs(5);
}
mod wire;

pub(crate) use client::CALL_TIMEOUT;
pub use client::{DEADLINE, Offline, PeerClient, SessionFn, with_deadline};
pub use devices::{Device, DeviceKind};
pub(crate) use devices::{DeviceOp, Devices, Merged, WriteLimit};
pub use error::MeshError;
pub use mesh::values;
pub use mesh::{
    DEFAULT_TICKET_TTL, DeviceStatus, InUse, JoinProtocol, Lease, Mesh, MeshProtocol, PeerStream,
    router, transport_config,
};
pub use snapshots::{Followed, Heard, Hold, LINGER, Snapshots};
pub use state::Key;
pub(crate) use state::{Applied, Entry, Heads, State};
pub use store::Held;
pub use team::{TeamTicket, TeamWrites, keep_contacts, secret_hash, take_roster};
pub use ticket::{Invitation, JoinSecret, JoinTicket, ShortTicket, TicketError};
pub use timeouts::{OPEN_TIMEOUT, RETRY};
pub use wire::{JOIN_ALPN, PEER_ALPN, ways};

#[cfg(test)]
mod tests;
