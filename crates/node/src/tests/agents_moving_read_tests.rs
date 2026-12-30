use super::saved::{Folder, Outgoing, Phase, Saved};
use super::{
    progress::Moves,
    read::{ALPN, Access, Leaving, Pulled, pull},
};
use crate::agents::Parts;
use crate::{agents::Agents, membership::Membership};
use beep_proto::SessionId;
use beep_proto::{AgentSlug, node::link};
use iroh::{
    Endpoint, SecretKey,
    endpoint::{Connection, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use std::{fs, path::Path, path::PathBuf, sync::Arc};
use tempfile::TempDir;

const ID: &str = "0b1c2d3e-0000-4000-8000-0123456789ab";

#[derive(Clone)]
enum TestLeaving {
    None,
    Project(PathBuf, Vec<String>),
}

#[derive(Clone)]
struct Server {
    moves: Arc<Moves>,
    allow: bool,
    outgoing: Option<Outgoing>,
    leaving: TestLeaving,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Server")
    }
}

impl ProtocolHandler for Server {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let Ok((send, recv)) = connection.accept_bi().await else {
            return Ok(());
        };
        let (tx, rx) = link(send, recv);
        let allow = self.allow;
        let check = move |_: super::read::Asked, _: &SessionId| allow;
        let outgoing = |_: &SessionId| self.outgoing;
        let leaving_kind = self.leaving.clone();
        let leaving = move |_: &SessionId| match &leaving_kind {
            TestLeaving::None => None,
            TestLeaving::Project(folder, worktrees) => Some(Leaving::Project {
                folder: folder.clone(),
                worktrees: worktrees.clone(),
            }),
        };
        let access = Access {
            check: &check,
            updates: None,
            leaving: &leaving,
            outgoing: self.outgoing.is_some().then_some(&outgoing),
        };
        let _ = super::read::serve(tx, rx, &self.moves, "laptop", access).await;
        connection.closed().await;
        Ok(())
    }
}

struct Source {
    _dir: TempDir,
    rollout: std::path::PathBuf,
    agents: Arc<Agents>,
}

fn source(content: &str) -> Source {
    let dir = TempDir::new().expect("a temp folder");
    let day = dir.path().join("sessions/2026/11/04");
    fs::create_dir_all(&day).expect("folders");
    let rollout = day.join(format!("rollout-2026-11-04T09-30-00-{ID}.jsonl"));
    fs::write(&rollout, content).expect("a rollout");
    let agents = Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            Default::default(),
            crate::logs::found::Stores::at(Some(dir.path()), None, None),
        ),
        ..Parts::default()
    });
    // The sessions open before the last stop run again: none were open.
    agents.reopen.reopened.send_replace(true);
    Source {
        _dir: dir,
        rollout,
        agents: Arc::new(agents),
    }
}

fn header(more: &str) -> String {
    format!(
        "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{ID}\",\"cwd\":\"/srv/app\"}}}}\n{more}"
    )
}

async fn endpoint() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .bind()
        .await
        .expect("an endpoint binds")
}

async fn read_from(server: &Router, copy: &Path, id: &str) -> anyhow::Result<Pulled> {
    let client = endpoint().await;
    let connection = client.connect(server.endpoint().addr(), ALPN).await?;
    let (send, recv) = connection.open_bi().await?;
    let (tx, rx) = link(send, recv);
    pull(
        tx,
        rx,
        super::read::Ask {
            agent: AgentSlug::CODEX,
            id: &SessionId::from(id),
            copy,
        },
    )
    .await
}

fn serving(agents: &Arc<Agents>) -> impl std::future::Future<Output = Router> {
    serving_move(agents, None)
}

fn serving_move(
    agents: &Arc<Agents>,
    outgoing: Option<Outgoing>,
) -> impl std::future::Future<Output = Router> {
    serving_over(agents.moves.clone(), outgoing)
}

fn serving_over(
    moves: Arc<Moves>,
    outgoing: Option<Outgoing>,
) -> impl std::future::Future<Output = Router> {
    let handler = Server {
        moves,
        allow: true,
        outgoing,
        leaving: TestLeaving::None,
    };
    async move {
        let endpoint = endpoint().await;
        Router::builder(endpoint).accept(ALPN, handler).spawn()
    }
}

#[tokio::test]
async fn a_replacement_target_cannot_take_a_session_the_previous_target_may_run() {
    let source = source(&header(""));
    let id = SessionId::from(ID);
    let folder = Folder::new(source._dir.path());
    source.agents.moves.keep_in(folder.clone());
    let mut old = Saved::over(1, Phase::Closed, None);
    old.destination = Some(SecretKey::generate().public());
    folder.save(&id, &old).expect("the source saved its close");

    let next = Outgoing {
        at: 2,
        to: SecretKey::generate().public(),
    };
    let server = serving_move(&source.agents, Some(next)).await;
    let copy = source._dir.path().join("copy.jsonl");

    let pulled = read_from(&server, &copy, ID)
        .await
        .expect("the transcript was copied");
    assert!(
        pulled.live,
        "the next target must wait while the old target settles"
    );

    old.phase = Phase::Done;
    folder
        .save(&id, &old)
        .expect("the source saved the old move's outcome");
    assert!(read_from(&server, &copy, ID).await.is_err());

    folder.clear(&id, old.at);
    let pulled = read_from(&server, &copy, ID)
        .await
        .expect("the old move was cleared");
    assert!(!pulled.live);
    server.shutdown().await.expect("the test router shuts down");
}

#[tokio::test]
async fn a_copy_that_is_not_a_start_of_the_source_is_kept_aside_and_read_again() {
    let source = source(&header("{\"a\":1}\n"));
    let server = serving(&source.agents).await;
    let mine = TempDir::new().expect("a temp folder");
    let copy = mine.path().join("copy.jsonl");
    fs::write(&copy, "something else entirely\n").expect("an old copy");

    read_from(&server, &copy, ID).await.expect("a read");
    assert_eq!(
        fs::read(&copy).expect("copy"),
        fs::read(&source.rollout).unwrap()
    );
    assert_eq!(
        fs::read(mine.path().join("copy.jsonl.diverged")).expect("the old copy"),
        b"something else entirely\n"
    );
}

#[tokio::test]
async fn a_device_outside_the_mesh_is_turned_away() {
    let source = source(&header(""));
    let handler =
        crate::agents::SessionsAlpn::new(source.agents.moves.clone(), Membership::default());
    let server = Router::builder(endpoint().await)
        .accept(ALPN, handler)
        .spawn();
    let client = endpoint().await;
    let connection = client
        .connect(server.endpoint().addr(), ALPN)
        .await
        .expect("connects");
    let closed = connection.closed().await;
    assert!(
        format!("{closed:?}").contains("not in the mesh"),
        "{closed:?}"
    );
}

/// A source that sends the file name it is told to.
#[derive(Clone)]
struct Naming(&'static str);

impl std::fmt::Debug for Naming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Naming")
    }
}

impl ProtocolHandler for Naming {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let Ok((send, recv)) = connection.accept_bi().await else {
            return Ok(());
        };
        let (mut tx, mut rx) = link(send, recv);
        let _ = rx.recv::<super::read::Request>().await;
        let _ = tx
            .send(&super::read::Reply::Head {
                from: 0,
                file_name: self.0.to_owned(),
            })
            .await;
        let _ = tx
            .send(&super::read::Reply::End {
                size: 0,
                live: false,
            })
            .await;
        connection.closed().await;
        Ok(())
    }
}

#[tokio::test]
async fn a_source_that_names_the_transcript_outside_the_store_is_refused_and_nothing_is_written() {
    for name in [
        "../../escape.jsonl",
        "/tmp/escape.jsonl",
        "a/b.jsonl",
        "x.txt",
    ] {
        let server = Router::builder(endpoint().await)
            .accept(ALPN, Naming(name))
            .spawn();
        let mine = TempDir::new().expect("a temp folder");
        let copy = mine.path().join("copy.jsonl");
        let err = read_from(&server, &copy, ID).await.expect_err("refused");
        assert!(err.is::<super::read::Refused>(), "{name}: {err:#}");
        assert!(!copy.exists(), "{name}");
    }
}

#[test]
fn a_move_record_lets_only_its_two_machines_read_and_ask() {
    use super::{alpn::permits, read::Asked};
    use beep_proto::node::mesh_state::SessionMove;
    let (a, b, c) = (
        SecretKey::generate().public(),
        SecretKey::generate().public(),
        SecretKey::generate().public(),
    );
    let record = SessionMove {
        agent: AgentSlug::CODEX,
        id: ID.into(),
        from: a,
        to: b,
        project: "p".into(),
        path: String::new(),
        mode: None,
        model: None,
        worktrees: Vec::new(),
        conversation: None,
        stop: false,
        at: 1,
        worktree: None,
    };
    // The source serves its target.
    assert!(permits(
        Some(&record),
        a,
        b,
        Asked::Read,
        &SessionId::from(ID)
    ));
    // Nobody else reads, a member of the mesh or not, and not the other way.
    assert!(!permits(
        Some(&record),
        a,
        c,
        Asked::Read,
        &SessionId::from(ID)
    ));
    assert!(!permits(
        Some(&record),
        b,
        a,
        Asked::Read,
        &SessionId::from(ID)
    ));
    assert!(!permits(None, a, b, Asked::Read, &SessionId::from(ID)));
    assert!(!permits(
        Some(&record),
        a,
        b,
        Asked::Read,
        &SessionId::from("another-session")
    ));
    // The target answers its source.
    let state = Asked::State(record.at);
    assert!(permits(Some(&record), b, a, state, &SessionId::from(ID)));
    assert!(!permits(Some(&record), b, c, state, &SessionId::from(ID)));
    assert!(!permits(Some(&record), a, b, state, &SessionId::from(ID)));
    assert!(!permits(
        Some(&record),
        b,
        a,
        Asked::State(record.at + 1),
        &SessionId::from(ID)
    ));
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A project folder with a worktree the session made (`feat`, a commit
/// and an untracked file ahead of main) and one it did not (`other`).
fn project() -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().expect("a temp folder");
    let main = dir.path().join("app");
    fs::create_dir(&main).expect("a folder");
    git(&main, &["init", "-q", "--initial-branch=main"]);
    fs::write(main.join("a.txt"), "one\n").expect("a file");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "first"]);
    git(
        &main,
        &["worktree", "add", "-q", "-b", "feat", ".worktrees/feat"],
    );
    git(
        &main,
        &["worktree", "add", "-q", "-b", "other", ".worktrees/other"],
    );
    let feat = main.join(".worktrees/feat");
    fs::write(feat.join("b.txt"), "two\n").expect("a file");
    git(&feat, &["add", "b.txt"]);
    git(&feat, &["commit", "-q", "-m", "on feat"]);
    fs::write(feat.join("new.txt"), "untracked\n").expect("a file");
    (dir, main)
}

async fn project_server() -> (TempDir, std::path::PathBuf, Router) {
    let (dir, main) = project();
    let agents = Agents::default();
    agents.reopen.reopened.send_replace(true);
    let endpoint = endpoint().await;
    let worktrees = vec![
        main.join(".worktrees/feat").to_string_lossy().into_owned(),
        main.join(".worktrees/gone").to_string_lossy().into_owned(),
        "/elsewhere/wt".to_owned(),
    ];
    let router = Router::builder(endpoint)
        .accept(
            ALPN,
            Server {
                moves: agents.moves.clone(),
                allow: true,
                outgoing: None,
                leaving: TestLeaving::Project(main.clone(), worktrees),
            },
        )
        .spawn();
    (dir, main, router)
}

async fn stream(server: &Router) -> (beep_proto::node::LinkTx, beep_proto::node::LinkRx) {
    let client = endpoint().await;
    let connection = client
        .connect(server.endpoint().addr(), ALPN)
        .await
        .expect("connects");
    let (send, recv) = connection.open_bi().await.expect("a stream");
    // The connection lives as long as the client endpoint the stream holds.
    std::mem::forget(client);
    link(send, recv)
}

#[tokio::test]
async fn a_worktree_the_session_did_not_make_is_refused() {
    let (_dir, _main, server) = project_server().await;
    let (tx, rx) = stream(&server).await;
    let ask = super::read::WorktreeAsk {
        id: &SessionId::from(ID),
        path: ".worktrees/other",
        base: "",
        bundle: false,
    };
    let refused = super::read::worktree(tx, rx, &ask)
        .await
        .expect_err("not the session's");
    assert!(format!("{refused:#}").contains("refused"), "{refused:#}");
}
