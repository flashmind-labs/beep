use super::*;
use crate::link::peers::Peers;
use beep_mesh::transport_config;
use beep_proto::node::mesh_state::{Credential, Place, ProjectRecord, ProjectSyncSettings};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::presets};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

#[tokio::test]
async fn the_master_pause_applies_to_all_projects_and_ignored_datasets() {
    use beep_proto::node::sync::IgnoredSync;
    let (mesh, _dir) = lone_mesh().await;
    let me = mesh.me();
    place(&mesh, "acme/widget", me, "/srv/project").await;
    let spec = SyncSpec {
        folders: [(me, "/srv/project".into())].into(),
        ignored: IgnoredSync {
            enabled: true,
            folders: vec!["assets".into()],
        },
        ..SyncSpec::default()
    };
    mesh.set(
        Key::Sync("acme/widget".into()),
        Some(spec.to_bytes().unwrap()),
    )
    .await
    .unwrap();
    let mut specs = BTreeMap::new();
    assert!(projects(&mesh, me, &mut specs).iter().all(|p| !p.paused));
    mesh.set(
        Key::ProjectSync,
        Some(
            ProjectSyncSettings {
                enabled: false,
                ..ProjectSyncSettings::default()
            }
            .to_bytes()
            .unwrap(),
        ),
    )
    .await
    .unwrap();
    let configured = projects(&mesh, me, &mut specs);
    assert_eq!(configured.len(), 2);
    assert!(configured.iter().all(|p| p.paused));
    mesh.set(
        Key::ProjectSync,
        Some(ProjectSyncSettings::default().to_bytes().unwrap()),
    )
    .await
    .unwrap();
    assert!(projects(&mesh, me, &mut specs).iter().all(|p| !p.paused));
}

#[tokio::test]
async fn selected_ignored_folders_are_independent_datasets_with_the_same_peers_and_pause() {
    use beep_proto::node::sync::IgnoredSync;
    let (mesh, _dir) = lone_mesh().await;
    let me = mesh.me();
    place(&mesh, "acme/widget", me, "/srv/project").await;
    let spec = SyncSpec {
        folders: [(me, "/srv/project".to_owned())].into(),
        paused: true,
        rules: String::new(),
        ignored: IgnoredSync {
            enabled: true,
            folders: vec!["assets/models".into()],
        },
    };
    mesh.set(
        Key::Sync("acme/widget".into()),
        Some(spec.to_bytes().unwrap()),
    )
    .await
    .unwrap();
    let configured = projects(&mesh, me, &mut BTreeMap::new());
    assert_eq!(configured.len(), 2);
    assert_eq!(configured[0].name, "acme/widget");
    assert_eq!(
        configured[1].name,
        ignored_project("acme/widget", "assets/models")
    );
    assert_eq!(configured[1].folder, "/srv/project/assets/models");
    assert!(configured.iter().all(|p| p.paused));
}

async fn lone_mesh() -> (Mesh, TempDir) {
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let mesh = Mesh::create(dir.path(), endpoint, "desktop")
        .await
        .expect("the mesh is made");
    (mesh, dir)
}

#[tokio::test]
async fn an_api_key_in_the_mesh_reaches_the_processes() {
    let (mesh, _dir) = lone_mesh().await;
    let env = |name: &str| {
        Credential::Env(beep_proto::node::EnvSecret {
            name: name.to_owned(),
            value: beep_proto::SecretText::new("placeholder"),
        })
    };
    for (id, value) in [
        (
            "key.1.openrouter",
            env(beep_proto::ApiKey::OpenRouter.env_var()),
        ),
        ("gh.2.octo", env(beep_proto::GITHUB_ENV_VAR)),
    ] {
        let bytes = value.to_bytes().expect("a credential encodes");
        mesh.set(Key::Credential(id.to_owned()), Some(bytes))
            .await
            .expect("the credential is set");
    }
    let names: Vec<String> = credentials(&mesh)
        .env
        .into_iter()
        .map(|secret| secret.name)
        .collect();
    assert_eq!(names, [beep_proto::GITHUB_ENV_VAR, "OPENROUTER_API_KEY"]);
}

fn config(agent: &str, program: Option<&str>) -> HarnessConfig {
    HarnessConfig {
        program: program.map(ToOwned::to_owned),
        ..HarnessConfig::new(agent)
    }
}

#[test]
fn a_program_path_reaches_only_the_device_it_is_for() {
    let named = || {
        vec![
            ("codex".to_owned(), config("codex", None)),
            (
                "codex/mac".to_owned(),
                config("codex", Some("/Users/a/bin/codex")),
            ),
            (
                "codex/linux".to_owned(),
                config("codex", Some("/usr/local/bin/codex")),
            ),
        ]
    };
    let on_linux = harnesses_for("linux", named());
    assert_eq!(on_linux.len(), 1);
    assert_eq!(on_linux[0].program.as_deref(), Some("/usr/local/bin/codex"));
    let elsewhere = harnesses_for("windows", named());
    assert_eq!(elsewhere.len(), 1);
    assert_eq!(elsewhere[0].program, None);
    // A path left in the shared value is nobody's.
    let stray = vec![(
        "codex".to_owned(),
        config("codex", Some("/Users/a/bin/codex")),
    )];
    assert_eq!(harnesses_for("linux", stray)[0].program, None);
}

#[tokio::test]
async fn instructions_use_the_latest_saved_version_including_an_empty_one() {
    let (mesh, _dir) = lone_mesh().await;
    assert_eq!(instructions(&mesh), None);
    for (key, saved_ms, text) in [
        ("1.a", 1, "Old text"),
        ("2.a", 2, "New text"),
        ("2.b", 2, ""),
    ] {
        let saved = SavedVersion {
            text: text.into(),
            note: String::new(),
            saved_ms,
        };
        mesh.set(
            Key::InstructionVersion(key.into()),
            Some(saved.to_bytes().unwrap()),
        )
        .await
        .unwrap();
        assert_eq!(instructions(&mesh).as_deref(), Some(text));
    }
}

/// What `run` holds of the follower set: its task, once it is started.
fn following(peers: &Peers) -> Option<tokio::task::Id> {
    crate::lock(&peers.inner.follower)
        .as_ref()
        .map(|follower| follower.abort_handle().id())
}

/// Waits, in the test's own time, for the follower set to change from `was`.
async fn changed_from(peers: &Peers, was: Option<tokio::task::Id>) -> Option<tokio::task::Id> {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let now = following(peers);

            if now != was {
                return now;
            }

            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the follower set changed")
}

#[tokio::test]
async fn the_follower_set_starts_on_install_restarts_on_transfers_and_ends_on_leave() {
    use crate::files::{Folders, syncthing::Syncthing};
    use crate::link::Offers;

    let dir = TempDir::new().expect("a temp folder");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .expect("the mesh is made");
    let peers = Peers::new(Offers::default().bound(&endpoint, dir.path(), "box")).await;
    assert!(following(&peers).is_none());

    peers.install(mesh);
    let started = changed_from(&peers, None).await;
    assert!(started.is_some());

    let transfers = crate::files::transfer::Transfers::start_with(
        &endpoint,
        &dir.path().join("blobs"),
        Folders::new(&[]),
        Syncthing::at(vec![dir.path().join("syncthing")], None),
    )
    .await
    .expect("the transfers start");
    peers.serve_transfers(transfers.clone());
    let restarted = changed_from(&peers, started).await;
    assert!(restarted.is_some());

    peers.leave().await;
    assert!(following(&peers).is_none());
    transfers.shutdown().await.expect("the transfers stop");
}

#[tokio::test]
async fn flsh_settings_in_the_mesh_are_written_to_disk_without_starting_a_session() {
    use crate::agents::{AgentKind, Parts, skills::Skills};
    use crate::link::Offers;
    use crate::machine::provision::Provision;
    use beep_proto::{FlshAutoCompact, FlshModelRule};

    let dir = TempDir::new().expect("a temp folder");
    let home = TempDir::new().expect("a temp home");
    let flsh_dir = TempDir::new().expect("a temp flsh dir");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("the endpoint binds");
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .expect("the mesh is made");
    let me = mesh.me();

    mesh.set(
        Key::Harness(format!("flsh/{me}")),
        Some(
            HarnessConfig {
                home: Some(flsh_dir.path().display().to_string()),
                ..HarnessConfig::new("flsh")
            }
            .to_bytes()
            .unwrap(),
        ),
    )
    .await
    .unwrap();

    let flsh_kind = AgentKind {
        name: "flsh".into(),
        program: "flsh".into(),
        args: vec!["acp".into()],
        ..AgentKind::default()
    };
    let parts = Parts {
        kinds: vec![flsh_kind],
        ..Parts::default()
    };
    let mut bound =
        Offers::local(parts, Provision::new(dir.path())).bound(&endpoint, dir.path(), "box");
    bound.skills = Skills::under(home.path().to_path_buf());
    let peers = Peers::new(bound).await;
    peers.install(mesh.clone());

    let updated = FlshSettings {
        zdr: Some(true),
        models: vec![FlshModelRule {
            model: "openrouter:vendor/model".parse().unwrap(),
            autocompact: FlshAutoCompact {
                enabled: true,
                tokens: None,
            },
            inherits_compaction: true,
            quantizations: Some(Vec::new()),
            only: Some(vec!["cloudflare".into()]),
        }],
        ..FlshSettings::default()
    };
    mesh.set(Key::Flsh, Some(updated.to_bytes().unwrap()))
        .await
        .unwrap();

    let config_path = flsh_dir.path().join("config.toml");
    let written = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&config_path)
                && text.contains("cloudflare")
            {
                return text;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("flsh config.toml updated from mesh");

    assert!(written.contains("zdr = true"), "{written}");
    assert!(written.contains("\"vendor/model\" = []"), "{written}");
    peers.leave().await;
}

/// `machine`'s checkout of `project`, as a desktop writes it.
async fn place(mesh: &Mesh, project: &str, machine: EndpointId, folder: &str) {
    let place = Place {
        folder: folder.to_owned(),
        imported_ms: 1,
        fork: None,
    };
    mesh.set(
        Key::Project(format!("{project}/{machine}")),
        Some(place.to_bytes().expect("encodes")),
    )
    .await
    .expect("written");
}

/// Another node of `mesh`, joined as one is.
async fn joined_node(mesh: &Mesh) -> (Mesh, iroh::protocol::Router, TempDir) {
    use beep_mesh::{DeviceKind, JOIN_ALPN, PEER_ALPN};
    let ticket = mesh
        .invite(DeviceKind::Node, std::time::Duration::from_secs(60))
        .await
        .expect("a ticket");
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = loopback().await;
    let joined = Mesh::join(dir.path(), endpoint.clone(), &ticket, "node")
        .await
        .expect("joins");
    let (peer, join) = joined.protocols();
    let router = iroh::protocol::Router::builder(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();

    (joined, router, dir)
}

async fn loopback() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .expect("loopback")
        .bind()
        .await
        .expect("the endpoint binds")
}

/// A desktop's mesh whose router serves it, so nodes can join.
async fn desktop_mesh() -> (Mesh, iroh::protocol::Router, TempDir) {
    use beep_mesh::{JOIN_ALPN, PEER_ALPN};
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = loopback().await;
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .expect("the mesh is made");
    let (peer, join) = mesh.protocols();
    let router = iroh::protocol::Router::builder(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();

    (mesh, router, dir)
}

async fn sync_record(mesh: &Mesh, project: &str, folders: &[(EndpointId, &str)]) {
    let spec = SyncSpec {
        folders: folders
            .iter()
            .map(|(id, folder)| (*id, (*folder).to_owned()))
            .collect(),
        ..SyncSpec::default()
    };
    mesh.set(
        Key::Sync(project.to_owned()),
        Some(spec.to_bytes().expect("encodes")),
    )
    .await
    .expect("written");
}

/// What the node's sync set holds of `mesh` for `me`: each project's folder and peers.
fn set_of(mesh: &Mesh, me: EndpointId) -> Vec<(String, Vec<EndpointId>)> {
    projects(mesh, me, &mut BTreeMap::new())
        .into_iter()
        .map(|project| {
            (
                project.folder,
                project.peers.iter().map(|peer| peer.id).collect(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_machine_syncs_only_with_a_checkout_and_only_with_machines_that_have_one() {
    let (mesh, _router, _dir) = desktop_mesh().await;
    let (node, _node_router, _node_dir) = joined_node(&mesh).await;
    let (me, other) = (mesh.me(), node.me());
    let both = [(me, "/srv/here"), (other, "/srv/there")];

    // The record first: nothing, until the checkout is there.
    sync_record(&mesh, "acme/widget", &both).await;
    assert_eq!(set_of(&mesh, me), []);
    place(&mesh, "acme/widget", me, "/srv/here").await;
    // The other one is named and has no checkout: it is no peer.
    assert_eq!(set_of(&mesh, me), [("/srv/here".to_owned(), vec![])]);
    place(&mesh, "acme/widget", other, "/srv/there").await;
    assert_eq!(set_of(&mesh, me), [("/srv/here".to_owned(), vec![other])]);

    // The checkout first, the record last.
    place(&mesh, "acme/gadget", me, "/srv/gadget").await;
    assert_eq!(set_of(&mesh, me).len(), 1);
    sync_record(&mesh, "acme/gadget", &[(me, "/srv/gadget")]).await;
    assert_eq!(set_of(&mesh, me).len(), 2);

    // Gone again: the record alone names nothing.
    mesh.set(Key::Project(format!("acme/widget/{me}")), None)
        .await
        .expect("deleted");
    assert_eq!(set_of(&mesh, me), [("/srv/gadget".to_owned(), vec![])]);
}

/// Two removals made at once can end in a record that names a machine whose checkout record
/// is gone: it syncs nothing.
#[tokio::test]
async fn a_record_that_names_a_machine_without_a_checkout_syncs_nothing_there() {
    let (mesh, _router, _dir) = desktop_mesh().await;
    let (node, _node_router, _node_dir) = joined_node(&mesh).await;
    let (me, other) = (mesh.me(), node.me());

    sync_record(&mesh, "acme/widget", &[(me, "/srv/here")]).await;
    place(&mesh, "acme/widget", other, "/srv/there").await;

    assert_eq!(set_of(&mesh, me), []);
}

/// Accounts moved from the old server can spell a project's name in two ways.
#[tokio::test]
async fn a_checkout_recorded_under_another_spelling_of_the_name_is_one() {
    let (mesh, _router, _dir) = desktop_mesh().await;
    let (node, _node_router, _node_dir) = joined_node(&mesh).await;
    let (me, other) = (mesh.me(), node.me());

    sync_record(
        &mesh,
        "Acme/Widget",
        &[(me, "/srv/here"), (other, "/srv/there")],
    )
    .await;
    place(&mesh, "acme/widget", me, "/srv/here").await;
    place(&mesh, "ACME/widget", other, "/srv/there").await;

    assert_eq!(set_of(&mesh, me), [("/srv/here".to_owned(), vec![other])]);
}

/// A node as `beep-node` runs it, with its transfer and sync services, on folders of its own.
struct RealNode {
    peers: Peers,
    syncs: crate::files::sync::Syncs,
    transfers: crate::files::transfer::Transfers,
    router: iroh::protocol::Router,
    id: EndpointId,
    home: PathBuf,
    _dir: TempDir,
}

impl RealNode {
    async fn join(desktop: &Mesh, name: &str) -> Self {
        use crate::files::{Folders, transfer::Transfers};
        use crate::link::{Offers, mount};
        let ticket = desktop
            .invite(
                beep_mesh::DeviceKind::Node,
                std::time::Duration::from_secs(60),
            )
            .await
            .expect("a ticket");
        let dir = TempDir::new().expect("a temp folder");
        let home = crate::fs::paths::canonicalize(dir.path())
            .expect("there")
            .join("home");
        std::fs::create_dir(&home).expect("made");
        let endpoint = loopback().await;
        let mesh = Mesh::join(&dir.path().join("mesh"), endpoint.clone(), &ticket, name)
            .await
            .expect("joins");
        let peers = Peers::new(Offers::default().bound(&endpoint, dir.path(), name)).await;
        let (transfers, served) = Transfers::start_shared(
            &endpoint,
            &dir.path().join("blobs"),
            Folders::new(std::slice::from_ref(&home)),
            peers.membership(),
            peers.occupancy(),
        )
        .await
        .expect("the transfers start");
        let router = served
            .add_to(mount(&peers, iroh::protocol::Router::builder(endpoint)))
            .spawn();
        peers.serve_transfers(transfers.clone());
        peers.install(mesh);

        Self {
            id: router.endpoint().id(),
            peers,
            syncs: transfers.syncs(),
            transfers,
            router,
            home,
            _dir: dir,
        }
    }

    fn folder(&self) -> PathBuf {
        self.home.join("notes")
    }

    /// Whether it syncs `project`: one it dropped stays listed for a while, as paused.
    fn lists(&self, project: &str) -> bool {
        self.syncs
            .status()
            .iter()
            .any(|status| status.name == project && !status.paused)
    }

    async fn stop(self) {
        self.peers.leave().await;
        self.router.shutdown().await.ok();
        self.transfers.shutdown().await.ok();
    }
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let waited = tokio::time::timeout(std::time::Duration::from_secs(90), async {
        while !check() {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "never: {what}");
}

const FILES: usize = 24;

fn has_all(folder: &Path) -> bool {
    (0..FILES).all(|i| {
        std::fs::read_to_string(folder.join(format!("{i}.txt")))
            .is_ok_and(|text| text == format!("note {i}\n"))
    })
}

/// A removal from a project without a repository, and a write made before it that arrives
/// after: the machine is named again while its folder is being deleted.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_write_that_names_a_removed_machine_deletes_nothing_elsewhere() {
    let (mesh, _router, _dir) = desktop_mesh().await;
    let a = RealNode::join(&mesh, "a-box").await;
    let b = RealNode::join(&mesh, "b-box").await;
    let x = RealNode::join(&mesh, "x-box").await;
    std::fs::create_dir(a.folder()).expect("made");
    for i in 0..FILES {
        std::fs::write(a.folder().join(format!("{i}.txt")), format!("note {i}\n"))
            .expect("written");
    }
    let record = ProjectRecord::default();
    mesh.set(
        Key::Project("acme/notes".into()),
        Some(record.to_bytes().expect("encodes")),
    )
    .await
    .expect("written");
    let folder = |node: &RealNode| node.folder().display().to_string();
    let all = [(a.id, folder(&a)), (b.id, folder(&b)), (x.id, folder(&x))];
    let named: Vec<(EndpointId, &str)> = all.iter().map(|(id, f)| (*id, f.as_str())).collect();

    for (id, folder) in &named {
        place(&mesh, "acme/notes", *id, folder).await;
    }
    std::fs::create_dir(b.folder()).expect("made");
    std::fs::create_dir(x.folder()).expect("made");
    sync_record(&mesh, "acme/notes", &named).await;
    eventually("b and x have the files", || {
        has_all(&b.folder()) && has_all(&x.folder())
    })
    .await;

    // `x` is taken off: out of the sync, then its checkout.
    sync_record(&mesh, "acme/notes", &named[..2]).await;
    mesh.set(Key::Project(format!("acme/notes/{}", x.id)), None)
        .await
        .expect("deleted");
    eventually("x lets go", || !x.lists("acme/notes")).await;
    // Its folder is half deleted when a write made before the removal arrives.
    let delete = async |files: std::ops::Range<usize>| {
        for i in files {
            let _ = std::fs::remove_file(x.folder().join(format!("{i}.txt")));
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    };
    delete(0..FILES / 2).await;
    sync_record(&mesh, "acme/notes", &named).await;
    // Time for a node that takes it to bring the folder in line again.
    for _ in 0..150 {
        if has_all(&x.folder()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let listed = x.lists("acme/notes");
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    // The delete goes on.
    delete(0..FILES).await;
    x.syncs.rescan("acme/notes").await.ok();
    for _ in 0..300 {
        if !has_all(&a.folder()) || !has_all(&b.folder()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    assert!(has_all(&a.folder()), "a lost files");
    assert!(has_all(&b.folder()), "b lost files");
    assert!(!listed, "x syncs a project it has no checkout of");

    for node in [a, b, x] {
        node.stop().await;
    }
}
