//! Streams to another node of the mesh: a call's stream opened with the
//! session handshake, and one topic of `peer-subscriptions/1` followed over it.
//! It names no other module of the node, so the agents, the team and the
//! elections can all use it.

use anyhow::{Context, Result, bail};
use beep_mesh::{DeviceKind, Mesh};
use beep_proto::{
    node::{
        LinkRx, LinkTx, Open, Opened,
        events::{HeldSessions, Topic, Value},
        link,
        subscriptions::{self, Open as SubscriptionsOpen, Reply, Request},
        tools,
    },
    watched,
};
use iroh::EndpointId;
use std::time::Duration;
use tokio::time::timeout;

/// How many times opening a call's stream is tried.
const HANDSHAKES: u32 = 3;
/// How long all attempts to connect and open a call's stream have together.
const OPEN_LIMIT: Duration = Duration::from_secs(15);
/// A silent stream is lost after this long without a message; the peer
/// sends one every `HEARTBEAT`.
const IDLE: Duration = Duration::from_secs(35);

/// How long a follow waits before it follows a machine that dropped again.
pub(crate) const REDIAL: Duration = Duration::from_secs(5);

/// The machine turned a stream away, which trying again does not change.
#[derive(Debug, thiserror::Error)]
#[error("the machine refused the call: {0}")]
pub(crate) struct Refused(pub(crate) String);

/// How long one call waits by default when the request gives no longer timeout.
const CALL_LIMIT: Duration = Duration::from_secs(35 * 60);

/// Opens `protocol` on `peer`. A link replaced while it opens (two machines
/// dialing each other keep one) is tried again; nothing has run yet.
pub(crate) async fn handshake(
    mesh: &Mesh,
    peer: EndpointId,
    protocol: &str,
) -> Result<(LinkTx, LinkRx)> {
    let opening = async {
        let mut tries = HANDSHAKES;

        loop {
            match try_handshake(mesh, peer, protocol).await {
                Err(e) if tries > 1 => {
                    log::debug!("opening {protocol} on {peer} failed, trying again: {e:#}");
                    tries -= 1;
                }
                Err(e) => return Err(e),
                Ok(Ok(streams)) => return Ok(streams),
                Ok(Err(reason)) => return Err(Refused(reason).into()),
            }
        }
    };

    timeout(OPEN_LIMIT, opening).await.context(
        "the machine did not connect and accept the call within 15 seconds; the request was not sent",
    )?
}

/// The streams, or why the machine turned the call away, which trying
/// again does not change.
async fn try_handshake(
    mesh: &Mesh,
    peer: EndpointId,
    protocol: &str,
) -> Result<Result<(LinkTx, LinkRx), String>> {
    let (send, recv) = open(mesh, peer).await?;
    let (mut tx, mut rx) = link(send, recv);
    tx.send(&Open {
        protocol: protocol.to_owned(),
        compress: protocol != beep_proto::node::device_video::PROTOCOL,
    })
    .await?;
    let opened: Opened = rx.recv().await?.context("the machine closed the call")?;

    Ok(match opened {
        Opened::Refused { reason } => Err(reason),
        Opened::ReadyCompressed {} => {
            rx.enable_zstd();
            Ok((tx, rx))
        }
        _ => Ok((tx, rx)),
    })
}

/// A stream to `peer`, waiting for a link within the handshake's deadline.
async fn open(
    mesh: &Mesh,
    peer: EndpointId,
) -> Result<(iroh::endpoint::SendStream, iroh::endpoint::RecvStream)> {
    let mut updates = mesh.updates();

    loop {
        watched::read_and_update(&mut updates, |_| ());

        match mesh.open_bi(peer).await {
            Ok(streams) => return Ok(streams),
            Err(e) => {
                if updates.changed().await.is_err() {
                    return Err(e).context("the mesh closed while waiting for the machine");
                }
            }
        }
    }
}

/// One topic of one peer being followed.
pub(crate) struct PeerWatch {
    /// Kept so the peer does not see the stream closed.
    _tx: LinkTx,
    rx: LinkRx,
    held: HeldSessions,
}

impl PeerWatch {
    /// Watches `topic` on `peer`. An error that is `Refused` when the peer will
    /// not serve it to a node, as one from before this.
    pub(crate) async fn open(mesh: &Mesh, peer: EndpointId, topic: Topic) -> Result<Self> {
        let (mut tx, mut rx) = handshake(mesh, peer, subscriptions::PROTOCOL).await?;
        let wants_compress = !rx.is_zstd();
        tx.send(&SubscriptionsOpen {
            compress: wants_compress,
        })
        .await?;

        match timeout(IDLE, rx.recv::<Reply>()).await?? {
            Some(Reply::Ready) => {}
            Some(Reply::ReadyCompressed) => {
                tx.enable_zstd();
                rx.enable_zstd();
            }
            _ => bail!("the subscription stream did not start with Ready"),
        }

        tx.send(&Request::Watch {
            id: 1,
            topic,
            queries: Vec::new(),
            deltas: true,
            query_deltas: false,
        })
        .await?;

        Ok(Self {
            _tx: tx,
            rx,
            held: HeldSessions::default(),
        })
    }

    /// The next value of the topic, the `agents` list whole. An error once the
    /// stream drops or goes quiet.
    pub(crate) async fn next(&mut self) -> Result<Value> {
        loop {
            let reply = timeout(IDLE, self.rx.recv::<Reply>())
                .await
                .context("the machine went quiet")??
                .context("the machine closed the stream")?;

            if let Some(value) = heard(reply, &mut self.held)? {
                return Ok(value);
            }
        }
    }
}

/// The value a reply carries, if it carries one. A delta that does not follow
/// the last message means one was missed: watching again starts with the
/// whole list. An error the machine sent on a stream it opened (a failed
/// read, a full cache, too many watches) says nothing of its version, so it
/// is not `Refused` and the stream is dialed again.
pub(crate) fn heard(reply: Reply, held: &mut HeldSessions) -> Result<Option<Value>> {
    match reply {
        Reply::Snapshot(snapshot) => {
            let snapshot = held
                .hear(*snapshot)
                .context("a change of the list was missed")?;

            Ok(Some(snapshot.value))
        }
        Reply::Error { reason, .. } | Reply::SnapshotError { reason, .. } => {
            Err(anyhow::anyhow!("the machine reported an error: {reason}"))
        }
        Reply::Ready | Reply::ReadyCompressed | Reply::Watching { .. } | Reply::Pong { .. } => {
            Ok(None)
        }
    }
}

/// Sends `request` to the machine `peer` over `tools/1` and reads its reply.
pub(crate) async fn over_the_mesh(
    mesh: &Mesh,
    peer: EndpointId,
    request: &tools::Request,
) -> Result<tools::Reply, CallFailed> {
    let limit = call_limit(request);
    let (mut tx, mut rx) = handshake(mesh, peer, tools::PROTOCOL)
        .await
        .map_err(CallFailed::Unsent)?;
    let answer = async {
        tx.send(request).await?;
        timeout(limit, rx.recv())
            .await
            .context("the call ran too long")??
            .context("the machine closed the call before answering")
    };

    answer.await.map_err(CallFailed::Sent)
}

fn call_limit(request: &tools::Request) -> Duration {
    if request.tool == tools::Tool::RunOn
        && let Ok(args) = serde_json::from_str::<serde_json::Value>(&request.args)
        && let Some(secs) = args.get("timeout_secs").and_then(serde_json::Value::as_u64)
    {
        return Duration::from_secs(secs.saturating_add(5 * 60)).max(CALL_LIMIT);
    }

    // Each file a node sends for another may take a whole call of its own,
    // and one more covers offering them.
    if request.tool == tools::Tool::SendFilesFrom
        && let Ok(args) = serde_json::from_str::<serde_json::Value>(&request.args)
        && let Some(paths) = args.get("paths").and_then(serde_json::Value::as_array)
    {
        let files = u32::try_from(paths.len()).unwrap_or(u32::MAX);
        return CALL_LIMIT.saturating_mul(files.saturating_add(1));
    }

    CALL_LIMIT
}

/// Why a call `over_the_mesh` failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CallFailed {
    /// The machine was not reached, or turned the call away: nothing ran.
    #[error("{0:#}")]
    Unsent(anyhow::Error),
    /// The call broke once the request was on its way: it may have run.
    #[error("{0:#}")]
    Sent(anyhow::Error),
}

pub(crate) fn elsewhere(machine: &str) -> String {
    format!("The project tools run in the Beep desktop; this session runs on {machine}.")
}

/// A desktop of the mesh that is online.
pub(crate) struct Desktop {
    pub(crate) id: EndpointId,
    pub(crate) name: String,
}

/// The desktops of the mesh that are online, by name. A phone is a desktop that only observes,
/// so it is left out.
pub(crate) fn online_desktops(mesh: &Mesh) -> Vec<Desktop> {
    let mut desktops: Vec<Desktop> = mesh
        .devices()
        .into_iter()
        .filter(|status| {
            status.device.kind == DeviceKind::Desktop
                && status.online
                && !mesh.is_observer(status.device.id)
        })
        .map(|status| Desktop {
            id: status.device.id,
            name: status.device.name,
        })
        .collect();
    desktops.sort_by(|a, b| a.name.cmp(&b.name));

    desktops
}

/// Sends the call to the first online desktop of the mesh.
pub(crate) async fn forward(mesh: &Mesh, request: &tools::Request) -> tools::Reply {
    let me = mesh.me();
    let here = mesh
        .devices()
        .into_iter()
        .find(|status| status.device.id == me)
        .map_or_else(|| "a node".to_owned(), |status| status.device.name);
    let desktops = online_desktops(mesh);

    let Some(desktop) = desktops.first() else {
        return failed(format!(
            "{} No desktop of the mesh is online.",
            elsewhere(&here)
        ));
    };
    let replied = over_the_mesh(mesh, desktop.id, request).await;

    from_desktop(&desktop.name, replied)
}

/// Sends the call to each online desktop of the mesh in turn until one does it. A desktop that is
/// behind the mesh refuses an offer based on newer state; another may have caught up. Gives the
/// last desktop's failure when none does.
pub(crate) async fn forward_until_done(mesh: &Mesh, request: &tools::Request) -> tools::Reply {
    let mut last = None;

    for desktop in online_desktops(mesh) {
        let reply = from_desktop(
            &desktop.name,
            over_the_mesh(mesh, desktop.id, request).await,
        );

        if matches!(reply, tools::Reply::Done { failed: false, .. }) {
            return reply;
        }

        last = Some(reply);
    }

    match last {
        Some(reply) => reply,
        None => forward(mesh, request).await,
    }
}

/// Whether a desktop from before a tool answered it: it reads the tool as `Unknown` and says it
/// serves no such tool (`peer_tools::answer`, with the tool's snake_case name).
pub(crate) fn too_old(reply: &tools::Reply) -> bool {
    let unknown = format!("does not serve {}", tools::Tool::Unknown);

    matches!(reply, tools::Reply::Done { text, failed: true } if text.contains(&unknown))
}

/// The reply of the desktop `name`.
pub(crate) fn from_desktop(name: &str, replied: Result<tools::Reply, CallFailed>) -> tools::Reply {
    match replied {
        Ok(reply) if too_old(&reply) => failed(format!(
            "{name}: That desktop's Beep is too old for this tool. Update it."
        )),
        Ok(reply) => reply,
        Err(e) => failed(format!("Could not reach the desktop {name}: {e:#}")),
    }
}

fn failed(text: String) -> tools::Reply {
    tools::Reply::Done { text, failed: true }
}
