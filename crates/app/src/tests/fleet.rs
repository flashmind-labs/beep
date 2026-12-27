use super::*;
use beep_mesh::{
    DEADLINE, DeviceKind, JOIN_ALPN, JoinTicket, Key, Mesh, PEER_ALPN, transport_config,
    with_deadline,
};
use beep_node::machine::provision::Provision;
use beep_proto::node::{
    files,
    harness::HarnessConfig,
    mesh_state::StateValue,
    status::Report,
    tools::{self, Reply, Request, Tool},
};
use beep_proto::{SessionId, watched};
use iroh::{SecretKey, endpoint::presets, protocol::Router};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::task::JoinSet;

pub(super) const LIMIT: Duration = Duration::from_secs(60);

/// An endpoint on loopback with no relay and no discovery: nothing here
/// can reach a network.
pub(super) async fn bind(key: &SecretKey) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(key.clone())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("the endpoint binds")
}

pub(super) fn offers(dir: &TempDir, endpoint: &Endpoint, name: &str) -> Bound {
    beep_node::link::Offers::local(
        beep_node::agents::Parts::default(),
        Provision::new(dir.path()),
    )
    .bound(endpoint, dir.path(), name)
}

pub(super) struct Mac {
    pub(super) fleet: Arc<Fleet>,
    pub(super) endpoint: Endpoint,
    pub(super) dir: TempDir,
}

/// A Mac that has started, with its mesh open and serving.
pub(super) async fn start(name: &str) -> Mac {
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = bind(&SecretKey::generate()).await;
    let fleet = Arc::new(
        Fleet::new(
            endpoint.clone(),
            dir.path(),
            name,
            offers(&dir, &endpoint, name),
        )
        .await,
    );
    fleet.run().await;
    Mac {
        fleet,
        endpoint,
        dir,
    }
}

pub(super) async fn until(mesh: &Mesh, ok: impl Fn(&Mesh) -> bool) {
    let mut updates = mesh.updates();
    timeout(LIMIT, async {
        loop {
            watched::read_and_update(&mut updates, |_| ());

            if ok(mesh) {
                return;
            }

            updates.changed().await.expect("the mesh is alive");
        }
    })
    .await
    .expect("the condition came true in time");
}

pub(super) fn online(mesh: &Mesh, id: EndpointId) -> bool {
    mesh.devices().iter().any(|d| d.device.id == id && d.online)
}

/// A device that joins the mesh of `host` as `kind`, serving its own
/// side of the mesh so the two connect.
pub(super) async fn join(host: &Fleet, kind: DeviceKind, name: &str) -> (Mesh, Router, Endpoint) {
    join_serving(host, kind, name, None).await
}

async fn join_serving(
    host: &Fleet,
    kind: DeviceKind,
    name: &str,
    commands: Option<SessionsProtocol>,
) -> (Mesh, Router, Endpoint) {
    let ticket = host
        .mesh()
        .expect("the host is in a mesh")
        .invite(kind, Duration::from_secs(3600))
        .await
        .expect("a ticket is minted");
    let dir = TempDir::new().expect("a temp dir").keep();
    let endpoint = bind(&SecretKey::generate()).await;
    let mesh = Mesh::join(&dir, endpoint.clone(), &ticket, name)
        .await
        .expect("the device joins");
    let (peer, join) = mesh.protocols();
    let mut router = Router::builder(endpoint.clone())
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join);
    if let Some(commands) = commands {
        router = router.accept(beep_proto::node::commands::ALPN, commands);
    }
    let router = router.spawn();
    (mesh, router, endpoint)
}

#[tokio::test]
async fn the_app_starts_with_no_server_and_makes_a_mesh() {
    let mac = start("Studio").await;
    let machines = mac.fleet.machines();
    assert_eq!(machines.len(), 1, "{machines:?}");
    let this = &machines[0];
    assert_eq!(this.device.id, mac.endpoint.id());
    assert_eq!(this.device.kind, DeviceKind::Desktop);
    assert!(this.online);
    assert!(mac.dir.path().join("mesh2").join("devices.bin").exists());
    // The next launch opens the same mesh, not a new one.
    mac.fleet.stop().await;
    let again = Fleet::new(
        mac.endpoint.clone(),
        mac.dir.path(),
        "Studio",
        offers(&mac.dir, &mac.endpoint, "Studio"),
    )
    .await;
    again.run().await;
    assert_eq!(again.machines().len(), 1);
    again.stop().await;
}

#[tokio::test]
async fn a_call_to_this_mac_does_not_touch_the_network() {
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = bind(&SecretKey::generate()).await;
    let fleet = Fleet::new(
        endpoint.clone(),
        dir.path(),
        "Studio",
        offers(&dir, &endpoint, "Studio"),
    )
    .await;
    // The endpoint is closed and the mesh never opened: whatever the call
    // reaches is in this process.
    endpoint.close().await;
    let started = Instant::now();
    let client = fleet.client(fleet.id()).await.expect("this Mac is local");
    let (_tx, mut rx) = client.open("status/1").await.expect("the node opens it");
    let Some(Report::Offers(offers)) = rx.recv().await.expect("the node answers") else {
        panic!("the node's first report is its offers");
    };
    assert!(!offers.is_empty());
    assert!(started.elapsed() < DEADLINE, "{:?}", started.elapsed());
}

#[tokio::test]
async fn a_local_file_read_does_not_wait_for_the_services() {
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = bind(&SecretKey::generate()).await;
    // `run` never starts: the blob store and sync are not up.
    let fleet = Fleet::new(
        endpoint.clone(),
        dir.path(),
        "Studio",
        offers(&dir, &endpoint, "Studio"),
    )
    .await;
    let client = fleet.client(fleet.id()).await.expect("this Mac is local");
    let (mut tx, mut rx) = client.open(files::PROTOCOL).await.expect("opens");
    tx.send(&files::Request::Roots {}).await.expect("sends");
    let reply = timeout(DEADLINE, rx.recv::<files::Reply>())
        .await
        .expect("the node answers without waiting for the services")
        .expect("the stream reads");
    assert!(
        matches!(reply, Some(files::Reply::Roots { .. })),
        "{reply:?}"
    );
}

#[tokio::test]
async fn a_machine_joining_wakes_what_follows_the_mesh() {
    let mac = start("Studio").await;
    let mut changes = mac.fleet.changes();
    let (_mesh, _router, _node) = join(&mac.fleet, DeviceKind::Node, "Server").await;

    let woke = timeout(LIMIT, changes.changed()).await;
    assert_eq!(woke.ok(), Some(true));
}

/// Issue #408: a session moving here from a node waited forever, since
/// its source could not ask this Mac how the move stood.
#[tokio::test]
async fn a_node_reaches_the_session_reads_of_this_mac() {
    let mac = start("Studio").await;
    let host = mac.fleet.mesh().expect("the mesh is open");
    let (_mesh, _router, node) = join(&mac.fleet, DeviceKind::Node, "Server").await;
    until(&host, |mesh| online(mesh, node.id())).await;
    let connection = timeout(
        LIMIT,
        node.connect(mac.endpoint.addr(), beep_node::agents::SESSIONS_ALPN),
    )
    .await
    .expect("connects in time")
    .expect("this Mac serves beep-sessions/1");
    assert_eq!(connection.alpn(), beep_node::agents::SESSIONS_ALPN);
}

/// Issue #390: a node runs commands on this Mac while Let Beep use this
/// Mac is on, and is told so plainly, not "offline", while it is off.
#[tokio::test]
async fn a_node_runs_commands_on_this_mac_only_while_it_is_lent() {
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = bind(&SecretKey::generate()).await;
    let mac_offers = offers(&dir, &endpoint, "Studio");
    let fleet =
        Arc::new(Fleet::new(endpoint.clone(), dir.path(), "Studio", mac_offers.clone()).await);
    fleet.run().await;
    let host = fleet.mesh().expect("the mesh is open");
    let (mesh, _router, node) = join(&fleet, DeviceKind::Node, "Server").await;
    until(&host, |mesh| online(mesh, node.id())).await;
    until(&mesh, |mesh| online(mesh, fleet.id())).await;
    let client = with_deadline(fleet.id(), &mesh)
        .await
        .expect("the node reaches this Mac");
    let request = Request {
        session: SessionId::from("a3f9c1").to_owned(),
        tool: Tool::RunOn,
        args: r#"{"command":"echo ran-here"}"#.to_owned(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = client
        .call(tools::PROTOCOL, &request)
        .await
        .expect("the node answers")
    else {
        panic!("the call was not answered");
    };
    assert!(!failed && text.contains("ran-here"), "{text}");
    mac_offers.lend_to_peers(false);
    let Reply::Done { text, failed } = client
        .call(tools::PROTOCOL, &request)
        .await
        .expect("the node answers")
    else {
        panic!("the call was not answered");
    };
    assert!(failed, "{text}");
    assert_eq!(
        text,
        "Studio doesn't run commands: Let Beep use this computer is off in its Settings."
    );
}

async fn ticket(mac: &Mac) -> JoinTicket {
    mac.fleet
        .mesh()
        .expect("the mesh is open")
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("a ticket is minted")
}

#[tokio::test]
async fn a_lone_mac_joins_another_mesh_and_keeps_its_settings() {
    let studio = start("Studio").await;
    let ticket = ticket(&studio).await;
    let laptop = start("Laptop").await;
    let key = Key::Project("notes".to_owned());
    laptop
        .fleet
        .mesh()
        .expect("the mesh is open")
        .set(key.clone(), Some(b"keep".to_vec()))
        .await
        .expect("the setting is written");
    laptop.fleet.join(&ticket, "Laptop").await.expect("joins");
    let mine = laptop.fleet.mesh().expect("the new mesh is open");
    assert_eq!(mine.devices().len(), 2);
    assert_eq!(mine.get(&key), Some(b"keep".to_vec()));
    let theirs = studio.fleet.mesh().expect("the mesh is open");
    until(&theirs, |mesh| mesh.get(&key).is_some()).await;
    assert_eq!(theirs.get(&key), Some(b"keep".to_vec()));
    // And the new mesh answers: the first Mac reaches the node.
    until(&theirs, |mesh| online(mesh, laptop.fleet.id())).await;
    let client = studio
        .fleet
        .client(laptop.fleet.id())
        .await
        .expect("connected");
    let (_tx, mut rx) = client.open("status/1").await.expect("the node opens it");
    let report = rx.recv::<Report>().await.expect("the node answers");
    assert!(matches!(report, Some(Report::Offers(_))), "{report:?}");
}

#[tokio::test]
async fn a_local_sync_call_waits_for_the_services_and_a_shell_does_not() {
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = bind(&SecretKey::generate()).await;
    let fleet = Fleet::new(
        endpoint.clone(),
        dir.path(),
        "Studio",
        offers(&dir, &endpoint, "Studio"),
    )
    .await;
    fleet.serve().await;
    let client = fleet.client(fleet.id()).await.expect("this Mac is local");
    timeout(LIMIT, client.open("shell/1"))
        .await
        .expect("answered in time")
        .expect("a shell opens at once");
    let waiting = client.clone();
    let sync = tokio::spawn(async move { waiting.open("sync/1").await.map(|_| ()) });

    for _ in 0..50 {
        tokio::task::yield_now().await;
    }

    assert!(!sync.is_finished(), "sync was served before its service");
    fleet.start_services().await;
    timeout(LIMIT, sync)
        .await
        .expect("answered in time")
        .expect("the task ran")
        .expect("sync opens once its service is up");
}

#[tokio::test]
async fn a_mesh_that_will_not_open_is_not_an_offline_machine() {
    let dir = TempDir::new().expect("a temp dir");
    std::fs::create_dir_all(dir.path().join("mesh2")).expect("a mesh folder");
    std::fs::write(
        dir.path().join("mesh2").join("devices.bin"),
        b"not a device list",
    )
    .expect("a broken list");
    let endpoint = bind(&SecretKey::generate()).await;
    let fleet = Fleet::new(
        endpoint.clone(),
        dir.path(),
        "Studio",
        offers(&dir, &endpoint, "Studio"),
    )
    .await;
    fleet.run().await;
    let started = Instant::now();
    let error = fleet
        .client(SecretKey::generate().public())
        .await
        .expect_err("there is no mesh");
    assert!(matches!(error, DesktopError::NoMesh(_)), "{error:?}");
    assert!(started.elapsed() < DEADLINE);
    assert!(fleet.machines().is_empty());
}

#[tokio::test]
async fn settings_a_join_was_carrying_are_set_at_the_next_start() {
    let dir = TempDir::new().expect("a temp dir");
    carry::save(dir.path(), &[(Key::Flsh, b"keep".to_vec())]).expect("saved");
    let endpoint = bind(&SecretKey::generate()).await;
    let fleet = Fleet::new(
        endpoint.clone(),
        dir.path(),
        "Studio",
        offers(&dir, &endpoint, "Studio"),
    )
    .await;
    fleet.run().await;
    let mesh = fleet.mesh().expect("the mesh is open");
    assert_eq!(mesh.get(&Key::Flsh), Some(b"keep".to_vec()));
    assert!(!dir.path().join("carry.json").exists());
}

#[tokio::test]
async fn the_node_follows_the_new_mesh_after_a_join() {
    let studio = start("Studio").await;
    let ticket = ticket(&studio).await;
    let dir = TempDir::new().expect("a temp dir");
    let endpoint = bind(&SecretKey::generate()).await;
    let node_offers = offers(&dir, &endpoint, "Laptop");
    let laptop = Fleet::new(endpoint, dir.path(), "Laptop", node_offers.clone()).await;
    laptop.run().await;
    laptop.join(&ticket, "Laptop").await.expect("joins");
    // A setting the first Mac writes in the mesh the Laptop joined
    // reaches the Laptop's node, which followed its old mesh before.
    let setting = HarnessConfig {
        enabled: false,
        ..HarnessConfig::new("codex")
    };
    studio
        .fleet
        .mesh()
        .expect("the mesh is open")
        .set(
            Key::Harness("codex".to_owned()),
            Some(setting.to_bytes().expect("it encodes")),
        )
        .await
        .expect("the setting is written");
    timeout(LIMIT, async {
        while node_offers.agents.catalog.settings().harnesses != [setting.clone()] {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the node took the setting from the new mesh");
}

/// A command peer that lists one session, or never answers.
#[derive(Debug)]
struct SessionsProtocol(bool);

impl iroh::protocol::ProtocolHandler for SessionsProtocol {
    async fn accept(
        &self,
        connection: iroh::endpoint::Connection,
    ) -> Result<(), iroh::protocol::AcceptError> {
        use beep_proto::node::{
            Opened,
            agent::{SessionInfo, SessionsReply, SessionsRequest},
            commands::Open,
            link,
        };
        let mut streams = JoinSet::new();
        loop {
            tokio::select! {
                stream = connection.accept_bi() => {
                    let Ok((send, recv)) = stream else { return Ok(()); };
                    let answers = self.0;
                    streams.spawn(async move {
                        let (mut tx, mut rx) = link(send, recv);
                        let Ok(Some(Open::Session { protocol, .. })) = rx.recv::<Open>().await else { return; };
                        if protocol != "agents/1" {
                            let _ = tx.send(&Opened::Refused { reason: "not offered".into() }).await;
                            return;
                        }
                        if tx.send(&Opened::Ready {}).await.is_err() { return; }
                        let Ok(Some(_)) = rx.recv::<SessionsRequest>().await else { return; };
                        if answers {
                            let _ = tx.send(&SessionsReply::Sessions { sessions: vec![SessionInfo { id: "s1".into(), agent: "claude".into(), ..SessionInfo::default() }] }).await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    });
                },
                Some(result) = streams.join_next() => result.unwrap(),
            }
        }
    }
}

#[tokio::test]
async fn one_peer_that_never_answers_does_not_hold_the_others() {
    let mac = start("Studio").await;
    let host = mac.fleet.mesh().expect("the mesh is open");
    let (_quick, _quick_router, quick_endpoint) = join_serving(
        &mac.fleet,
        DeviceKind::Node,
        "Quick",
        Some(SessionsProtocol(true)),
    )
    .await;
    let (_slow, _slow_router, slow_endpoint) = join_serving(
        &mac.fleet,
        DeviceKind::Node,
        "Slow",
        Some(SessionsProtocol(false)),
    )
    .await;
    let (quick_id, slow_id) = (quick_endpoint.id(), slow_endpoint.id());
    until(&host, |mesh| {
        online(mesh, quick_id) && online(mesh, slow_id)
    })
    .await;
    let started = Instant::now();
    let (quick, slow) = tokio::join!(
        agents::sessions_of(&mac.fleet, quick_id),
        agents::sessions_of(&mac.fleet, slow_id),
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    let quick = quick.expect("the quick peer answers");
    assert_eq!(quick.len(), 1, "{quick:?}");
    assert_eq!(quick[0].session.machine_name, "Quick");
    assert!(slow.is_none());
}

#[tokio::test]
async fn a_desktop_clears_an_observer_marker_carried_from_an_older_build() {
    let mac = start("build-box").await;
    let key = Key::Observer(mac.fleet.id().to_string());
    carry::save(mac.dir.path(), &[(key, b"desktop".to_vec())])
        .expect("the previous controller's settings are saved");
    mac.fleet.stop().await;
    let again = Fleet::new(
        mac.endpoint.clone(),
        mac.dir.path(),
        "build-box",
        offers(&mac.dir, &mac.endpoint, "build-box"),
    )
    .await;
    again.run().await;
    let mesh = again
        .ready()
        .await
        .expect("the full build reopens the mesh");
    assert!(
        !mesh.is_observer(again.id()),
        "a full build advertises local hosting"
    );
    again.stop().await;
}

const NODE_TICKET: &str = "That ticket is for a node or a companion, and it is used now. \
    On your desktop, open Add a machine, choose Desktop and use the new ticket.";

/// `mac` again, as after a restart: the same key on a new endpoint.
async fn restarted(mac: &Mac, name: &str) -> Fleet {
    mac.fleet.stop().await;
    let endpoint = bind(mac.endpoint.secret_key()).await;
    let again = Fleet::new(
        endpoint.clone(),
        mac.dir.path(),
        name,
        offers(&mac.dir, &endpoint, name),
    )
    .await;
    again.run().await;
    again
}

/// This device's kind in the mesh `fleet` has open.
fn own_kind(fleet: &Fleet) -> Option<DeviceKind> {
    let mesh = fleet.mesh().expect("the mesh is open");
    mesh.devices()
        .into_iter()
        .find(|status| status.device.id == fleet.id())
        .map(|status| status.device.kind)
}

async fn mint(host: &Fleet, kind: DeviceKind) -> JoinTicket {
    host.mesh()
        .expect("the host is in a mesh")
        .invite(kind, Duration::from_secs(3600))
        .await
        .expect("a ticket is minted")
}

async fn assert_desktop_of(host: &Fleet, fleet: &Fleet) {
    assert_eq!(own_kind(fleet), Some(DeviceKind::Desktop));
    let mine = fleet.mesh().expect("the mesh is open");
    assert_eq!(
        mine.id(),
        host.mesh().expect("open").id(),
        "the host's mesh"
    );
    mine.invite(DeviceKind::Node, Duration::from_secs(60))
        .await
        .expect("a desktop can invite");
}

#[tokio::test]
async fn a_ticket_for_a_node_leaves_a_desktop_in_a_mesh_of_its_own() {
    for companion in [false, true] {
        refuses_a_node_ticket(companion).await;
    }
}

async fn refuses_a_node_ticket(companion: bool) {
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    let key = Key::Project("notes".to_owned());
    laptop
        .fleet
        .mesh()
        .expect("the mesh is open")
        .set(key.clone(), Some(b"keep".to_vec()))
        .await
        .expect("the setting is written");
    let host = studio.fleet.mesh().expect("open");
    let minute = Duration::from_secs(60);
    let wrong = match companion {
        true => host.invite_companion(minute).await,
        false => host.invite(DeviceKind::Node, minute).await,
    }
    .expect("a ticket");

    let refused = laptop.fleet.join(&wrong, "Laptop").await;

    assert_eq!(refused.expect_err("refused").to_string(), NODE_TICKET);
    let mine = laptop.fleet.mesh().expect("a mesh of its own is open");
    assert_eq!(mine.id(), laptop.fleet.id());
    assert_eq!(mine.devices().len(), 1);
    assert_eq!(own_kind(&laptop.fleet), Some(DeviceKind::Desktop));
    assert_eq!(mine.get(&key), Some(b"keep".to_vec()), "settings are kept");

    let again = restarted(&laptop, "Laptop").await;
    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    again.join(&right, "Laptop").await.expect("joins");
    assert_desktop_of(&studio.fleet, &again).await;
    again.stop().await;
}

/// An earlier version kept the mesh it joined with a node's ticket. A companion's ticket
/// is one too, with the observer mark.
#[tokio::test]
async fn a_desktop_left_as_a_node_joins_with_a_desktop_ticket() {
    for companion in [false, true] {
        let studio = start("Studio").await;
        let laptop = start("Laptop").await;
        laptop.fleet.stop().await;
        let host = studio.fleet.mesh().expect("open");
        let minute = Duration::from_secs(60);
        let wrong = match companion {
            true => host.invite_companion(minute).await,
            false => host.invite(DeviceKind::Node, minute).await,
        }
        .expect("a ticket");
        let endpoint = bind(laptop.endpoint.secret_key()).await;
        let broken = Mesh::join_replacing_lone(laptop.dir.path(), endpoint, &wrong, "Laptop")
            .await
            .expect("an earlier version joins");
        broken.close().await.expect("closes");

        let again = restarted(&laptop, "Laptop").await;
        assert_eq!(own_kind(&again), Some(DeviceKind::Node), "{companion}");
        let right = mint(&studio.fleet, DeviceKind::Desktop).await;

        again.join(&right, "Laptop").await.expect("joins");

        assert_desktop_of(&studio.fleet, &again).await;
        again.stop().await;
    }
}

/// A device an earlier version left as a node of `studio`'s mesh, restarted.
async fn left_as_a_node(studio: &Mac) -> (Mac, Fleet) {
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    let wrong = mint(&studio.fleet, DeviceKind::Node).await;
    let endpoint = bind(laptop.endpoint.secret_key()).await;
    let broken = Mesh::join_replacing_lone(laptop.dir.path(), endpoint, &wrong, "Laptop")
        .await
        .expect("an earlier version joins");
    broken.close().await.expect("closes");
    let again = restarted(&laptop, "Laptop").await;
    (laptop, again)
}

async fn join_in_time(fleet: &Fleet, ticket: &JoinTicket) -> crate::error::Result<()> {
    timeout(LIMIT, fleet.join(ticket, "Laptop"))
        .await
        .expect("a join ends")
}

#[cfg(unix)]
#[tokio::test]
async fn a_node_mesh_that_cannot_be_deleted_does_not_hold_later_joins() {
    use std::os::unix::fs::PermissionsExt;

    let studio = start("Studio").await;
    let (laptop, again) = left_as_a_node(&studio).await;
    let mode = |mode| {
        std::fs::set_permissions(laptop.dir.path(), std::fs::Permissions::from_mode(mode))
            .expect("set")
    };
    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    // Nothing in the folder can be renamed or removed.
    mode(0o500);
    let refused = join_in_time(&again, &right).await;
    mode(0o700);
    refused.expect_err("the mesh stays");

    // The ticket was spent on the way.
    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    join_in_time(&again, &right).await.expect("joins");

    assert_desktop_of(&studio.fleet, &again).await;
    again.stop().await;
}

#[tokio::test]
async fn a_node_mesh_in_use_stays_open_for_another_try() {
    let studio = start("Studio").await;
    let (_laptop, again) = left_as_a_node(&studio).await;
    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    let held = again.mesh().expect("open");
    join_in_time(&again, &right).await.expect_err("in use");
    drop(held);

    join_in_time(&again, &right).await.expect("joins");

    assert_desktop_of(&studio.fleet, &again).await;
    again.stop().await;
}

/// What a join cut short leaves on disk: what it carried, and its mark.
fn cut_short(dir: &Path, key: &Key) {
    carry::save(dir, &[(key.clone(), b"keep".to_vec())]).expect("carried");
    carry::begin(dir).expect("marked");
}

/// The join's mark on disk, which `carry::begin` makes.
fn marked(dir: &Path) -> bool {
    dir.join("carry.joining").exists()
}

/// `laptop` as a node of `studio`'s mesh, with its fleet stopped, once it holds what
/// `studio`'s mesh says of `key`, if anything.
async fn swapped_to_a_node(studio: &Mac, laptop: &Mac, key: &Key) {
    let wrong = mint(&studio.fleet, DeviceKind::Node).await;
    let endpoint = bind(laptop.endpoint.secret_key()).await;
    let joined = Mesh::join_replacing_lone(laptop.dir.path(), endpoint, &wrong, "Laptop")
        .await
        .expect("joins");
    if studio.fleet.mesh().expect("open").get(key).is_some() {
        until(&joined, |mesh| mesh.get(key).is_some()).await;
    }
    joined.close().await.expect("closes");
}

fn assert_started_over(fleet: &Fleet, key: &Key) {
    let mine = fleet.mesh().expect("open");
    assert_eq!(mine.id(), fleet.id(), "a mesh of its own");
    assert_eq!(own_kind(fleet), Some(DeviceKind::Desktop));
    assert_eq!(mine.get(key), Some(b"keep".to_vec()));
}

/// A crash between the swap to the node's mesh and leaving it: what the join carried still
/// waits.
#[tokio::test]
async fn a_start_leaves_a_node_mesh_a_join_was_cut_short_in() {
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    let key = Key::Project("notes".to_owned());
    cut_short(laptop.dir.path(), &key);
    swapped_to_a_node(&studio, &laptop, &key).await;

    let again = restarted(&laptop, "Laptop").await;

    assert_started_over(&again, &key);
    assert!(!marked(laptop.dir.path()));
    again.stop().await;
}

/// An earlier version left the settings it carried beside a node's mesh, with no mark: the
/// device works as a node, and stays one until the user joins it.
#[tokio::test]
async fn a_start_keeps_a_node_an_earlier_version_made() {
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    let key = Key::Project("notes".to_owned());
    // The node's mesh holds the key, which a replay into it takes as set.
    let host = studio.fleet.mesh().expect("open");
    host.set(key.clone(), Some(b"theirs".to_vec()))
        .await
        .expect("set");
    carry::save(laptop.dir.path(), &[(key.clone(), b"keep".to_vec())]).expect("carried");
    swapped_to_a_node(&studio, &laptop, &key).await;

    let again = restarted(&laptop, "Laptop").await;

    assert_eq!(own_kind(&again), Some(DeviceKind::Node));
    assert_eq!(again.mesh().expect("open").id(), host.id());
    assert!(
        carry::waits(laptop.dir.path()),
        "what it carried still waits"
    );

    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    join_in_time(&again, &right).await.expect("joins");
    assert_desktop_of(&studio.fleet, &again).await;
    again.stop().await;
}

/// A companion ticket an earlier version kept left a mesh it could not open at all.
#[tokio::test]
async fn a_start_leaves_a_companions_mesh_beside_carried_settings() {
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    let key = Key::Project("notes".to_owned());
    carry::save(laptop.dir.path(), &[(key.clone(), b"keep".to_vec())]).expect("carried");
    let host = studio.fleet.mesh().expect("open");
    let wrong = host
        .invite_companion(Duration::from_secs(60))
        .await
        .expect("a ticket");
    let endpoint = bind(laptop.endpoint.secret_key()).await;
    let joined = Mesh::join_replacing_lone(laptop.dir.path(), endpoint, &wrong, "Laptop")
        .await
        .expect("joins");
    let me = laptop.endpoint.id();
    until(&joined, |mesh| mesh.is_observer(me)).await;
    joined.close().await.expect("closes");

    let again = restarted(&laptop, "Laptop").await;

    assert_started_over(&again, &key);
    again.stop().await;
}

/// The places a crash can stop a join other than in a node's mesh.
#[tokio::test]
async fn a_start_after_a_join_cut_short_keeps_what_was_carried() {
    let key = Key::Project("notes".to_owned());

    // Before the swap: the mesh there is its own.
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    cut_short(laptop.dir.path(), &key);
    let again = restarted(&laptop, "Laptop").await;
    assert_started_over(&again, &key);
    assert!(!marked(laptop.dir.path()));
    again.stop().await;

    // After the node's mesh is gone, before a new one is made.
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    cut_short(laptop.dir.path(), &key);
    Mesh::forget(laptop.dir.path()).await.expect("forgotten");
    let again = restarted(&laptop, "Laptop").await;
    assert_started_over(&again, &key);
    assert!(!marked(laptop.dir.path()));
    again.stop().await;

    // After the swap to a desktop's mesh, before the settings are set in it.
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    cut_short(laptop.dir.path(), &key);
    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    let endpoint = bind(laptop.endpoint.secret_key()).await;
    let joined = Mesh::join_replacing_lone(laptop.dir.path(), endpoint, &right, "Laptop")
        .await
        .expect("joins");
    joined.close().await.expect("closes");
    let again = restarted(&laptop, "Laptop").await;
    assert_desktop_of(&studio.fleet, &again).await;
    assert_eq!(
        again.mesh().expect("open").get(&key),
        Some(b"keep".to_vec())
    );
    assert!(!marked(laptop.dir.path()));
    again.stop().await;
}

/// The old mesh's folder is removed first, and a file in its place cannot be removed as one.
#[tokio::test]
async fn a_start_that_cannot_leave_a_node_mesh_keeps_what_was_carried() {
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    laptop.fleet.stop().await;
    let key = Key::Project("notes".to_owned());
    let host = studio.fleet.mesh().expect("open");
    host.set(key.clone(), Some(b"theirs".to_vec()))
        .await
        .expect("set");
    cut_short(laptop.dir.path(), &key);
    swapped_to_a_node(&studio, &laptop, &key).await;
    let obstacle = laptop.dir.path().join("mesh");
    std::fs::write(&obstacle, b"not a folder").expect("written");

    let again = restarted(&laptop, "Laptop").await;

    assert_eq!(own_kind(&again), Some(DeviceKind::Node));
    assert!(
        carry::waits(laptop.dir.path()),
        "what it carried still waits"
    );
    assert!(marked(laptop.dir.path()), "the next start tries again");

    std::fs::remove_file(obstacle).expect("removed");
    again.stop().await;
    let endpoint = bind(laptop.endpoint.secret_key()).await;
    let next = Fleet::new(
        endpoint.clone(),
        laptop.dir.path(),
        "Laptop",
        offers(&laptop.dir, &endpoint, "Laptop"),
    )
    .await;
    next.run().await;
    assert_started_over(&next, &key);
    next.stop().await;
}

/// Every way a join ends takes its mark away.
#[tokio::test]
async fn a_join_that_ends_leaves_no_mark() {
    let studio = start("Studio").await;
    let host = studio.fleet.mesh().expect("open");
    let laptop = start("Laptop").await;
    let dir = laptop.dir.path();

    let held = laptop.fleet.mesh().expect("open");
    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    join_in_time(&laptop.fleet, &right)
        .await
        .expect_err("in use");
    drop(held);
    assert!(!marked(dir), "in use");

    let wrong = mint(&studio.fleet, DeviceKind::Node).await;
    join_in_time(&laptop.fleet, &wrong)
        .await
        .expect_err("refused");
    assert!(!marked(dir), "a node's ticket");

    join_in_time(&laptop.fleet, &wrong).await.expect_err("used");
    assert!(!marked(dir), "a ticket that does not work");

    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    join_in_time(&laptop.fleet, &right).await.expect("joins");
    assert_eq!(laptop.fleet.mesh().expect("open").id(), host.id());
    assert!(!marked(dir), "joined");
}

#[tokio::test]
async fn a_removed_desktop_joins_again() {
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    let first = mint(&studio.fleet, DeviceKind::Desktop).await;
    join_in_time(&laptop.fleet, &first).await.expect("joins");
    let mine = laptop.fleet.mesh().expect("open");
    let host = studio.fleet.mesh().expect("open");
    until(&host, |mesh| online(mesh, laptop.fleet.id())).await;
    studio
        .fleet
        .remove(laptop.fleet.id())
        .await
        .expect("removed");
    until(&mine, |mesh| !mesh.is_member(laptop.fleet.id())).await;
    drop(mine);

    let second = mint(&studio.fleet, DeviceKind::Desktop).await;
    join_in_time(&laptop.fleet, &second)
        .await
        .expect("joins again");

    assert_desktop_of(&studio.fleet, &laptop.fleet).await;
}

/// A node's ticket is spent and its mesh is there, but it cannot be left now.
#[tokio::test]
async fn a_join_that_cannot_leave_a_nodes_mesh_leaves_it_at_the_next_start() {
    let studio = start("Studio").await;
    let laptop = start("Laptop").await;
    let key = Key::Project("notes".to_owned());
    laptop
        .fleet
        .mesh()
        .expect("open")
        .set(key.clone(), Some(b"keep".to_vec()))
        .await
        .expect("set");
    let obstacle = laptop.dir.path().join("mesh");
    std::fs::write(&obstacle, b"not a folder").expect("written");
    let wrong = mint(&studio.fleet, DeviceKind::Node).await;

    join_in_time(&laptop.fleet, &wrong)
        .await
        .expect_err("the node's mesh stays");

    assert_eq!(own_kind(&laptop.fleet), Some(DeviceKind::Node));
    assert!(marked(laptop.dir.path()), "the next start tries again");
    std::fs::remove_file(obstacle).expect("removed");
    let again = restarted(&laptop, "Laptop").await;
    assert_started_over(&again, &key);
    assert!(!marked(laptop.dir.path()));
    again.stop().await;
}

#[tokio::test]
async fn a_node_tries_a_ticket_before_it_leaves_its_mesh() {
    let studio = start("Studio").await;
    let (laptop, again) = left_as_a_node(&studio).await;
    let key = Key::Project("notes".to_owned());
    // What an earlier version left waiting beside the node's mesh.
    carry::save(laptop.dir.path(), &[(key.clone(), b"keep".to_vec())]).expect("carried");
    let host = studio.fleet.mesh().expect("open");
    let expired = host
        .invite(DeviceKind::Desktop, Duration::ZERO)
        .await
        .expect("a ticket");

    join_in_time(&again, &expired)
        .await
        .expect_err("the ticket is no good");

    assert_eq!(own_kind(&again), Some(DeviceKind::Node));
    assert_eq!(again.mesh().expect("open").id(), host.id());
    assert!(
        carry::waits(laptop.dir.path()),
        "what it carried still waits"
    );
    assert!(!marked(laptop.dir.path()), "the next start keeps the node");

    let right = mint(&studio.fleet, DeviceKind::Desktop).await;
    join_in_time(&again, &right).await.expect("joins");

    assert_desktop_of(&studio.fleet, &again).await;
    assert_eq!(
        again.mesh().expect("open").get(&key),
        Some(b"keep".to_vec())
    );
    assert!(!carry::waits(laptop.dir.path()));
    again.stop().await;
}
