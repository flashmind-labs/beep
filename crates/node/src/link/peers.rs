//! The node in its mesh: `beep-peer/2` and `beep-join/2` on the node's
//! endpoint, and what a peer gets from the node. A desktop gets what the
//! server gets, every session. Another node gets `status/1` and `tools/1`
//! only. A node never mints a ticket or adds a device; it only joins one.
//!
//! The protocols are served from the start and answer once the node is in a
//! mesh, so `join` takes effect without a restart.

use crate::{
    agents::SessionsAlpn,
    files::transfer::Transfers,
    link::Protocol,
    machine::{env, stats},
    run::local_socket::{Listener, Stream},
    status::{MESH_SOCKET, STATUS_LINE},
    team::link::TeamLink,
    tools::{Node, team_link::TeamAlpn},
    watchdog::{self, Step},
};
use anyhow::{Context, Result, bail};
use beep_mesh::{DeviceKind, Invitation, Mesh, PeerStream};
use beep_proto::node::{EnvReport, LinkRx, LinkTx, status::Report};
use beep_proto::watched;
#[cfg(feature = "cli")]
use beep_report::Share;
use beep_report::collect;
use iroh::{
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler},
};
use serde::de::IgnoredAny;
use std::{
    collections::BTreeSet,
    fmt::Write,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, split},
    sync::{mpsc, watch},
    task::JoinSet,
    time::timeout,
};
use tokio_util::task::AbortOnDropHandle;

mod offers;
mod own;

pub(crate) use crate::status::Own;
pub use offers::{Bound, Offers};
pub(crate) use offers::{Who, read_open, withheld};

/// `join <ticket>`; the node answers `joined`, or `failed <why>`.
const JOIN: &str = "join ";
/// The node answers one line per device, then `end`.
const DEVICES: &str = "devices";
/// `leave`; the node answers `left`, or `failed <why>`.
const LEAVE: &str = "leave";
/// `report <since>`, Unix seconds; the node answers every device's
/// `Share` of a problem report, a `Vec<Share>` in compact msgpack, then
/// closes. A node from before it closes without answering.
const REPORT: &str = "report ";
/// `agents <json order>`: an order for this machine's coding agents
/// (`agents::control`); the node answers one JSON line.
const AGENTS: &str = "agents ";

/// How long a channel may wait for its opening frame.
pub(super) const CHANNEL_OPEN_WAIT: Duration = Duration::from_secs(10);

/// A mesh the node took, with the streams its peers open on it. `install`
/// takes them as it sets the mesh, so none is refused in between.
pub(super) struct Installed {
    pub(super) mesh: Mesh,
    pub(super) incoming: mpsc::Receiver<PeerStream>,
}

pub(super) struct Inner {
    /// The node's key, name and folder.
    pub(super) own: Own,
    /// `beep-team/1`, served whether or not the node is in a mesh.
    pub(super) team: TeamLink,
    pub(super) offers: Mutex<Offers>,
    /// Protocols a host will offer once its services are up.
    pub(super) later: watch::Sender<BTreeSet<String>>,
    /// Applies the mesh's state to the node while it is a member: started
    /// by `from_mesh::run` when the mesh or the transfers are set, and ended
    /// by `leave`.
    pub(super) follower: Mutex<Option<AbortOnDropHandle<()>>>,
    /// Watches the mesh and the transfers to start the follower.
    pub(super) _following: OnceLock<AbortOnDropHandle<()>>,
    /// Hands each installed mesh and its incoming streams to
    /// `streams::serve_meshes`.
    pub(super) installed: mpsc::UnboundedSender<Installed>,
    /// The stream server, which ends with the node.
    pub(super) _serving: OnceLock<AbortOnDropHandle<()>>,
}

impl Inner {
    pub(super) fn offers(&self) -> MutexGuard<'_, Offers> {
        crate::lock(&self.offers)
    }

    fn follower(&self) -> MutexGuard<'_, Option<AbortOnDropHandle<()>>> {
        crate::lock(&self.follower)
    }

    pub(super) fn active(&self) -> Option<Mesh> {
        self.offers().mesh.get()
    }

    /// What the tools and diagnostics read of this node.
    pub(super) fn node(&self) -> Node {
        self.offers().node(&self.own, &self.team)
    }
}

/// The node's membership, shared by the router, the control socket and the
/// shutdown. A host that is a node itself, such as the Mac app, makes one
/// with its own mesh through `install`.
#[derive(Clone)]
pub struct Peers {
    pub(super) inner: Arc<Inner>,
}

impl std::fmt::Debug for Peers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Peers")
    }
}

impl Peers {
    /// Adds a protocol to what peers can open, for a host that starts it
    /// after the node is up.
    pub fn offer(&self, protocol: Arc<dyn Protocol>) {
        self.inner.offers().extra.push(protocol);
    }

    /// Names protocols a later `offer` will add, so a session that opens one
    /// waits for it instead of being refused. `settle` ends the wait.
    pub fn expect(&self, protocols: &[&str]) {
        self.inner.later.send_modify(|later| {
            later.extend(protocols.iter().map(|name| (*name).to_owned()));
        });
    }

    /// Nothing more is coming: waiting sessions go on, to be served or refused.
    pub fn settle(&self) {
        self.inner.later.send_modify(BTreeSet::clear);
    }

    /// Lets go of the mesh, so it can stop: the mesh is cleared first, so the
    /// follower starts nothing on it; the follower is then aborted and
    /// awaited, which drops what it held. The streams being served end once
    /// the stream server sees the mesh cleared, so they still hold the mesh
    /// for a moment after this returns, until their shutdown finishes; a
    /// close that waits for the mesh waits for them. Peers are refused until
    /// `install`.
    pub async fn leave(&self) {
        let offers = self.inner.offers().clone();
        // Cleared first: the follower starts nothing on a mesh that is gone.
        offers.mesh.clear();
        let follower = self.inner.follower().take();

        if let Some(follower) = follower {
            follower.abort();
            // Returns once the task, and the mesh it held, is gone.
            follower.await.ok();
        }

        if let Some(transfers) = offers.transfers.get() {
            transfers.syncs().forget_recoveries();
        }

        // The gateway stopped with the follower: no team is served from here.
        self.inner.team.reset();
    }

    /// The `beep-peer/2` handler.
    pub fn peer_handler(&self) -> PeerAlpn {
        PeerAlpn(self.clone())
    }

    pub(super) fn channel_offers(&self) -> Offers {
        self.inner.offers().clone()
    }

    pub(super) fn channel_access(
        &self,
        connection: &iroh::endpoint::Connection,
    ) -> Option<(iroh::EndpointId, watch::Receiver<u64>)> {
        let peer = connection.remote_id();
        let active = self.active()?;
        active.track_protocol_connection(connection).ok()?;
        self.channel_allowed(peer, active.id())
            .then(|| (active.id(), active.updates()))
    }

    pub(super) fn channel_allowed(&self, peer: iroh::EndpointId, mesh: iroh::EndpointId) -> bool {
        self.channel_who(peer, mesh).is_some()
    }

    pub(super) fn controller_allowed(
        &self,
        peer: iroh::EndpointId,
        mesh: iroh::EndpointId,
    ) -> bool {
        matches!(self.channel_who(peer, mesh), Some(Who::Everything(_)))
            && self.inner.offers().lends_to_peers()
    }

    pub(super) fn channel_who(
        &self,
        peer: iroh::EndpointId,
        mesh: iroh::EndpointId,
    ) -> Option<Who> {
        let active = self.active()?;
        if active.id() != mesh || !active.is_member(active.me()) {
            return None;
        }

        let devices = active.devices();
        let kind = devices
            .iter()
            .find(|status| status.device.id == peer)?
            .device
            .kind;
        let desktop_here = devices.iter().any(|status| {
            status.device.id == active.me() && status.device.kind == DeviceKind::Desktop
        });

        Some(Who::of(kind, peer, desktop_here))
    }

    /// The `beep-team/1` handler.
    pub fn team_handler(&self) -> TeamAlpn {
        TeamAlpn::new(self.inner.node())
    }

    /// The `beep-join/2` handler.
    pub fn join_handler(&self) -> JoinAlpn {
        JoinAlpn(self.clone())
    }

    /// The `beep-sessions/1` handler: the other machine of a move reads
    /// this node's sessions through it.
    pub fn sessions_handler(&self) -> SessionsAlpn {
        let offers = self.inner.offers();
        SessionsAlpn::new(offers.agents.moves.clone(), offers.mesh.clone())
    }

    /// Takes the mesh the node's folder holds, if it holds one.
    pub(crate) async fn open(&self) -> Result<bool> {
        let dir = self.inner.own.dir.clone();
        let opened = Mesh::open(&dir, self.inner.own.endpoint.clone())
            .await
            .context("could not open the mesh")?;
        Ok(match opened {
            Some(mesh) => {
                self.install(mesh);
                true
            }
            None => false,
        })
    }

    /// Joins the mesh a desktop's ticket names. The ticket is read once and
    /// never logged or put in an error. A node whose mesh removed it has no
    /// mesh to keep and takes the new one in its place, also after a refused
    /// try already closed the old one.
    pub(crate) async fn join(&self, ticket: &str) -> Result<()> {
        let invite: Invitation = ticket.parse()?;
        let old = self.active();

        if old.as_ref().is_some_and(|mesh| mesh.is_member(mesh.me())) {
            bail!("this node already belongs to a mesh");
        }

        if let Some(old) = old {
            self.leave().await;
            close_within(old).await?;
        }

        let mesh = Mesh::join_replacing_lone(
            &self.inner.own.dir,
            self.inner.own.endpoint.clone(),
            invite,
            &self.inner.own.name,
        )
        .await
        .context("could not join")?;
        self.install(mesh);
        Ok(())
    }

    /// Leaves the mesh for good and deletes what it kept: the node is in none
    /// after this, and can join another.
    pub(crate) async fn forget(&self) -> Result<()> {
        let old = self.active();
        self.leave().await;

        if let Some(old) = old {
            close_within(old).await?;
        }

        Mesh::forget(&self.inner.own.dir)
            .await
            .context("could not delete the mesh")
    }

    /// Whether this device is in a mesh it was not removed from.
    pub fn is_member(&self) -> bool {
        self.active().is_some_and(|mesh| mesh.is_member(mesh.me()))
    }

    fn active(&self) -> Option<Mesh> {
        self.inner.active()
    }

    /// Who works in which folder on this machine, for a service started
    /// beside the router.
    pub fn occupancy(&self) -> crate::occupancy::Occupancy {
        self.inner.offers().occupancy.clone()
    }

    /// The node's membership, for a service started beside the router.
    pub fn membership(&self) -> crate::membership::Membership {
        self.inner.offers().mesh.clone()
    }

    /// Takes `mesh` as the node's membership; its peers' streams are served
    /// from here on, by `streams::serve_meshes`.
    pub fn install(&self, mesh: Mesh) {
        // Taken here, so a stream a peer opens at once is not refused.
        let incoming = mesh.incoming();
        // The streams are served only while the mesh is the node's.
        self.inner.offers().mesh.set(mesh.clone());
        self.inner.installed.send(Installed { mesh, incoming }).ok();
    }

    /// The node's transfer and sync services started: the mesh drives them.
    pub fn serve_transfers(&self, transfers: Transfers) {
        self.inner.offers().transfers.set(transfers);
    }
}

/// Serves `beep-peer/2`.
#[derive(Clone, Debug)]
pub struct PeerAlpn(Peers);

impl ProtocolHandler for PeerAlpn {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        // Only the protocol is kept for the connection's life: a leave waits
        // for every holder of the mesh.
        let peer = self.0.inner.active().map(|mesh| mesh.protocols().0);

        match peer {
            Some(peer) => peer.accept(connection).await,
            None => {
                connection.close(1u32.into(), b"not in a mesh");
                Ok(())
            }
        }
    }
}

/// Serves `beep-join/2`; a node refuses it, since only a desktop mints
/// tickets.
#[derive(Clone, Debug)]
pub struct JoinAlpn(Peers);

impl ProtocolHandler for JoinAlpn {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let join = self.0.inner.active().map(|mesh| mesh.protocols().1);

        match join {
            Some(join) => join.accept(connection).await,
            None => {
                connection.close(1u32.into(), b"not in a mesh");
                Ok(())
            }
        }
    }
}

/// Serves `status/1`: the offers, then the machine's reports until the peer
/// closes the stream.
pub(crate) async fn status(tx: LinkTx, rx: LinkRx, offers: Offers) -> Result<()> {
    status_with(tx, rx, offers, env::machine()).await
}

/// `status` with the machine's probes given. Every stream follows the one
/// shared probe: it sends the latest report at once and each new one, so a
/// stream never starts a probe of its own.
async fn status_with(
    mut tx: LinkTx,
    mut rx: LinkRx,
    offers: Offers,
    probes: &Arc<env::Probes>,
) -> Result<()> {
    // An agent whose adapter the node installed later is offered then.
    let mut kinds = offers.agents.catalog.kinds_changed();
    kinds.mark_unchanged();
    let mut adapters = offers.agents.catalog.adapters_changed();
    adapters.mark_unchanged();
    tx.send(&Report::Offers(offers.names())).await?;
    let mut probed = probes.follow();
    probed.mark_changed();
    // The sample is taken once for every stream; each sends a part when it
    // differs from what it sent.
    let traffic = offers.traffic.clone();
    let mut sampled = offers.sampler.follow(
        Box::new(|| Box::pin(stats::sample(dirs::home_dir().into_iter().collect()))),
        Box::new(move || traffic.report()),
    );
    let mut reported = None;
    let mut stats_sent = None;
    let mut traffic_sent = None;

    loop {
        tokio::select! {
            // The peer finished its side: it has no more to say, or left.
            gone = rx.recv::<IgnoredAny>() => {
                gone?;
                return Ok(());
            }
            Ok(()) = kinds.changed() => {
                tx.send(&Report::Offers(offers.names())).await?;
            }
            Ok(()) = probed.changed() => {
                let now = watched::read_and_update(&mut probed, |probed| {
                    probed.as_ref().map(|probed| probed.report.clone())
                });

                if let Some(now) = now {
                    let now = EnvReport { adapters: offers.agents.catalog.adapter_installs(), ..now };
                    send_env(&mut tx, &mut reported, now).await?;
                }
            }
            // An adapter install started or ended: said with the last probe.
            Ok(()) = adapters.changed() => {
                if let Some(before) = reported.clone() {
                    let now = EnvReport { adapters: offers.agents.catalog.adapter_installs(), ..before };
                    send_env(&mut tx, &mut reported, now).await?;
                }
            }
            Ok(()) = sampled.changed() => {
                let sample = watched::read_and_update(&mut sampled, Clone::clone);

                if let Some(stats) = sample.stats
                    && stats_sent.as_ref() != Some(&stats)
                {
                    tx.send(&Report::Stats(stats.clone())).await?;
                    stats_sent = Some(stats);
                }

                if let Some(traffic) = sample.traffic
                    && traffic_sent.as_ref() != Some(&traffic)
                {
                    tx.send(&Report::Traffic(traffic.clone())).await?;
                    traffic_sent = Some(traffic);
                }
            }
        }
    }
}

/// Sends `now` when it differs from what was `reported`.
async fn send_env(tx: &mut LinkTx, reported: &mut Option<EnvReport>, now: EnvReport) -> Result<()> {
    if reported.as_ref() != Some(&now) {
        tx.send(&Report::Env(now.clone())).await?;
        *reported = Some(now);
    }

    Ok(())
}

/// How long a close waits for the tasks that still hold the mesh to let go.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// Closes `mesh` once the tasks that were just stopped let go of their
/// handles, waiting at most `CLOSE_WAIT` for them.
async fn close_within(mesh: Mesh) -> Result<()> {
    let _ = timeout(CLOSE_WAIT, mesh.released()).await;

    mesh.close()
        .await
        .map_err(|in_use| anyhow::anyhow!("{in_use}"))
}

/// Takes the mesh commands on the node's socket until the node stops.
pub(crate) async fn listen(dir: &Path, peers: Peers) -> Result<()> {
    let mut listener = Listener::bind(&dir.join(MESH_SOCKET))?;
    let mut commands = JoinSet::new();
    log::info!("taking mesh commands on the control socket");

    loop {
        let stream = listener.accept().await.context("taking a mesh command")?;

        if commands.len() >= MAX_COMMANDS {
            log::warn!("refused a mesh command: {MAX_COMMANDS} already open");
            continue;
        }

        let peers = peers.clone();
        commands.spawn(async move {
            let _running = watchdog::enter(Step::MeshCommand);

            match timeout(COMMAND_LIMIT, answer(stream, &peers)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => log::debug!("a mesh command failed: {e:#}"),
                Err(_) => log::debug!("a mesh command took too long"),
            }
        });
        // Finished commands are collected as they come.
        while commands.try_join_next().is_some() {}
    }
}

/// Takes `beep-node agents` orders on the socket of a node that serves no
/// mesh commands of its own, such as the one inside the desktop app, so a
/// local program drives its agents the same way it drives a `beep-node`'s.
pub async fn listen_agents(dir: &Path, agents: Arc<crate::agents::Agents>) -> Result<()> {
    let mut listener = Listener::bind(&dir.join(MESH_SOCKET))?;
    let mut orders = JoinSet::new();
    log::info!("taking agent orders on the control socket");

    loop {
        let stream = listener.accept().await.context("taking an agent order")?;

        if orders.len() >= MAX_COMMANDS {
            log::warn!("refused an agent order: {MAX_COMMANDS} already open");
            continue;
        }

        let agents = agents.clone();
        orders.spawn(async move {
            match timeout(COMMAND_LIMIT, answer_agents(stream, &agents)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => log::debug!("an agent order failed: {e:#}"),
                Err(_) => log::debug!("an agent order took too long"),
            }
        });
        while orders.try_join_next().is_some() {}
    }
}

async fn answer_agents(stream: Stream, agents: &crate::agents::Agents) -> Result<()> {
    let (read, mut write) = split(stream);
    let request = BufReader::new(read.take(MAX_REQUEST))
        .lines()
        .next_line()
        .await?
        .unwrap_or_default();
    let Some(order) = request.strip_prefix(AGENTS) else {
        return Ok(());
    };
    let answer = match serde_json::from_str(order) {
        Ok(order) => agents.control(order).await,
        Err(e) => serde_json::json!({ "error": format!("not an order: {e}") }),
    };
    write.write_all(format!("{answer}\n").as_bytes()).await?;

    Ok(())
}

/// The most mesh commands open at once.
const MAX_COMMANDS: usize = 8;
/// How long a command may take; a join dials a desktop, which has its own
/// shorter limits.
const COMMAND_LIMIT: Duration = Duration::from_secs(60);

async fn answer(stream: Stream, peers: &Peers) -> Result<()> {
    let (read, mut write) = split(stream);
    let request = BufReader::new(read.take(MAX_REQUEST))
        .lines()
        .next_line()
        .await?
        .unwrap_or_default();
    let reply = if let Some(ticket) = request.strip_prefix(JOIN) {
        match peers.join(ticket).await {
            Ok(()) => {
                log::info!("joined a mesh");
                "joined\n".to_owned()
            }
            Err(e) => format!("failed {e:#}\n"),
        }
    } else if request == LEAVE {
        match peers.forget().await {
            Ok(()) => {
                log::info!("left the mesh");
                "left\n".to_owned()
            }
            Err(e) => format!("failed {e:#}\n"),
        }
    } else if request == DEVICES {
        let mut out = String::new();

        for status in peers.inner.own.devices(&peers.inner.node()) {
            let device = status.device;
            let online = if status.online { "online" } else { "offline" };
            writeln!(
                out,
                "{} {online} {} {}",
                device.kind, device.id, device.name
            )?;
        }

        out.push_str("end\n");
        out
    } else if request == STATUS_LINE {
        let node = peers.inner.node();
        let status = peers.inner.own.local_status(&node).await?;
        write.write_all(&rmp_serde::to_vec(&status)?).await?;
        write.shutdown().await?;
        return Ok(());
    } else if let Some(order) = request.strip_prefix(AGENTS) {
        let answer = match serde_json::from_str(order) {
            Ok(order) => peers.inner.node().agents.control(order).await,
            Err(e) => serde_json::json!({ "error": format!("not an order: {e}") }),
        };
        format!("{answer}\n")
    } else if let Some(since) = request.strip_prefix(REPORT) {
        let since: i64 = since.trim().parse().context("reading the report's start")?;
        let node = peers.inner.node();
        let shares = collect(peers.inner.own.report_targets(&node), since).await;
        write.write_all(&rmp_serde::to_vec(&shares)?).await?;
        write.shutdown().await?;
        return Ok(());
    } else {
        return Ok(());
    };
    write.write_all(reply.as_bytes()).await?;
    Ok(())
}

/// The longest request the node reads; a ticket is far shorter.
const MAX_REQUEST: u64 = 16 * 1024;

/// Joins the mesh `ticket` names through the node running from `dir`. The
/// ticket goes over the node's own socket, which only its user can open.
#[cfg(feature = "cli")]
pub async fn join(dir: &Path, ticket: &str) -> Result<()> {
    expect_reply(
        ask(dir, &format!("{JOIN}{}", ticket.trim())).await?,
        "joined",
    )
}

/// `Ok` when the node's first line is `done`, else its failure.
#[cfg(feature = "cli")]
fn expect_reply(lines: Vec<String>, done: &str) -> Result<()> {
    match lines.first().map(String::as_str) {
        Some(line) if line == done => Ok(()),
        Some(failed) => bail!("{}", failed.strip_prefix("failed ").unwrap_or(failed)),
        None => bail!("the node closed without answering"),
    }
}

/// Has the node running from `dir` leave its mesh and delete what it kept.
#[cfg(feature = "cli")]
pub async fn leave(dir: &Path) -> Result<()> {
    expect_reply(ask(dir, LEAVE).await?, "left")
}

/// Whether a node is running from `dir` and takes mesh commands.
#[cfg(feature = "cli")]
pub fn is_running(dir: &Path) -> bool {
    crate::run::local_socket::is_listening(&dir.join(MESH_SOCKET))
}

/// How long `join_when_up` waits for a node that was just started.
#[cfg(feature = "cli")]
pub const START_LIMIT: Duration = Duration::from_secs(15);

/// Joins like `join`, but first waits up to `limit` for the node's socket,
/// which a node started a moment ago has not opened yet. The ticket is sent
/// only once the node accepts a connection, so a node that never comes up
/// does not spend it.
#[cfg(feature = "cli")]
pub async fn join_when_up(dir: &Path, ticket: &str, limit: Duration) -> Result<()> {
    wait_for_node(dir, limit, || {}).await?;
    join(dir, ticket).await
}

/// Retries a connection to the node's socket until `limit` runs out;
/// `retrying` runs after each failed attempt.
#[cfg(feature = "cli")]
async fn wait_for_node(dir: &Path, limit: Duration, mut retrying: impl FnMut()) -> Result<()> {
    use crate::run::local_socket;
    /// The pause between attempts.
    const RETRY: Duration = Duration::from_millis(100);
    let socket = dir.join(MESH_SOCKET);
    let attempts = async {
        loop {
            if local_socket::connect(&socket).await.is_ok() {
                return;
            }

            retrying();
            tokio::time::sleep(RETRY).await;
        }
    };
    timeout(limit, attempts).await.map_err(|_| {
        anyhow::anyhow!(
            "the node did not start listening within {}s; run `beep-node run` in another \
             terminal, then join again",
            limit.as_secs()
        )
    })
}

/// The devices of the mesh the node running from `dir` belongs to, one
/// printable line each.
#[cfg(feature = "cli")]
pub async fn devices(dir: &Path) -> Result<Vec<String>> {
    let mut lines = ask(dir, DEVICES).await?;
    lines.retain(|line| line != "end");
    Ok(lines)
}

/// Why the running node gave no report; the text is the share's status.
#[cfg(feature = "cli")]
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error("the running node did not answer in {0} seconds")]
    Silent(u64),
    #[error("the running node is older and cannot collect")]
    Older,
}

/// How long the running node has to collect a report.
#[cfg(feature = "cli")]
const REPORT_LIMIT: Duration = Duration::from_secs(30);

/// Every device's share of a problem report from Unix second `since`, as
/// the node running from `dir` collects it; `None` when no node runs there.
#[cfg(feature = "cli")]
pub async fn collect_report(dir: &Path, since: i64) -> Result<Option<Vec<Share>>> {
    collect_report_within(dir, since, REPORT_LIMIT).await
}

/// `collect_report` with the node given `limit` to answer.
#[cfg(feature = "cli")]
pub async fn collect_report_within(
    dir: &Path,
    since: i64,
    limit: Duration,
) -> Result<Option<Vec<Share>>> {
    use crate::run::local_socket;
    /// The most bytes read: every device's share at its cap, and more.
    const MAX_SHARES: u64 = 64 * 1024 * 1024;
    let Ok(stream) = local_socket::connect(&dir.join(MESH_SOCKET)).await else {
        return Ok(None);
    };
    let (read, mut write) = split(stream);
    let mut bytes = Vec::new();
    timeout(limit, async {
        write
            .write_all(format!("{REPORT}{since}\n").as_bytes())
            .await?;
        read.take(MAX_SHARES).read_to_end(&mut bytes).await
    })
    .await
    .map_err(|_| ReportError::Silent(limit.as_secs()))??;

    if bytes.is_empty() {
        return Err(ReportError::Older.into());
    }

    let shares = beep_proto::lenient::from_slice(&bytes).context("reading the node's report")?;
    Ok(Some(shares))
}

/// Hands a JSON `order` for the coding agents to the node running from
/// `dir` and returns its JSON answer (`agents::control`).
#[cfg(feature = "cli")]
pub async fn agents(dir: &Path, order: &serde_json::Value) -> Result<String> {
    let mut lines = ask(dir, &format!("{AGENTS}{order}")).await?;
    if lines.is_empty() {
        bail!("the node closed without answering; it may be older than this command");
    }
    Ok(lines.remove(0))
}

#[cfg(feature = "cli")]
async fn ask(dir: &Path, request: &str) -> Result<Vec<String>> {
    use crate::run::local_socket;
    /// How long a command waits for the running node.
    const ASK_LIMIT: Duration = Duration::from_secs(60);
    let stream = local_socket::connect(&dir.join(MESH_SOCKET))
        .await
        .context("no node is running from this folder; start it with `beep-node run`")?;
    let (read, mut write) = split(stream);
    write.write_all(format!("{request}\n").as_bytes()).await?;
    let mut lines = BufReader::new(read).lines();
    let mut answer = Vec::new();
    timeout(ASK_LIMIT, async {
        while let Some(line) = lines.next_line().await? {
            let end = line == "end";
            answer.push(line);

            if end {
                break;
            }
        }

        anyhow::Ok(())
    })
    .await
    .context("the node took too long to answer")??;
    Ok(answer)
}

#[cfg(all(test, feature = "cli"))]
#[path = "../tests/link_peers.rs"]
mod tests;
