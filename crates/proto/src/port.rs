//! Fixed UDP ports for iroh endpoints, so a firewall can let them through,
//! and the settings every device's endpoint has.

use futures::{StreamExt, future::BoxFuture, stream::BoxStream};
use iroh::{
    Endpoint, SecretKey,
    endpoint::{
        BindError, BindOpts, Builder, DefaultNetworkMonitor, NetReportConfig, NetworkChange,
        NetworkMonitor, NetworkMonitorError, NetworkState, PortmapperConfig, QuicTransportConfig,
        QuicTransportConfigBuilder, presets,
    },
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// The UDP port every beep-node binds unless `node.toml` names another.
pub const NODE_PORT: u16 = 47120;
/// The TCP port the server takes reports on unless its config names another.
pub const SERVER_HTTP_PORT: u16 = 47122;

/// Binds an endpoint as `identity` that serves nothing yet: the caller
/// serves its protocols through a `Router`. HTTPS probes stay on, since
/// without them a network that blocks QUIC never finds a home relay, and DNS
/// is encrypted, since some networks rewrite the relays' names.
pub async fn bind_endpoint(
    identity: SecretKey,
    transport: QuicTransportConfig,
) -> anyhow::Result<Endpoint> {
    let mut net_report = NetReportConfig::default();
    net_report.captive_portal_check = false;
    Ok(Endpoint::builder(presets::N0)
        .secret_key(identity)
        .dns_resolver(crate::dns::resolver())
        // UPnP and PCP never work on cellular, and each probe wakes the radio.
        .portmapper_config(PortmapperConfig::Disabled)
        .net_report_config(net_report)
        .transport_config(transport)
        .network_monitor(PhysicalNetwork::watch().await?)
        .bind()
        .await?)
}

/// What iroh sees of this machine's network: everything but the addresses a VPN
/// gave it. Offered to a peer, such an address is a second way to the same
/// machine, and iroh opens and closes the two in turn.
#[derive(Clone, Debug)]
pub struct PhysicalNetwork(DefaultNetworkMonitor);

impl PhysicalNetwork {
    pub async fn watch() -> Result<Self, NetworkMonitorError> {
        DefaultNetworkMonitor::new().await.map(Self)
    }
}

impl NetworkMonitor for PhysicalNetwork {
    fn state(&self) -> NetworkState {
        without_vpn(self.0.state())
    }

    fn changes(&self) -> BoxStream<'static, NetworkChange> {
        self.0
            .changes()
            .map(|mut change| {
                change.state = without_vpn(change.state);
                change
            })
            .boxed()
    }

    fn network_change(&self) -> BoxFuture<'static, ()> {
        self.0.network_change()
    }
}

/// How the names of the interfaces that Tailscale makes start, in lower case: on Linux, on
/// macOS and iOS, on Android, and on Windows, where it is always this one.
const TAILSCALE_INTERFACES: [&str; 4] = [
    "tailscale",
    "utun",
    "tun",
    "{37217669-42da-4657-a55b-0d995d328250}",
];

/// Drops the addresses Tailscale and Rayfish give out. Carriers and clouds use
/// Tailscale's IPv4 range too, so one from it goes only when a tunnel has it.
fn without_vpn(mut state: NetworkState) -> NetworkState {
    state.addrs.retain(|addr| match addr.ip {
        // Tailscale: `100.64.0.0/10`.
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            let tunnel = addr.interface.as_ref().is_some_and(|name| {
                let name = name.to_ascii_lowercase();
                TAILSCALE_INTERFACES
                    .iter()
                    .any(|start| name.starts_with(start))
            });

            !(first == 100 && second & 0xc0 == 64 && tunnel)
        }
        // Tailscale: `fd7a:115c:a1e0::/48`. Rayfish: `200::/7`.
        IpAddr::V6(ip) => {
            let segments = ip.segments();
            segments[..3] != [0xfd7a, 0x115c, 0xa1e0] && segments[0] & 0xfe00 != 0x0200
        }
    });

    state
}

/// The transport of everything that stays connected. It sends each datagram on
/// its own: on a network card without checksum offload, batches fail. The socket
/// notices at the first one, but iroh gives each connection the batch size as it
/// was when the connection was made, so every older one goes on sending batches
/// that are dropped without a word. Anything larger than a datagram then waits
/// for retries, for seconds or minutes on a connection that looks healthy.
pub fn transport() -> QuicTransportConfigBuilder {
    QuicTransportConfig::builder().enable_segmentation_offload(false)
}

/// Binds the endpoint `builder` makes on UDP `port`, IPv4 and, where the
/// machine has it, IPv6. A port that is taken gets a warning and a random
/// one instead; 0 is random from the start.
pub async fn bind_on(builder: impl Fn() -> Builder, port: u16) -> Result<Endpoint, BindError> {
    if port != 0 {
        let fixed = builder()
            .clear_ip_transports()
            .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))
            .and_then(|fixed| {
                fixed.bind_addr_with_opts(
                    SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)),
                    BindOpts::default().set_is_required(false),
                )
            });
        match fixed {
            Ok(fixed) => match fixed.bind().await {
                Ok(endpoint) => return Ok(endpoint),
                Err(e) => log::warn!("UDP port {port} is not free, binding a random one: {e}"),
            },
            Err(e) => log::warn!("cannot bind UDP port {port}, binding a random one: {e}"),
        }
    }

    builder().bind().await
}
