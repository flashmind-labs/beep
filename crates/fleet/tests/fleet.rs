//! Desktops and machines on loopback, relays off. A desktop calls a machine through a fake node
//! that answers `status/1`, `shell/1` and `agents/1`; the desktops and the machines are real
//! members of one mesh. Waits ride on `updates()` and outer timeouts; nothing sleeps.

use beep_fleet::{
    Added, Desk, FleetError, ImportJob, Machines, Options, RemoteOutcomeStatus, RemoteSource,
    RepositoryRename, RepositoryRenameResult, SaveRemoteRequest, Session, StandIn, Waiting,
    project_id,
};
use beep_mesh::{
    DeviceKind, JOIN_ALPN, Key, Mesh, PEER_ALPN, PeerClient, SessionFn, transport_config,
};
use beep_proto::SessionId;
use beep_proto::watched;
use beep_proto::{
    SecretText, Service, SpendReport, SyncStatus, WorkDiff,
    node::{
        EnvReport, LinkRx, LinkTx, Open, Opened, SyncthingFolder, ToolInfo,
        agent::{DiffAsk, SESSIONS_PROTOCOL, SessionsReply, SessionsRequest},
        harness::{AutoCompact, HarnessConfig, ModelCompact},
        mesh_state::{Credential, Place, ProjectRecord, StateValue, SyncSpec},
        search,
        shell::{self, Event, Request},
        skill_library,
        status::Report,
        sync::{self, FOLDER_MISSING, ProjectStatus, State as SyncState, SyncthingFiles},
        usage::{HourSpend, PlanUsage, SessionSpend, SpendCursor},
    },
};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::presets, protocol::Router};
use std::{
    collections::BTreeSet,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(60);
const SECRET: &str = "ghp_exampleSecretToken9f3a";

struct Dev {
    mesh: Mesh,
    id: EndpointId,
    _router: Router,
    _dir: TempDir,
}

async fn bind(key: &SecretKey) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(key.clone())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("endpoint binds")
}

fn serve(endpoint: Endpoint, mesh: &Mesh) -> Router {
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
    Dev {
        id: key.public(),
        _router: serve(endpoint, &mesh),
        mesh,
        _dir: dir,
    }
}

async fn join(from: &Dev, kind: DeviceKind, name: &str) -> Dev {
    join_as(from, kind, name, SecretKey::generate()).await
}

/// [`join`] with a key of its own choosing, so that one machine can be in two meshes.
async fn join_as(from: &Dev, kind: DeviceKind, name: &str, key: SecretKey) -> Dev {
    let ticket = from
        .mesh
        .invite(kind, Duration::from_secs(3600))
        .await
        .expect("ticket is minted");
    let dir = TempDir::new().expect("temp dir");
    let endpoint = bind(&key).await;
    let mesh = Mesh::join(dir.path(), endpoint.clone(), &ticket, name)
        .await
        .expect("device joins");
    Dev {
        id: key.public(),
        _router: serve(endpoint, &mesh),
        mesh,
        _dir: dir,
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

type ShellHook = Arc<dyn Fn(&str) + Send + Sync>;

/// A machine's side of its sessions: what it prints for a command, and what its agents spent.
#[derive(Default)]
struct FakeNode {
    /// A test supplies each Git inspection result after the request arrives.
    skill_reads: Option<mpsc::UnboundedSender<oneshot::Sender<skill_library::Reply>>>,
    /// Commands the shell ran.
    ran: Mutex<Vec<String>>,
    /// Optional hook called when `shell/1` receives a command, before replying.
    on_shell: Option<ShellHook>,
    /// What a command prints, by a word it contains.
    prints: Vec<(&'static str, &'static str)>,
    /// What `FollowUsage` says.
    usage: Vec<SessionsReply>,
    /// From where the last `FollowUsage` asked.
    usage_after: watch::Sender<Option<SpendCursor>>,
    /// The tools its `status/1` reports.
    tools: Vec<&'static str>,
    /// The diffs it was asked for.
    diffed: Mutex<Vec<DiffAsk>>,
    /// The folders its Syncthing keeps in step.
    syncthing: Vec<SyncthingFolder>,
    /// What its `sync/1` says of the projects it syncs.
    synced: Vec<ProjectStatus>,
    /// The folder its projects go in; without one it does not say.
    projects_in: Option<&'static str>,
    /// Set once it is told a folder may be deleted: it lists no project from then.
    let_go: AtomicBool,
    /// A node from before it could say how far it is: no versions, no `DeleteIsSafe`.
    released: bool,
    /// Once told, it has let go and answers only when the other such node was told too.
    told: Option<Arc<tokio::sync::Barrier>>,
}

impl FakeNode {
    fn session(self: &Arc<Self>) -> SessionFn {
        let node = self.clone();
        Arc::new(move |tx, rx| {
            let node = node.clone();
            Box::pin(async move { node.serve(tx, rx).await })
        })
    }

    /// What `command` prints: its line in `prints`, else a folder that is not there yet, else a
    /// clone that lands.
    fn prints_for(&self, command: &str) -> String {
        // What looking before a delete runs: a mark made, and a folder that is there.
        if command.contains("mark.tmp\" && printf") {
            return "BEEP:end\t\n".to_owned();
        }

        if command.contains("BEEP:there") {
            return "BEEP:there\n".to_owned();
        }

        if let Some((_, out)) = self.prints.iter().find(|(word, _)| command.contains(word)) {
            return (*out).to_owned();
        }

        let asked = || {
            let word = command.lines().find_map(|line| line.strip_prefix("d="));
            word.unwrap_or_default()
                .replace(['\'', '"'], "")
                .replace("$HOME", "/home/user")
        };

        // A folder asked for before an add: not there yet, on a disk with room.
        if command.contains("BEEP_AUTO:") {
            return format!("BEEP_AUTO: free 100000000\nBEEP_AUTO: take {}\n", asked());
        }

        if !command.contains("BEEP_FOLDER:") {
            return "BEEP_IMPORT: cloned\n".to_owned();
        }

        format!("BEEP_FOLDER: missing {}\n", asked())
    }

    async fn serve(&self, mut tx: LinkTx, mut rx: LinkRx) {
        let Ok(Some(open)) = rx.recv::<Open>().await else {
            return;
        };

        if tx.send(&Opened::Ready {}).await.is_err() {
            return;
        }

        match open.protocol.as_str() {
            search::PROTOCOL => {
                let (Ok(Some(search::Request::Get {})), Some(folder)) =
                    (rx.recv::<search::Request>().await, self.projects_in)
                else {
                    return;
                };
                let folder = folder.to_owned();
                tx.send(&search::Reply::Folder { folder }).await.ok();
            }
            skill_library::PROTOCOL => {
                let Some(reads) = &self.skill_reads else {
                    return;
                };
                if let Ok(Some(skill_library::Request::Inspect { .. })) = rx.recv().await {
                    let (send, receive) = tokio::sync::oneshot::channel();
                    reads.send(send).expect("the test is listening");
                    if let Ok(reply) = receive.await {
                        tx.send(&reply).await.expect("the reader answers");
                    }
                }
            }
            "status/1" => {
                let offers = vec![shell::PROTOCOL.to_owned(), SESSIONS_PROTOCOL.to_owned()];
                let env = EnvReport {
                    os: "linux".into(),
                    home: "/home/user".into(),
                    tools: ["gh"]
                        .iter()
                        .chain(&self.tools)
                        .map(|name| ToolInfo {
                            name: (*name).into(),
                            version: None,
                        })
                        .collect(),
                    syncthing: self.syncthing.clone(),
                    ..EnvReport::default()
                };

                if tx.send(&Report::Offers(offers)).await.is_err()
                    || tx.send(&Report::Env(env)).await.is_err()
                {
                    return;
                }
                // Held open until the desktop goes.
                while let Ok(Some(_)) = rx.recv::<Open>().await {}
            }
            "shell/1" => {
                while let Ok(Some(Request::Run { command, .. })) = rx.recv::<Request>().await {
                    if let Some(hook) = &self.on_shell {
                        hook(&command);
                    }
                    let text = self.prints_for(&command);
                    self.ran.lock().expect("log").push(command);
                    let done = Event::Done {
                        exit_code: Some(0),
                        timed_out: false,
                        cwd: None,
                        fresh: false,
                        truncated: false,
                    };

                    if tx.send(&Event::Output { text }).await.is_err()
                        || tx.send(&done).await.is_err()
                    {
                        return;
                    }
                }
            }
            "sync/1" => match rx.recv::<sync::Request>().await {
                Ok(Some(sync::Request::Status {})) => {
                    let projects = match self.let_go.load(Ordering::SeqCst) {
                        true => Vec::new(),
                        false => self.synced.clone(),
                    };
                    tx.send(&sync::Reply::Status { projects }).await.ok();
                }
                Ok(Some(sync::Request::Rescan { project })) => {
                    let found = self.synced.clone().into_iter().find(|s| s.name == project);
                    if let Some(status) = found {
                        tx.send(&sync::Reply::Rescanned { status }).await.ok();
                    }
                }
                Ok(Some(sync::Request::Holdings { project, .. })) if !self.released => {
                    let datasets = vec![sync::Holding {
                        name: project,
                        held: Some(sync::Held {
                            digest: [1; 32],
                            files: 1,
                        }),
                        why: None,
                    }];
                    tx.send(&sync::Reply::Holdings { datasets }).await.ok();
                }
                Ok(Some(sync::Request::Skipped { .. })) => {
                    let skipped = sync::Skipped::default();
                    tx.send(&sync::Reply::Skipped { skipped }).await.ok();
                }
                Ok(Some(sync::Request::DeleteIsSafe { .. })) if !self.released => {
                    self.let_go.store(true, Ordering::SeqCst);

                    if let Some(both) = &self.told {
                        both.wait().await;
                    }
                    tx.send(&sync::Reply::DeleteNoted {}).await.ok();
                }
                // Logged with the commands, so a test sees it came before the folder was made.
                Ok(Some(sync::Request::SyncthingFiles { folder, enabled })) => {
                    self.ran
                        .lock()
                        .expect("log")
                        .push(format!("syncthing files {folder} {enabled:?}"));
                    let files = SyncthingFiles {
                        available: true,
                        enabled: enabled.unwrap_or(true),
                        label: Some("share".into()),
                    };
                    tx.send(&sync::Reply::SyncthingFiles { files }).await.ok();
                }
                _ => {}
            },
            "agents/1" => {
                let first = rx.recv::<SessionsRequest>().await;

                if let Ok(Some(SessionsRequest::Diff { ask })) = first {
                    let diff = WorkDiff {
                        root: ask.root.clone(),
                        base: "main".into(),
                        merge_base: "abc123".into(),
                        working_tree: false,
                        files: Vec::new(),
                        additions: 3,
                        deletions: 1,
                        more: 0,
                    };
                    self.diffed.lock().expect("log").push(ask);
                    tx.send(&SessionsReply::Diff { diff }).await.ok();
                    return;
                }

                let Ok(Some(SessionsRequest::FollowUsage { after, .. })) = first else {
                    return;
                };
                self.usage_after.send_replace(after);

                for reply in &self.usage {
                    if tx.send(reply).await.is_err() {
                        return;
                    }
                }

                // Open until the reader goes.
                while let Ok(Some(SessionsRequest::RefreshPlanUsage {})) =
                    rx.recv::<SessionsRequest>().await
                {}
            }
            _ => {}
        }
    }
}

/// The desktop's machines: real links to the other desktops, and the fake nodes standing in for
/// the machines' own sessions, each pushing the sync status it holds.
fn peering(dev: &Dev, nodes: &[(&Dev, &Arc<FakeNode>)], stuck: &[&Dev]) -> Arc<Machines> {
    let machines = Machines::for_tests(dev.mesh.clone());

    for (dev, node) in nodes {
        let topic = sync_topic();
        machines.stand_in(dev.id, StandIn::Node(node.session()));
        machines.snapshots().open_stream(dev.id, topic);
        machines.snapshots().push(
            dev.id,
            beep_proto::node::events::Read::SyncList,
            beep_proto::node::events::Value::Sync(Box::new(sync::Reply::Status {
                projects: node.synced.clone(),
            })),
        );
    }

    for dev in stuck {
        machines.stand_in(dev.id, StandIn::Stalled);
    }

    machines
}

fn sync_topic() -> beep_proto::node::events::Topic {
    beep_proto::node::events::Read::SyncList
        .topic()
        .expect("the sync list has a topic")
}

async fn desk(dev: &Dev, nodes: &[(&Dev, &Arc<FakeNode>)]) -> Desk {
    Desk::open(peering(dev, nodes, &[]))
        .await
        .expect("the desk opens")
}

/// Two desktops and a machine, all online to each other.
struct Fleet {
    studio: Dev,
    laptop: Dev,
    build: Dev,
}

async fn fleet() -> Fleet {
    let studio = create("Studio").await;
    let laptop = join(&studio, DeviceKind::Desktop, "Laptop").await;
    let build = join(&studio, DeviceKind::Node, "build-box").await;
    until(&studio.mesh, |m| {
        online(m, laptop.id) && online(m, build.id)
    })
    .await;
    until(&laptop.mesh, |m| {
        online(m, studio.id) && online(m, build.id)
    })
    .await;
    Fleet {
        studio,
        laptop,
        build,
    }
}

async fn next_skill_read(
    reads: &mut mpsc::UnboundedReceiver<oneshot::Sender<skill_library::Reply>>,
) -> oneshot::Sender<skill_library::Reply> {
    timeout(LIMIT, reads.recv())
        .await
        .expect("a Git inspection was requested")
        .expect("reader is running")
}

async fn check_without_fetching(
    desk: &Desk,
    reads: &mut mpsc::UnboundedReceiver<oneshot::Sender<skill_library::Reply>>,
) {
    tokio::select! {
        result = desk.check_skill_libraries() => result.unwrap(),
        _ = reads.recv() => panic!("unexpected Git inspection"),
    }
}

#[tokio::test]
async fn one_controller_updates_due_skill_libraries_and_keeps_edits_made_during_fetch() {
    use beep_proto::node::mesh_state::{LibrarySkill, Pick};

    let f = fleet().await;
    let (send, mut reads) = tokio::sync::mpsc::unbounded_channel();
    let reader = Arc::new(FakeNode {
        skill_reads: Some(send),
        ..FakeNode::default()
    });
    let hosts = [(&f.studio, &reader), (&f.laptop, &reader)];
    let a = desk(&f.studio, &hosts).await;
    let b = desk(&f.laptop, &hosts).await;
    let url = "https://example.org/skills.git";
    let inspected = |revision: &str| skill_library::Reply::Inspected {
        revision: revision.to_owned(),
        skills: vec![LibrarySkill {
            name: "notes".into(),
            description: "Notes".into(),
        }],
    };

    let (added, ()) = tokio::join!(a.add_skill_library(url.into(), true), async {
        next_skill_read(&mut reads)
            .await
            .send(inspected("first"))
            .unwrap();
    });
    let (name, first) = added.unwrap();
    let key = Key::SkillLibrary(name.clone());
    let checked = Key::SkillLibraryCheck(name.clone());
    until(&f.laptop.mesh, |mesh| {
        mesh.get(&checked).is_some() && mesh.get(&key).is_some()
    })
    .await;
    a.check_skill_libraries().await.unwrap();
    b.check_skill_libraries().await.unwrap();
    for dev in [&f.studio, &f.laptop] {
        until(&dev.mesh, |mesh| {
            mesh.scan("skill-library-checker/").len() == 2
        })
        .await;
    }

    let (leader, follower) = if f.studio.id < f.laptop.id {
        (&a, &b)
    } else {
        (&b, &a)
    };
    // Adding counted as today's check. An older installation or an expired check is due.
    check_without_fetching(leader, &mut reads).await;
    // Today's check makes the next one due in about a day.
    let wait = leader.next_library_check_in().expect("a library is held");
    assert!(wait > Duration::from_secs(23 * 60 * 60));
    let yesterday = rmp_serde::to_vec(&(url, &first.revision, f.studio.id, 1u64)).unwrap();
    f.studio
        .mesh
        .set(checked.clone(), Some(yesterday.clone()))
        .await
        .unwrap();
    until(&f.laptop.mesh, |mesh| {
        mesh.get(&checked).as_ref() == Some(&yesterday)
    })
    .await;
    check_without_fetching(follower, &mut reads).await;
    assert_eq!(follower.next_library_check_in(), Some(Duration::ZERO));

    until(&f.build.mesh, |mesh| mesh.get(&key).is_some()).await;
    let node_key = f.build._router.endpoint().secret_key().clone();
    f.build._router.shutdown().await.unwrap();
    drop(f.build.mesh);
    until(&f.studio.mesh, |mesh| !online(mesh, f.build.id)).await;

    let pick = Pick::Only(["notes".to_owned()].into());
    let (pass, ()) = tokio::join!(leader.check_skill_libraries(), async {
        let answer = next_skill_read(&mut reads).await;
        leader
            .edit_skill_library(&name, |lib| lib.global = pick.clone())
            .await
            .unwrap();
        answer.send(inspected("second")).unwrap();
    });
    pass.unwrap();
    // Reopen the offline node with its original files and membership.
    let endpoint = bind(&node_key).await;
    let reconnected = Mesh::open(f.build._dir.path(), endpoint.clone())
        .await
        .unwrap()
        .unwrap();
    let _router = serve(endpoint, &reconnected);
    until(&reconnected, |mesh| {
        mesh.get(&key).is_some_and(|bytes| {
            beep_proto::node::mesh_state::SkillLibrary::from_bytes(&bytes)
                .is_ok_and(|lib| lib.revision == "second" && lib.global == pick)
        })
    })
    .await;
    check_without_fetching(leader, &mut reads).await;

    // Manual update still reads immediately. Removing during a fetch keeps the library removed.
    let (updated, ()) = tokio::join!(leader.update_skill_library(&name), async {
        let answer = next_skill_read(&mut reads).await;
        leader.remove_skill_library(&name).await.unwrap();
        answer.send(inspected("third")).unwrap();
    });
    assert!(matches!(updated, Err(FleetError::NotFound)));
    assert!(leader.skill_library(&name).is_none());
}

#[tokio::test]
async fn a_project_imported_on_one_desktop_shows_on_the_other() {
    let f = fleet().await;
    let node = Arc::new(FakeNode::default());
    let studio = desk(&f.studio, &[(&f.build, &node)]).await;
    let imported = studio
        .import(ImportJob {
            repo: "acme/widget",
            machine_id: Some(&f.build.id.to_string()),
            folder: None,
            parent: None,
            worktrees: &[],
        })
        .await
        .expect("the import works");
    assert_eq!(imported.project, "acme/widget");
    assert!(imported.cloned);
    assert_eq!(imported.machine_name, "build-box");
    let clones: Vec<String> = node
        .ran
        .lock()
        .expect("log")
        .iter()
        .filter(|command| command.contains("clone --quiet"))
        .cloned()
        .collect();
    assert_eq!(clones.len(), 1, "{clones:?}");

    // The other desktop was not asked anything: the project reaches it through the mesh.
    // The project and its checkout, which are two keys.
    until(&f.laptop.mesh, |m| m.scan("project/").len() == 2).await;
    let laptop = desk(&f.laptop, &[]).await;
    let seen = laptop.imported().await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].project, "acme/widget");
    assert_eq!(seen[0].url, "https://github.com/acme/widget");
    assert_eq!(seen[0].machine_name, "build-box");
    assert_eq!(seen[0].folder, imported.folder);
    // The page's id is the same on both.
    assert_eq!(
        laptop.project_name(project_id("acme/widget")).as_deref(),
        Some("acme/widget")
    );
    // Removing it on one forgets it on the other.
    laptop.remove("acme/widget").await.expect("it is removed");
    until(&f.studio.mesh, |m| {
        m.get(&Key::Project("acme/widget".into())).is_none()
    })
    .await;
}

/// Everything `log` was told, to look for a secret in.
fn logged() -> &'static Mutex<Vec<String>> {
    static LOG: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    static INIT: OnceLock<()> = OnceLock::new();
    let lines = LOG.get_or_init(Mutex::default);
    INIT.get_or_init(|| {
        struct Capture;
        impl log::Log for Capture {
            fn enabled(&self, _: &log::Metadata<'_>) -> bool {
                true
            }
            fn log(&self, record: &log::Record<'_>) {
                logged()
                    .lock()
                    .expect("log")
                    .push(format!("{}", record.args()));
            }
            fn flush(&self) {}
        }
        log::set_logger(&Capture).expect("one logger");
        log::set_max_level(log::LevelFilter::Trace);
    });
    lines
}

/// A host that answers GitHub's `user` and `user/orgs`, once per connection.
async fn github() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let base = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut head = vec![0; 2048];
            let read = socket.read(&mut head).await.unwrap_or(0);
            let head = String::from_utf8_lossy(&head[..read]);
            const RUN: &str = r#"{"id":77,"name":"CI","run_number":5,"event":"push","status":"in_progress","head_branch":"main","actor":{"login":"octo"}}"#;
            let body = if head.starts_with("GET /user/orgs") {
                r#"[{"login":"acme"}]"#.to_owned()
            } else if head.starts_with("GET /repos/acme/widget/actions/runs/77/jobs") {
                r#"{"jobs":[{"id":3,"name":"Build","status":"in_progress","steps":[{"name":"Run tests","status":"in_progress","number":1}]}]}"#.to_owned()
            } else if head.starts_with("GET /repos/acme/widget/actions/runs/77") {
                RUN.to_owned()
            } else if head.starts_with("GET /repos/acme/widget/actions/runs") {
                format!(r#"{{"total_count":1,"workflow_runs":[{RUN}]}}"#)
            } else if head.contains("hexa-token") {
                r#"{"login":"hexa"}"#.to_owned()
            } else {
                r#"{"login":"octo"}"#.to_owned()
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.ok();
        }
    });
    base
}

#[tokio::test]
async fn a_saved_github_token_reaches_every_node_and_no_log_and_a_removed_one_leaves_them() {
    let lines = logged();
    let f = fleet().await;
    let api = github().await;
    let studio = desk(&f.studio, &[]).await.github_api(&api);
    let saved = studio
        .save_credential(&Service::GitHub, &SecretText::new(SECRET))
        .await
        .expect("the token is saved");
    assert_eq!(saved.account.as_deref(), Some("octo"));
    assert_eq!(saved.last4, "9f3a");
    assert_eq!(saved.env_var, "GH_TOKEN");

    // The machine reads it as the env var its processes get; so does the other desktop.
    for mesh in [&f.build.mesh, &f.laptop.mesh] {
        // The account's own key, and one for the org it serves.
        until(mesh, |m| m.scan("credential/").len() == 2).await;
        let mut vars: Vec<(String, String)> = mesh
            .scan("credential/")
            .iter()
            .map(|(_, bytes)| {
                let value = Credential::from_bytes(bytes).expect("a node reads it");
                assert!(!format!("{value:?}").contains(SECRET));

                match value {
                    Credential::Env(env) => (env.name, env.value.expose().to_owned()),
                    other => panic!("{other:?}"),
                }
            })
            .collect();
        vars.sort();
        let token = SECRET.to_owned();
        assert_eq!(
            vars,
            [
                ("BEEP_GH_TOKEN_ACME".to_owned(), token.clone()),
                ("GH_TOKEN".to_owned(), token)
            ]
        );
    }

    let laptop = desk(&f.laptop, &[]).await;
    let listed = laptop.credentials();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].account.as_deref(), Some("octo"));
    assert!(!format!("{listed:?}").contains(SECRET));
    let accounts = laptop.github_accounts();
    assert_eq!(accounts.len(), 1);
    assert!(accounts[0].default);
    assert_eq!(accounts[0].orgs, ["acme"]);

    studio
        .remove_credential(&saved.id)
        .await
        .expect("it is removed");
    until(&f.build.mesh, |m| m.scan("credential/").is_empty()).await;
    assert!(studio.credentials().is_empty());
    studio
        .remove_credential(&saved.id)
        .await
        .expect_err("it is gone");

    for line in lines.lock().expect("log").iter() {
        assert!(!line.contains(SECRET), "{line}");
    }
}

#[tokio::test]
async fn issues_and_pull_requests_read_with_no_server() {
    let f = fleet().await;
    let node = Arc::new(FakeNode {
        prints: vec![
            (
                "issue list",
                r#"[{"number":7,"title":"Crash on save","labels":["bug"],"author":"octo","createdAt":"2026-10-01T10:00:00Z","comments":2,"url":"https://github.com/acme/widget/issues/7"}]"#,
            ),
            (
                "pr list",
                r#"[{"number":9,"title":"Fix save","url":"https://github.com/acme/widget/pull/9","author":"octo","isDraft":false,"createdAt":"2026-10-02T10:00:00Z","updatedAt":"2026-10-03T10:00:00Z","headRefName":"fix-save","labels":[]}]"#,
            ),
            ("api user", "octo\n"),
            (
                "pr view",
                r#"{"number":9,"headRefName":"fix-save","isCrossRepository":false}"#,
            ),
        ],
        ..FakeNode::default()
    });
    let studio = desk(&f.studio, &[(&f.build, &node)]).await;
    studio
        .import(ImportJob {
            repo: "acme/widget",
            machine_id: Some(&f.build.id.to_string()),
            folder: None,
            parent: None,
            worktrees: &[],
        })
        .await
        .expect("the import works");
    // The other desktop reads them: the project came through the mesh, the host through the machine.
    // The project and its checkout, which are two keys.
    until(&f.laptop.mesh, |m| m.scan("project/").len() == 2).await;
    let laptop = desk(&f.laptop, &[(&f.build, &node)]).await;
    let lists = laptop.lists("acme/widget").await.expect("lists read");
    assert_eq!(lists.lists.issues.len(), 1);
    assert_eq!(lists.lists.issues[0].number, 7);
    assert_eq!(lists.lists.issues[0].labels, ["bug"]);
    assert_eq!(lists.lists.issues[0].comments, 2);
    assert_eq!(lists.lists.pull_requests.len(), 1);
    assert_eq!(lists.lists.pull_requests[0].number, 9);
    assert!(lists.lists.pull_requests[0].mine);
    assert_eq!(lists.pr_labels, [Vec::<String>::new()]);
    assert!(lists.lists.prs_error.is_none() && lists.lists.issues_error.is_none());
    let head = laptop.pr_head("acme/widget", 9).await.expect("a head");
    assert_eq!(head.branch, "fix-save");
    assert!(!head.fork);
}

/// Follows usage until the report is as `ready` says, and gives it.
async fn usage_until(session: &Arc<Session>, ready: impl Fn(&SpendReport) -> bool) -> SpendReport {
    let mut changes = session.changes().expect("the feed is free");
    let (_active, active) = watch::channel(true);
    let following = tokio::spawn(session.clone().follow_usage(active));
    let report = timeout(LIMIT, async {
        loop {
            let report = session.spend(false).await.expect("the report reads");

            if ready(&report) {
                return report;
            }

            changes.recv().await.expect("a change");
        }
    })
    .await
    .expect("the machines report in time");
    following.abort();
    report
}

#[tokio::test]
async fn usage_sums_every_machine_and_keeps_it() {
    let f = fleet().await;
    let second = join(&f.studio, DeviceKind::Node, "mac-box").await;
    until(&f.studio.mesh, |m| online(m, second.id)).await;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after the epoch")
        .as_secs();
    let at = |revision| {
        Some(SpendCursor {
            epoch: "record-a".into(),
            revision,
        })
    };
    let spend = |session: &str, cost: f64, tokens: u64, at| SessionsReply::SessionSpend {
        usage: SessionSpend {
            agent: "claude".into(),
            session: session.into(),
            cwd: "/home/user/widget".into(),
            since: 0,
            historical: vec![beep_proto::node::usage::HistoricalSpend {
                first: Some(now - 172800),
                last: Some(now - 86400),
                cost_usd: 1.25,
                tokens: 1000,
                billing: beep_proto::node::usage::Billing::Metered,
            }],
            hours: vec![HourSpend {
                hour: now - now % 3600,
                model: "claude-opus-4-1".into(),
                input_tokens: tokens,
                cost_usd: cost,
                billing: beep_proto::node::usage::Billing::Metered,
                ..HourSpend::default()
            }],
        },
        at,
    };
    let plan = |at: u64, used: f64| SessionsReply::PlanUsage {
        usage: PlanUsage {
            agent: "claude".into(),
            plan: Some("max".into()),
            windows: vec![beep_proto::node::usage::LimitWindow {
                minutes: 300,
                used_percent: used,
                ..Default::default()
            }],
            credits: Vec::new(),
            account: None,
            at,
        },
    };
    let build = Arc::new(FakeNode {
        usage: vec![
            spend("a", 0.5, 80, at(1)),
            spend("a", 1.5, 100, at(2)),
            plan(now - 60, 10.0),
        ],
        ..FakeNode::default()
    });
    // A node from before it kept a record.
    let mac = Arc::new(FakeNode {
        usage: vec![spend("b", 2.0, 50, None), plan(now, 40.0)],
        ..FakeNode::default()
    });
    let dir = TempDir::new().expect("temp dir");
    let session = |nodes: &[(&Dev, &Arc<FakeNode>)]| {
        let options = Options {
            usage_file: Some(dir.path().join("usage.sqlite")),
            ..Options::default()
        };
        Session::new(peering(&f.studio, nodes, &[]), options).expect("a session")
    };
    let nodes = [(&f.build, &build), (&second, &mac)];
    let whole = |report: &SpendReport| {
        report.today.metered_tokens == 150
            && report
                .limits
                .first()
                .is_some_and(|plan| plan.windows[0].used_percent == 40.0)
    };
    let first = session(&nodes);
    let bill = usage_until(&first, whole).await;
    assert_eq!(bill.today.cost_usd, 3.5);
    assert_eq!(bill.today.daily.len(), 1);
    assert_eq!(bill.today.daily[0].cost_usd, 3.5);
    assert_eq!(bill.week.cost_usd, 3.5);
    assert_eq!(bill.today.harnesses.len(), 1);
    assert_eq!(bill.historical.len(), 2);
    assert!(bill.historical.iter().all(|row| row.cost_usd == 1.25));
    // The freshest plan reading of an agent wins, and names the machine that read it.
    assert_eq!(bill.limits.len(), 1);
    assert_eq!(bill.limits[0].machine_name, "mac-box");

    // A period of any days says which hours used what.
    let today = chrono::Local::now().date_naive();
    let days = first
        .spend_on(today - chrono::Days::new(1)..=today)
        .await
        .expect("the days read");
    assert_eq!(days.cells.len(), 1);
    assert_eq!(days.cells[0].hours.len(), 1);
    let hour = &days.cells[0].hours[0];
    assert!((24..48).contains(&hour.at), "{hour:?}");
    assert_eq!((hour.tokens, hour.cost_usd), (150, 3.5));

    // The next run has it all with no machine there, and asks only for what came since.
    drop(first);
    let kept = session(&[]).spend(false).await.expect("the kept report");
    assert_eq!(kept, bill);
    let mut asked = build.usage_after.subscribe();
    let (_active, active) = watch::channel(true);
    let following = tokio::spawn(session(&nodes).follow_usage(active));
    timeout(
        LIMIT,
        watched::wait_for(&mut asked, |after| *after == at(2)),
    )
    .await
    .expect("it asks in time")
    .expect("the machine is there");
    following.abort();

    // The same computer paired again, with a new key, sends its sessions again: they count once.
    f.studio
        .mesh
        .remove(second.id)
        .await
        .expect("it is removed");
    let again = join(&f.studio, DeviceKind::Node, "mac-box").await;
    until(&f.studio.mesh, |m| online(m, again.id)).await;
    let newer = Arc::new(FakeNode {
        usage: vec![spend("b", 2.0, 50, None), spend("c", 0.5, 5, None)],
        ..FakeNode::default()
    });
    let once = |report: &SpendReport| report.today.metered_tokens == 155;
    let bill = usage_until(&session(&[(&f.build, &build), (&again, &newer)]), once).await;
    assert_eq!(bill.historical.len(), 3);
}

#[tokio::test]
async fn settings_are_set_by_key_with_the_checks_of_their_saves() {
    let f = fleet().await;
    let studio = desk(&f.studio, &[]).await;

    studio
        .set_setting("flsh.zdr", serde_json::json!(true), None)
        .await
        .expect("a flsh key is set");
    assert_eq!(studio.flsh().zdr, Some(true));
    assert!(
        studio
            .set_setting("flsh.sort", serde_json::json!("cheapest"), None)
            .await
            .is_err()
    );

    assert!(studio.tool_patch_updates());
    studio
        .set_setting("tools.patch_updates", serde_json::json!(false), None)
        .await
        .expect("the patch update switch is set");
    assert!(!studio.tool_patch_updates());

    studio
        .set_setting(
            "harness.codex.env.HTTPS_PROXY",
            serde_json::json!("proxy-secret-2"),
            None,
        )
        .await
        .expect("an env value is set");
    studio
        .set_setting("harness.codex.enabled", serde_json::json!(false), None)
        .await
        .expect("a harness key is set");
    let shown = studio.harness_settings("codex").expect("settings read");
    assert!(!shown[0].settings.enabled);
    assert_eq!(shown[0].settings.env[0].name, "HTTPS_PROXY");
    assert_eq!(shown[0].settings.env[0].value, None);
    assert!(
        studio
            .set_setting("harness.pi.driver", serde_json::json!("direct"), None)
            .await
            .is_err(),
        "only Claude Code and Codex run directly"
    );

    studio
        .set_setting("instructions", serde_json::json!("- Be brief."), None)
        .await
        .expect("instructions are saved");
    assert_eq!(
        studio.instructions().map(|v| v.note).as_deref(),
        Some("beep_settings")
    );

    // A value that changed while the user decided is not overwritten.
    studio
        .set_setting(
            "instructions",
            serde_json::json!("- Other."),
            Some(serde_json::json!("- Be brief.")),
        )
        .await
        .expect("the shown text is still the saved one");
    let stale = studio
        .set_setting(
            "instructions",
            serde_json::json!("- Late."),
            Some(serde_json::json!("- Be brief.")),
        )
        .await;
    assert!(stale.is_err(), "the text changed since it was shown");
    assert_eq!(
        studio.instructions().map(|v| v.text).as_deref(),
        Some("- Other.")
    );
    studio
        .set_setting(
            "flsh.zdr",
            serde_json::json!(false),
            Some(serde_json::json!(null)),
        )
        .await
        .expect_err("zdr was true, not null");

    studio
        .set_setting("theme", serde_json::json!("linear"), None)
        .await
        .expect("a desktop key is only checked");
    assert!(
        studio
            .set_setting("theme", serde_json::json!("neon"), None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn groups_pins_and_settings_replicate_to_every_desktop() {
    let f = fleet().await;
    let studio = desk(&f.studio, &[]).await;
    let group = studio
        .save_group(None, "", &["~/Projects/work".to_owned()])
        .await
        .expect("a group is saved");
    assert_eq!(group.name, "work");
    studio.pin("acme/widget", true).await.expect("pinned");
    studio
        .save_harness_settings(
            &f.build.id.to_string(),
            "codex",
            beep_proto::HarnessSettings {
                enabled: true,
                program: "/opt/codex".into(),
                home: String::new(),
                args: vec!["--profile".into(), "work".into()],
                env: vec![beep_proto::HarnessEnv {
                    name: "HTTPS_PROXY".into(),
                    value: Some(SecretText::new("proxy-secret-1")),
                }],
            },
        )
        .await
        .expect("settings are saved");
    let compact = AutoCompact {
        enabled: false,
        percent: Some(60),
        tokens: None,
    };
    studio
        .save_harness_compact("codex", Some(compact))
        .await
        .expect("compaction is saved");
    assert!(
        studio
            .save_harness_compact(
                "codex",
                Some(AutoCompact {
                    enabled: true,
                    percent: Some(101),
                    tokens: None,
                })
            )
            .await
            .is_err(),
        "a percent over 100 is refused"
    );
    studio
        .save_harness_default_model("codex", Some("model-large".into()))
        .await
        .expect("default saved");
    assert!(
        studio
            .save_harness_default_model("codex", Some("bad\nmodel".into()))
            .await
            .is_err()
    );
    let rules = vec![ModelCompact {
        model: "model-small".into(),
        compact: AutoCompact {
            enabled: true,
            percent: None,
            tokens: Some(240_000),
        },
    }];
    studio
        .save_harness_model_compacts("codex", rules.clone())
        .await
        .expect("model overrides saved");
    let mut duplicate = rules.clone();
    duplicate.extend(rules.clone());
    assert!(
        studio
            .save_harness_model_compacts("codex", duplicate)
            .await
            .is_err()
    );
    let first = studio
        .save_instructions("- Write plainly.", None, "")
        .await
        .expect("instructions are saved");
    assert_eq!(first.version, 1);
    let stale = studio.save_instructions("again", None, "").await;
    assert!(stale.is_err(), "a save from an old base is refused");
    until(&f.laptop.mesh, |m| {
        !m.scan("instructions/").is_empty()
            && m.get(&Key::Harness("codex".into()))
                .and_then(|bytes| HarnessConfig::from_bytes(&bytes).ok())
                .is_some_and(|config| config.compact.is_some() && !config.compact_models.is_empty())
            && m.get(&Key::Pin("acme/widget".into())).is_some()
    })
    .await;
    let laptop = desk(&f.laptop, &[]).await;
    assert_eq!(laptop.groups(), vec![group.clone()]);
    assert_eq!(laptop.on_top(), ["acme/widget"]);
    assert_eq!(
        laptop.instructions().map(|v| v.text).as_deref(),
        Some("- Write plainly.")
    );
    let shown = laptop.harness_settings("codex").expect("settings read");
    assert_eq!(shown.len(), 3, "one row per machine");
    assert_eq!(shown[0].settings.args, ["--profile", "work"]);
    // The path is the machine's own: no other machine has it.
    let build_id = f.build.id.to_string();

    for row in &shown {
        let want = if row.machine_id == build_id {
            "/opt/codex"
        } else {
            ""
        };
        assert_eq!(row.settings.program, want, "{}", row.machine_name);
    }
    // The value never comes back, and a save without one keeps it.
    assert_eq!(shown[0].settings.env[0].value, None);
    laptop
        .save_harness_settings(
            &f.build.id.to_string(),
            "codex",
            beep_proto::HarnessSettings {
                env: vec![beep_proto::HarnessEnv {
                    name: "HTTPS_PROXY".into(),
                    value: None,
                }],
                ..shown[0].settings.clone()
            },
        )
        .await
        .expect("settings are saved again");
    let bytes = f
        .laptop
        .mesh
        .get(&Key::Harness("codex".into()))
        .expect("held");
    let config = HarnessConfig::from_bytes(&bytes).expect("reads");
    assert_eq!(config.env[0].value.expose(), "proxy-secret-1");
    // Saving the other settings keeps the compaction setting.
    assert_eq!(config.compact, Some(compact));
    assert_eq!(config.compact_models, rules);
    assert_eq!(
        config.default_model.as_ref().map(AsRef::as_ref),
        Some("model-large")
    );
    assert_eq!(
        laptop.harness_default_model("codex").unwrap(),
        config.default_model
    );
    laptop
        .save_harness_default_model("codex", None)
        .await
        .unwrap();
    assert_eq!(laptop.harness_default_model("codex").unwrap(), None);
    assert_eq!(
        laptop.harness_model_compacts("codex").expect("model rules"),
        rules
    );
    assert_eq!(
        laptop.harness_compact("codex").expect("read"),
        Some(compact)
    );
    laptop.delete_group(group.id).await.expect("deleted");
    until(&f.studio.mesh, |m| {
        m.get(&Key::Group(group.id.to_string())).is_none()
    })
    .await;
}

#[tokio::test]
async fn a_node_cannot_write_a_credential() {
    let f = fleet().await;
    let key = Key::Credential("gh.1.octo".into());
    let value = Credential::Env(beep_proto::node::EnvSecret {
        name: "GH_TOKEN".into(),
        value: SecretText::new(SECRET),
    })
    .to_bytes()
    .expect("encodes");
    f.build
        .mesh
        .set(key.clone(), Some(value))
        .await
        .expect_err("a node may not write state");
    assert!(f.studio.mesh.get(&key).is_none());
}

fn found(provider: beep_proto::ApiKey, secret: &str) -> beep_proto::node::tools::FoundKey {
    beep_proto::node::tools::FoundKey {
        provider,
        secret: SecretText::new(secret),
        agent: "pi".into(),
    }
}

#[tokio::test]
async fn an_imported_api_key_saves_once_and_a_removed_one_stays_out() {
    use beep_fleet::Imported;
    use beep_proto::ApiKey;

    let f = fleet().await;
    let studio = desk(&f.studio, &[]).await;
    let first = studio
        .import_api_keys(vec![found(ApiKey::OpenRouter, "or-key-1")])
        .await
        .expect("imports");
    assert_eq!(first, vec![(ApiKey::OpenRouter, Imported::Saved)]);
    // Another key for the same provider does not replace the first.
    let second = studio
        .import_api_keys(vec![found(ApiKey::OpenRouter, "or-key-2")])
        .await
        .expect("imports");
    assert_eq!(second, vec![(ApiKey::OpenRouter, Imported::Kept)]);
    assert_eq!(studio.credentials().len(), 1);

    let id = studio.credentials()[0].id.clone();
    studio.remove_credential(&id).await.expect("removed");
    // The removed key does not come back, a different one does.
    let again = studio
        .import_api_keys(vec![found(ApiKey::OpenRouter, "or-key-1")])
        .await
        .expect("imports");
    assert_eq!(again, vec![(ApiKey::OpenRouter, Imported::Removed)]);
    assert!(studio.credentials().is_empty());
    let other = studio
        .import_api_keys(vec![found(ApiKey::OpenRouter, "or-key-3")])
        .await
        .expect("imports");
    assert_eq!(other, vec![(ApiKey::OpenRouter, Imported::Saved)]);
}

#[tokio::test]
async fn a_bad_key_does_not_stop_the_others_and_a_replaced_key_is_not_imported_back() {
    use beep_fleet::Imported;
    use beep_proto::ApiKey;

    let f = fleet().await;
    let studio = desk(&f.studio, &[]).await;
    let done = studio
        .import_api_keys(vec![
            found(ApiKey::OpenRouter, "has a space"),
            found(ApiKey::Mistral, "mistral-key-1"),
        ])
        .await
        .expect("imports");
    assert_eq!(
        done,
        vec![
            (ApiKey::OpenRouter, Imported::Refused),
            (ApiKey::Mistral, Imported::Saved)
        ]
    );

    // Pasting another key over the imported one removes the old one for good.
    studio
        .save_credential(
            &Service::ApiKey {
                provider: ApiKey::Mistral,
            },
            &SecretText::new("mistral-key-2"),
        )
        .await
        .expect("saved");
    let again = studio
        .import_api_keys(vec![found(ApiKey::Mistral, "mistral-key-1")])
        .await
        .expect("imports");
    assert_eq!(again, vec![(ApiKey::Mistral, Imported::Removed)]);
}

#[tokio::test]
async fn a_replaced_github_token_keeps_its_account_and_the_default() {
    let f = fleet().await;
    let api = github().await;
    let studio = desk(&f.studio, &[]).await.github_api(&api);
    for token in ["octo-token-1", "hexa-token-1"] {
        studio
            .save_credential(&Service::GitHub, &SecretText::new(token))
            .await
            .expect("the token is saved");
    }
    let account = |login: &str| {
        studio
            .github_accounts()
            .into_iter()
            .find(|account| account.login == login)
            .expect("an account")
    };
    let octo = account("octo").id;

    studio
        .replace_github(&octo, &SecretText::new("hexa-token-2"))
        .await
        .expect_err("a token of another account");
    assert_eq!(account("octo").id, octo);

    studio
        .replace_github(&octo, &SecretText::new("octo-token-2"))
        .await
        .expect("replaced");
    assert_eq!(studio.github_accounts().len(), 2);
    assert!(!account("octo").default);
    assert!(account("hexa").default);

    studio
        .replace_github(&account("hexa").id, &SecretText::new("hexa-token-3"))
        .await
        .expect("replaced");
    assert!(account("hexa").default);
    assert!(!account("octo").default);
}

#[tokio::test]
async fn a_removed_token_leaves_every_node() {
    let f = fleet().await;
    let api = github().await;
    let studio = desk(&f.studio, &[]).await.github_api(&api);
    let saved = studio
        .save_credential(&Service::GitHub, &SecretText::new(SECRET))
        .await
        .expect("the token is saved");
    until(&f.build.mesh, |m| m.scan("credential/").len() == 2).await;
    studio
        .remove_credential(&saved.id)
        .await
        .expect("it is removed");
    until(&f.build.mesh, |m| m.scan("credential/").is_empty()).await;
    assert!(studio.credentials().is_empty());
    studio
        .remove_credential(&saved.id)
        .await
        .expect_err("it is gone");
}

#[tokio::test]
async fn a_forgejo_token_is_checked_from_a_machine_that_reaches_the_server() {
    let f = fleet().await;
    let node = Arc::new(FakeNode {
        tools: vec!["teacli"],
        prints: vec![("teacli", r#"{"id":1,"login":"octo"}"#)],
        ..FakeNode::default()
    });
    let studio = desk(&f.studio, &[(&f.build, &node)]).await;
    // Nothing answers here, so this Mac cannot check it and it is saved unchecked.
    let saved = studio
        .save_credential(
            &Service::Forgejo {
                url: "http://127.0.0.1:9".parse().unwrap(),
            },
            &SecretText::new("forge-token-5521"),
        )
        .await
        .expect("an unreachable server is saved unchecked");
    let checked = studio
        .check_credential(&saved.id)
        .await
        .expect("it is checked");
    assert_eq!(
        checked,
        beep_proto::CredentialCheck::Valid {
            account: "octo".into(),
            machine: Some("build-box".into()),
        }
    );
    assert_eq!(node.ran.lock().expect("log").len(), 1);
}

#[tokio::test]
async fn two_desktops_importing_a_project_on_different_machines_keep_both() {
    let f = fleet().await;
    let second = join(&f.studio, DeviceKind::Node, "mac-box").await;
    until(&f.studio.mesh, |m| online(m, second.id)).await;
    until(&f.laptop.mesh, |m| online(m, second.id)).await;
    let (build, mac) = (Arc::new(FakeNode::default()), Arc::new(FakeNode::default()));
    let studio = desk(&f.studio, &[(&f.build, &build), (&second, &mac)]).await;
    let laptop = desk(&f.laptop, &[(&f.build, &build), (&second, &mac)]).await;
    let (a, b) = (f.build.id.to_string(), second.id.to_string());
    let job = |machine: &'static str| ImportJob {
        repo: "acme/widget",
        machine_id: Some(machine),
        folder: None,
        parent: None,
        worktrees: &[],
    };
    let (one, two) = tokio::join!(studio.import(job(a.leak())), laptop.import(job(b.leak())));
    one.expect("the first import works");
    two.expect("the second import works");

    for dev in [&f.studio, &f.laptop] {
        until(&dev.mesh, |m| m.scan("project/").len() == 3).await;
        let seen = desk(dev, &[]).await.imported().await;
        let mut names: Vec<_> = seen.iter().map(|p| p.machine_name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["build-box", "mac-box"]);
    }
}

#[tokio::test]
async fn a_project_on_two_machines_syncs_and_a_pause_and_a_pin_stay() {
    let f = fleet().await;
    let second = join(&f.studio, DeviceKind::Node, "mac-box").await;
    until(&f.studio.mesh, |m| online(m, second.id)).await;
    let (build, mac) = (Arc::new(FakeNode::default()), Arc::new(FakeNode::default()));
    let nodes = [(&f.build, &build), (&second, &mac)];
    let studio = desk(&f.studio, &nodes).await;
    let job = |machine: String| ImportJob {
        repo: "acme/widget",
        machine_id: Some(machine.leak()),
        folder: None,
        parent: None,
        worktrees: &[],
    };
    let key = Key::Sync("acme/widget".to_owned());
    let spec = |mesh: &Mesh| {
        mesh.get(&key)
            .map(|bytes| SyncSpec::from_bytes(&bytes).expect("a spec reads"))
    };

    // One checkout has nothing to sync with; two do, imported one at a time.
    studio
        .import(job(f.build.id.to_string()))
        .await
        .expect("the first import works");
    assert_eq!(spec(&f.studio.mesh), None);
    studio
        .import(job(second.id.to_string()))
        .await
        .expect("the second import works");
    let written = spec(&f.studio.mesh).expect("the record is written");
    assert_eq!(written.folders.keys().copied().collect::<Vec<_>>().len(), 2);
    assert!(written.folders.contains_key(&f.build.id) && written.folders.contains_key(&second.id));

    // A project imported before the rule gets its record with the session's first desk.
    f.studio
        .mesh
        .set(key.clone(), None)
        .await
        .expect("the record goes");
    let peers = peering(&f.studio, &nodes, &[]);
    let session = Session::new(peers.clone(), Options::default()).expect("a session");
    session.desk().await.expect("the desk opens");
    assert_eq!(spec(&f.studio.mesh), Some(written.clone()));

    // A record that says more keeps it: a pause, or a pin with no machines.
    studio
        .pause_sync("acme/widget", true)
        .await
        .expect("it pauses");
    studio
        .import(job(f.build.id.to_string()))
        .await
        .expect("importing again works");
    assert!(spec(&f.studio.mesh).expect("still there").paused);
    let pinned = SyncSpec::default().to_bytes().expect("a spec encodes");
    f.studio
        .mesh
        .set(key.clone(), Some(pinned))
        .await
        .expect("the pin is written");
    let session = Session::new(peers, Options::default()).expect("a session");
    let desk = session.desk().await.expect("the desk opens");
    assert_eq!(spec(&f.studio.mesh), Some(SyncSpec::default()));
    assert!(
        desk.sync_detail("acme/widget")
            .await
            .expect("a detail")
            .pinned
    );
}

#[tokio::test]
async fn adding_a_project_to_a_machine_makes_the_folder_and_joins_its_sync() {
    let f = fleet().await;
    let joined = |name: &'static str| {
        let studio = &f.studio;
        async move {
            let dev = join(studio, DeviceKind::Node, name).await;
            until(&studio.mesh, |m| online(m, dev.id)).await;
            dev
        }
    };
    let (empty, full, kept, files) = tokio::join!(
        joined("empty-box"),
        joined("full-box"),
        joined("kept-box"),
        joined("files-box"),
    );
    let build = Arc::new(FakeNode::default());
    let lister = |prints: &'static str| {
        Arc::new(FakeNode {
            prints: vec![("BEEP_FOLDER:", prints)],
            ..FakeNode::default()
        })
    };
    let at_empty = lister("BEEP_FOLDER: missing /srv/it's new\n");
    let at_full = lister(
        "BEEP_FOLDER: path /srv/work\nBEEP_FOLDER: git https://github.com/acme/other.git\nBEEP_FOLDER: full\n",
    );
    let at_files = lister("BEEP_FOLDER: path /srv/widget\nBEEP_FOLDER: full\n");
    let at_kept = Arc::new(FakeNode {
        prints: vec![("BEEP_FOLDER:", "BEEP_FOLDER: missing /sync/share/widget\n")],
        syncthing: vec![SyncthingFolder {
            id: "share".into(),
            label: String::new(),
            path: "/sync/share".into(),
        }],
        ..FakeNode::default()
    });
    let studio = desk(
        &f.studio,
        &[
            (&f.build, &build),
            (&empty, &at_empty),
            (&full, &at_full),
            (&kept, &at_kept),
            (&files, &at_files),
        ],
    )
    .await;
    studio
        .import(ImportJob {
            repo: "acme/widget",
            machine_id: Some(&f.build.id.to_string()),
            folder: None,
            parent: None,
            worktrees: &[],
        })
        .await
        .expect("the import works");
    let key = Key::Sync("acme/widget".to_owned());
    let spec = |mesh: &Mesh| {
        mesh.get(&key)
            .map(|bytes| SyncSpec::from_bytes(&bytes).expect("a spec reads"))
    };
    let made = |node: &FakeNode| {
        let ran = node.ran.lock().expect("log");
        ran.iter()
            .filter(|command| command.contains("mkdir"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let refused = |said: Result<_, FleetError>| match said {
        Err(FleetError::Refused(text)) => text,
        Err(e) => panic!("another error: {e}"),
        Ok(_) => panic!("it was not refused"),
    };

    // Another repository's checkout, or a folder Syncthing keeps for a project that uses
    // Syncthing, is refused: nothing made or written.
    let said = studio
        .add_to_machine("acme/widget", &full.id.to_string(), "/srv/work")
        .await;
    assert_eq!(
        refused(said),
        "/srv/work is a checkout of another repository. Choose an empty folder or a checkout of acme/widget."
    );
    assert!(made(&at_full).is_empty());
    studio
        .project_syncthing_mode("acme/widget", Some(true))
        .await
        .expect("the project uses Syncthing");
    let said = studio
        .add_to_machine("acme/widget", &kept.id.to_string(), "/sync/share/widget")
        .await;
    assert_eq!(
        refused(said),
        "Syncthing keeps /sync/share/widget in step on kept-box, and this project uses Syncthing. Choose another folder."
    );
    assert!(made(&at_kept).is_empty());
    assert_eq!(spec(&f.studio.mesh), None);

    // A folder that is not there is made, quoted, and both machines sync.
    let added = studio
        .add_to_machine("ACME/widget", &empty.id.to_string(), "/srv/it's new")
        .await
        .expect("it is added");
    assert_eq!(added.project, "acme/widget");
    assert_eq!(added.folder, "/srv/it's new");
    assert_eq!(
        made(&at_empty),
        [r#"mkdir -p -- "/srv/it's new" 2>&1"#.to_owned()]
    );
    let written = spec(&f.studio.mesh).expect("the record is written");
    assert_eq!(
        written.folders.get(&empty.id).map(String::as_str),
        Some("/srv/it's new")
    );
    assert!(written.folders.contains_key(&f.build.id));
    let rows = studio
        .project_machines("acme/widget")
        .await
        .expect("the machines");
    let row = rows
        .iter()
        .find(|row| row.machine_id == empty.id.to_string())
        .expect("its row");
    assert_eq!(row.folder.as_deref(), Some("/srv/it's new"));

    // A folder that has the files and no `.git` joins as it is: the history comes to it.
    let added = studio
        .add_to_machine("acme/widget", &files.id.to_string(), "/srv/widget")
        .await
        .expect("it is added");
    assert_eq!(added.folder, "/srv/widget");
    assert!(made(&at_files).is_empty());
    let written = spec(&f.studio.mesh).expect("the record is written");
    assert_eq!(
        written.folders.get(&files.id).map(String::as_str),
        Some("/srv/widget")
    );

    // In a Syncthing share, the folder is made, then leaves the share: the node reads it first.
    studio
        .project_syncthing_mode("acme/widget", Some(false))
        .await
        .expect("the project uses Beep sync");
    let added = studio
        .add_to_machine("acme/widget", &kept.id.to_string(), "/sync/share/widget")
        .await
        .expect("it is added");
    assert_eq!(added.folder, "/sync/share/widget");
    let ran = at_kept.ran.lock().expect("log").clone();
    let asked = |line: &str| ran.iter().position(|ran| ran == line);
    let left = asked("syncthing files /sync/share/widget Some(false)").expect("it left the share");
    let made_at = ran
        .iter()
        .position(|ran| ran.contains("mkdir"))
        .expect("the folder is made");
    assert!(made_at < left);

    // On it already, a second Add changes nothing.
    let said = studio
        .add_to_machine("acme/widget", &empty.id.to_string(), "/srv/other")
        .await;
    assert_eq!(
        refused(said),
        "acme/widget is already on empty-box, in /srv/it's new."
    );
    assert_eq!(made(&at_empty).len(), 1);

    // A project pinned to where it is never syncs, so no folder would ever fill.
    let pinned = SyncSpec::default().to_bytes().expect("a spec encodes");
    f.studio
        .mesh
        .set(key.clone(), Some(pinned))
        .await
        .expect("the pin is written");
    let said = studio
        .add_to_machine("acme/widget", &full.id.to_string(), "/srv/new")
        .await;
    assert_eq!(
        refused(said),
        "acme/widget is pinned to where it is: it never syncs."
    );
    assert!(made(&at_full).is_empty());
}

#[tokio::test]
async fn a_machine_points_at_an_empty_folder_or_a_checkout_and_the_old_one_stays() {
    let f = fleet().await;
    let mac = join(&f.studio, DeviceKind::Node, "mac-box").await;
    until(&f.studio.mesh, |m| online(m, mac.id)).await;
    let build = Arc::new(FakeNode::default());
    let at_mac = Arc::new(FakeNode {
        prints: vec![
            ("/srv/empty", "BEEP_FOLDER: missing /srv/empty\n"),
            (
                "/srv/other",
                "BEEP_FOLDER: path /srv/other\nBEEP_FOLDER: git https://github.com/acme/other.git\nBEEP_FOLDER: full\n",
            ),
            (
                "/srv/clone",
                "BEEP_FOLDER: path /srv/clone\nBEEP_FOLDER: git https://github.com/acme/widget.git\nBEEP_FOLDER: full\n",
            ),
        ],
        ..FakeNode::default()
    });
    let studio = desk(&f.studio, &[(&f.build, &build), (&mac, &at_mac)]).await;

    for dev in [&f.build, &mac] {
        studio
            .import(ImportJob {
                repo: "acme/widget",
                machine_id: Some(&dev.id.to_string()),
                folder: None,
                parent: None,
                worktrees: &[],
            })
            .await
            .expect("the import works");
    }

    let key = Key::Sync("acme/widget".to_owned());
    let folder_on = |id: EndpointId| {
        f.studio
            .mesh
            .get(&key)
            .map(|bytes| SyncSpec::from_bytes(&bytes).expect("a spec reads"))
            .and_then(|spec| spec.folders.get(&id).cloned())
    };
    let before = folder_on(f.build.id).expect("the build box syncs");
    let ran = |node: &FakeNode, word: &str| {
        node.ran
            .lock()
            .expect("log")
            .iter()
            .filter(|command| command.contains(word))
            .count()
    };
    let refused = |said: Result<_, FleetError>| match said {
        Err(FleetError::Refused(text)) => text,
        Err(e) => panic!("another error: {e}"),
        Ok(_) => panic!("it was not refused"),
    };

    let made = ran(&at_mac, "mkdir -p --");
    // Another repository's checkout is refused, and nothing is made or written.
    let said = studio
        .change_folder("acme/widget", &mac.id.to_string(), "/srv/other")
        .await;
    assert_eq!(
        refused(said),
        "/srv/other is a checkout of another repository. Choose an empty folder or a checkout of acme/widget."
    );
    assert_eq!(ran(&at_mac, "mkdir -p --"), made);

    // A missing folder is made, and the others fill it.
    let changed = studio
        .change_folder("ACME/widget", &mac.id.to_string(), "/srv/empty")
        .await
        .expect("it changes");
    assert_eq!(changed.folder, "/srv/empty");
    assert_eq!(folder_on(mac.id).as_deref(), Some("/srv/empty"));
    assert_eq!(ran(&at_mac, "mkdir -p --"), made + 1);

    // A checkout of the same repository joins as it is.
    studio
        .change_folder("acme/widget", &mac.id.to_string(), "/srv/clone")
        .await
        .expect("it changes");
    assert_eq!(folder_on(mac.id).as_deref(), Some("/srv/clone"));
    assert_eq!(ran(&at_mac, "mkdir -p --"), made + 1);
    assert_eq!(folder_on(f.build.id), Some(before));

    let said = studio
        .change_folder("acme/widget", &mac.id.to_string(), "/srv/clone")
        .await;
    assert_eq!(
        refused(said),
        "acme/widget is already in /srv/clone on mac-box."
    );
}

#[tokio::test]
async fn each_machine_says_how_it_syncs_and_only_an_unreachable_one_is_offline() {
    let f = fleet().await;
    let mut others = Vec::new();

    for name in ["mac-box", "win-box"] {
        let dev = join(&f.studio, DeviceKind::Node, name).await;
        until(&f.studio.mesh, |m| online(m, dev.id)).await;
        others.push(dev);
    }

    let status = |state: SyncState, error: Option<String>| ProjectStatus {
        name: "acme/widget".into(),
        folder: "/srv/widget".into(),
        state,
        error,
        ..ProjectStatus::default()
    };
    let missing = format!("{FOLDER_MISSING}: /srv/widget");
    let fakes = [
        Arc::new(FakeNode {
            synced: vec![status(SyncState::Idle, None)],
            ..FakeNode::default()
        }),
        // A node from before it reported the projects it refused.
        Arc::new(FakeNode::default()),
        Arc::new(FakeNode {
            synced: vec![status(SyncState::Failed, Some(missing.clone()))],
            ..FakeNode::default()
        }),
    ];
    let devs = [&f.build, &others[0], &others[1]];
    let nodes: Vec<(&Dev, &Arc<FakeNode>)> = devs.iter().copied().zip(fakes.iter()).collect();
    let studio = desk(&f.studio, &nodes).await;

    for dev in devs {
        studio
            .import(ImportJob {
                repo: "acme/widget",
                machine_id: Some(&dev.id.to_string()),
                folder: None,
                parent: None,
                worktrees: &[],
            })
            .await
            .expect("the import works");
    }

    let detail = studio.sync_detail("acme/widget").await.expect("a detail");
    let of = |dev: &Dev| {
        detail
            .machines
            .iter()
            .find(|m| m.sync.machine_id == dev.id.to_string())
            .map(|m| (m.sync.status, m.sync.error.clone()))
            .expect("its row")
    };
    assert_eq!(of(&f.build), (SyncStatus::InSync {}, None));
    let (said, why) = of(&others[0]);
    assert_eq!(said, SyncStatus::Failed {});
    assert!(why.is_some_and(|why| why.contains("Update beep-node")));
    assert_eq!(of(&others[1]), (SyncStatus::Failed {}, Some(missing)));
}

/// The machines a desk lists the project on, in order.
async fn on(desk: &Desk) -> Vec<EndpointId> {
    let mut ids: Vec<EndpointId> = desk
        .imported()
        .await
        .iter()
        .map(|p| p.machine_id.parse().expect("an id"))
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn removing_a_project_from_a_machine_stops_its_sync_and_keeps_the_last_one() {
    let f = fleet().await;
    let mut others = Vec::new();

    for name in ["mac-box", "mini-box"] {
        let dev = join(&f.studio, DeviceKind::Node, name).await;
        until(&f.studio.mesh, |m| online(m, dev.id)).await;
        others.push(dev);
    }

    let listing = || node_that_lists(vec![listed("acme/widget")]);
    let fakes = [listing(), listing(), listing()];
    let devs = [&f.build, &others[0], &others[1]];
    let nodes: Vec<(&Dev, &Arc<FakeNode>)> = devs.iter().copied().zip(fakes.iter()).collect();
    let studio = desk(&f.studio, &nodes).await;

    for dev in devs {
        studio
            .import(ImportJob {
                repo: "acme/widget",
                machine_id: Some(&dev.id.to_string()),
                folder: None,
                parent: None,
                worktrees: &[],
            })
            .await
            .expect("the import works");
    }

    let key = Key::Sync("acme/widget".to_owned());
    let spec = |mesh: &Mesh| {
        mesh.get(&key)
            .map(|bytes| SyncSpec::from_bytes(&bytes).expect("a spec reads"))
    };
    let sorted = |mut ids: Vec<EndpointId>| {
        ids.sort_unstable();
        ids
    };
    assert_eq!(spec(&f.studio.mesh).expect("synced").folders.len(), 3);

    // Off one of three, deleting its folder there: the other two keep syncing with each other,
    // and only that machine is asked to delete, once its node no longer syncs the project.
    let folder = studio
        .project_machines("acme/widget")
        .await
        .expect("the machines")
        .into_iter()
        .find(|row| row.machine_id == others[1].id.to_string())
        .and_then(|row| row.folder)
        .expect("its folder");
    let said = studio
        .remove_from_machine("ACME/widget", &others[1].id.to_string(), true, None)
        .await
        .expect("it is removed");
    assert_eq!(said, Some(format!("Deleted {folder} on mini-box.")));
    let deletes = |node: &FakeNode| {
        node.ran
            .lock()
            .expect("log")
            .iter()
            .filter(|command| command.contains("BEEP_RM:"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(deletes(&fakes[2]).len(), 1);
    assert!(deletes(&fakes[2])[0].contains(&folder));
    assert!(deletes(&fakes[0]).is_empty() && deletes(&fakes[1]).is_empty());
    let left = spec(&f.studio.mesh).expect("still synced");
    assert_eq!(
        left.folders.keys().copied().collect::<Vec<_>>(),
        sorted(vec![f.build.id, others[0].id])
    );
    assert_eq!(on(&studio).await, sorted(vec![f.build.id, others[0].id]));

    // Off one of two: nothing left to sync with, so the record goes. Its folder stays.
    let said = studio
        .remove_from_machine("acme/widget", &others[0].id.to_string(), false, None)
        .await
        .expect("it is removed");
    assert_eq!(said, None);
    assert!(deletes(&fakes[1]).is_empty());
    assert_eq!(spec(&f.studio.mesh), None);
    assert_eq!(on(&studio).await, vec![f.build.id]);

    // A new session puts every project on two machines in sync: the removed ones stay out.
    let session =
        Session::new(peering(&f.studio, &nodes, &[]), Options::default()).expect("a session");
    let again = session.desk().await.expect("the desk opens");
    assert_eq!(spec(&f.studio.mesh), None);
    assert_eq!(on(&again).await, vec![f.build.id]);

    // The last machine keeps it, and one without it has nothing to remove.
    let refused = |said: Result<Option<String>, FleetError>| match said {
        Err(FleetError::Refused(text)) => text,
        Err(e) => panic!("another error: {e}"),
        Ok(_) => panic!("it was not refused"),
    };
    let said = studio
        .remove_from_machine("acme/widget", &f.build.id.to_string(), true, None)
        .await;
    assert_eq!(refused(said), "A project stays on at least one machine.");
    assert!(deletes(&fakes[0]).is_empty());
    let said = studio
        .remove_from_machine("acme/widget", &others[0].id.to_string(), false, None)
        .await;
    assert_eq!(refused(said), "acme/widget is not on mac-box.");
    assert_eq!(on(&studio).await, vec![f.build.id]);
}

#[tokio::test]
async fn two_desktops_saving_instructions_keep_both_versions() {
    let f = fleet().await;
    let (studio, laptop) = (desk(&f.studio, &[]).await, desk(&f.laptop, &[]).await);
    studio
        .save_instructions("from the studio", None, "")
        .await
        .expect("the studio saves");
    until(&f.laptop.mesh, |m| m.scan("instructions/").len() == 1).await;
    let second = laptop
        .save_instructions("from the laptop", Some(1), "")
        .await
        .expect("the laptop saves on top");
    assert_eq!(second.version, 2);

    for dev in [&f.studio, &f.laptop] {
        until(&dev.mesh, |m| m.scan("instructions/").len() == 2).await;
        let versions = desk(dev, &[]).await.instructions_versions();
        let texts: Vec<_> = versions.iter().map(|v| v.text.as_str()).collect();
        assert_eq!(texts, ["from the laptop", "from the studio"]);
    }
    // Versions saved at the same moment on two desktops are two keys, so neither is lost.
    for (dev, id) in [(&f.studio, "a"), (&f.laptop, "b")] {
        dev.mesh
            .set(
                Key::InstructionVersion(format!("1793000000000.{id}")),
                Some(vec![1]),
            )
            .await
            .expect("a desktop writes it");
    }

    for dev in [&f.studio, &f.laptop] {
        until(&dev.mesh, |m| m.scan("instructions/").len() == 4).await;
    }
    // The groups list does not mistake a version for a group.
    assert!(desk(&f.studio, &[]).await.groups().is_empty());
}

#[tokio::test]
async fn a_projects_runs_read_with_the_hosts_token() {
    let f = fleet().await;
    let api = github().await;
    let node = Arc::new(FakeNode::default());
    let studio = desk(&f.studio, &[(&f.build, &node)]).await.github_api(&api);
    studio
        .save_credential(&Service::GitHub, &SecretText::new(SECRET))
        .await
        .expect("the token is saved");
    studio
        .import(ImportJob {
            repo: "acme/widget",
            machine_id: Some(&f.build.id.to_string()),
            folder: None,
            parent: None,
            worktrees: &[],
        })
        .await
        .expect("the import works");
    let runs = studio.runs("acme/widget").await.expect("the runs read");
    assert_eq!(runs.error, None);
    assert_eq!(runs.runs.len(), 1);
    assert_eq!(runs.runs[0].run.id, 77);
    assert_eq!(runs.hosts[0].repo, "acme/widget");
    assert!(runs.hosts[0].primary && runs.hosts[0].error.is_none());
    let one = studio
        .run("acme/widget", None, 77)
        .await
        .expect("the run reads");
    assert_eq!(one.jobs.len(), 1);
    assert!(one.run.progress.is_some(), "a running run shows its step");
}

#[tokio::test]
async fn a_branch_diff_of_a_mesh_project_is_read_from_its_checkout_with_no_server() {
    let f = fleet().await;
    let node = Arc::new(FakeNode::default());
    let studio = desk(&f.studio, &[(&f.build, &node)]).await;
    studio
        .import(ImportJob {
            repo: "acme/widget",
            machine_id: Some(&f.build.id.to_string()),
            folder: None,
            parent: None,
            worktrees: &[],
        })
        .await
        .expect("the import works");
    // The mesh records the project and where its checkout is: no server is asked.
    assert!(beep_fleet::has_project(&f.studio.mesh, "acme/widget"));
    let places = beep_fleet::places(&f.studio.mesh, "acme/widget");
    assert_eq!(places.len(), 1, "{places:?}");
    let (machine, folder) = places[0].clone();
    assert_eq!(machine, f.build.id);
    // The desktop reads the diff on that machine for the branch, against the checkout's default.
    let client = PeerClient::local(node.session());
    let ask = DiffAsk {
        root: folder.clone(),
        base: String::new(),
        head: "feature/login".into(),
        only: Vec::new(),
        lockfiles: false,
        context: 3,
    };
    let beep_mesh::machine::sessions::NodeWork::Done(diff) =
        beep_mesh::machine::sessions::diff(&client, ask)
            .await
            .expect("the machine answers")
    else {
        panic!("the machine refused the diff");
    };
    assert_eq!((diff.additions, diff.deletions), (3, 1));
    let asked = node.diffed.lock().expect("log").clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].root, folder);
    assert_eq!(asked[0].head, "feature/login");
    assert_eq!(asked[0].base, "");
}

#[tokio::test]
async fn a_move_is_asked_for_in_the_mesh_and_refused_in_plain_words_when_it_cannot_go() {
    use beep_fleet::MoveAsk;
    use beep_proto::node::mesh_state::{SessionMove, StateValue, SyncSpec};
    let f = fleet().await;
    let second = join(&f.studio, DeviceKind::Node, "mac-box").await;
    until(&f.studio.mesh, |m| online(m, second.id)).await;
    until(&f.laptop.mesh, |m| online(m, second.id)).await;
    let desk = desk(&f.studio, &[]).await;
    let spec = SyncSpec {
        ignored: Default::default(),
        folders: [
            (f.build.id, "/srv/build/app".to_owned()),
            (second.id, "/Users/me/app".to_owned()),
        ]
        .into(),
        paused: false,
        rules: String::new(),
    };
    f.studio
        .mesh
        .set(
            Key::Sync("acme/app".to_owned()),
            Some(spec.to_bytes().expect("a spec encodes")),
        )
        .await
        .expect("the spec is written");
    for (dev, folder) in [(&f.build, "/srv/build/app"), (&second, "/Users/me/app")] {
        let place = Place {
            folder: folder.to_owned(),
            imported_ms: 1,
            fork: None,
        };
        f.studio
            .mesh
            .set(
                place_key("acme/app", dev),
                Some(place.to_bytes().expect("encodes")),
            )
            .await
            .expect("written");
    }
    let s1 = SessionId::from("s1");
    let ask = |agent: &'static str, cwd: &'static str| MoveAsk {
        agent,
        id: &s1,
        from: f.build.id,
        to: second.id,
        project: "acme/app",
        cwd,
        mode: None,
        model: None,
        worktrees: Vec::new(),
        stop: false,
    };
    let why = |result: Result<_, FleetError>| match result {
        Err(FleetError::Refused(why)) => why,
        other => panic!("not refused: {:?}", other.map(|_| ())),
    };
    assert!(why(desk.move_session(ask("opencode", "/srv/build/app")).await).contains("yet"));
    assert!(why(desk.move_session(ask("codex", "/elsewhere")).await).contains("outside"));

    let record = desk
        .move_session(ask("codex", "/srv/build/app/crates/a"))
        .await
        .expect("the move is asked for");
    assert_eq!(record.path, "crates/a");
    assert_eq!(desk.moves().len(), 1);
    // A record of a move long over goes when the next move is asked for.
    let old = SessionMove {
        at: 1,
        id: "s0".into(),
        ..record.clone()
    };
    f.studio
        .mesh
        .set(
            Key::SessionMove(SessionId::from("s0")),
            Some(old.to_bytes().expect("a record encodes")),
        )
        .await
        .expect("the old record is written");
    assert_eq!(desk.moves().len(), 2);
    let again = MoveAsk {
        id: &SessionId::from("s2"),
        ..ask("codex", "/srv/build/app")
    };
    desk.move_session(again).await.expect("a second move");
    let mut ids: Vec<_> = desk.moves().into_iter().map(|m| m.id).collect();
    ids.sort();
    assert_eq!(ids, ["s1", "s2"], "the old record is gone");
    desk.cancel_move(&SessionId::from("s2"))
        .await
        .expect("taken back");
    // Another desktop sees it, and may take it back.
    until(&f.laptop.mesh, |m| m.scan("session-move/").len() == 1).await;
    desk.cancel_move(&SessionId::from("s1"))
        .await
        .expect("taken back");
    until(&f.laptop.mesh, |m| m.scan("session-move/").is_empty()).await;
}

#[tokio::test]
async fn a_temporary_device_offline_for_a_day_is_removed_and_a_normal_one_stays() {
    use beep_fleet::temporary::{GONE_AFTER, Leftovers, sweep};
    use std::time::Instant;
    let desk = create("desk").await;
    let other_desk = join(&desk, DeviceKind::Desktop, "other desk").await;
    let ticket = desk
        .mesh
        .invite_temporary(Duration::from_secs(3600))
        .await
        .expect("ticket is minted");
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("temp dir");
    let container = Mesh::join(dir.path(), bind(&key).await, &ticket, "container")
        .await
        .expect("device joins");
    let gone = key.public();
    let normal = join(&desk, DeviceKind::Node, "normal").await;
    until(&other_desk.mesh, |m| m.temporaries().contains(&gone)).await;
    // Both are off now: the container never served, the normal node stops.
    drop(container);
    let normal_id = normal.id;
    drop(normal);
    until(&desk.mesh, |m| !online(m, gone) && !online(m, normal_id)).await;
    let (mut here, mut there) = (Leftovers::default(), Leftovers::default());
    let start = Instant::now();
    assert!(
        sweep(&desk.mesh, &mut here, start)
            .await
            .expect("swept")
            .is_empty()
    );
    assert!(
        sweep(&other_desk.mesh, &mut there, start)
            .await
            .expect("swept")
            .is_empty()
    );
    let later = start + GONE_AFTER - Duration::from_secs(1);
    assert!(
        sweep(&desk.mesh, &mut here, later)
            .await
            .expect("swept")
            .is_empty()
    );
    let due = start + GONE_AFTER;
    let removed = sweep(&desk.mesh, &mut here, due).await.expect("swept");
    assert_eq!(removed.iter().map(|d| d.id).collect::<Vec<_>>(), [gone]);
    assert!(desk.mesh.is_removed(gone));
    assert!(desk.mesh.is_member(normal_id));
    // The other desktop gets there too and finds it done, or removes it first: never an error.
    sweep(&other_desk.mesh, &mut there, due)
        .await
        .expect("swept");
    until(&other_desk.mesh, |m| {
        m.is_removed(gone) && !m.temporaries().contains(&gone)
    })
    .await;
    assert!(
        sweep(&other_desk.mesh, &mut there, due + GONE_AFTER)
            .await
            .expect("swept")
            .is_empty()
    );
    assert!(other_desk.mesh.is_member(normal_id));
}

#[tokio::test]
async fn pi_settings_save_per_field_and_never_overwrite_another_field() {
    use beep_proto::node::mesh_state::{PiField, PiSettings};

    let studio = create("Studio").await;
    let laptop = join(&studio, DeviceKind::Desktop, "Laptop").await;
    let a = desk(&studio, &[]).await;
    let b = desk(&laptop, &[]).await;
    assert_eq!(a.pi(), PiSettings::default());

    // Two desktops save different fields from the same empty view: both stay.
    let theme = PiSettings {
        theme: Some("dark".into()),
        ..PiSettings::default()
    };
    let model = PiSettings {
        default_model: Some("sonnet".into()),
        default_tools: Some(vec![]),
        ..PiSettings::default()
    };
    a.save_pi(&theme, &[PiField::Theme]).await.expect("saves");
    b.save_pi(&model, &[PiField::DefaultModel, PiField::DefaultTools])
        .await
        .expect("saves");
    let both = |mesh: &Mesh| mesh.scan("settings/pi/").len() == 3;
    until(&studio.mesh, both).await;
    until(&laptop.mesh, both).await;
    assert_eq!(a.pi().theme.as_deref(), Some("dark"));
    assert_eq!(a.pi().default_model.as_deref(), Some("sonnet"));
    assert_eq!(a.pi().default_tools, Some(vec![]));
    assert_eq!(a.pi(), b.pi());

    // A cleared field replicates as unset, and the others stay.
    a.save_pi(&PiSettings::default(), &[PiField::Theme])
        .await
        .expect("clears");
    until(&laptop.mesh, |_| b.pi().theme.is_none()).await;
    assert_eq!(b.pi().default_model.as_deref(), Some("sonnet"));

    // A model with no provider saves.
    let alone = PiSettings {
        default_provider: Some("two words".into()),
        ..PiSettings::default()
    };
    assert!(
        b.save_pi(&alone, &[PiField::DefaultProvider])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_node_offer_writes_a_field_only_while_the_mesh_has_the_write_it_was_based_on() {
    use beep_proto::node::mesh_state::{PiField, PiOffered, PiSettings, PiStamp};

    let studio = create("Studio").await;
    let a = desk(&studio, &[]).await;
    let stamp = |field| studio.mesh.stamp(&Key::Pi(field)).map(PiStamp::from);
    let offer = |field, base| PiOffered { field, base };
    let theme = |name: &str| PiSettings {
        theme: Some(name.into()),
        ..PiSettings::default()
    };

    // The mesh holds nothing: an offer based on nothing seeds it.
    let seeded = a
        .import_pi(&theme("dark"), &[offer(PiField::Theme, None)])
        .await
        .expect("imports");
    assert_eq!((seeded.written, seeded.skipped), (1, 0));
    let first = stamp(PiField::Theme).expect("held");

    // A node that still saw it unheld is behind.
    let behind = a
        .import_pi(&theme("light"), &[offer(PiField::Theme, None)])
        .await
        .expect("imports");
    assert_eq!((behind.written, behind.skipped), (0, 1));
    assert_eq!(a.pi().theme.as_deref(), Some("dark"));

    // One based on the held write wins, and its old stamp is behind afterwards.
    let won = a
        .import_pi(&theme("light"), &[offer(PiField::Theme, Some(first))])
        .await
        .expect("imports");
    assert_eq!(won.written, 1);
    assert_ne!(stamp(PiField::Theme), Some(first));
    let stale = a
        .import_pi(&theme("solarized"), &[offer(PiField::Theme, Some(first))])
        .await
        .expect("imports");
    assert_eq!((stale.written, stale.skipped), (0, 1));
    assert_eq!(a.pi().theme.as_deref(), Some("light"));

    // A bad value, a field this build does not know and a good one: only the good one is written.
    let mixed = PiSettings {
        theme: Some("two words".into()),
        default_model: Some("sonnet".into()),
        ..PiSettings::default()
    };
    let done = a
        .import_pi(
            &mixed,
            &[
                offer(PiField::Theme, stamp(PiField::Theme)),
                offer(PiField::Unknown, None),
                offer(PiField::DefaultModel, None),
            ],
        )
        .await
        .expect("imports");
    assert_eq!((done.written, done.skipped), (1, 1));
    assert_eq!(a.pi().theme.as_deref(), Some("light"));
    assert_eq!(a.pi().default_model.as_deref(), Some("sonnet"));

    // A value and its stamp come from one snapshot.
    let stamped = studio.mesh.scan_stamped("settings/pi/theme");
    assert_eq!(stamped.len(), 1);
    assert_eq!(
        Some(stamped[0].2),
        studio.mesh.stamp(&Key::Pi(PiField::Theme))
    );

    // The user's save skips a field this build does not know and writes the rest, even when
    // another is refused.
    let save = PiSettings {
        theme: Some("two words".into()),
        default_provider: Some("anthropic".into()),
        ..PiSettings::default()
    };
    assert!(
        a.save_pi(&save, &[PiField::Theme, PiField::DefaultProvider])
            .await
            .is_err()
    );
    assert_eq!(a.pi().default_provider.as_deref(), Some("anthropic"));
}

#[tokio::test]
async fn ignored_folder_selection_reaches_later_machines_and_preserves_pause_and_places() {
    use beep_proto::node::{mesh_state::ProjectRecord, sync::IgnoredSync};
    let studio = create("studio").await;
    let desk = desk(&studio, &[]).await;
    studio
        .mesh
        .set(
            Key::Project("example/repo".into()),
            Some(
                ProjectRecord {
                    url: "https://example.com/example/repo".into(),
                    ..ProjectRecord::default()
                }
                .to_bytes()
                .unwrap(),
            ),
        )
        .await
        .unwrap();
    let key = Key::Sync("example/repo".into());
    let spec = SyncSpec {
        folders: [(studio.id, "/srv/project".into())].into(),
        paused: true,
        ..SyncSpec::default()
    };
    studio
        .mesh
        .set(key.clone(), Some(spec.to_bytes().unwrap()))
        .await
        .unwrap();
    assert_eq!(
        desk.project_ignored_sync("example/repo", None)
            .await
            .unwrap(),
        IgnoredSync::default()
    );
    let selection = IgnoredSync {
        enabled: true,
        folders: vec!["models".into()],
    };
    desk.project_ignored_sync("example/repo", Some(selection.clone()))
        .await
        .unwrap();
    let later = join(&studio, DeviceKind::Node, "build-box").await;
    until(&later.mesh, |mesh| {
        mesh.get(&key).is_some_and(|bytes| {
            let got = SyncSpec::from_bytes(&bytes).unwrap();
            got.ignored == selection && got.paused && got.folders == spec.folders
        })
    })
    .await;
    assert!(
        desk.project_ignored_sync(
            "example/repo",
            Some(IgnoredSync {
                enabled: true,
                folders: vec!["../outside".into()]
            })
        )
        .await
        .is_err()
    );
    desk.project_ignored_sync(
        "example/repo",
        Some(IgnoredSync {
            enabled: false,
            ..selection.clone()
        }),
    )
    .await
    .unwrap();
    until(&later.mesh, |mesh| {
        mesh.get(&key).is_some_and(|bytes| {
            let got = SyncSpec::from_bytes(&bytes).unwrap();
            !got.ignored.enabled && got.ignored.folders == selection.folders && got.paused
        })
    })
    .await;
}

#[tokio::test]
async fn project_rename_preserves_identity_checkouts_pins_and_sync() {
    use beep_proto::node::mesh_state::{Place, ProjectRecord};
    let dev = create("Desktop").await;
    let desk = desk(&dev, &[]).await;
    let key = Key::Project("acme/widget".into());
    let record = ProjectRecord {
        url: "https://github.com/acme/widget".into(),
        git_auto_recovery: true,
        ..ProjectRecord::default()
    };
    dev.mesh
        .set(key.clone(), Some(record.to_bytes().unwrap()))
        .await
        .unwrap();
    let place_key = Key::Project(format!("acme/widget/{}", dev.id));
    let place = Place {
        folder: "/srv/project".into(),
        imported_ms: 42,
        fork: None,
    };
    dev.mesh
        .set(place_key.clone(), Some(place.to_bytes().unwrap()))
        .await
        .unwrap();
    let sync_key = Key::Sync("acme/widget".into());
    let sync = SyncSpec {
        folders: [(dev.id, place.folder.clone())].into(),
        paused: true,
        ..SyncSpec::default()
    };
    dev.mesh
        .set(sync_key.clone(), Some(sync.to_bytes().unwrap()))
        .await
        .unwrap();
    desk.pin("acme/widget", true).await.unwrap();
    let pinned = dev.mesh.get(&Key::Pin("acme/widget".into()));
    desk.rename_project("acme/widget", " New project ", &[])
        .await
        .unwrap();
    let renamed = ProjectRecord::from_bytes(&dev.mesh.get(&key).unwrap()).unwrap();
    assert_eq!(renamed.display_name.as_deref(), Some("New project"));
    assert_eq!(renamed.url, record.url);
    assert!(renamed.git_auto_recovery);
    assert_eq!(dev.mesh.get(&place_key).unwrap(), place.to_bytes().unwrap());
    assert_eq!(dev.mesh.get(&sync_key).unwrap(), sync.to_bytes().unwrap());
    assert_eq!(dev.mesh.get(&Key::Pin("acme/widget".into())), pinned);
    let imported = desk.imported().await;
    assert_eq!(imported[0].project, "acme/widget");
    assert_eq!(imported[0].display_name.as_deref(), Some("New project"));
    for bad in ["", "  ", "name\nother"] {
        assert!(desk.rename_project("acme/widget", bad, &[]).await.is_err());
    }
    let other = ProjectRecord {
        display_name: Some("Taken".into()),
        ..record
    };
    dev.mesh
        .set(
            Key::Project("acme/other".into()),
            Some(other.to_bytes().unwrap()),
        )
        .await
        .unwrap();
    assert!(
        desk.rename_project("acme/widget", "taken", &[])
            .await
            .is_err()
    );
    assert!(
        desk.rename_project(
            "acme/widget",
            "New project",
            &[RepositoryRename {
                url: "https://github.com/acme/widget".into(),
                name: "../bad".into()
            }]
        )
        .await
        .is_err()
    );
    assert_eq!(
        ProjectRecord::from_bytes(&dev.mesh.get(&key).unwrap()).unwrap(),
        renamed
    );
}

#[tokio::test]
async fn repository_copies_rename_independently_and_retries_keep_successful_hosts() {
    use beep_proto::node::mesh_state::{Place, ProjectRecord};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let deny = Arc::new(AtomicBool::new(true));
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let denied = deny.clone();
    let seen = requests.clone();
    let server = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = [0; 4096];
            let size = socket.read(&mut buffer).await.unwrap();
            let request = String::from_utf8_lossy(&buffer[..size]);
            let line = request.lines().next().unwrap_or_default().to_owned();
            let forbidden = line.starts_with("PATCH /forge/") && denied.load(Ordering::SeqCst);
            if line.starts_with("PATCH ") {
                seen.lock().unwrap().push(line.clone());
            }
            let body = if line.starts_with("GET /user/orgs") {
                r#"[{"login":"acme"}]"#
            } else if line.contains("/actions/runs") {
                r#"{"workflow_runs":[]}"#
            } else {
                r#"{"login":"octo"}"#
            };
            let status = if forbidden { "403 Forbidden" } else { "200 OK" };
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let forge = format!("{api}/forge");
    let remotes = Box::leak(format!("@@dir /srv/widget\nremote.origin.url https://github.com/acme/widget.git\nremote.forge.url {forge}/team/mirror-copy.git\nremote.forge-ssh.url git@127.0.0.1:team/mirror-copy.git\nremote.fork.url https://github.com/fork/widget.git\nremote.unrelated.url {forge}/team/other.git\n").into_boxed_str());
    let f = fleet().await;
    let node = Arc::new(FakeNode {
        prints: vec![(
            "get-regexp",
            "@@dir /srv/widget\nremote.origin.url https://github.com/acme/widget.git\n",
        )],
        ..FakeNode::default()
    });
    let mirror = Arc::new(FakeNode {
        prints: vec![("get-regexp", remotes)],
        ..FakeNode::default()
    });
    let desk = desk(&f.studio, &[(&f.build, &node), (&f.laptop, &mirror)])
        .await
        .github_api(&api);
    desk.save_credential(&Service::GitHub, &SecretText::new(SECRET))
        .await
        .unwrap();
    desk.save_credential(
        &Service::Forgejo {
            url: forge.parse().unwrap(),
        },
        &SecretText::new("example-token"),
    )
    .await
    .unwrap();
    desk.import(ImportJob {
        repo: "acme/widget",
        machine_id: Some(&f.build.id.to_string()),
        folder: None,
        parent: None,
        worktrees: &[],
    })
    .await
    .unwrap();
    f.studio
        .mesh
        .set(
            Key::Project(format!("acme/widget/{}", f.laptop.id)),
            Some(
                Place {
                    folder: "/srv/widget".into(),
                    imported_ms: 0,
                    fork: None,
                }
                .to_bytes()
                .unwrap(),
            ),
        )
        .await
        .unwrap();
    let targets = desk.rename_repositories("acme/widget").await.unwrap();
    assert_eq!(
        targets.len(),
        2,
        "SSH and HTTPS copies are deduplicated, forks and unrelated repos stay out"
    );
    assert_eq!(targets[0].url, "https://github.com/acme/widget");
    assert_eq!(targets[1].url, format!("{forge}/team/mirror-copy"));
    let choices = [
        RepositoryRename {
            url: targets[0].url.clone(),
            name: "renamed".into(),
        },
        RepositoryRename {
            url: targets[1].url.clone(),
            name: "mirrored".into(),
        },
    ];
    let results = desk
        .rename_project("acme/widget", "New name", &choices)
        .await
        .unwrap();
    assert!(matches!(
        results.as_slice(),
        [
            RepositoryRenameResult::Renamed { .. },
            RepositoryRenameResult::Failed { .. }
        ]
    ));
    let key = Key::Project("acme/widget".into());
    let saved = ProjectRecord::from_bytes(&f.studio.mesh.get(&key).unwrap()).unwrap();
    assert_eq!(saved.remote_renames.len(), 1);
    assert_eq!(saved.url, "https://github.com/acme/renamed");
    assert_eq!(saved.display_name.as_deref(), Some("New name"));
    deny.store(false, Ordering::SeqCst);
    let retried = desk
        .rename_project("acme/widget", "New name", &choices[1..])
        .await
        .unwrap();
    assert!(matches!(
        retried.as_slice(),
        [RepositoryRenameResult::Renamed { .. }]
    ));
    let saved = ProjectRecord::from_bytes(&f.studio.mesh.get(&key).unwrap()).unwrap();
    assert_eq!(saved.remote_renames.len(), 2);
    assert_eq!(saved.remote_renames[1].to, format!("{forge}/team/mirrored"));
    let repeated = desk
        .rename_project("acme/widget", "New name", &choices)
        .await
        .unwrap();
    assert!(
        repeated
            .iter()
            .all(|result| matches!(result, RepositoryRenameResult::Renamed { .. }))
    );
    let targets = desk.rename_repositories("acme/widget").await.unwrap();
    assert_eq!(targets[0].url, "https://github.com/acme/renamed");
    assert_eq!(targets[1].url, format!("{forge}/team/mirrored"));
    let runs = desk.runs("acme/widget").await.unwrap();
    assert_eq!(runs.hosts.len(), 2);
    assert!(runs.hosts.iter().any(|host| host.repo == "team/mirrored"));
    let imported = desk
        .import(ImportJob {
            repo: &format!("{forge}/team/mirrored"),
            machine_id: Some(&f.build.id.to_string()),
            folder: None,
            parent: None,
            worktrees: &[],
        })
        .await
        .unwrap();
    assert_eq!(imported.project, "acme/widget");
    assert_eq!(desk.imported().await.len(), 2);
    let calls = requests.lock().unwrap().clone();
    assert_eq!(
        calls
            .iter()
            .filter(|line| line.starts_with("PATCH /repos/"))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|line| line.starts_with("PATCH /forge/"))
            .count(),
        2
    );
    let forged = [RepositoryRename {
        url: "https://github.com/other/widget".into(),
        name: "renamed".into(),
    }];
    assert!(
        desk.rename_project("acme/widget", "Unwanted", &forged)
            .await
            .is_err()
    );
    assert_eq!(requests.lock().unwrap().len(), calls.len());
    server.abort();
}

#[tokio::test]
async fn project_sync_keeps_unset_projects_out_of_syncthing() {
    use beep_proto::node::mesh_state::ProjectRecord;
    let studio = create("studio").await;
    let desk = desk(&studio, &[]).await;
    for (name, syncthing_files) in [("example/unset", None), ("example/kept", Some(true))] {
        let record = ProjectRecord {
            url: format!("https://example.com/{name}"),
            syncthing_files,
            ..ProjectRecord::default()
        };
        studio
            .mesh
            .set(
                Key::Project(name.to_owned()),
                Some(record.to_bytes().unwrap()),
            )
            .await
            .unwrap();
    }

    assert_eq!(
        desk.project_syncthing_mode("example/unset", None)
            .await
            .unwrap(),
        Some(false)
    );
    assert_eq!(
        desk.project_syncthing_mode("example/kept", None)
            .await
            .unwrap(),
        Some(true)
    );

    desk.set_project_sync_enabled(false).await.unwrap();

    assert_eq!(
        desk.project_syncthing_mode("example/unset", None)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_named_agent_account_sits_beside_the_default_one() {
    let f = fleet().await;
    let studio = desk(&f.studio, &[]).await;
    studio
        .save_agent_token("claude", None, &SecretText::new("sk-ant-oat-personal-1111"))
        .await
        .expect("the default token is saved");
    studio
        .save_agent_token(
            "claude",
            Some("Work"),
            &SecretText::new("sk-ant-oat-work-2222"),
        )
        .await
        .expect("the work token is saved");
    studio
        .save_agent_token(
            "codex",
            Some("Work"),
            &SecretText::new("at-work-token-3333"),
        )
        .await
        .expect("a ChatGPT access token is saved");

    // A node reads the named ones as agent logins, apart from the env vars every process gets.
    until(&f.build.mesh, |m| m.scan("credential/").len() == 3).await;
    let mut logins: Vec<(String, String, String)> = f
        .build
        .mesh
        .scan("credential/")
        .iter()
        .filter_map(
            |(_, bytes)| match Credential::from_bytes(bytes).expect("a node reads it") {
                Credential::Agent(login) => Some((
                    login.agent.as_ref().to_owned(),
                    login.name.to_string(),
                    login.env.name,
                )),
                _ => None,
            },
        )
        .collect();
    logins.sort();
    assert_eq!(
        logins,
        [
            (
                "claude".into(),
                "Work".into(),
                "CLAUDE_CODE_OAUTH_TOKEN".into()
            ),
            ("codex".into(), "Work".into(), "CODEX_ACCESS_TOKEN".into()),
        ]
    );

    let accounts = studio.agent_accounts().await.expect("it lists");
    assert_eq!(
        accounts.claude.map(|token| token.last4).as_deref(),
        Some("1111")
    );
    let named: Vec<_> = accounts
        .named
        .iter()
        .map(|named| {
            (
                named.agent.as_ref(),
                named.name.as_ref(),
                named.token.last4.as_str(),
            )
        })
        .collect();
    assert_eq!(
        named,
        [("claude", "Work", "2222"), ("codex", "Work", "3333")]
    );

    studio
        .revoke_agent_token("claude", Some("work"))
        .await
        .expect("the work account goes, whatever its case");
    let accounts = studio.agent_accounts().await.expect("it lists");
    assert!(accounts.claude.is_some());
    assert_eq!(accounts.named.len(), 1);
    assert!(
        studio
            .save_agent_token("claude", Some("default"), &SecretText::new("sk-ant-oat-x"))
            .await
            .is_err()
    );
    // A Codex API key would lose to the machine's own sign-in.
    assert!(
        studio
            .save_agent_token(
                "codex",
                Some("Home"),
                &SecretText::new("sk-proj-example-1234")
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn project_remote_updates_online_checkouts_before_writing_mesh_change() {
    use beep_proto::node::mesh_state::{Place, ProjectRecord};

    let f = fleet().await;
    let project = "local/app";
    let key = Key::Project(project.into());
    f.studio
        .mesh
        .set(
            key.clone(),
            Some(ProjectRecord::default().to_bytes().unwrap()),
        )
        .await
        .unwrap();
    f.studio
        .mesh
        .set(
            Key::Project(format!("{project}/{}", f.build.id)),
            Some(
                Place {
                    folder: "/srv/local-app".into(),
                    imported_ms: 1,
                    fork: None,
                }
                .to_bytes()
                .unwrap(),
            ),
        )
        .await
        .unwrap();

    let observed_during_apply = Arc::new(Mutex::new(Vec::<usize>::new()));
    let mesh_for_hook = f.studio.mesh.clone();
    let key_for_hook = key.clone();
    let observed = observed_during_apply.clone();
    let node = Arc::new(FakeNode {
        on_shell: Some(Arc::new(move |command| {
            if command.contains("remote add") || command.contains("remote remove") {
                let record =
                    ProjectRecord::from_bytes(&mesh_for_hook.get(&key_for_hook).unwrap()).unwrap();
                observed
                    .lock()
                    .expect("observed")
                    .push(record.remote_changes.len());
            }
        })),
        prints: vec![(
            "get-regexp",
            "@@dir /srv/local-app\nremote.origin.url https://github.com/acme/local-app.git\n",
        )],
        ..FakeNode::default()
    });
    let desk = desk(&f.studio, &[(&f.build, &node)]).await;

    let saved = desk
        .save_project_remote(
            project,
            &SaveRemoteRequest {
                name: "origin".into(),
                source: RemoteSource::Url {
                    url: "https://github.com/acme/local-app.git".into(),
                },
                push: false,
            },
        )
        .await
        .expect("remote saved");
    assert_eq!(saved.machines.len(), 1);
    assert_eq!(saved.machines[0].status, RemoteOutcomeStatus::Updated);

    let after_save = ProjectRecord::from_bytes(&f.studio.mesh.get(&key).unwrap()).unwrap();
    assert_eq!(after_save.url, "https://github.com/acme/local-app");
    assert_eq!(after_save.remote_changes.len(), 1);

    let removed = desk
        .remove_project_remote(project, "origin")
        .await
        .expect("remote removed");
    assert_eq!(removed.machines.len(), 1);
    assert_eq!(removed.machines[0].status, RemoteOutcomeStatus::Updated);

    let after_remove = ProjectRecord::from_bytes(&f.studio.mesh.get(&key).unwrap()).unwrap();
    assert!(after_remove.url.is_empty());
    assert_eq!(after_remove.remote_changes.len(), 2);

    // Neither shell write saw the mesh `RemoteChange` yet, so nodes cannot race `.git/config`.
    assert_eq!(*observed_during_apply.lock().unwrap(), vec![0, 1]);
}

/// A device that adds synced projects on its own, and two that sync them: the desk reads and
/// writes the first one's copy of the mesh.
struct Adding {
    _studio: Dev,
    web: Dev,
    a: Dev,
    b: Dev,
}

const WIDGET: &str = "acme/widget";
/// Enough, as a probe of a fake node answers.
const NEEDED: u64 = 1024;

async fn adding() -> Adding {
    let studio = create("Studio").await;
    let web = join(&studio, DeviceKind::Desktop, "web-box").await;
    let a = join(&studio, DeviceKind::Node, "a-box").await;
    let b = join(&studio, DeviceKind::Node, "b-box").await;

    for dev in [&a, &b] {
        until(&web.mesh, |m| online(m, dev.id)).await;
    }

    Adding {
        _studio: studio,
        web,
        a,
        b,
    }
}

fn web_node() -> Arc<FakeNode> {
    Arc::new(FakeNode {
        projects_in: Some("/home/user"),
        ..FakeNode::default()
    })
}

impl Adding {
    /// A desk on the web device, whose own node is `node`.
    async fn desk(&self, node: &Arc<FakeNode>) -> Desk {
        desk(&self.web, &[(&self.web, node)]).await
    }

    async fn put<T: StateValue>(&self, key: Key, value: Option<&T>) {
        let bytes = value.map(|value| value.to_bytes().expect("encodes"));
        self.web.mesh.set(key, bytes).await.expect("written");
    }

    /// `name`'s record, with a checkout on each of `on`.
    async fn project(&self, name: &str, on: &[(&Dev, &str)]) {
        let record = ProjectRecord {
            url: format!("https://github.com/{name}"),
            ..ProjectRecord::default()
        };
        self.put(Key::Project(name.to_owned()), Some(&record)).await;

        for (dev, folder) in on {
            let place = Place {
                folder: (*folder).to_owned(),
                imported_ms: 1,
                fork: None,
            };
            self.put(place_key(name, dev), Some(&place)).await;
        }
    }

    async fn sync(&self, name: &str, on: &[(&Dev, &str)]) {
        let spec = SyncSpec {
            folders: on
                .iter()
                .map(|(dev, folder)| (dev.id, (*folder).to_owned()))
                .collect(),
            ..SyncSpec::default()
        };
        self.put(Key::Sync(name.to_owned()), Some(&spec)).await;
    }

    /// Synced between `a` and `b`.
    async fn synced(&self, name: &str) {
        let on = [(&self.a, "/srv/a"), (&self.b, "/srv/b")];
        self.project(name, &on).await;
        self.sync(name, &on).await;
    }

    fn spec(&self, name: &str) -> Option<SyncSpec> {
        self.web
            .mesh
            .get(&Key::Sync(name.to_owned()))
            .map(|bytes| SyncSpec::from_bytes(&bytes).expect("a spec reads"))
    }

    fn named(&self, name: &str) -> Vec<EndpointId> {
        self.spec(name)
            .map(|spec| spec.folders.keys().copied().collect())
            .unwrap_or_default()
    }

    fn placed(&self, name: &str) -> Option<String> {
        self.web
            .mesh
            .get(&place_key(name, &self.web))
            .map(|bytes| Place::from_bytes(&bytes).expect("a place reads").folder)
    }

    /// Every record of the mesh with when it was written: the same when nothing wrote.
    fn written(&self) -> Vec<(Key, Vec<u8>, (u64, EndpointId))> {
        let mut all = self.web.mesh.scan_stamped("project/");
        all.extend(self.web.mesh.scan_stamped("sync/"));
        all
    }
}

fn place_key(name: &str, dev: &Dev) -> Key {
    Key::Project(format!("{name}/{}", dev.id))
}

fn ids<const N: usize>(devs: [&Dev; N]) -> Vec<EndpointId> {
    let mut ids: Vec<EndpointId> = devs.iter().map(|dev| dev.id).collect();
    ids.sort_unstable();
    ids
}

async fn offered(desk: &Desk) -> Vec<(String, Option<Waiting>)> {
    desk.synced_elsewhere(&BTreeSet::new())
        .await
        .expect("read")
        .into_iter()
        .map(|candidate| (candidate.project, candidate.waiting))
        .collect()
}

async fn added(desk: &Desk, name: &str) -> Added {
    desk.add_synced(name, NEEDED)
        .await
        .unwrap_or_else(|failed| panic!("{}", failed.error))
}

#[tokio::test]
async fn a_project_two_devices_sync_is_added_with_its_files() {
    let f = adding().await;
    f.synced(WIDGET).await;
    let desk = f.desk(&web_node()).await;

    // One it had before is not added again.
    let had = BTreeSet::from([WIDGET.to_owned()]);
    assert!(desk.synced_elsewhere(&had).await.expect("read").is_empty());

    let candidates = desk.synced_elsewhere(&BTreeSet::new()).await.expect("read");
    let [candidate] = candidates.as_slice() else {
        panic!("{} candidates", candidates.len());
    };
    assert_eq!(candidate.folder, "/home/user/acme/widget");
    assert_eq!(candidate.waiting, None);
    assert_eq!(added(&desk, WIDGET).await, Added::Done);

    // Its files come by the sync: it is named with its folder, and has its checkout.
    assert_eq!(f.named(WIDGET), ids([&f.web, &f.a, &f.b]));
    assert_eq!(f.placed(WIDGET).as_deref(), Some("/home/user/acme/widget"));
    assert_eq!(desk.here(), BTreeSet::from([WIDGET.to_owned()]));
    assert_eq!(offered(&desk).await, []);
}

#[tokio::test]
async fn a_folder_with_files_is_left_alone() {
    let f = adding().await;
    f.synced(WIDGET).await;
    let node = Arc::new(FakeNode {
        prints: vec![("BEEP_AUTO:", "BEEP_AUTO: free 100000000\nBEEP_AUTO: keep\n")],
        projects_in: Some("/home/user"),
        ..FakeNode::default()
    });
    let desk = f.desk(&node).await;
    let before = f.written();

    assert_eq!(
        offered(&desk).await,
        [(WIDGET.to_owned(), Some(Waiting::NeedsFolder))]
    );
    assert_eq!(added(&desk, WIDGET).await, Added::NeedsFolder);
    assert_eq!(f.written(), before);
    let ran = node.ran.lock().expect("log");
    assert!(
        !ran.iter().any(|command| command.contains("mkdir")),
        "{ran:?}"
    );
}

#[tokio::test]
async fn a_half_written_removal_is_not_undone() {
    let f = adding().await;
    f.synced(WIDGET).await;
    let desk = f.desk(&web_node()).await;
    assert_eq!(added(&desk, WIDGET).await, Added::Done);
    // `b` is taken off: out of the sync, its checkout not yet gone.
    f.sync(
        WIDGET,
        &[(&f.a, "/srv/a"), (&f.web, "/home/user/acme/widget")],
    )
    .await;
    let before = f.written();

    desk.keep_in_sync().await.expect("kept");

    assert_eq!(f.written(), before);
}

/// A desk over `f.studio` with one node, whose pushed list still has the project, and the
/// machines to push a new one with.
async fn removal(f: &Fleet, node: &Arc<FakeNode>) -> (Desk, Arc<Machines>) {
    let other = node_that_lists(vec![listed("acme/widget")]);
    let machines = peering(&f.studio, &[(&f.build, node), (&f.laptop, &other)], &[]);
    let desk = Desk::open(machines.clone()).await.expect("the desk opens");

    for dev in [&f.build, &f.laptop] {
        desk.import(ImportJob {
            repo: "acme/widget",
            machine_id: Some(&dev.id.to_string()),
            folder: None,
            parent: None,
            worktrees: &[],
        })
        .await
        .expect("the import works");
    }

    (desk, machines)
}

/// `name`, synced and in step.
fn listed(name: &str) -> ProjectStatus {
    ProjectStatus {
        name: name.to_owned(),
        state: SyncState::Idle,
        ..ProjectStatus::default()
    }
}

fn deletes(node: &FakeNode) -> usize {
    let ran = node.ran.lock().expect("log");
    ran.iter()
        .filter(|command| command.contains("BEEP_RM:"))
        .count()
}

fn node_that_lists(synced: Vec<ProjectStatus>) -> Arc<FakeNode> {
    Arc::new(FakeNode {
        prints: vec![("cygpath", "BEEP_RM: deleted\n")],
        synced,
        ..FakeNode::default()
    })
}

#[tokio::test]
async fn a_folder_put_back_while_its_node_let_go_is_not_deleted() {
    let f = fleet().await;
    let node = node_that_lists(vec![listed("acme/widget")]);
    let (desk, machines) = removal(&f, &node).await;
    let build = f.build.id.to_string();
    let key = Key::Sync("acme/widget".to_owned());
    let before = f.studio.mesh.get(&key).expect("synced");
    let removing = desk.remove_from_machine("acme/widget", &build, true, None);
    let undone = async {
        let place = place_key("acme/widget", &f.build);
        until(&f.studio.mesh, |mesh| mesh.get(&place).is_none()).await;
        // A write made before the removal arrives, and only then does the node let go.
        f.studio
            .mesh
            .set(key.clone(), Some(before.clone()))
            .await
            .expect("written");
        machines.snapshots().push(
            f.build.id,
            beep_proto::node::events::Read::SyncList,
            beep_proto::node::events::Value::Sync(Box::new(sync::Reply::Status {
                projects: Vec::new(),
            })),
        );
    };

    let (said, ()) = tokio::join!(removing, undone);

    let said = said.expect("taken off").expect("says what became of it");
    assert!(said.contains("stays"), "{said}");
    assert_eq!(deletes(&node), 0);
}

/// A node from before it could say what it has is never trusted: neither one that would
/// lose its folder, nor one that would keep the only other copy.
#[tokio::test]
async fn a_folder_stays_when_either_node_cannot_say_what_it_has() {
    for released in ["the one that loses it", "the one that keeps it"] {
        let f = fleet().await;
        let node = |old: bool| {
            Arc::new(FakeNode {
                prints: vec![("cygpath", "BEEP_RM: deleted\n")],
                synced: vec![listed("acme/widget")],
                released: old,
                ..FakeNode::default()
            })
        };
        let (losing, keeping) = (
            node(released == "the one that loses it"),
            node(released == "the one that keeps it"),
        );
        let machines = peering(
            &f.studio,
            &[(&f.build, &losing), (&f.laptop, &keeping)],
            &[],
        );
        let desk = Desk::open(machines).await.expect("the desk opens");

        for dev in [&f.build, &f.laptop] {
            desk.import(ImportJob {
                repo: "acme/widget",
                machine_id: Some(&dev.id.to_string()),
                folder: None,
                parent: None,
                worktrees: &[],
            })
            .await
            .expect("the import works");
        }

        let said = desk
            .remove_from_machine("acme/widget", &f.build.id.to_string(), true, None)
            .await
            .expect("taken off")
            .expect("says what became of it");

        assert!(said.contains("stays: "), "{released}: {said}");
        assert!(said.contains("older Beep"), "{released}: {said}");
        assert_eq!(deletes(&losing), 0, "{released}");
    }
}

/// Two desktops that never see each other's writes, each taking `acme/widget` with its folder
/// off one of the two machines that have it: two meshes with the same two machines, which
/// answer both. `both_let_go` holds each machine back until the other let go too, so neither
/// desktop asks before.
async fn taken_off_both() -> [(Arc<FakeNode>, String); 2] {
    let keys = [SecretKey::generate(), SecretKey::generate()];
    let both = Arc::new(tokio::sync::Barrier::new(2));
    let node = || {
        Arc::new(FakeNode {
            prints: vec![("cygpath", "BEEP_RM: deleted\n")],
            synced: vec![listed("acme/widget")],
            told: Some(both.clone()),
            ..FakeNode::default()
        })
    };
    let nodes = [node(), node()];
    let mut desks = Vec::new();

    for name in ["Studio", "Laptop"] {
        let desktop = create(name).await;
        let mut machines = Vec::new();

        for (key, machine) in keys.iter().zip(["build-box", "other-box"]) {
            let dev = join_as(&desktop, DeviceKind::Node, machine, key.clone()).await;
            until(&desktop.mesh, |m| online(m, dev.id)).await;
            machines.push(dev);
        }
        let on = [(&machines[0], &nodes[0]), (&machines[1], &nodes[1])];
        let desk = desk(&desktop, &on).await;

        for dev in &machines {
            desk.import(ImportJob {
                repo: "acme/widget",
                machine_id: Some(&dev.id.to_string()),
                folder: None,
                parent: None,
                worktrees: &[],
            })
            .await
            .expect("the import works");
        }
        desks.push((desk, desktop, machines));
    }
    let [build, second] = keys.map(|key| key.public().to_string());
    let removals = (
        desks[0]
            .0
            .remove_from_machine("acme/widget", &build, true, None),
        desks[1]
            .0
            .remove_from_machine("acme/widget", &second, true, None),
    );
    let answers = tokio::join!(removals.0, removals.1);

    let text = |said: Result<Option<String>, FleetError>| {
        said.expect("taken off").expect("says what became of it")
    };
    let [a, b] = nodes;

    [(a, text(answers.0)), (b, text(answers.1))]
}

#[tokio::test]
async fn two_desktops_that_take_both_copies_at_once_delete_neither() {
    let [(a, first), (b, second)] = taken_off_both().await;

    assert_eq!((deletes(&a), deletes(&b)), (0, 0), "{first} / {second}");
}
