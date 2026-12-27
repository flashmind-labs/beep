//! The "Add a machine" sheet: a one-time ticket from this Mac that the
//! machine redeems with `beep-node mesh join <ticket>`. The machines view
//! carries `ticket_machine` for each ticket minted and not yet expired, so
//! the sheet learns which machine joined with it from the push.
//! Only a desktop mints tickets.

use crate::beep::epoch_ms;
use crate::disk::lock;
use crate::{
    App, Capabilities, State,
    error::{DesktopError, Result},
    fleet::{
        Fleet, Machines, files as direct,
        jobs::{FAST_JOB_WAIT, JobKind},
        view_signal::View,
    },
};
use beep_mesh::{DeviceKind, Invitation, MeshError, ShortTicket};
use iroh_tickets::Ticket;
use qrcode::{EcLevel, QrCode, render::svg::Color};
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

/// The most tickets followed at once: the newest.
const TICKETS_KEPT: usize = 16;

/// The tickets this desktop minted that have not expired, with when each does.
#[derive(Default)]
pub struct Tickets(Mutex<Vec<(String, u64)>>);

impl Tickets {
    fn keep(&self, token: String, expires_at: u64) {
        let mut held = lock(&self.0);
        held.push((token, expires_at));

        if held.len() > TICKETS_KEPT {
            held.remove(0);
        }
    }

    /// The tickets that have not expired.
    fn live(&self) -> Vec<String> {
        let now = epoch_ms(SystemTime::now());
        let mut held = lock(&self.0);
        held.retain(|(_, expires_at)| *expires_at > now);
        held.iter().map(|(token, _)| token.clone()).collect()
    }
}

/// `ticket_machine` for each ticket minted and not expired, for the machines view to push.
pub async fn ticket_views(app: &App) -> Vec<View> {
    let fleet = app.state::<Arc<Fleet>>();
    let fleet: &Fleet = &fleet;
    let reads = app
        .state::<Tickets>()
        .live()
        .into_iter()
        .map(|ticket| async move {
            let args = serde_json::json!({ "ticket": ticket });

            match joined_by(fleet, &ticket).await {
                Ok(machine) => View::new("ticket_machine", args, machine),
                Err(error) => Some(View::failed("ticket_machine", args, &error.to_string())),
            }
        });

    futures::future::join_all(reads)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// A ticket as the sheet shows it.
#[derive(Debug, Serialize)]
pub struct TokenView {
    /// The ticket.
    token: String,
    /// What to copy: `beep-node mesh join <ticket>` for a node, the ticket for another Mac.
    command: String,
    /// QR code of the ticket, for a phone.
    qr_svg: Option<String>,
    /// In milliseconds since the Unix epoch.
    expires_at: u64,
}

/// A ticket that brings a device of `kind` into the mesh, with what to copy: the line a node
/// runs, or the ticket itself for another Mac to paste. A `temporary` node, such as a
/// container, is removed after a day offline.
pub async fn mesh_invite(
    fleet: State<Arc<Fleet>>,
    tickets: State<Tickets>,
    kind: DeviceKind,
    temporary: Option<bool>,
    phone: Option<bool>,
    companion: Option<bool>,
) -> Result<TokenView> {
    let is_phone = phone.unwrap_or(false);
    let is_companion = companion.unwrap_or(false);
    let ticket = if is_phone {
        if kind != DeviceKind::Desktop || temporary.unwrap_or(false) || is_companion {
            return Err(DesktopError::BadRequest(
                "A phone pairs as a workspace controller.".into(),
            ));
        }

        fleet
            .ready()
            .await?
            .invite_observer(Duration::from_secs(300))
            .await?
    } else if is_companion {
        if kind != DeviceKind::Node || temporary.unwrap_or(false) {
            return Err(DesktopError::BadRequest(
                "A companion pairs as a non-compute observer node.".into(),
            ));
        }

        fleet
            .ready()
            .await?
            .invite_companion(Duration::from_secs(300))
            .await?
    } else {
        match (kind, temporary.unwrap_or(false)) {
            (DeviceKind::Node, true) => fleet.invite_temporary().await?,
            _ => fleet.invite(kind).await?,
        }
    };
    let code = ShortTicket::from(&ticket);
    let token = code.encode_string();
    let command = if is_companion {
        format!("beep-companion join {token}")
    } else {
        match kind {
            DeviceKind::Node => format!("beep-node mesh join {token}"),
            DeviceKind::Desktop => token.clone(),
        }
    };
    let qr_svg = if is_phone { Some(qr_svg(&code)?) } else { None };
    tickets.keep(token.clone(), ticket.expires_ms);
    Ok(TokenView {
        token,
        qr_svg,
        command,
        expires_at: ticket.expires_ms,
    })
}

/// What the join window says of a ticket that does not work.
const USED: &str = "This ticket expired or was already used. Ask for a new one.";

/// What a server's page is told when the desktop that made the ticket does not answer.
const NO_ANSWER: &str =
    "No answer from the desktop that made this ticket. Check that Beep runs there, then try again.";

/// Joins the mesh a ticket from another desktop names, under this Mac's name. A Mac that is
/// alone in its own mesh leaves it and brings its settings along.
pub async fn mesh_join(
    fleet: State<Arc<Fleet>>,
    capabilities: State<Capabilities>,
    ticket: String,
) -> Result<()> {
    let invite = ticket
        .parse::<Invitation>()
        .map_err(|e| DesktopError::BadRequest(e.to_string()))?;

    match fleet.join(invite, &fleet.name().await).await {
        Err(DesktopError::Mesh(MeshError::Refused(_))) => {
            Err(DesktopError::BadRequest(USED.into()))
        }
        // A page that runs elsewhere than the app: its server's network error says nothing.
        Err(DesktopError::Mesh(MeshError::Net(e))) if !capabilities.native_files => {
            log::warn!("not joining: {e}");
            Err(DesktopError::BadRequest(NO_ANSWER.into()))
        }
        joined => joined,
    }
}

/// `code` as a QR code for a phone to scan: in capitals, which a QR code packs smaller, at the
/// lowest error correction, so its modules stay large enough to read off a screen.
fn qr_svg(code: &ShortTicket) -> Result<String> {
    let data = code.encode_string().to_ascii_uppercase();
    let qr = QrCode::with_error_correction_level(data, EcLevel::L)
        .map_err(|e| DesktopError::BadRequest(e.to_string()))?;
    Ok(qr
        .render::<Color>()
        .quiet_zone(false)
        .dark_color(Color("#0A0E0C"))
        .light_color(Color("#F4F8F5"))
        .build())
}

/// The id of the machine that joined with `ticket`, `None` while it is
/// unused. The desktop records the authenticated key that redeemed the secret.
pub async fn ticket_machine(fleet: State<Arc<Fleet>>, ticket: String) -> Result<Option<String>> {
    joined_by(&fleet, &ticket).await
}

async fn joined_by(fleet: &Fleet, ticket: &str) -> Result<Option<String>> {
    let invite = ticket
        .parse::<Invitation>()
        .map_err(|e| DesktopError::BadRequest(e.to_string()))?;
    let joined = fleet.ready().await?.joined_with(&invite).await?;
    Ok(joined.map(|id| id.to_string()))
}

/// Where `machine_id` looks for git checkouts, `~/` for home.
pub async fn machine_search(fleet: Machines, machine_id: String) -> Result<String> {
    let machine = fleet.machine(&machine_id)?;
    let fleet_arc = fleet.inner().clone();
    fleet
        .projections()
        .search
        .read(
            machine,
            PartialEq::eq,
            || {},
            move || async move { direct::machine_search(&fleet_arc, machine).await },
        )
        .await
}

/// Has `machine_id` look for git checkouts in `search` and walk it again.
pub async fn set_machine_search(
    app: App,
    fleet: Machines,
    machine_id: String,
    search: String,
) -> Result<String> {
    let machine = fleet.machine(&machine_id)?;
    let trimmed = search.trim();
    let optimistic = if trimmed.is_empty() {
        "~/".to_owned()
    } else {
        trimmed.to_owned()
    };
    fleet.projections().search.put(machine, optimistic.clone());
    let fleet_arc = fleet.inner().clone();
    fleet
        .node_ops()
        .submit(
            Some(app.clone()),
            fleet_arc,
            machine,
            JobKind::SetSearch { search },
            FAST_JOB_WAIT,
        )
        .await?;
    Ok(fleet
        .projections()
        .search
        .peek(&machine)
        .unwrap_or(optimistic))
}
