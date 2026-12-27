use super::*;
use beep_mesh::{
    DeviceKind, JOIN_ALPN, JoinTicket, Key, Mesh, PEER_ALPN, transport_config, with_deadline,
};
use beep_node::machine::provision::Provision;
use beep_proto::node::{
    status::Report,
    tools::{self, Reply, Request, Tool},
};
use beep_proto::{SessionId, watched};
use iroh::{SecretKey, endpoint::presets, protocol::Router};
use std::{sync::Arc, time::Duration};
use tempfile::TempDir;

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
    let router = Router::builder(endpoint.clone())
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();
    (mesh, router, endpoint)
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
