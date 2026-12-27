use super::*;
use crate::fs::paths;
use beep_mesh::Mesh;
use beep_mesh::{DeviceKind, JOIN_ALPN, PEER_ALPN, transport_config};
use iroh::{Endpoint, SecretKey, endpoint::presets, protocol::Router};
use tempfile::TempDir;

async fn bind() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("an endpoint binds")
}

#[tokio::test]
async fn a_removed_device_is_refused_and_mesh_owns_configure() {
    let desktop_dir = TempDir::new().expect("a temp folder");
    let desktop = bind().await;
    let mesh = Mesh::create(desktop_dir.path(), desktop.clone(), "desktop")
        .await
        .expect("the mesh is made");
    let (peer, join) = mesh.protocols();
    let _router = Router::builder(desktop)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();
    let ticket = mesh
        .invite(DeviceKind::Node, Duration::from_secs(60))
        .await
        .expect("a ticket");
    let (node_dir, node) = (TempDir::new().expect("a temp folder"), bind().await);
    let joined = Mesh::join(node_dir.path(), node.clone(), &ticket, "node")
        .await
        .expect("the node joins");

    let shared = TempDir::new().expect("a temp folder");
    std::fs::create_dir(shared.path().join("proj")).expect("a project folder");
    let state = TempDir::new().expect("a temp folder");
    let here = bind().await;
    let syncthing = Syncthing::at(vec![state.path().join("syncthing")], None);
    let transfers = crate::files::transfer::Transfers::start_with(
        &here,
        state.path(),
        Folders::new(&[shared.path().to_owned()]),
        syncthing,
    )
    .await
    .expect("the transfers start");
    let syncs = transfers.syncs();
    syncs.inner.mesh.set(mesh.clone());
    let project = Project {
        name: "proj".to_owned(),
        folder: paths::canonicalize(shared.path().join("proj"))
            .expect("the folder exists")
            .display()
            .to_string(),
        peers: vec![node.addr()],
        paused: false,
        rules: String::new(),
    };
    let reply = answer(
        &syncs,
        Request::Configure {
            projects: vec![project.clone()],
        },
    )
    .await
    .expect("answered");
    assert_eq!(
        reply,
        Reply::Configured {
            addr: syncs.addr(),
            refused: vec![Refused {
                project: "proj".to_owned(),
                message: "this machine takes its projects from its mesh".to_owned(),
            }],
        }
    );

    let refused = syncs.configure_from_mesh(vec![project]).await;
    assert!(refused.is_empty(), "{refused:?}");
    let id = node.id();
    assert!(syncs.is_peer(&id), "a peer of the list connects");

    mesh.remove(id).await.expect("the removal is signed");
    assert!(!syncs.is_peer(&id), "a removed device does not");

    // Leaving the mesh clears the one copy: no mesh, nobody is removed.
    syncs.inner.mesh.clear();
    assert!(syncs.allows(&id), "no mesh removes nobody");
    joined.close().await.ok();
    transfers.shutdown().await.expect("the node stops");
}

#[test]
fn a_project_in_another_folder_keeps_other_state() {
    let a = key_of("game", Path::new("/srv/project"));
    assert_eq!(a, key_of("game", Path::new("/srv/project")));
    assert_ne!(a, key_of("game", Path::new("/srv/other")));
    assert_ne!(a, key_of("gam", Path::new("e/srv/project")));
}

#[test]
fn a_missing_folder_is_made_only_where_the_folder_above_it_is() {
    let shared = TempDir::new().expect("a temp folder");
    let base = paths::canonicalize(shared.path()).expect("it is there");
    let folders = Folders::new(std::slice::from_ref(&base));
    let here = base.join("game");
    let made = make_missing(&folders, &here.to_string_lossy()).expect("it is made");
    assert!(made && here.is_dir());
    let again = make_missing(&folders, &here.to_string_lossy()).expect("it is there");
    assert!(!again);

    // A disk that is not mounted leaves no folder above the project's.
    let unmounted = base.join("disk").join("game");
    let said = make_missing(&folders, &unmounted.to_string_lossy()).expect_err("nothing is made");
    assert!(format!("{said:#}").starts_with(PARENT_MISSING), "{said:#}");
    assert!(!base.join("disk").exists());
}

#[tokio::test]
async fn a_project_handed_to_syncthing_forgets_its_state() {
    let shared = TempDir::new().expect("a temp folder");
    let base = paths::canonicalize(shared.path()).expect("it is there");
    let folder = base.join("proj");
    std::fs::create_dir(&folder).expect("a project folder");
    std::fs::write(folder.join("a.txt"), "one").expect("a file");
    let state = TempDir::new().expect("a temp folder");
    let transfers = crate::files::transfer::Transfers::start_with(
        &bind().await,
        state.path(),
        Folders::new(std::slice::from_ref(&base)),
        Syncthing::at(Vec::new(), Some(base.clone())),
    )
    .await
    .expect("the transfers start");
    let syncs = transfers.syncs();
    let project = Project {
        name: "proj".to_owned(),
        folder: folder.display().to_string(),
        peers: Vec::new(),
        paused: false,
        rules: String::new(),
    };
    let refused = syncs.configure(vec![project]).await;
    assert!(refused.is_empty(), "{refused:?}");

    // Syncthing starts keeping the folder in step.
    std::fs::write(base.join(".stfolder"), "").expect("a marker");
    syncs
        .syncthing_files(&folder.display().to_string(), Some(true))
        .await
        .ok();

    assert!(syncs.held().contains("proj"));
    let states = std::fs::read_dir(&syncs.inner.dir)
        .expect("the state folder")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "state"))
        .count();
    assert_eq!(states, 0, "a held project keeps no state");
    transfers.shutdown().await.expect("the node stops");
}

async fn local_transfers(state: &Path, base: &Path) -> crate::files::transfer::Transfers {
    crate::files::transfer::Transfers::start_with(
        &bind().await,
        state,
        Folders::new(std::slice::from_ref(&base.to_path_buf())),
        Syncthing::at(vec![state.join("syncthing")], None),
    )
    .await
    .expect("the transfers start")
}

fn alone(name: &str, folder: &Path) -> Project {
    Project {
        name: name.to_owned(),
        folder: folder.display().to_string(),
        peers: Vec::new(),
        paused: false,
        rules: String::new(),
    }
}

/// Whoever reads the list waits for the dropped project to go: the ring that says to read it
/// again comes once its state is forgotten and the saved list no longer names it.
#[tokio::test]
async fn a_dropped_project_rings_once_nothing_of_it_is_left() {
    let shared = TempDir::new().expect("a temp folder");
    let base = paths::canonicalize(shared.path()).expect("it is there");
    let folder = base.join("proj");
    std::fs::create_dir(&folder).expect("a project folder");
    std::fs::write(folder.join("a.txt"), "one").expect("a file");
    let state = TempDir::new().expect("a temp folder");
    let transfers = local_transfers(state.path(), &base).await;
    let syncs = transfers.syncs();
    let refused = syncs.configure(vec![alone("dropped", &folder)]).await;
    assert!(refused.is_empty(), "{refused:?}");
    // The first scan is saved.
    syncs.rescan("dropped").await.expect("scanned");
    let states = || {
        std::fs::read_dir(state.path().join("sync"))
            .expect("the state folder")
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "state"))
            .count()
    };
    let saved = || std::fs::read_to_string(state.path().join("sync").join(CONFIG)).expect("saved");
    syncs.delete_is_safe("dropped").await.expect("noted");
    // Every change of the list was read before.
    let mut rings = crate::events::system().subscribe();
    let topic = beep_proto::node::events::Topic::new("sync");
    let dropping = tokio::spawn({
        let syncs = syncs.clone();
        async move { syncs.configure(Vec::new()).await }
    });

    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let change = rings.recv().await.expect("the hub lives");

            if change.topic == topic && syncs.status().iter().all(|s| s.name != "dropped") {
                break;
            }
        }
    })
    .await
    .expect("a ring says the project is gone");
    assert!(!saved().contains("dropped"), "{}", saved());
    assert_eq!(states(), 0, "its state is forgotten");
    dropping.await.expect("dropped");
    transfers.shutdown().await.expect("the node stops");
}

/// A node stopped before it saved a list without a removed project reads it again, with the
/// folder deleted meanwhile: only the mesh, which knows of the removal, makes a folder.
#[tokio::test]
async fn a_start_from_the_saved_list_makes_no_folder() {
    let shared = TempDir::new().expect("a temp folder");
    let base = paths::canonicalize(shared.path()).expect("it is there");
    let folder = base.join("proj");
    std::fs::create_dir(&folder).expect("a project folder");
    let state = TempDir::new().expect("a temp folder");
    let transfers = local_transfers(state.path(), &base).await;
    let refused = transfers
        .syncs()
        .configure(vec![alone("proj", &folder)])
        .await;
    assert!(refused.is_empty(), "{refused:?}");
    transfers.shutdown().await.expect("the node stops");
    std::fs::remove_dir_all(&folder).expect("deleted");

    let transfers = local_transfers(state.path(), &base).await;
    let syncs = transfers.syncs();
    syncs.check_folders().await;

    assert!(!folder.exists());
    let status = syncs.status();
    let error = status[0].error.as_deref().unwrap_or_default();
    assert!(error.starts_with(FOLDER_MISSING), "{status:?}");
    let refused = syncs
        .configure_from_mesh(vec![alone("proj", &folder)])
        .await;
    assert!(refused.is_empty(), "{refused:?}");
    assert!(folder.is_dir());
    transfers.shutdown().await.expect("the node stops");
}

/// A list without a project says it is gone, so a node that cannot say answers an error.
#[tokio::test]
async fn a_node_that_is_closing_answers_no_list() {
    let shared = TempDir::new().expect("a temp folder");
    let base = paths::canonicalize(shared.path()).expect("it is there");
    let folder = base.join("proj");
    std::fs::create_dir(&folder).expect("a project folder");
    let state = TempDir::new().expect("a temp folder");
    let transfers = local_transfers(state.path(), &base).await;
    let syncs = transfers.syncs();
    let refused = syncs.configure(vec![alone("proj", &folder)]).await;
    assert!(refused.is_empty(), "{refused:?}");
    let reply = answer(&syncs, Request::Status {}).await.expect("answered");
    assert!(
        matches!(&reply, Reply::Status { projects } if projects.len() == 1),
        "{reply:?}"
    );

    syncs.shutdown().await;

    let said = answer(&syncs, Request::Status {}).await;
    assert!(said.is_err(), "{said:?}");
    transfers.shutdown().await.expect("the node stops");
}

/// One synced project with a file, on a node of its own.
struct Alone {
    transfers: crate::files::transfer::Transfers,
    base: std::path::PathBuf,
    state: TempDir,
    _shared: TempDir,
}

impl Alone {
    async fn new() -> Self {
        let shared = TempDir::new().expect("a temp folder");
        let base = paths::canonicalize(shared.path()).expect("it is there");
        std::fs::create_dir(base.join("proj")).expect("a project folder");
        std::fs::write(base.join("proj/a.txt"), "one").expect("a file");
        let state = TempDir::new().expect("a temp folder");
        let transfers = local_transfers(state.path(), &base).await;
        let alone = Self {
            transfers,
            base,
            state,
            _shared: shared,
        };
        alone.set().await;
        alone
    }

    fn syncs(&self) -> Syncs {
        self.transfers.syncs()
    }

    async fn set(&self) {
        let project = alone("proj", &self.base.join("proj"));
        let refused = self.syncs().configure(vec![project]).await;
        assert!(refused.is_empty(), "{refused:?}");
    }

    async fn drop_it(&self) {
        let refused = self.syncs().configure(Vec::new()).await;
        assert!(refused.is_empty(), "{refused:?}");
    }

    fn listed(&self) -> Option<beep_proto::node::sync::ProjectStatus> {
        self.syncs().status().into_iter().find(|s| s.name == "proj")
    }
}

/// A desktop that does not check for another copy waits 20 s from when its own link is up,
/// and then leaves the folder when the node still lists the project. The node's wait starts at
/// the drop, so it is far longer.
#[tokio::test]
async fn a_dropped_project_stays_listed_until_its_wait_ends() {
    let node = Alone::new().await;
    node.drop_it().await;
    assert!(node.listed().expect("still listed").paused);

    // A second list without it starts no new wait.
    pass(Duration::from_secs(60)).await;
    node.drop_it().await;
    pass(Duration::from_secs(55)).await;
    assert!(node.listed().is_some(), "gone too soon");

    pass(Duration::from_secs(10)).await;
    assert_eq!(node.listed(), None);
    node.transfers.shutdown().await.expect("the node stops");
}

/// Moves the clock on by `time`, and lets what that woke run.
async fn pass(time: Duration) {
    tokio::time::pause();
    tokio::time::advance(time).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(500)).await;
}

#[tokio::test]
async fn a_word_before_or_after_the_drop_ends_the_wait() {
    let node = Alone::new().await;
    node.syncs().delete_is_safe("proj").await.expect("noted");
    node.drop_it().await;
    assert_eq!(node.listed(), None, "the word came first");

    node.set().await;
    node.drop_it().await;
    assert!(node.listed().is_some(), "a word is for one drop");
    node.syncs().delete_is_safe("proj").await.expect("noted");
    assert_eq!(node.listed(), None, "the word came last");
    node.transfers.shutdown().await.expect("the node stops");
}

#[tokio::test]
async fn a_word_for_a_drop_that_never_came_runs_out() {
    let node = Alone::new().await;
    node.syncs().delete_is_safe("proj").await.expect("noted");
    tokio::time::sleep(Duration::from_secs(21)).await;

    node.drop_it().await;

    assert!(node.listed().is_some());
    node.transfers.shutdown().await.expect("the node stops");
}

#[tokio::test]
async fn setting_a_dropped_project_again_ends_its_wait() {
    let node = Alone::new().await;
    node.drop_it().await;

    node.set().await;

    node.syncs().rescan("proj").await.expect("it syncs");
    pass(Duration::from_secs(125)).await;
    assert!(node.listed().is_some_and(|status| !status.paused));
    node.transfers.shutdown().await.expect("the node stops");
}

#[tokio::test]
async fn a_node_stopped_during_the_wait_lists_the_project_again() {
    let node = Alone::new().await;
    node.drop_it().await;
    node.transfers.shutdown().await.expect("the node stops");

    let transfers = local_transfers(node.state.path(), &node.base).await;

    let listed = transfers.syncs().status();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(listed[0].paused, "{listed:?}");
    assert!(transfers.syncs().project("proj").is_none());
    transfers.shutdown().await.expect("the node stops");
}

/// What a node from before `DeleteIsSafe` does with it, as with any request it does not know:
/// it ends the stream without a word.
#[tokio::test]
async fn a_request_a_node_does_not_know_gets_no_reply() {
    #[derive(serde::Serialize)]
    enum Newer {
        SomethingNewer { project: String },
    }
    let node = Alone::new().await;
    let link = beep_proto::node::local_link();
    let (mut tx, mut rx) = link.caller;
    let (node_tx, node_rx) = link.node;
    let serving = tokio::spawn(serve(node.syncs(), node_tx, node_rx));

    tx.send(&Newer::SomethingNewer {
        project: "proj".to_owned(),
    })
    .await
    .expect("sent");

    let said = rx.recv::<Reply>().await;
    assert!(!matches!(said, Ok(Some(_))), "{said:?}");
    assert!(serving.await.expect("ran").is_err());
    node.transfers.shutdown().await.expect("the node stops");
}

/// Waits until some change holds the list of projects.
async fn list_taken(syncs: &Syncs) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while syncs.inner.projects.list.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the list is taken before the gates");
}

/// A configure holds the gates of what it drops while it loads the rest, so a change that
/// takes several gates takes the list first, or the two can wait for each other for ever.
#[tokio::test]
async fn a_start_over_takes_the_list_before_its_gates() {
    let node = Alone::new().await;
    let syncs = node.syncs();
    let gate = syncs.inner.projects.gate("proj").await;
    let starting = tokio::spawn({
        let syncs = syncs.clone();
        async move { syncs.start_over("proj").await }
    });

    list_taken(&syncs).await;

    drop(gate);
    starting.await.expect("ran").expect("started over");
    node.transfers.shutdown().await.expect("the node stops");
}

#[tokio::test]
async fn a_change_of_syncthing_takes_the_list_before_its_gates() {
    let node = Alone::new().await;
    let syncs = node.syncs();
    let folder = node.base.join("proj").display().to_string();
    let held = format!("syncthing {folder}");
    let gate = syncs.inner.projects.gate(&held).await;
    let changing = tokio::spawn({
        let syncs = syncs.clone();
        async move { syncs.syncthing_files(&folder, Some(true)).await.map(drop) }
    });

    list_taken(&syncs).await;

    drop(gate);
    // There is no Syncthing to change here; only the order matters.
    changing.await.expect("ran").ok();
    node.transfers.shutdown().await.expect("the node stops");
}

/// What a project saw in a folder stays on disk while it does not run, and would hold a
/// folder made again for another one.
#[tokio::test]
async fn a_dropped_project_that_does_not_run_is_forgotten_too() {
    let node = Alone::new().await;
    node.syncs().rescan("proj").await.expect("scanned");
    node.transfers.shutdown().await.expect("the node stops");
    let folder = node.base.join("proj");
    std::fs::remove_dir_all(&folder).expect("deleted");
    let transfers = local_transfers(node.state.path(), &node.base).await;
    let syncs = transfers.syncs();
    assert!(
        syncs.status()[0].error.is_some(),
        "it does not run: {:?}",
        syncs.status()
    );

    syncs.configure(Vec::new()).await;

    let states = std::fs::read_dir(node.state.path().join("sync"))
        .expect("the state folder")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "state"))
        .count();
    assert_eq!(states, 0);
    transfers.shutdown().await.expect("the node stops");
}

#[test]
fn restored_refuses_a_folder_with_no_sync_and_makes_nothing() {
    let dir = tempfile::TempDir::new().unwrap();
    let blobs = dir.path().join("blobs");

    assert!(mark_restored(&blobs, "`--dir`").is_err());
    assert!(!blobs.exists());
}
