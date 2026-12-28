//! The commands the Report a problem sheet calls: collect a draft, send it,
//! and open the GitHub issue with the user's own `gh`. Sending signs with
//! the device key.

use crate::{
    error::{DesktopError, Result},
    fleet::Fleet,
    host::State,
    machines::this_mac::Machine,
    settings::cli_login::find_tool,
};
use anyhow::Context;
#[cfg(mobile)]
use beep_mesh::ways;
use beep_mesh::{Device, DeviceKind, PeerClient};
#[cfg(mobile)]
use beep_report::{Answer, Share, local_log};
use beep_report::{
    BundleError, Draft, Manifest, Period, Sender, Target, collect, draft, find_gh, gh_signed_in,
    issue, open_issue, redact, send, server_url, zip,
};
use futures::future::join_all;
use iroh::EndpointId;
#[cfg(mobile)]
use iroh::Watcher;
#[cfg(mobile)]
use iroh_metrics::{MetricsSource, Registry};
use serde::Serialize;
#[cfg(mobile)]
use std::io;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{task::spawn_blocking, time::timeout};

/// How long a machine has to be reached before it is listed offline.
const REACH_LIMIT: Duration = Duration::from_secs(3);

/// What a report says of the app that sends it, as its host gave it to `start`.
pub(crate) struct Origin {
    pub(crate) app: &'static str,
    pub(crate) version: &'static str,
    /// The host's log folder, which a phone reads its own share from.
    #[cfg_attr(desktop, expect(dead_code))]
    pub(crate) log_dir: Option<PathBuf>,
}

/// A sent report, as the sheet reads it.
#[derive(Debug, Serialize)]
pub struct Sent {
    reference: String,
    /// Whether `gh` is here and signed in, so the sheet offers the issue.
    gh: bool,
}

/// Every machine's share of the report for `period`, redacted, with no text
/// yet: the text is added at send time.
pub async fn report_collect(
    fleet: State<Arc<Fleet>>,
    machine: State<Machine>,
    origin: State<Origin>,
    period: Period,
) -> Result<Draft> {
    let since = period.since_now();
    let me = fleet.id();
    let mut devices: Vec<Device> = fleet
        .mesh()
        .map(|mesh| mesh.code_hosts())
        .unwrap_or_default()
        .into_iter()
        .map(|status| status.device)
        .collect();
    // Until the mesh opens it lists nobody, this Mac included. A phone has no
    // node to ask: its own share is read here below.
    if cfg!(desktop) && devices.is_empty() {
        devices.push(Device {
            id: me,
            name: machine.name().to_owned(),
            kind: DeviceKind::Desktop,
            added_at_ms: 0,
        });
    }

    let fleet: &Fleet = &fleet;
    let targets = join_all(devices.into_iter().map(|device| async move {
        let client = reach(fleet, device.id, &device.name).await;
        Target {
            id: device.id,
            name: device.name,
            kind: device.kind,
            client,
        }
    }))
    .await;
    #[cfg_attr(desktop, expect(unused_mut))]
    let mut shares = collect(targets, since).await;
    #[cfg(mobile)]
    shares.insert(
        0,
        phone_share(fleet, &origin, machine.name().to_owned(), since).await,
    );
    let sender = Sender {
        id: me,
        mesh: fleet.mesh().map(|mesh| mesh.id()),
        app: origin.app,
        app_version: origin.version.to_owned(),
    };
    // Redaction runs regexes over every share's log: off the async workers.
    let draft = spawn_blocking(move || draft("", period, since, sender, shares))
        .await
        .map_err(anyhow::Error::from)?;
    Ok(draft.map_err(anyhow::Error::from)?)
}

/// The phone's own part of a report: its app log from `since` on, so a phone
/// that reaches no machine can still say why.
#[cfg(mobile)]
async fn phone_share(fleet: &Fleet, origin: &Origin, name: String, since: i64) -> Share {
    let log = match origin.log_dir.clone() {
        Some(dir) => spawn_blocking(move || local_log(&dir, since))
            .await
            .map_err(io::Error::other)
            .and_then(|read| read)
            .unwrap_or_else(|e| format!("the log could not be read: {e}")),
        None => "this phone keeps no log file".to_owned(),
    };

    Share {
        id: fleet.id(),
        name,
        kind: DeviceKind::Desktop,
        answer: Answer::Answered,
        log,
        status: phone_status(fleet).await,
        version: origin.version.to_owned(),
        os: std::env::consts::OS.to_owned(),
        os_version: String::new(),
    }
}

/// What the phone's network looks like: how it is reached itself, its relay
/// and what its last network check found, each machine with whether it is
/// linked, the address held for it and the paths iroh knows to it, then the
/// transport's counters.
#[cfg(mobile)]
async fn phone_status(fleet: &Fleet) -> String {
    let me = fleet.id();
    let endpoint = fleet.endpoint();
    let devices = fleet.mesh().map(|mesh| mesh.devices()).unwrap_or_default();
    let machines = join_all(
        devices
            .into_iter()
            .filter(|status| status.device.id != me)
            .map(|status| async move {
                let link = match (status.online, status.last_seen) {
                    (true, _) => "linked".to_owned(),
                    (false, Some(seen)) => format!(
                        "last linked {} s ago",
                        seen.elapsed().map_or(0, |ago| ago.as_secs())
                    ),
                    (false, None) => "not linked since the app opened".to_owned(),
                };
                let held = status.addr.as_ref().map_or_else(|| "none".to_owned(), ways);
                let paths = match endpoint.remote_info(status.device.id).await {
                    Some(info) => info
                        .addrs()
                        .map(|path| format!("{} ({:?})", path.addr(), path.usage()))
                        .collect::<Vec<_>>()
                        .join(", "),
                    None => "none".to_owned(),
                };

                format!(
                    "{} ({}): {link}; address held: {held}; paths: {paths}",
                    status.device.name,
                    status.device.id.fmt_short()
                )
            }),
    )
    .await;

    let mut registry = Registry::default();
    registry.register_all(endpoint.metrics());
    let counters = registry
        .encode_openmetrics_to_string()
        .unwrap_or_else(|e| format!("not read: {e}"));

    format!(
        "this phone ({}): {}\nsockets: {:?}\nhome relay: {:?}\nnetwork check: {:?}\n\n{}\n\ntransport counters:\n{counters}",
        me.fmt_short(),
        ways(&endpoint.addr()),
        endpoint.bound_sockets(),
        endpoint.home_relay_status().get(),
        endpoint.net_report().get(),
        machines.join("\n")
    )
}

/// A client for `id` within `REACH_LIMIT`, or why there is none.
async fn reach(fleet: &Fleet, id: EndpointId, name: &str) -> Result<PeerClient, String> {
    match timeout(REACH_LIMIT, fleet.client(id)).await {
        Ok(Ok(client)) => Ok(client),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(DesktopError::Offline(name.to_owned()).to_string()),
    }
}

/// Sends `draft` with `text`, signed by this Mac's key, straight to the
/// report endpoint.
pub async fn report_send(fleet: State<Arc<Fleet>>, draft: Draft, text: String) -> Result<Sent> {
    // Redacting every file again and deflating them is CPU work: off the async workers.
    let body = spawn_blocking(move || -> Result<Vec<u8>, BundleError> {
        let mut draft = draft;
        draft.manifest.text = redact(&text)?;
        zip(&draft)
    })
    .await
    .map_err(anyhow::Error::from)?
    .map_err(anyhow::Error::from)?;
    let url = server_url().map_err(anyhow::Error::from)?;
    let receipt = send(&url, body, &fleet.secret_key())
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Sent {
        reference: receipt.reference,
        gh: signed_in(gh()).await.is_some(),
    })
}

/// Opens the public issue for a sent report and returns its URL.
pub async fn report_issue(manifest: Manifest, reference: String) -> Result<String> {
    let gh = gh().ok_or_else(|| DesktopError::BadRequest("gh is not installed".into()))?;
    let issue = issue(&manifest, &reference).map_err(anyhow::Error::from)?;
    Ok(open_issue(&gh, &issue)
        .await
        .context("the report was sent, but the GitHub issue did not open")?)
}

/// The issue's title and body, as `report_issue` would open it.
pub fn report_issue_text(manifest: Manifest, reference: String) -> Result<String> {
    let issue = issue(&manifest, &reference).map_err(anyhow::Error::from)?;
    Ok(format!("{}\n\n{}", issue.title, issue.body))
}

/// `gh` on the login `PATH` or in the usual tool folders.
fn gh() -> Option<PathBuf> {
    find_tool("gh").or_else(find_gh)
}

/// `gh` when it is signed in to GitHub.
async fn signed_in(gh: Option<PathBuf>) -> Option<PathBuf> {
    let gh = gh?;
    gh_signed_in(&gh).await.then_some(gh)
}
