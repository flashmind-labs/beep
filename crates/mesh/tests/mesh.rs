//! Real iroh endpoints on loopback, relays off. Waits ride on `updates()`
//! and outer timeouts; nothing sleeps.

use beep_mesh::{
    DeviceKind, InUse, Invitation, JOIN_ALPN, JoinProtocol, JoinSecret, JoinTicket, Key, Mesh,
    MeshError, MeshProtocol, OPEN_TIMEOUT, PEER_ALPN, PeerClient, PeerStream, SessionFn,
    ShortTicket, transport_config, with_deadline,
};
use beep_proto::node::{LinkRx, LinkTx, Open, Opened, link};
use beep_proto::watched;
use futures::StreamExt;
use iroh::address_lookup::{AddressLookup, EndpointInfo, Error as LookupError, Item as LookupItem};
use iroh::endpoint::{Connection, presets};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use iroh_tickets::Ticket;
use std::fs::{copy, create_dir_all, read_dir};
use std::future::Future;
use std::future::pending as never;
use std::net::UdpSocket;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::time::{Instant, pause, timeout};

const LIMIT: Duration = Duration::from_secs(60);

struct Dev {
    mesh: Mesh,
    router: Router,
    key: SecretKey,
    dir: TempDir,
}

impl Dev {
    fn id(&self) -> EndpointId {
        self.key.public()
    }

    async fn stop(self) -> (SecretKey, TempDir) {
        self.router.shutdown().await.expect("router stops");
        drop(self.mesh);
        (self.key, self.dir)
    }
}

async fn bind(key: &SecretKey) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(key.clone())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("endpoint binds")
}

fn serve(endpoint: Endpoint, mesh: Mesh) -> Router {
    let (peer, join) = mesh.protocols();
    Router::builder(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn()
}

async fn create(name: &str) -> Dev {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("temp dir");
    let endpoint = bind(&key).await;
    let mesh = Mesh::create(dir.path(), endpoint.clone(), name)
        .await
        .expect("mesh is created");
    let router = serve(endpoint, mesh.clone());
    Dev {
        mesh,
        router,
        key,
        dir,
    }
}

async fn try_join(from: &Dev, kind: DeviceKind, name: &str) -> Result<Dev, MeshError> {
    let ticket = from
        .mesh
        .invite(kind, Duration::from_secs(3600))
        .await
        .expect("ticket is minted");
    join_with(&ticket, name).await
}

async fn join_with(ticket: &JoinTicket, name: &str) -> Result<Dev, MeshError> {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("temp dir");
    let endpoint = bind(&key).await;
    let mesh = Mesh::join(dir.path(), endpoint.clone(), ticket, name).await?;
    let router = serve(endpoint, mesh.clone());
    Ok(Dev {
        mesh,
        router,
        key,
        dir,
    })
}

async fn join(from: &Dev, kind: DeviceKind, name: &str) -> Dev {
    try_join(from, kind, name).await.expect("device joins")
}

async fn reopen(key: SecretKey, dir: TempDir) -> Dev {
    let endpoint = bind(&key).await;
    let mesh = Mesh::open(dir.path(), endpoint.clone())
        .await
        .expect("mesh opens")
        .expect("this directory is in a mesh");
    let router = serve(endpoint, mesh.clone());
    Dev {
        mesh,
        router,
        key,
        dir,
    }
}

async fn until(mesh: &Mesh, ok: impl Fn(&Mesh) -> bool) {
    let mut updates = mesh.updates();
    timeout(LIMIT, async {
        loop {
            watched::read_and_update(&mut updates, |_| ());

            if ok(mesh) {
                return;
            }

            updates.changed().await.expect("mesh is alive");
        }
    })
    .await
    .expect("the condition came true in time");
}

fn online(mesh: &Mesh, id: EndpointId) -> bool {
    mesh.devices().iter().any(|d| d.device.id == id && d.online)
}

fn listed(mesh: &Mesh) -> usize {
    mesh.devices().len()
}

fn project(name: &str) -> Key {
    Key::Project(name.to_owned())
}

#[tokio::test]
async fn a_third_device_joins_through_one_member_and_reaches_the_other() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    let c = join(&a, DeviceKind::Node, "c").await;
    until(&b.mesh, |m| listed(m) == 3 && online(m, c.id())).await;
    until(&c.mesh, |m| listed(m) == 3 && online(m, b.id())).await;
    let kinds: Vec<_> = c.mesh.devices().iter().map(|d| d.device.kind).collect();
    assert_eq!(kinds.iter().filter(|k| **k == DeviceKind::Node).count(), 1);

    let mut changes = c.mesh.changes();
    b.mesh
        .set(project("p"), Some(b"one".to_vec()))
        .await
        .expect("desktop writes");
    until(&c.mesh, |m| {
        m.get(&project("p")).as_deref() == Some(&b"one"[..])
    })
    .await;
    let key = timeout(LIMIT, changes.recv())
        .await
        .expect("a change came in time")
        .expect("channel open");
    assert_eq!(key, project("p"));
}

#[tokio::test]
async fn a_rename_shows_on_every_member_and_clearing_it_restores_the_name() {
    let a = create("a").await;
    let node = join(&a, DeviceKind::Node, "host-123").await;
    let id = node.id();
    a.mesh
        .rename(id, Some("build-box".into()))
        .await
        .expect("renamed");
    assert_eq!(a.mesh.name_of(id), "build-box");
    until(&node.mesh, |m| m.name_of(id) == "build-box").await;

    a.mesh.rename(id, None).await.expect("cleared");
    until(&node.mesh, |m| m.name_of(id) == "host-123").await;

    // A removed machine leaves no name behind.
    let box_ = join_temporary(&a, "box").await;
    a.mesh
        .rename(box_.id(), Some("scratch".into()))
        .await
        .expect("renamed");
    assert!(a.mesh.remove_temporary(box_.id()).await.expect("removed"));
    assert_eq!(a.mesh.get(&Key::MachineName(box_.id().to_string())), None);
    a.mesh
        .rename(id, Some("gone".into()))
        .await
        .expect("renamed");
    a.mesh.remove(id).await.expect("removed");
    assert_eq!(a.mesh.get(&Key::MachineName(id.to_string())), None);

    // An unknown id shows as its short id.
    let stranger = SecretKey::generate().public();
    assert_eq!(a.mesh.name_of(stranger), stranger.fmt_short().to_string());
}

async fn join_temporary(from: &Dev, name: &str) -> Dev {
    let ticket = from
        .mesh
        .invite_temporary(Duration::from_secs(3600))
        .await
        .expect("ticket is minted");
    assert!(ticket.temporary);
    join_with(&ticket, name).await.expect("device joins")
}

#[tokio::test]
async fn a_temporary_ticket_marks_the_device_on_every_member() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    let box_ = join_temporary(&a, "box").await;
    let node = join(&a, DeviceKind::Node, "node").await;
    assert!(a.mesh.temporaries().contains(&box_.id()));
    assert!(!a.mesh.temporaries().contains(&node.id()));
    until(&b.mesh, |m| m.temporaries().contains(&box_.id())).await;
    until(&box_.mesh, |m| m.temporaries().contains(&box_.id())).await;
    assert_eq!(
        b.mesh.temporaries().into_iter().collect::<Vec<_>>(),
        [box_.id()]
    );
}

#[tokio::test]
async fn a_desktop_removes_only_a_temporary_device() {
    let a = create("a").await;
    let box_ = join_temporary(&a, "box").await;
    let other = join_temporary(&a, "other").await;
    let node = join(&a, DeviceKind::Node, "node").await;
    assert!(matches!(
        a.mesh.remove_temporary(node.id()).await,
        Err(MeshError::Refused(_))
    ));
    assert!(a.mesh.is_member(node.id()));
    // Gone, and its mark with it.
    assert!(a.mesh.remove_temporary(box_.id()).await.expect("removed"));
    assert!(a.mesh.is_removed(box_.id()));
    assert!(!a.mesh.temporaries().contains(&box_.id()));
    // Asked again, it is done already.
    assert!(!a.mesh.remove_temporary(box_.id()).await.expect("done"));
    // A node cannot remove anyone.
    until(&node.mesh, |m| m.temporaries().contains(&other.id())).await;
    assert!(node.mesh.remove_temporary(other.id()).await.is_err());
}

#[tokio::test]
async fn two_desktops_removing_one_temporary_device_both_succeed() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    let box_ = join_temporary(&a, "box").await;
    until(&b.mesh, |m| m.temporaries().contains(&box_.id())).await;
    let (on_a, on_b) = tokio::join!(
        a.mesh.remove_temporary(box_.id()),
        b.mesh.remove_temporary(box_.id())
    );
    assert!(on_a.expect("a removes") || on_b.expect("b removes"));

    for mesh in [&a.mesh, &b.mesh] {
        until(mesh, |m| {
            m.is_removed(box_.id()) && !m.temporaries().contains(&box_.id())
        })
        .await;
        assert!(
            !mesh
                .remove_temporary(box_.id())
                .await
                .expect("done already")
        );
    }
}

#[tokio::test]
async fn a_lone_device_leaves_its_mesh_for_another() {
    let studio = create("Studio").await;
    let ticket = studio
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let lone = create("Laptop").await;
    let (key, dir) = lone.stop().await;
    let endpoint = bind(&key).await;
    let mesh = Mesh::join_replacing_lone(dir.path(), endpoint.clone(), &ticket, "Laptop")
        .await
        .expect("the lone device joins");
    assert_eq!(mesh.devices().len(), 2);
    until(&studio.mesh, |m| m.devices().len() == 2).await;
    // The next start opens the new mesh, and nothing waits aside.
    drop(mesh);
    endpoint.close().await;
    assert!(!dir.path().join("mesh2.old").exists());
    let again = Mesh::open(dir.path(), bind(&key).await)
        .await
        .expect("opens")
        .expect("in a mesh");
    assert_eq!(again.devices().len(), 2);
}

/// As a scanner holding a file does on Windows, a folder here cannot be deleted: the old mesh
/// is left beside it.
#[cfg(unix)]
#[tokio::test]
async fn an_old_mesh_that_cannot_be_deleted_fails_no_join() {
    use std::os::unix::fs::PermissionsExt;

    let studio = create("Studio").await;
    let ticket = studio
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let (key, dir) = create("Laptop").await.stop().await;
    let held = dir.path().join("mesh2").join("held");
    std::fs::create_dir(&held).expect("made");
    std::fs::write(held.join("file"), b"open elsewhere").expect("written");
    let mode = |folder: &std::path::Path, mode| {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).expect("set")
    };
    mode(&held, 0o500);

    let joined = Mesh::join_replacing_lone(dir.path(), bind(&key).await, &ticket, "Laptop").await;

    // Where the folder is now, so that the test's own can go.
    let held: Vec<_> = std::fs::read_dir(dir.path())
        .expect("read")
        .map(|entry| entry.expect("an entry").path().join("held"))
        .filter(|held| held.exists())
        .collect();
    let mesh = joined.expect("joins");
    mesh.close().await.expect("closes");
    let again = Mesh::open(dir.path(), bind(&key).await)
        .await
        .expect("opens")
        .expect("in a mesh");
    assert_eq!(again.devices().len(), 2);
    again.close().await.expect("closes");
    assert!(
        !dir.path().join("mesh2.old").exists(),
        "out of the next swap's way"
    );
    Mesh::forget(dir.path()).await.expect("left");
    for folder in held {
        mode(&folder, 0o700);
    }
}

#[tokio::test]
async fn a_device_with_company_does_not_leave_its_mesh() {
    let studio = create("Studio").await;
    let laptop = join(&studio, DeviceKind::Desktop, "Laptop").await;
    let other = create("Other").await;
    let ticket = other
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let (key, dir) = laptop.stop().await;
    let result = Mesh::join_replacing_lone(dir.path(), bind(&key).await, &ticket, "Laptop").await;
    assert!(
        matches!(result, Err(MeshError::NotLone)),
        "{:?}",
        result.map(|_| ())
    );
    // Still the old mesh.
    let kept = Mesh::open(dir.path(), bind(&key).await)
        .await
        .expect("opens")
        .expect("in a mesh");
    assert_eq!(kept.devices().len(), 2);
}

#[tokio::test]
async fn a_removed_device_leaves_its_mesh_for_another() {
    let studio = create("Studio").await;
    let laptop = join(&studio, DeviceKind::Desktop, "Laptop").await;
    let other = create("Other").await;
    let ticket = other
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    studio
        .mesh
        .remove(laptop.id())
        .await
        .expect("the removal is signed");
    until(&laptop.mesh, |m| m.is_removed(laptop.id())).await;
    let (key, dir) = laptop.stop().await;
    let mesh = Mesh::join_replacing_lone(dir.path(), bind(&key).await, &ticket, "Laptop")
        .await
        .expect("a removed device counts as lone");
    assert!(mesh.is_member(mesh.me()));
    assert_eq!(mesh.devices().len(), 2);
}

#[tokio::test]
async fn a_removed_device_rejoins_with_a_fresh_ticket_and_its_key() {
    let studio = create("Studio").await;
    let laptop = join(&studio, DeviceKind::Node, "Laptop").await;
    studio
        .mesh
        .remove(laptop.id())
        .await
        .expect("the removal is signed");
    until(&laptop.mesh, |m| m.is_removed(laptop.id())).await;
    let ticket = studio
        .mesh
        .invite(DeviceKind::Node, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let (key, dir) = laptop.stop().await;
    let mesh = Mesh::join_replacing_lone(dir.path(), bind(&key).await, &ticket, "Laptop")
        .await
        .expect("the desktop takes the removed key back");
    assert_eq!(mesh.me(), key.public());
    assert!(mesh.is_member(mesh.me()));
    until(&studio.mesh, |m| m.is_member(key.public())).await;
}

#[tokio::test]
async fn the_short_ticket_names_the_device_that_joined_with_it() {
    let studio = create("Studio").await;
    let ticket = studio
        .mesh
        .invite(DeviceKind::Node, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let invite: Invitation = ShortTicket::from(&ticket)
        .encode_string()
        .parse()
        .expect("reads");
    assert_eq!(studio.mesh.joined_with(&invite).await.expect("asks"), None);
    let node = join_with(&ticket, "Box").await.expect("joins");
    assert_eq!(
        studio.mesh.joined_with(&invite).await.expect("asks"),
        Some(node.id())
    );
}

#[tokio::test]
async fn forgetting_a_mesh_leaves_a_folder_with_none() {
    let studio = create("Studio").await;
    let laptop = join(&studio, DeviceKind::Node, "Laptop").await;
    let (key, dir) = laptop.stop().await;
    Mesh::forget(dir.path())
        .await
        .expect("the mesh is forgotten");
    assert!(
        Mesh::open(dir.path(), bind(&key).await)
            .await
            .expect("opens")
            .is_none()
    );
}

#[tokio::test]
async fn a_swap_cut_short_leaves_the_old_mesh_or_the_new_one() {
    let lone = create("Laptop").await;
    let (key, dir) = lone.stop().await;
    let mesh_dir = dir.path().join("mesh2");
    let aside = dir.path().join("mesh2.old");
    // Cut after the old mesh moved aside, with the new one half written.
    copy_dir(&mesh_dir, &aside);
    std::fs::remove_file(mesh_dir.join("devices.bin")).expect("half written");
    let opened = Mesh::open(dir.path(), bind(&key).await)
        .await
        .expect("opens")
        .expect("the old mesh came back");
    assert_eq!(opened.devices().len(), 1);
    assert!(!aside.exists());
    // Cut after the new mesh was complete, before the old one was removed.
    drop(opened);
    copy_dir(&mesh_dir, &aside);
    let opened = Mesh::open(dir.path(), bind(&key).await)
        .await
        .expect("opens")
        .expect("the new mesh stays");
    assert_eq!(opened.devices().len(), 1);
    assert!(!aside.exists());
}

#[tokio::test]
async fn a_mesh_closes_once_it_is_the_only_handle_and_not_before() {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("temp dir");
    let mesh = Mesh::create(dir.path(), bind(&key).await, "a")
        .await
        .expect("created");
    let held = mesh.clone();
    let Err(InUse(mesh)) = mesh.close().await else {
        panic!("closed with another handle alive");
    };
    assert_eq!(mesh.devices().len(), 1);
    drop(held);
    mesh.close().await.expect("the only handle closes");
    // Its files are free: the directory opens again.
    let again = Mesh::open(dir.path(), bind(&key).await)
        .await
        .expect("opens")
        .expect("in a mesh");
    assert_eq!(again.devices().len(), 1);
}

#[tokio::test]
async fn a_mesh_says_when_the_other_handles_are_gone() {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("temp dir");
    let mesh = Mesh::create(dir.path(), bind(&key).await, "a")
        .await
        .expect("created");
    let held = mesh.clone();
    let waiting = {
        let mesh = mesh.clone();
        tokio::spawn(async move {
            mesh.released().await;
            mesh
        })
    };

    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());
    drop(held);
    drop(mesh);

    waiting
        .await
        .expect("released")
        .close()
        .await
        .expect("the only handle closes");
}

#[tokio::test]
async fn only_the_issued_ticket_works_and_only_once() {
    let a = create("a").await;
    let ticket = a
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let mut wrong = ticket.clone();
    wrong.secret = JoinSecret::generate();
    match join_with(&wrong, "x").await {
        Err(MeshError::Refused(message)) => assert_eq!(message, "ticket not valid"),
        other => panic!("wrong secret must be refused, got {:?}", other.map(|_| ())),
    }
    assert_eq!(a.mesh.devices().len(), 1);

    let _b = join_with(&ticket, "b").await.expect("first use works");
    let before = a.mesh.devices().len();
    let again = join_with(&ticket, "x").await;

    match again {
        Err(MeshError::Refused(message)) => assert_eq!(message, "ticket not valid"),
        other => panic!("second use must be refused, got {:?}", other.map(|_| ())),
    }

    assert_eq!(a.mesh.devices().len(), before);
}

#[tokio::test]
async fn two_joiners_racing_one_ticket_have_exactly_one_winner() {
    let a = create("a").await;
    let ticket = a
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let (x, y) = tokio::join!(join_with(&ticket, "x"), join_with(&ticket, "y"));
    assert_eq!(x.is_ok() as u8 + y.is_ok() as u8, 1);
    assert_eq!(a.mesh.devices().len(), 2);
}

#[tokio::test]
async fn an_expired_ticket_is_refused() {
    let a = create("a").await;
    let ticket = a
        .mesh
        .invite(DeviceKind::Desktop, Duration::ZERO)
        .await
        .expect("ticket");
    match join_with(&ticket, "late").await {
        Err(MeshError::Refused(message)) => assert_eq!(message, "ticket expired"),
        other => panic!("expired must be refused, got {:?}", other.map(|_| ())),
    }

    assert_eq!(a.mesh.devices().len(), 1);
}

#[tokio::test]
async fn a_used_ticket_stays_used_after_the_inviter_restarts() {
    let a = create("a").await;
    let ticket = a
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let _b = join_with(&ticket, "b").await.expect("first use works");
    let (key, dir) = a.stop().await;
    let a = reopen(key, dir).await;
    // The restarted endpoint listens elsewhere, so point the old ticket at it.
    let mut ticket = ticket;
    ticket.addr = a.router.endpoint().addr();
    assert!(matches!(
        join_with(&ticket, "x").await,
        Err(MeshError::Refused(_))
    ));
    assert_eq!(a.mesh.devices().len(), 2);
}

#[tokio::test]
async fn a_change_reaches_a_device_that_was_off_when_it_came_back() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&a.mesh, |m| online(m, b.id())).await;
    let (key, dir) = b.stop().await;
    until(&a.mesh, |m| {
        m.devices()
            .iter()
            .all(|d| d.device.kind != DeviceKind::Desktop || d.online == (d.device.id == a.id()))
    })
    .await;
    a.mesh
        .set(project("later"), Some(b"x".to_vec()))
        .await
        .expect("write");
    let b = reopen(key, dir).await;
    until(&b.mesh, |m| m.get(&project("later")).is_some()).await;
}

#[tokio::test]
async fn a_change_made_while_the_first_inviter_is_closed_still_spreads() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    let c = join(&a, DeviceKind::Desktop, "c").await;
    until(&b.mesh, |m| online(m, c.id())).await;
    until(&c.mesh, |m| online(m, b.id())).await;
    let a_id = a.id();
    let _ = a.stop().await;
    until(&b.mesh, |m| !online(m, a_id)).await;
    b.mesh
        .set(project("p"), Some(b"1".to_vec()))
        .await
        .expect("write");
    until(&c.mesh, |m| m.get(&project("p")).is_some()).await;
}

#[tokio::test]
async fn a_stranger_is_refused_on_the_peer_alpn() {
    let a = create("a").await;
    let stranger = bind(&SecretKey::generate()).await;
    let connection = stranger
        .connect(a.router.endpoint().addr(), PEER_ALPN)
        .await
        .expect("the handshake itself works");
    let reason = timeout(LIMIT, connection.closed()).await.expect("closed");
    assert!(reason.to_string().contains("not a member"), "{reason}");
    assert!(a.mesh.peer(stranger.id()).is_none());
    assert_eq!(a.mesh.devices().len(), 1);
}

#[tokio::test]
async fn a_node_cannot_mint_a_ticket() {
    let a = create("a").await;
    let n = join(&a, DeviceKind::Node, "n").await;
    let other = SecretKey::generate().public();
    assert!(matches!(
        n.mesh
            .invite(DeviceKind::Desktop, Duration::from_secs(60))
            .await,
        Err(MeshError::NotDesktop(_))
    ));
    assert!(matches!(
        n.mesh.remove(other).await,
        Err(MeshError::NotDesktop(_))
    ));
    assert!(matches!(
        n.mesh.set(project("p"), None).await,
        Err(MeshError::NotDesktop(_))
    ));
}

#[tokio::test]
async fn a_node_refuses_a_join_on_the_join_alpn() {
    let a = create("a").await;
    let n = join(&a, DeviceKind::Node, "n").await;
    let caller = bind(&SecretKey::generate()).await;
    let connection = caller
        .connect(n.router.endpoint().addr(), JOIN_ALPN)
        .await
        .expect("the handshake itself works");
    let reason = timeout(LIMIT, connection.closed()).await.expect("closed");
    assert!(reason.to_string().contains("not a desktop"), "{reason}");
    assert_eq!(n.mesh.devices().len(), 2);
}

#[tokio::test]
async fn a_node_ticket_does_not_make_a_desktop() {
    let a = create("a").await;
    let ticket = a
        .mesh
        .invite(DeviceKind::Node, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let mut lie = ticket.clone();
    lie.kind = DeviceKind::Desktop;
    let liar = join_with(&lie, "liar").await.expect("joins");
    let me = liar
        .mesh
        .devices()
        .into_iter()
        .find(|d| d.device.id == liar.id())
        .expect("listed");
    assert_eq!(me.device.kind, DeviceKind::Node);
    assert!(matches!(
        liar.mesh
            .invite(DeviceKind::Desktop, Duration::from_secs(60))
            .await,
        Err(MeshError::NotDesktop(_))
    ));
    assert!(liar.mesh.set(project("p"), None).await.is_err());
}

#[tokio::test]
async fn a_removed_device_is_cut_off_and_learns_why() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&b.mesh, |m| online(m, a.id())).await;
    let live = b.mesh.peer(a.id()).expect("connected to a");
    a.mesh.remove(b.id()).await.expect("a removes b");
    timeout(LIMIT, live.closed()).await.expect("cut off");
    until(&b.mesh, |m| {
        m.devices().iter().all(|d| d.device.id != b.id())
    })
    .await;
    assert!(matches!(
        b.mesh.set(project("p"), None).await,
        Err(MeshError::Removed(_))
    ));
    assert_eq!(a.mesh.devices().len(), 1);
    until(&a.mesh, |m| m.peer(b.id()).is_none()).await;
}

#[tokio::test]
async fn an_oversize_frame_closes_the_connection_and_the_mesh_goes_on() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    let (key, dir) = b.stop().await;
    let raw = bind(&key).await;
    let connection = raw
        .connect(a.router.endpoint().addr(), PEER_ALPN)
        .await
        .expect("connects");
    let (mut send, _recv) = connection.open_bi().await.expect("stream");
    send.write_all(&u32::MAX.to_be_bytes())
        .await
        .expect("write");
    timeout(LIMIT, connection.closed()).await.expect("closed");
    a.mesh
        .set(project("p"), Some(b"ok".to_vec()))
        .await
        .expect("still serving");
    drop(dir);
}

#[tokio::test]
async fn a_removed_device_that_comes_back_learns_it_was_removed() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    let b_id = b.id();
    let (key, dir) = b.stop().await;
    a.mesh.remove(b_id).await.expect("a removes b");
    let b = reopen(key, dir).await;
    until(&b.mesh, |m| m.devices().iter().all(|d| d.device.id != b_id)).await;
    assert!(matches!(
        b.mesh.set(project("p"), None).await,
        Err(MeshError::Removed(_))
    ));
}

/// Counts connections that reach the peer ALPN, then serves them.
#[derive(Clone, Debug)]
struct Counting {
    inner: MeshProtocol,
    seen: Arc<AtomicUsize>,
    tx: UnboundedSender<()>,
}

impl ProtocolHandler for Counting {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        self.seen.fetch_add(1, Ordering::SeqCst);
        self.tx.send(()).ok();
        self.inner.accept(connection).await
    }
}

#[tokio::test]
async fn a_removed_device_stops_dialing() {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("temp dir");
    let endpoint = bind(&key).await;
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "a")
        .await
        .expect("mesh");
    let (peer, join_protocol) = mesh.protocols();
    let (tx, mut rx) = unbounded_channel();
    let counting = Counting {
        inner: peer,
        seen: Default::default(),
        tx,
    };
    let router = Router::builder(endpoint)
        .accept(PEER_ALPN, counting.clone())
        .accept(JOIN_ALPN, join_protocol)
        .spawn();
    let a = Dev {
        mesh,
        router,
        key,
        dir,
    };
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&a.mesh, |m| online(m, b.id())).await;
    a.mesh.remove(b.id()).await.expect("removes");
    until(&b.mesh, |m| {
        m.devices().iter().all(|d| d.device.id != b.id())
    })
    .await;
    // Whatever was in flight lands first.
    while rx.try_recv().is_ok() {}
    let settled = counting.seen.load(Ordering::SeqCst);
    // Absence cannot be waited for: allow two full backoff steps.
    let again = timeout(Duration::from_millis(2500), async {
        while counting.seen.load(Ordering::SeqCst) == settled {
            rx.recv().await;
        }
    })
    .await;
    assert!(again.is_err(), "the removed device dialed again");
}

fn copy_dir(from: &Path, to: &Path) {
    create_dir_all(to).expect("mkdir");

    for entry in read_dir(from).expect("read dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            copy(entry.path(), target).expect("copy");
        }
    }
}

fn echo() -> StreamHandler {
    Arc::new(|mut stream: PeerStream| {
        Box::pin(async move {
            assert_eq!(stream.kind, DeviceKind::Desktop);
            let mut byte = [0u8; 1];

            if stream.recv.read_exact(&mut byte).await.is_ok() {
                stream.send.write_all(&byte).await.ok();
                stream.send.finish().ok();
                stream.send.stopped().await.ok();
            }
        })
    })
}

#[tokio::test]
async fn a_peers_extra_stream_reaches_the_handler() {
    let a = create("a").await;
    on_stream(&a.mesh, echo());
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&b.mesh, |m| online(m, a.id())).await;
    let conn = b.mesh.peer(a.id()).expect("connected");
    let (mut send, mut recv) = conn.open_bi().await.expect("stream");
    send.write_all(b"x").await.expect("write");
    let mut back = [0u8; 1];
    timeout(LIMIT, recv.read_exact(&mut back))
        .await
        .expect("answered")
        .expect("read");
    assert_eq!(&back, b"x");
}

#[tokio::test]
async fn a_peer_may_open_more_than_64_streams() {
    let a = create("a").await;
    let (entered, mut entries) = unbounded_channel();
    on_stream(
        &a.mesh,
        Arc::new(move |stream: PeerStream| {
            let entered = entered.clone();
            Box::pin(async move {
                entered.send(()).ok();
                // Hold the stream open until the connection goes.
                let _keep = stream;
                never::<()>().await;
            })
        }),
    );
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&b.mesh, |m| online(m, a.id())).await;
    let conn = b.mesh.peer(a.id()).expect("connected");
    let mut open = Vec::new();

    for _ in 0..70 {
        let (mut send, recv) = conn.open_bi().await.expect("stream");
        send.write_all(b"x").await.expect("write");
        open.push((send, recv));
    }

    for _ in 0..70 {
        timeout(LIMIT, entries.recv())
            .await
            .expect("entered")
            .expect("open");
    }
}

/// A stand-in for the node's `session()`.
async fn session(mut tx: LinkTx, mut rx: LinkRx) {
    let Ok(Some(open)) = rx.recv::<Open>().await else {
        return;
    };

    match open.protocol.as_str() {
        "echo/1" => {
            tx.send(&Opened::Ready {}).await.ok();

            if let Ok(Some(n)) = rx.recv::<u32>().await {
                tx.send(&(n + 1)).await.ok();
            }
        }
        "count/1" => {
            tx.send(&Opened::Ready {}).await.ok();

            if let Ok(Some(n)) = rx.recv::<u32>().await {
                for i in 0..n {
                    tx.send(&i).await.ok();
                }
            }
        }
        "stall/1" => {
            tx.send(&Opened::Ready {}).await.ok();

            if let Ok(Some(_)) = rx.recv::<u32>().await {
                tx.send(&7u32).await.ok();
                never::<()>().await;
            }
        }
        other => {
            let reason = format!("this node does not offer {other}");
            tx.send(&Opened::Refused { reason }).await.ok();
        }
    }
}

fn session_fn() -> SessionFn {
    Arc::new(|tx, rx| Box::pin(session(tx, rx)))
}

fn session_handler() -> StreamHandler {
    Arc::new(|stream: PeerStream| {
        Box::pin(async move {
            let (tx, rx) = link(stream.send, stream.recv);
            session(tx, rx).await;
        })
    })
}

async fn count(client: &PeerClient, n: u32) -> Vec<u32> {
    client
        .follow::<u32, u32>("count/1", &n)
        .await
        .expect("opened")
        .map(|item| item.expect("item"))
        .collect()
        .await
}

#[tokio::test]
async fn the_local_client_and_the_network_client_answer_alike() {
    let a = create("a").await;
    on_stream(&a.mesh, session_handler());
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&b.mesh, |m| online(m, a.id())).await;
    with_deadline(a.id(), &b.mesh).await.expect("online");
    let net = PeerClient::new(b.mesh.peer(a.id()).expect("raw mesh connection"));
    let local = PeerClient::local(session_fn());

    for client in [&net, &local] {
        let reply: u32 = client.call("echo/1", &41u32).await.expect("answered");
        assert_eq!(reply, 42);
        assert_eq!(count(client, 4).await, [0, 1, 2, 3]);
    }

    let refused = |client: &PeerClient| {
        let client = client.clone();
        async move {
            client
                .open("nope/1")
                .await
                .err()
                .expect("refused")
                .to_string()
        }
    };
    assert_eq!(refused(&net).await, refused(&local).await);
}

#[tokio::test]
async fn follow_ends_with_the_error_when_the_connection_drops() {
    let a = create("a").await;
    on_stream(&a.mesh, session_handler());
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&b.mesh, |m| online(m, a.id())).await;
    with_deadline(a.id(), &b.mesh).await.expect("online");
    let net = PeerClient::new(b.mesh.peer(a.id()).expect("raw mesh connection"));
    let mut items = Box::pin(net.follow::<u32, u32>("stall/1", &0).await.expect("opened"));
    let first = timeout(LIMIT, items.next()).await.expect("first item");
    assert_eq!(first.expect("an item").expect("ok"), 7);
    a.stop().await;
    let next = timeout(LIMIT, items.next()).await.expect("did not hang");
    assert!(matches!(next, Some(Err(_))), "{next:?}");
    assert!(timeout(LIMIT, items.next()).await.expect("ended").is_none());
}

#[tokio::test]
async fn a_removed_device_is_offline_at_once() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&a.mesh, |m| online(m, b.id())).await;
    a.mesh.remove(b.id()).await.expect("removed");
    pause();
    let start = Instant::now();
    with_deadline(b.id(), &a.mesh).await.expect_err("offline");
    assert_eq!(start.elapsed(), Duration::ZERO);
}

#[tokio::test]
async fn an_open_to_a_node_at_its_stream_cap_ends_within_the_open_timeout() {
    let a = create("a").await;
    on_stream(
        &a.mesh,
        Arc::new(|stream: PeerStream| {
            Box::pin(async move {
                let _keep = stream;
                never::<()>().await;
            })
        }),
    );
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&b.mesh, |m| online(m, a.id())).await;
    let conn = b.mesh.peer(a.id()).expect("connected");
    let mut held = Vec::new();

    for _ in 0..64 {
        let (mut send, recv) = conn.open_bi().await.expect("stream");
        send.write_all(b"x").await.expect("write");
        held.push((send, recv));
    }

    let client = PeerClient::new(conn.clone());
    pause();
    let start = Instant::now();
    let opened = timeout(Duration::from_secs(600), client.open("echo/1"))
        .await
        .expect("open returned by itself");
    assert!(opened.is_err());
    assert!(start.elapsed() <= OPEN_TIMEOUT + Duration::from_millis(2));
}

#[tokio::test]
async fn a_peer_client_reports_a_missing_link_as_a_link_error() {
    let a = create("a").await;
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&a.mesh, |m| online(m, b.id())).await;
    let gone = b.id();
    b.stop().await;
    until(&a.mesh, |m| !online(m, gone)).await;
    let client = PeerClient::over(a.mesh.clone(), gone);
    let err = client.open("echo/1").await.err().expect("not connected");
    assert!(matches!(err, MeshError::Link(_)), "{err:?}");
}

#[tokio::test]
async fn dropping_a_network_follow_reaches_the_session() {
    let (gone, mut gone_rx) = unbounded_channel();
    let a = create("a").await;
    on_stream(
        &a.mesh,
        Arc::new(move |stream: PeerStream| {
            let gone = gone.clone();
            Box::pin(async move {
                let (mut tx, mut rx) = link(stream.send, stream.recv);

                if rx.recv::<Open>().await.is_err() {
                    return;
                }

                tx.send(&Opened::Ready {}).await.ok();
                rx.recv::<u32>().await.ok();
                let mut i = 0u32;

                while tx.send(&i).await.is_ok() {
                    i = i.wrapping_add(1);
                }

                gone.send(()).ok();
            })
        }),
    );
    let b = join(&a, DeviceKind::Desktop, "b").await;
    until(&b.mesh, |m| online(m, a.id())).await;
    with_deadline(a.id(), &b.mesh).await.expect("online");
    let net = PeerClient::new(b.mesh.peer(a.id()).expect("raw mesh connection"));
    let mut items = Box::pin(net.follow::<u32, u32>("tick/1", &0).await.expect("opened"));
    items.next().await.expect("an item").expect("ok");
    drop(items);
    timeout(LIMIT, gone_rx.recv())
        .await
        .expect("the session noticed")
        .expect("signal");
}

#[tokio::test]
async fn a_stranger_may_not_send_more_than_a_small_join_request() {
    let a = create("a").await;
    let stranger = bind(&SecretKey::generate()).await;
    let connection = stranger
        .connect(a.router.endpoint().addr(), JOIN_ALPN)
        .await
        .expect("connects");
    let (mut send, _recv) = connection.open_bi().await.expect("stream");
    send.write_all(&5000u32.to_be_bytes()).await.expect("write");
    timeout(LIMIT, connection.closed()).await.expect("closed");
    assert_eq!(a.mesh.devices().len(), 1);
}

#[tokio::test]
async fn forgetting_also_removes_a_mesh_folder_from_before_the_move() {
    let dir = TempDir::new().expect("temp dir");
    let old = dir.path().join("mesh");
    create_dir_all(&old).expect("folder");
    std::fs::write(old.join("state.log"), b"credentials").expect("old file");
    Mesh::forget(dir.path())
        .await
        .expect("the mesh is forgotten");
    assert!(!old.exists());
}

/// Ticket text, with no network.
mod tickets {
    use beep_mesh::{DeviceKind, Invitation, JoinSecret, JoinTicket, ShortTicket, TicketError};
    use iroh::{EndpointAddr, SecretKey};
    use iroh_tickets::Ticket;

    fn ticket() -> JoinTicket {
        let key = SecretKey::generate();
        JoinTicket {
            mesh: key.public(),
            addr: EndpointAddr::new(key.public()),
            kind: DeviceKind::Node,
            secret: JoinSecret::generate(),
            expires_ms: 1_700_000_000_000,
            temporary: false,
            observer: false,
        }
    }

    #[test]
    fn a_ticket_reads_back_from_its_text() {
        let t = ticket();
        let text = t.encode_string();
        assert!(text.starts_with("beepjoin"));
        let back = JoinTicket::decode_string(&text).unwrap();
        assert_eq!(back.mesh, t.mesh);
        assert_eq!(back.addr, t.addr);
        assert_eq!(back.kind, t.kind);
        assert_eq!(back.expires_ms, t.expires_ms);
        assert!(back.secret.verify(&t.secret));
    }

    #[test]
    fn a_temporary_ticket_reads_back_and_an_older_one_is_not_temporary() {
        let t = JoinTicket {
            temporary: true,
            ..ticket()
        };
        let back = JoinTicket::decode_string(&t.encode_string()).unwrap();
        assert!(back.temporary);
        // A ticket from before both flags: the same array without its last two elements.
        let mut bytes = rmp_serde::to_vec(&ticket()).expect("encodes");
        assert_eq!(bytes[0], 0x97, "seven fields");
        bytes[0] = 0x95;
        bytes.truncate(bytes.len() - 2);
        let old: JoinTicket = beep_proto::lenient::from_slice(&bytes).expect("reads");
        assert!(!old.temporary);
        assert!(!old.observer);
    }

    #[test]
    fn an_old_ticket_says_so() {
        // Postcard-era tickets are `beepjoin` followed by base32.
        assert_eq!(
            JoinTicket::parse("beepjoinabcdefghijklmnop").unwrap_err(),
            TicketError::Old
        );
        assert_eq!(
            JoinTicket::parse("beepjoin2abcdefg").unwrap_err(),
            TicketError::Old
        );
        assert_eq!(
            JoinTicket::parse("hello").unwrap_err(),
            TicketError::Unreadable
        );
        let text = ticket().encode_string();
        assert!(JoinTicket::parse(&format!(" {text}\n")).is_ok());
    }

    #[test]
    fn an_invitation_reads_a_short_or_a_full_ticket() {
        let full = ticket().encode_string();
        let short = ShortTicket::from(&ticket()).encode_string();
        assert!(short.starts_with("beepjoin3"));
        assert!(short.len() < full.len());

        for text in [&short, &short.to_ascii_uppercase(), &full] {
            assert!(text.parse::<Invitation>().is_ok(), "{text}");
        }

        assert!(matches!(
            "hello".parse::<Invitation>(),
            Err(TicketError::Unreadable)
        ));
    }

    #[test]
    fn a_ticket_expires_at_its_deadline() {
        let t = ticket();
        assert!(!t.expired(t.expires_ms - 1));
        assert!(t.expired(t.expires_ms));
    }

    #[test]
    fn a_tickets_debug_hides_the_secret() {
        let t = ticket();
        // The secret is written as `bin`: two header bytes, then the 32 bytes.
        let encoded = rmp_serde::to_vec(&t.secret).expect("encodes");
        let secret = &encoded[2..];
        assert_eq!(secret.len(), 32);
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let shown = format!("{t:?} {:?}", t.secret);
        assert!(!shown.contains(&hex));
        assert!(!shown.contains(&format!("{secret:?}")));
    }
}

/// `PeerClient::local`: the node in this process, no network.
mod local_client {
    use beep_mesh::{PeerClient, SessionFn};
    use beep_proto::node::{LinkRx, LinkTx, Open, Opened};
    use futures::StreamExt;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
    use tokio::time::timeout as within;

    /// Sends until the caller is gone, then says so.
    async fn tick(mut tx: LinkTx, mut rx: LinkRx, gone: UnboundedSender<()>) {
        if rx.recv::<Open>().await.is_err() {
            return;
        }

        tx.send(&Opened::Ready {}).await.ok();
        rx.recv::<u32>().await.ok();
        let mut i = 0u32;

        while tx.send(&i).await.is_ok() {
            i = i.wrapping_add(1);
        }

        gone.send(()).ok();
    }

    #[tokio::test]
    async fn dropping_a_local_follow_reaches_the_session() {
        let (gone, mut gone_rx) = unbounded_channel();
        let session: SessionFn = Arc::new(move |tx, rx| Box::pin(tick(tx, rx, gone.clone())));
        let client = PeerClient::local(session);
        let mut items = Box::pin(
            client
                .follow::<u32, u32>("tick/1", &0)
                .await
                .expect("opened"),
        );
        items.next().await.expect("an item").expect("ok");
        drop(items);
        within(Duration::from_secs(60), gone_rx.recv())
            .await
            .expect("the session noticed")
            .expect("signal");
    }

    /// A node that answers `Open` only after it read the request, as a slow
    /// link makes it look: a call that waits for the answer before sending
    /// the request never finishes.
    async fn eager(mut tx: LinkTx, mut rx: LinkRx) {
        let Ok(Some(_)) = rx.recv::<Open>().await else {
            return;
        };
        let Ok(Some(n)) = rx.recv::<u32>().await else {
            return;
        };
        tx.send(&Opened::Ready {}).await.ok();
        tx.send(&(n + 1)).await.ok();
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_sends_its_request_right_behind_open() {
        let client = PeerClient::local(Arc::new(|tx, rx| Box::pin(eager(tx, rx))));
        let reply = client
            .call_within::<u32, u32>(Duration::from_secs(5), "eager/1", &41)
            .await;
        assert_eq!(reply.expect("answered"), 42);
    }
}

#[tokio::test]
async fn observer_phones_stay_members_but_never_become_hosts() {
    let desktop = create("Desktop").await;
    let node = join(&desktop, DeviceKind::Node, "Build box").await;
    let ticket = desktop
        .mesh
        .invite_observer(Duration::from_secs(300))
        .await
        .unwrap();
    assert!(ticket.observer);
    let phone = join_with(&ticket, "Phone").await.unwrap();
    let phone_id = phone.id();
    assert!(desktop.mesh.is_member(phone_id));
    assert!(desktop.mesh.is_observer(phone_id));
    until(&node.mesh, |mesh| mesh.is_observer(phone_id)).await;
    until(&phone.mesh, |mesh| mesh.is_observer(phone_id)).await;

    for mesh in [&desktop.mesh, &node.mesh, &phone.mesh] {
        assert!(
            mesh.machines()
                .iter()
                .any(|status| status.device.id == phone_id)
        );
        assert!(
            !mesh
                .code_hosts()
                .iter()
                .any(|status| status.device.id == phone_id)
        );
    }
    // Controllers still save shared settings and reach hosts.
    let key = Key::Group("example".into());
    phone
        .mesh
        .set(key.clone(), Some(b"shared".to_vec()))
        .await
        .unwrap();
    until(&node.mesh, |mesh| mesh.get(&key).is_some()).await;
    let (phone_key, phone_dir) = phone.stop().await;
    until(&desktop.mesh, |mesh| !online(mesh, phone_id)).await;
    assert!(
        !desktop
            .mesh
            .code_hosts()
            .iter()
            .any(|status| status.device.id == phone_id)
    );
    let phone = reopen(phone_key, phone_dir).await;
    assert!(phone.mesh.is_observer(phone_id));
    assert!(
        !phone
            .mesh
            .code_hosts()
            .iter()
            .any(|status| status.device.id == phone_id)
    );
    let (desktop_key, desktop_dir) = desktop.stop().await;
    let desktop = reopen(desktop_key, desktop_dir).await;
    assert!(desktop.mesh.is_observer(phone_id));
    assert_eq!(desktop.mesh.code_hosts().len(), 2);
}

#[tokio::test]
async fn companion_nodes_stay_observers_without_admin_rights() {
    let desktop = create("Desktop").await;
    let node = join(&desktop, DeviceKind::Node, "Build box").await;
    let ticket = desktop
        .mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .unwrap();
    assert!(ticket.observer);
    assert_eq!(ticket.kind, DeviceKind::Node);

    let companion = join_with(&ticket, "Companion").await.unwrap();
    let companion_id = companion.id();
    assert!(desktop.mesh.is_member(companion_id));
    assert!(desktop.mesh.is_observer(companion_id));
    assert!(desktop.mesh.is_companion(companion_id));
    until(&node.mesh, |mesh| mesh.is_companion(companion_id)).await;
    until(&companion.mesh, |mesh| mesh.is_companion(companion_id)).await;

    for mesh in [&desktop.mesh, &node.mesh, &companion.mesh] {
        assert!(mesh.inventory().iter().any(|device| matches!(
            device,
            beep_mesh::machine::Device::Companion(status) if status.device.id == companion_id
        )));
        assert!(
            !mesh
                .code_hosts()
                .iter()
                .any(|status| status.device.id == companion_id)
        );
    }

    // Companions have no controller or mesh-admin write authority.
    assert!(
        companion
            .mesh
            .set(Key::Group("denied".into()), Some(b"nope".to_vec()))
            .await
            .is_err()
    );
    assert!(companion.mesh.remove(node.id()).await.is_err());
    assert!(
        companion
            .mesh
            .invite_companion(Duration::from_secs(60))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_non_host_desktop_keeps_controller_authority_and_can_host_again() {
    let desktop = create("Controller").await;
    let node = join(&desktop, DeviceKind::Node, "Build box").await;
    let id = desktop.id();
    desktop.mesh.set_desktop_hosting(false).await.unwrap();
    until(&node.mesh, |mesh| mesh.is_desktop_observer(id)).await;

    for mesh in [&desktop.mesh, &node.mesh] {
        assert!(mesh.is_observer(id));
        assert!(mesh.inventory().iter().any(|device| matches!(
            device,
            beep_mesh::machine::Device::Desktop(status) if status.device.id == id
        )));
        assert!(
            !mesh
                .code_hosts()
                .iter()
                .any(|status| status.device.id == id)
        );
    }

    let key = Key::Group("example".into());
    desktop
        .mesh
        .set(key.clone(), Some(b"shared".to_vec()))
        .await
        .unwrap();
    until(&node.mesh, |mesh| mesh.get(&key).is_some()).await;
    desktop
        .mesh
        .invite_observer(Duration::from_secs(300))
        .await
        .unwrap();

    let (secret, dir) = desktop.stop().await;
    let desktop = reopen(secret, dir).await;
    assert!(desktop.mesh.is_desktop_observer(id));
    desktop.mesh.set_desktop_hosting(true).await.unwrap();
    until(&node.mesh, |mesh| !mesh.is_observer(id)).await;

    for mesh in [&desktop.mesh, &node.mesh] {
        assert!(
            mesh.code_hosts()
                .iter()
                .any(|status| status.device.id == id)
        );
    }
}

#[tokio::test]
async fn two_set_if_new_at_once_write_only_the_first() {
    let dev = create("desktop").await;
    let key = project("acme/once");
    let (a, b) = tokio::join!(
        dev.mesh.set_if_new(key.clone(), b"first".to_vec()),
        dev.mesh.set_if_new(key.clone(), b"second".to_vec()),
    );
    let wrote = [a.expect("first call"), b.expect("second call")];

    assert_eq!(wrote.iter().filter(|w| **w).count(), 1);
    assert_eq!(dev.mesh.get(&key), Some(b"first".to_vec()));
}

#[tokio::test]
async fn a_swap_writes_only_over_what_was_read_deletes_included() {
    let dev = create("desktop").await;
    let key = project("acme/swapped");
    let held = dev.mesh.held(&key).await.expect("read");
    assert_eq!((held.value.as_deref(), held.stamp), (None, None));
    assert!(
        dev.mesh
            .swap(key.clone(), &held, Some(b"first".to_vec()))
            .await
            .expect("written")
    );
    // What was read before that write is stale.
    assert!(
        !dev.mesh
            .swap(key.clone(), &held, Some(b"second".to_vec()))
            .await
            .expect("answered")
    );
    let first = dev.mesh.held(&key).await.expect("read");
    dev.mesh.set(key.clone(), None).await.expect("deleted");
    assert!(
        !dev.mesh
            .swap(key.clone(), &first, None)
            .await
            .expect("answered")
    );
    // A create after a delete goes by the delete's stamp.
    let deleted = dev.mesh.held(&key).await.expect("read");
    assert!(deleted.value.is_none() && deleted.stamp.is_some());
    assert!(
        dev.mesh
            .swap(key.clone(), &deleted, Some(b"again".to_vec()))
            .await
            .expect("written")
    );
    let again = dev.mesh.held(&key).await.expect("read");
    assert!(
        dev.mesh
            .swap(key.clone(), &again, None)
            .await
            .expect("deleted")
    );
    assert_eq!(dev.mesh.get(&key), None);
}

type StreamHandler =
    Arc<dyn Fn(PeerStream) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Runs `handler` for each stream a peer opens on `mesh`.
fn on_stream(mesh: &Mesh, handler: StreamHandler) {
    let mut incoming = mesh.incoming();

    tokio::spawn(async move {
        while let Some(stream) = incoming.recv().await {
            tokio::spawn(handler(stream));
        }
    });
}

/// An address lookup that finds nothing the first `missing` times it is asked, as the public one
/// does for a device that has only just started.
#[derive(Debug)]
struct Late {
    missing: usize,
    found: EndpointInfo,
    asked: Arc<AtomicUsize>,
}

impl AddressLookup for Late {
    fn resolve(
        &self,
        _: EndpointId,
    ) -> Option<futures::stream::BoxStream<'static, Result<LookupItem, LookupError>>> {
        let found = (self.asked.fetch_add(1, Ordering::SeqCst) >= self.missing)
            .then(|| Ok(LookupItem::new(self.found.clone(), "late", None)));

        Some(futures::stream::iter(found).boxed())
    }
}

/// A short ticket of `from`, which names only its id, redeemed on `endpoint`.
async fn redeem_short(from: &Dev, endpoint: Endpoint) -> Result<Mesh, MeshError> {
    let ticket = from
        .mesh
        .invite(DeviceKind::Node, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let invite: Invitation = ShortTicket::from(&ticket)
        .encode_string()
        .parse()
        .expect("reads");
    let dir = TempDir::new().expect("temp dir");

    timeout(LIMIT, Mesh::join(dir.path(), endpoint, invite, "Box"))
        .await
        .expect("the join ends")
}

async fn bind_with(lookup: Late) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .transport_config(transport_config())
        .address_lookup(lookup)
        .bind()
        .await
        .expect("endpoint binds")
}

#[tokio::test]
async fn a_join_waits_for_a_desktop_that_has_not_published_its_address() {
    let studio = create("Studio").await;
    let asked = Arc::new(AtomicUsize::new(0));
    let lookup = Late {
        missing: 2,
        found: studio.router.endpoint().addr().into(),
        asked: asked.clone(),
    };

    let joined = redeem_short(&studio, bind_with(lookup).await).await;

    assert!(joined.is_ok(), "{:?}", joined.err());
    assert!(asked.load(Ordering::SeqCst) >= 3);
}

#[tokio::test]
async fn a_join_that_never_finds_the_desktop_says_so() {
    let studio = create("Studio").await;
    let lookup = Late {
        missing: usize::MAX,
        found: studio.router.endpoint().addr().into(),
        asked: Arc::default(),
    };
    let started = Instant::now();

    let joined = redeem_short(&studio, bind_with(lookup).await).await;

    let Err(error) = joined else {
        panic!("joined with no desktop to find");
    };
    let said = error.to_string();
    assert!(said.contains("No addressing information"), "{said}");
    assert!(started.elapsed() >= Duration::from_secs(10), "{said}");
}

#[tokio::test]
async fn a_join_with_no_way_to_look_up_the_desktop_fails_at_once() {
    let studio = create("Studio").await;
    let started = Instant::now();

    let joined = redeem_short(&studio, bind(&SecretKey::generate()).await).await;

    let Err(error) = joined else {
        panic!("joined with no desktop to find");
    };
    let said = error.to_string();
    assert!(said.contains("No addressing information"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5), "{said}");
}

/// A desktop's join handler that answers late, as one across a slow link does.
#[derive(Debug)]
struct Slow(JoinProtocol, Duration);

impl ProtocolHandler for Slow {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        tokio::time::sleep(self.1).await;
        self.0.accept(conn).await
    }
}

/// The search and the exchange have a limit each: a desktop found late still gets its answer
/// through, and the joiner is not left out of a mesh that lists it.
#[tokio::test]
async fn a_join_that_found_the_desktop_late_still_has_time_for_its_answer() {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("temp dir");
    let endpoint = bind(&key).await;
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "Studio")
        .await
        .expect("mesh is created");
    let router = Router::builder(endpoint)
        .accept(JOIN_ALPN, Slow(mesh.protocols().1, Duration::from_secs(5)))
        .spawn();
    let studio = Dev {
        mesh,
        router,
        key,
        dir,
    };
    // Found after about 12 s, and answered 5 s after that.
    let lookup = Late {
        missing: 24,
        found: studio.router.endpoint().addr().into(),
        asked: Arc::default(),
    };

    let joined = redeem_short(&studio, bind_with(lookup).await).await;

    assert!(joined.is_ok(), "{:?}", joined.err());
    assert!(
        studio
            .mesh
            .devices()
            .iter()
            .any(|status| status.device.name == "Box")
    );
}

#[tokio::test]
async fn a_join_that_found_an_address_that_never_answers_does_not_say_none_was_found() {
    let studio = create("Studio").await;
    // Bound and never read, so the handshake hangs.
    let silent = UdpSocket::bind("127.0.0.1:0").expect("a socket");
    let address =
        EndpointAddr::new(studio.id()).with_ip_addr(silent.local_addr().expect("an address"));
    // Found after about 8 s, so the hang outlasts the search.
    let lookup = Late {
        missing: 16,
        found: address.into(),
        asked: Arc::default(),
    };

    let joined = redeem_short(&studio, bind_with(lookup).await).await;

    let Err(error) = joined else {
        panic!("joined over an address that never answers");
    };
    let said = error.to_string();
    assert!(said.contains("timed out"), "{said}");
    assert!(!said.contains("No addressing information"), "{said}");
}
