//! A phone's place in the mesh: an observer that controls code hosts and hosts nothing. It
//! answers the mesh and join protocols only, so no session, terminal or sync runs on it.

use crate::error::{FleetError, Result};
use beep_mesh::{DeviceKind, Invitation, JOIN_ALPN, JoinTicket, Key, Mesh, PEER_ALPN, ShortTicket};
use iroh::protocol::{Router, RouterBuilder};

/// The invite in `text`: the short code of a desktop's phone QR code, or a full phone pairing
/// ticket copied from the desktop.
pub fn phone_ticket(text: &str) -> Result<Invitation> {
    if let Ok(code) = ShortTicket::parse(text) {
        return Ok(Into::<Invitation>::into(&code));
    }

    let ticket = JoinTicket::parse(text).map_err(|error| FleetError::refused(error.to_string()))?;

    if ticket.kind != DeviceKind::Desktop {
        return Err(FleetError::refused(
            "Create a Phone pairing ticket on desktop to give this phone project controls.",
        ));
    }

    Ok(Into::<Invitation>::into(&ticket))
}

/// Marks this device as an observer (once; the mark replicates) and serves the mesh and join
/// protocols on `router`, which the caller may have given more. Hold the router for as long as
/// `mesh` is in use.
pub async fn observe(mesh: &Mesh, router: RouterBuilder) -> Result<Router> {
    if mesh.is_member(mesh.me()) && !mesh.is_observer(mesh.me()) {
        mesh.set(Key::Observer(mesh.me().to_string()), Some(Vec::new()))
            .await?;
    }

    let (peer, join) = mesh.protocols();
    Ok(router
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::{Endpoint, SecretKey, address_lookup::memory::MemoryLookup, endpoint::presets};
    use iroh_tickets::Ticket;
    use std::time::Duration;
    use tempfile::TempDir;

    async fn bind() -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::generate())
            .transport_config(beep_mesh::transport_config())
            .bind()
            .await
            .expect("the endpoint binds")
    }

    /// The phone QR code holds only the desktop's id and the secret, in capitals; iroh finds
    /// the desktop by its id, which a memory lookup stands in for here.
    #[tokio::test]
    async fn a_phone_pairs_with_the_short_qr_code() {
        let desk_dir = TempDir::new().expect("a temp dir");
        let desk_endpoint = bind().await;
        let desktop = Mesh::create(desk_dir.path(), desk_endpoint.clone(), "desktop")
            .await
            .expect("the mesh is made");
        let _desktop_router = serve(&desktop, &desk_endpoint);
        let ticket = desktop
            .invite_observer(Duration::from_secs(3600))
            .await
            .expect("a ticket");
        let code = ShortTicket::from(&ticket)
            .encode_string()
            .to_ascii_uppercase();
        assert!(code.len() < 130, "{} characters", code.len());

        let lookup = MemoryLookup::new();
        lookup.add_endpoint_info(desk_endpoint.addr());
        let phone_endpoint = Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::generate())
            .transport_config(beep_mesh::transport_config())
            .address_lookup(lookup)
            .bind()
            .await
            .expect("the endpoint binds");
        let phone_dir = TempDir::new().expect("a temp dir");
        let invite = phone_ticket(&code).expect("a phone code");
        let phone = Mesh::join(phone_dir.path(), phone_endpoint, invite, "phone")
            .await
            .expect("the phone joins");

        assert_eq!(phone.id(), desktop.id());
        assert!(phone.is_member(phone.me()));
    }

    fn serve(mesh: &Mesh, endpoint: &Endpoint) -> Router {
        let (peer, join) = mesh.protocols();
        Router::builder(endpoint.clone())
            .accept(PEER_ALPN, peer)
            .accept(JOIN_ALPN, join)
            .spawn()
    }
}
