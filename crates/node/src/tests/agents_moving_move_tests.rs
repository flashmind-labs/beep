//! The source's side of a move, with a shell script for the agent, and the
//! pieces the target uses.

use super::{
    Env,
    harness::Stored,
    progress::Target,
    saved::{Folder, Phase},
    source,
    store::{StoreRoots, write},
};
use crate::agents::{AgentKind, Agents, Begin, Parts};
use beep_mesh::{Mesh, transport_config};
use beep_proto::SessionId;
use beep_proto::watched;
use beep_proto::{
    AgentSlug,
    node::{agent::Status, mesh_state::SessionMove},
};
use iroh::{Endpoint, SecretKey, endpoint::presets};
use std::{collections::BTreeMap, fs, path::PathBuf, sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::sync::watch;
use tokio::time::timeout;

/// An ACP adapter in shell. It asks permission on the prompt "first" and
/// ends that turn once answered or cancelled; other prompts end at once.
const ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
read -r line
reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}'
while read -r line; do
  case "$line" in
    *'"session/new"'*) reply '{"sessionId":"held-1"}' ;;
    *'"session/load"'*) reply '{}' ;;
    *'"text":"first'*) prompt=$(id)
      echo '{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{"sessionId":"held-1","toolCall":{"toolCallId":"t1","title":"Run cargo test"},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}]}}' ;;
    *'"p1"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt" ;;
    *'"session/cancel"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt" ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) reply '{}' ;;
  esac
done
"#;

fn kind() -> AgentKind {
    AgentKind {
        name: "fake".into(),
        program: "sh".into(),
        args: vec!["-c".into(), ADAPTER.into(), "fake-adapter".into()],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

struct Source {
    _dir: TempDir,
    agents: Arc<Agents>,
    env: Env,
    work: PathBuf,
}

async fn source_env() -> Source {
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .bind()
        .await
        .expect("an endpoint binds");
    let mesh = Mesh::create(&dir.path().join("mesh"), endpoint.clone(), "laptop")
        .await
        .expect("the mesh is made");
    let work = dir.path().join("work");
    fs::create_dir_all(&work).expect("a work folder");
    let agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind()],
        ..Parts::default()
    }));
    agents.starter.reopen(Vec::new()).await;
    let env = Env {
        moves: agents.moves.clone(),
        starter: agents.starter.clone(),
        family: agents.family.clone(),
        usage: agents.usage.clone(),
        catalog: agents.catalog.clone(),
        mesh,
        endpoint,
        state: Folder::new(dir.path()),
        roots: StoreRoots {
            claude: dir.path().join("claude"),
            codex: dir.path().join("codex"),
            pi: dir.path().join("pi"),
            omp: dir.path().join("omp"),
            grok: dir.path().join("grok"),
            flsh: dir.path().join("flsh"),
            agy: dir.path().join("agy"),
        },
    };
    Source {
        _dir: dir,
        agents,
        env,
        work,
    }
}

fn record(env: &Env, stop: bool) -> SessionMove {
    SessionMove {
        agent: AgentSlug::from("fake"),
        id: "held-1".into(),
        from: env.mesh.me(),
        to: SecretKey::generate().public(),
        project: "org/app".into(),
        path: String::new(),
        mode: None,
        model: None,
        worktrees: Vec::new(),
        conversation: None,
        stop,
        at: 1_793_696_400_000,
        worktree: None,
    }
}

async fn asking(source: &Source) -> Arc<crate::agents::Session> {
    let session = source
        .agents
        .starter
        .start(
            &kind(),
            Some(&source.work.to_string_lossy()),
            Begin {
                prompt: Some("first".into()),
                ..Begin::default()
            },
        )
        .await
        .expect("the session starts");
    let mut live = session.live.clone();
    timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| live.status() == Status::Asking),
    )
    .await
    .expect("the turn asks in time")
    .expect("the session is kept");
    session
}

/// A source that hears of its target through `said`, which a test fills.
fn told(first: Target) -> (watch::Sender<Target>, watch::Receiver<Target>) {
    watch::channel(first)
}

async fn ended(session: &crate::agents::Session) {
    let mut live = session.live.clone();
    timeout(
        Duration::from_secs(30),
        watched::wait_for(&mut live, |live| live.status() == Status::Ended),
    )
    .await
    .expect("the session ends in time")
    .expect("the session is kept");
}

#[tokio::test]
async fn a_target_that_gives_up_after_the_session_ended_has_it_start_again_here() {
    let source = source_env().await;
    let session = asking(&source).await;
    let record = record(&source.env, true);
    let (said, mut target) = told(Target::Taken);
    let moving = source::run(&source.env, &record, &mut target);
    tokio::pin!(moving);
    tokio::select! {
        done = &mut moving => panic!("the move ended early: {done:?}"),
        () = ended(&session) => {}
    }
    said.send(Target::Failed("the files did not come".into()))
        .expect("the source listens");
    let done = timeout(Duration::from_secs(30), moving)
        .await
        .expect("it ends in time");
    assert!(done.is_err(), "the move did not happen");
    assert!(
        source.agents.sessions.runs(&SessionId::from("held-1")),
        "the session runs again where it was"
    );
    assert_eq!(
        source
            .env
            .state
            .load(&SessionId::from("held-1"))
            .map(|saved| saved.phase),
        Some(Phase::Failed)
    );
    source.agents.shutdown().await;
}

#[tokio::test]
async fn a_move_cancelled_after_the_session_ended_does_not_start_it_while_the_target_is_away() {
    let source = source_env().await;
    let session = asking(&source).await;
    let record = record(&source.env, true);
    let (_said, mut target) = told(Target::Taken);
    {
        let moving = source::run(&source.env, &record, &mut target);
        tokio::pin!(moving);
        tokio::select! {
            done = &mut moving => panic!("the move ended early: {done:?}"),
            () = ended(&session) => {}
        }
    }
    // The target took it and cannot be asked since: it may run it.
    source::cancel(
        &source.env,
        &SessionId::from("held-1"),
        record.at,
        record.to,
    )
    .await;
    assert!(
        !source.agents.sessions.runs(&SessionId::from("held-1")),
        "the session does not run on two machines"
    );
    source.agents.shutdown().await;
}

#[test]
fn a_transcript_is_written_private_and_a_different_one_is_kept_aside() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().expect("a temp folder");
    let path = dir.path().join("projects/-work-app/s1.jsonl");
    let stored = |text: &str| Stored {
        bytes: text.as_bytes().to_vec(),
        path: PathBuf::from("s1.jsonl"),
    };
    write(&path, &stored("a\n")).expect("written");
    assert_eq!(
        fs::metadata(&path).expect("it exists").permissions().mode() & 0o777,
        0o600
    );
    // The same session moving back: the new one only adds.
    write(&path, &stored("a\nb\n")).expect("replaced");
    assert_eq!(fs::read_to_string(&path).expect("read"), "a\nb\n");
    let kept = || -> Vec<PathBuf> {
        fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|f| f.path())
            .filter(|f| f.to_string_lossy().contains(".replaced-"))
            .collect()
    };
    assert!(kept().is_empty());
    // Another history under that name is not thrown away.
    write(&path, &stored("x\n")).expect("replaced");
    assert_eq!(fs::read_to_string(&path).expect("read"), "x\n");
    let kept = kept();
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read_to_string(&kept[0]).expect("kept"), "a\nb\n");
}
