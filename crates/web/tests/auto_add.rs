//! `beep-web` run as its own program joins the mesh of two desktops that sync a project, which
//! then comes to it with its files.
#![cfg(unix)]

mod common;
#[path = "auto_add/last_copy.rs"]
mod last_copy;
#[path = "common/program.rs"]
mod program;
#[path = "../../app/src/tests/scratch_home.rs"]
mod scratch_home;

use beep_app::fleet::Fleet;
use beep_fleet::Desk;
use beep_mesh::{DeviceKind, Key, Mesh};
use beep_proto::node::{
    mesh_state::{Place, ProjectRecord, StateValue, SyncSpec},
    sync,
};
use iroh::EndpointId;
use iroh_tickets::Ticket;
use program::{Folders, LIMIT, NAME, Web, bind, until};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

const WIDGET: &str = "acme/widget";
/// A project the web has not seen, whose arrival says a pass ran.
const WITNESS: &str = "acme/witness";
/// Past the quiet a pass waits for, twice.
const SETTLED: Duration = Duration::from_secs(12);
const FILES: [(&str, &str); 3] = [
    ("readme.md", "widget\n"),
    ("src/main.rs", "fn main() {}\n"),
    (".env.example", "KEY=\n"),
];

/// A desktop with its node, as the app starts one, on loopback.
struct Device {
    fleet: Arc<Fleet>,
    mesh: Mesh,
    id: EndpointId,
    /// Where its checkouts are.
    projects: PathBuf,
    _events: tokio_util::task::AbortOnDropHandle<()>,
    _dir: TempDir,
}

impl Device {
    /// One of a new mesh, or of `from`'s.
    async fn start(name: &str, from: Option<&Device>) -> Self {
        let dir = TempDir::new().expect("a folder");
        let endpoint = bind(None).await;
        let offers = beep_node::link::Offers::local(
            beep_node::agents::Parts::default(),
            beep_node::machine::provision::Provision::new(dir.path()),
        );
        // As a node does: what the process counts, such as a synced project, is pushed.
        let events = offers.agents.events.forward_system();
        let offers = offers.bound(&endpoint, dir.path(), name);
        let fleet = Arc::new(Fleet::new(endpoint.clone(), dir.path(), name, offers).await);
        fleet.run().await;

        if let Some(from) = from {
            let ticket = from
                .fleet
                .invite(DeviceKind::Desktop)
                .await
                .expect("a ticket")
                .encode_string()
                .parse::<beep_mesh::Invitation>()
                .expect("an invitation");
            fleet.join(ticket, name).await.expect("joined");
        }

        let mesh = fleet.ready().await.expect("a mesh");
        // Under the home the desktops share their folders from.
        let projects = PathBuf::from(std::env::var_os("HOME").expect("a home"))
            .join(format!("{name}-{}", endpoint.id().fmt_short()));

        Self {
            id: endpoint.id(),
            fleet,
            mesh,
            projects,
            _events: events,
            _dir: dir,
        }
    }

    fn folder(&self, project: &str) -> PathBuf {
        self.projects.join(project)
    }

    async fn desk(&self) -> Desk {
        Desk::open(self.fleet.reach().clone())
            .await
            .expect("a desk")
    }

    async fn put(&self, key: Key, value: &impl StateValue) {
        let bytes = value.to_bytes().expect("encodes");
        self.mesh.set(key, Some(bytes)).await.expect("written");
    }
}

/// `name`, checked out on `a` and `b` and in sync between them, with `a`'s files.
async fn synced(a: &Device, b: &Device, name: &str) {
    let url = format!("https://github.com/{name}");
    synced_as(a, b, name, url).await;
}

/// [`synced`], with the repository `url`; empty for a folder of plain files.
async fn synced_as(a: &Device, b: &Device, name: &str, url: String) {
    for (path, content) in FILES {
        let path = a.folder(name).join(path);
        std::fs::create_dir_all(path.parent().expect("in a folder")).expect("made");
        std::fs::write(path, content).expect("written");
    }
    synced_record(a, b, name, url).await;
}

/// `name`, in the folder `a` has, in sync with an empty one on `b`.
async fn synced_with(a: &Device, b: &Device, name: &str) {
    synced_record(a, b, name, format!("https://github.com/{name}")).await;
}

async fn synced_record(a: &Device, b: &Device, name: &str, url: String) {
    std::fs::create_dir_all(b.folder(name)).expect("made");

    let record = ProjectRecord {
        url,
        ..ProjectRecord::default()
    };
    a.put(Key::Project(name.to_owned()), &record).await;
    let mut spec = SyncSpec::default();

    for device in [a, b] {
        let folder = device.folder(name).display().to_string();
        let place = Place {
            folder: folder.clone(),
            imported_ms: 1,
            fork: None,
        };
        a.put(Key::Project(format!("{name}/{}", device.id)), &place)
            .await;
        spec.folders.insert(device.id, folder);
    }
    a.put(Key::Sync(name.to_owned()), &spec).await;
}

/// Waits for `ready`, looking again every tenth of a second.
async fn wait(what: &str, ready: impl Fn() -> bool) {
    timeout(LIMIT, async {
        while !ready() {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} never came"));
}

fn holds_the_files(folder: &Path) -> bool {
    FILES.iter().all(|(path, content)| {
        std::fs::read_to_string(folder.join(path)).is_ok_and(|read| read == *content)
    })
}

/// A desktop of two that sync `acme/widget`, and `beep-web`, not yet in their mesh.
struct Setup {
    a: Device,
    b: Device,
    web: Web,
}

impl Setup {
    /// Two desktops that sync a folder of plain files, and the web not yet in their mesh.
    async fn without_a_repository() -> Self {
        let a = Device::start("a", None).await;
        let b = Device::start("b", Some(&a)).await;
        synced_as(&a, &b, WIDGET, String::new()).await;
        wait("b's copy", || holds_the_files(&b.folder(WIDGET))).await;
        let web = Web::start().await;

        Self { a, b, web }
    }

    async fn new(folders: Folders) -> Self {
        let a = Device::start("a", None).await;
        let b = Device::start("b", Some(&a)).await;
        synced(&a, &b, WIDGET).await;
        wait("b's copy", || holds_the_files(&b.folder(WIDGET))).await;
        let web = Web::start_in(folders).await;

        Self { a, b, web }
    }

    /// Joined with the automatic adding off.
    async fn turned_off() -> (Self, EndpointId) {
        let mut setup = Self::new(Folders::new()).await;
        setup
            .web
            .call("web_projects_set", json!({ "automatic": false }))
            .await
            .expect("turned off");
        let web = setup.join().await;

        (setup, web)
    }

    /// Writes what the web keeps: the adding on, and the project had on `mesh`.
    fn kept(&self, mesh: &str) {
        let kept = json!({ "mesh": mesh, "automatic": true, "had": [WIDGET] });
        let file = self.web.folders.data().join("auto-add.json");
        std::fs::write(file, kept.to_string()).expect("written");
    }

    async fn join(&mut self) -> EndpointId {
        let ticket = self
            .a
            .fleet
            .invite(DeviceKind::Desktop)
            .await
            .expect("a ticket");
        self.web
            .join(&ticket.encode_string())
            .await
            .expect("joined");
        let named = |mesh: &Mesh| {
            mesh.code_hosts()
                .into_iter()
                .find(|host| host.device.name == NAME && host.online)
                .map(|host| host.device.id)
        };
        until(&self.a.mesh, |mesh| named(mesh).is_some()).await;

        named(&self.a.mesh).expect("the web")
    }

    /// Where `project` goes on the web: its projects folder is its home.
    fn on_web(&self, project: &str) -> PathBuf {
        self.web
            .folders
            .root
            .path()
            .canonicalize()
            .expect("a real path")
            .join("home")
            .join(project)
    }

    async fn state(&mut self) -> Value {
        self.web
            .call("web_projects", json!({}))
            .await
            .expect("told")
    }

    fn names(&self, project: &str, device: EndpointId) -> bool {
        self.a
            .mesh
            .get(&Key::Sync(project.to_owned()))
            .and_then(|bytes| SyncSpec::from_bytes(&bytes).ok())
            .is_some_and(|spec| spec.folders.contains_key(&device))
    }

    fn placed(&self, project: &str, device: EndpointId) -> bool {
        self.a
            .mesh
            .get(&Key::Project(format!("{project}/{device}")))
            .is_some()
    }

    /// Waits until the web has `project` with its files.
    async fn arrived(&self, project: &str, web: EndpointId) {
        let folder = self.on_web(project);
        wait(project, || {
            holds_the_files(&folder) && self.placed(project, web) && self.names(project, web)
        })
        .await;
    }

    /// Waits for a pass of the web after now: a project it never saw arrives.
    async fn passed(&mut self, web: EndpointId) {
        synced(&self.a, &self.b, WITNESS).await;
        self.arrived(WITNESS, web).await;
    }

    /// Taken off on another desktop, and the folder on the web deleted as that does.
    async fn taken_off_from_a_desktop(&mut self, web: EndpointId) {
        let desk = self.a.desk().await;
        desk.remove_from_machine(WIDGET, &web.to_string(), false, None)
            .await
            .expect("taken off");
        self.folder_deleted(web).await;
    }

    /// Deletes the web's folder once its node stopped syncing it: an empty place again, which
    /// only `had` keeps the project out of.
    async fn folder_deleted(&self, web: EndpointId) {
        let web_node = beep_mesh::PeerClient::over(self.a.mesh.clone(), web);
        timeout(LIMIT, async {
            loop {
                let said: sync::Reply = web_node
                    .call(sync::PROTOCOL, &sync::Request::Status {})
                    .await
                    .expect("the web's node answers");
                let sync::Reply::Status { projects } = said else {
                    panic!("{said:?}");
                };

                // A dropped project stays listed for a while, as paused.
                if projects
                    .iter()
                    .all(|status| status.name != WIDGET || status.paused)
                {
                    return;
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("it stops syncing");
        // The node saves its list once the run has halted: killed before that, it starts from
        // the old one and makes the folder again.
        let saved = self
            .web
            .folders
            .data()
            .join("node/blobs/sync/projects.json");
        wait("the saved list", || {
            std::fs::read(&saved)
                .ok()
                .and_then(|list| serde_json::from_slice::<Value>(&list).ok())
                .is_some_and(|list| !list["projects"].to_string().contains(WIDGET))
        })
        .await;
        std::fs::remove_dir_all(self.on_web(WIDGET)).expect("deleted");
    }

    /// Restarts the web, and waits for a pass after that.
    async fn restarted(&mut self, web: EndpointId) {
        self.web.restart().await;
        until(&self.a.mesh, |mesh| {
            mesh.code_hosts()
                .iter()
                .any(|host| host.device.id == web && host.online)
        })
        .await;
        self.passed(web).await;
        assert!(!self.placed(WIDGET, web) && !self.names(WIDGET, web));
    }

    fn assert_the_others_keep_their_files(&self) {
        assert!(holds_the_files(&self.a.folder(WIDGET)));
        assert!(holds_the_files(&self.b.folder(WIDGET)));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_adds_a_project_after_joining() {
    let mut setup = Setup::new(Folders::new()).await;
    let web = setup.join().await;

    setup.arrived(WIDGET, web).await;

    let state = setup.state().await;
    assert_eq!(state["automatic"], true);
    assert_eq!(state["waiting"], json!({}), "{state}");
    setup.assert_the_others_keep_their_files();
}

#[tokio::test(flavor = "multi_thread")]
async fn taken_off_from_a_desktop_it_stays_off_after_a_restart() {
    let mut setup = Setup::new(Folders::new()).await;
    let web = setup.join().await;
    setup.arrived(WIDGET, web).await;

    setup.taken_off_from_a_desktop(web).await;
    setup.restarted(web).await;

    assert!(!setup.on_web(WIDGET).exists());
    setup.assert_the_others_keep_their_files();
}

/// Taken off from its own page.
#[tokio::test(flavor = "multi_thread")]
async fn sync_here_brings_it_back() {
    let mut setup = Setup::new(Folders::new()).await;
    let web = setup.join().await;
    setup.arrived(WIDGET, web).await;

    let args = json!({ "project": WIDGET, "machineId": web.to_string(), "deleteFolder": false });
    setup
        .web
        .call("project_remove_from_machine", args)
        .await
        .expect("taken off");
    setup.folder_deleted(web).await;
    setup.restarted(web).await;
    assert!(!setup.on_web(WIDGET).exists());
    setup.assert_the_others_keep_their_files();

    setup
        .web
        .call(
            "web_sync_here",
            json!({ "project": WIDGET, "folder": null }),
        )
        .await
        .expect("synced here");
    setup.arrived(WIDGET, web).await;
    setup.assert_the_others_keep_their_files();
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_off_it_adds_nothing() {
    let mut setup = Setup::new(Folders::new()).await;
    setup
        .web
        .call("web_projects_set", json!({ "automatic": false }))
        .await
        .expect("turned off");
    setup.web.restart().await;
    let web = setup.join().await;

    sleep(SETTLED).await;

    assert_eq!(setup.state().await["automatic"], false);
    assert!(!setup.on_web(WIDGET).exists());
    assert!(!setup.placed(WIDGET, web) && !setup.names(WIDGET, web));

    setup
        .web
        .call("web_projects_set", json!({ "automatic": true }))
        .await
        .expect("turned on");
    setup.arrived(WIDGET, web).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn low_space_adds_nothing() {
    let mut folders = Folders::new();
    folders
        .env
        .push(("BEEP_TEST_MIN_FREE", u64::MAX.to_string()));
    let mut setup = Setup::new(folders).await;
    let web = setup.join().await;

    timeout(LIMIT, async {
        while setup.state().await["waiting"][WIDGET]["state"] != "low_space" {
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("it says the disk is full");

    assert!(!setup.on_web(WIDGET).exists());
    assert!(!setup.placed(WIDGET, web) && !setup.names(WIDGET, web));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_with_files_waits_and_is_left_alone() {
    let mut setup = Setup::new(Folders::new()).await;
    let folder = setup.on_web(WIDGET);
    std::fs::create_dir_all(&folder).expect("made");
    std::fs::write(folder.join("mine.txt"), "mine\n").expect("written");
    let web = setup.join().await;

    setup.passed(web).await;

    assert_eq!(
        setup.state().await["waiting"][WIDGET]["state"],
        "needs_folder"
    );
    let left: Vec<_> = std::fs::read_dir(&folder)
        .expect("read")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, ["mine.txt"]);
    assert_eq!(
        std::fs::read_to_string(folder.join("mine.txt")).expect("read"),
        "mine\n"
    );
    assert!(!setup.placed(WIDGET, web) && !setup.names(WIDGET, web));
    setup.assert_the_others_keep_their_files();
}

/// The state a crash in an add leaves, after which the project was taken off: its name saved
/// for this mesh, and nothing of it in the records.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_during_an_add_then_a_removal_stays_removed() {
    let (mut setup, web) = Setup::turned_off().await;
    setup.kept(&setup.a.mesh.id().to_string());
    setup.restarted(web).await;

    assert!(!setup.on_web(WIDGET).exists());
    assert!(!setup.placed(WIDGET, web) && !setup.names(WIDGET, web));
}

/// The names kept from another mesh are other projects.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_had_on_another_mesh_does_not_keep_a_project_out() {
    let (mut setup, web) = Setup::turned_off().await;
    setup.kept("another");
    setup.web.restart().await;

    setup.arrived(WIDGET, web).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn taking_a_project_off_a_node_with_its_folder_deletes_it() {
    let mut setup = Setup::new(Folders::new()).await;
    let web = setup.join().await;
    setup.arrived(WIDGET, web).await;

    let args = json!({
        "project": WIDGET,
        "machineId": setup.b.id.to_string(),
        "deleteFolder": true,
    });
    let asked = std::time::Instant::now();
    let said = setup
        .web
        .call("project_remove_from_machine", args)
        .await
        .expect("taken off");

    assert!(
        said.as_str()
            .is_some_and(|said| said.starts_with("Deleted ")),
        "{said}"
    );
    // The node's push, not the question asked once the wait ends.
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(15), "{took:?}");
    assert!(!setup.b.folder(WIDGET).exists());
    assert!(holds_the_files(&setup.a.folder(WIDGET)));
    assert!(holds_the_files(&setup.on_web(WIDGET)));
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_files_are_added_taken_off_with_their_folder_and_brought_back() {
    let mut setup = Setup::without_a_repository().await;
    let web = setup.join().await;
    setup.arrived(WIDGET, web).await;

    let args = json!({ "project": WIDGET, "machineId": web.to_string(), "deleteFolder": true });
    let said = setup
        .web
        .call("project_remove_from_machine", args)
        .await
        .expect("taken off");
    assert!(
        said.as_str()
            .is_some_and(|said| said.starts_with("Deleted ")),
        "{said}"
    );
    setup.restarted(web).await;
    assert!(!setup.on_web(WIDGET).exists());
    setup.assert_the_others_keep_their_files();

    setup
        .web
        .call(
            "web_sync_here",
            json!({ "project": WIDGET, "folder": null }),
        )
        .await
        .expect("synced here");
    setup.arrived(WIDGET, web).await;
    setup.assert_the_others_keep_their_files();
}
