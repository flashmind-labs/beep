use super::*;
use crate::fs::paths;
use beep_mesh::transport_config;
use iroh::{Endpoint, SecretKey, endpoint::presets};
use tempfile::TempDir;

async fn bind() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("an endpoint binds")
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

async fn local_transfers(state: &Path, base: &Path) -> crate::files::transfer::Transfers {
    crate::files::transfer::Transfers::start_with(
        &bind().await,
        state,
        Folders::new(std::slice::from_ref(&base.to_path_buf())),
        Syncthing::at(vec![state.join("syncthing")], None),
        Pace::TEST,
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
    _state: TempDir,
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
            _state: state,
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

#[test]
fn restored_refuses_a_folder_with_no_sync_and_makes_nothing() {
    let dir = tempfile::TempDir::new().unwrap();
    let blobs = dir.path().join("blobs");

    assert!(mark_restored(&blobs, "`--dir`").is_err());
    assert!(!blobs.exists());
}
