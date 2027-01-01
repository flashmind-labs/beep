//! Real iroh endpoints on loopback, relays off. Waits ride on `updates()`
//! and outer timeouts; nothing sleeps.

use beep_mesh::{
    DeviceKind, Invitation, JOIN_ALPN, JoinSecret, JoinTicket, Key, Mesh, MeshError, PEER_ALPN,
    ShortTicket, transport_config,
};
use beep_proto::watched;
use futures::StreamExt;
use iroh::address_lookup::{AddressLookup, EndpointInfo, Error as LookupError, Item as LookupItem};
use iroh::endpoint::presets;
use iroh::protocol::Router;
use iroh::{Endpoint, EndpointId, SecretKey};
use iroh_tickets::Ticket;
use std::fs::{copy, create_dir_all, read_dir};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tempfile::TempDir;
use tokio::time::timeout;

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

/// Where the old mesh can be neither deleted nor moved, the swap would fail once the ticket
/// is spent: the join fails before.
#[cfg(unix)]
#[tokio::test]
async fn a_join_that_cannot_finish_leaves_its_ticket_unspent() {
    use std::os::unix::fs::PermissionsExt;

    let studio = create("Studio").await;
    let ticket = studio
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let (key, dir) = create("Laptop").await.stop().await;
    let held = dir.path().join("mesh2.old").join("held");
    std::fs::create_dir_all(&held).expect("made");
    std::fs::write(held.join("file"), b"open elsewhere").expect("written");
    let mode = |folder: &std::path::Path, mode| {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).expect("set")
    };
    mode(&held, 0o500);
    mode(dir.path(), 0o500);

    let refused = Mesh::join_replacing_lone(dir.path(), bind(&key).await, &ticket, "Laptop").await;
    mode(dir.path(), 0o700);
    mode(&held, 0o700);

    assert!(refused.is_err());
    Mesh::join_replacing_lone(dir.path(), bind(&key).await, &ticket, "Laptop")
        .await
        .expect("the same ticket still joins");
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
async fn a_ticket_that_is_wrong_expired_or_used_is_refused() {
    let a = create("a").await;
    let ticket = a
        .mesh
        .invite(DeviceKind::Desktop, Duration::from_secs(3600))
        .await
        .expect("ticket");
    let expired = a
        .mesh
        .invite(DeviceKind::Desktop, Duration::ZERO)
        .await
        .expect("ticket");
    let mut wrong = ticket.clone();
    wrong.secret = JoinSecret::generate();
    refused(&wrong, "ticket not valid").await;
    refused(&expired, "ticket expired").await;
    assert_eq!(a.mesh.devices().len(), 1);

    let _b = join_with(&ticket, "b").await.expect("first use works");
    refused(&ticket, "ticket not valid").await;
    assert_eq!(a.mesh.devices().len(), 2);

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

async fn refused(ticket: &JoinTicket, why: &str) {
    match join_with(ticket, "x").await {
        Err(MeshError::Refused(message)) => assert_eq!(message, why),
        other => panic!("{why}: must be refused, got {:?}", other.map(|_| ())),
    }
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
async fn a_node_mints_no_ticket_and_takes_no_join() {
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

/// Ticket text, with no network.
mod tickets {
    use beep_mesh::{DeviceKind, JoinSecret, JoinTicket};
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

    // A node that joins later must never hold the companion without its observer flag.
    let late = join(&desktop, DeviceKind::Node, "Late box").await;
    assert!(
        late.mesh.is_member(node.id()),
        "the welcome names the other nodes"
    );
    assert!(!late.mesh.is_member(companion_id) || late.mesh.is_observer(companion_id));
    until(&late.mesh, |mesh| mesh.is_companion(companion_id)).await;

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
async fn a_new_device_learns_a_node_added_by_a_desktop_removed_since() {
    let studio = create("Studio").await;
    let laptop = join(&studio, DeviceKind::Desktop, "Laptop").await;
    until(&studio.mesh, |mesh| mesh.is_member(laptop.id())).await;
    let node = join(&laptop, DeviceKind::Node, "Build box").await;
    until(&studio.mesh, |mesh| mesh.is_member(node.id())).await;
    let ticket = laptop
        .mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("a ticket");
    let companion = join_with(&ticket, "Companion").await.expect("joins").id();
    until(&studio.mesh, |mesh| mesh.is_companion(companion)).await;
    studio.mesh.remove(laptop.id()).await.expect("removed");

    let late = join(&studio, DeviceKind::Desktop, "Late").await;
    assert!(late.mesh.is_member(node.id()));
    // The removed desktop's companion is never a full node: it is not learned at all.
    assert!(!late.mesh.is_member(companion));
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
