use super::*;
use crate::agents::{Agents, Parts};
use crate::{
    agents::{AgentKind, Session, live::Live},
    link::restart::Reopen,
};
use beep_proto::ModelId;
use beep_proto::node::agent::EntryKind;
use beep_proto::watched;
use std::time::Duration;
use std::{path::Path, sync::Arc};
use tokio::{sync::watch, time::timeout};

/// An ACP adapter in shell that logs each line it reads to `$1`. It
/// asks permission on the prompt "first" and ends that turn once
/// answered; other prompts end at once. It can load sessions.
const ADAPTER: &str = r#"
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}'
while read -r line; do
  log "$1"
  case "$line" in
    *'"session/new"'*) reply '{"sessionId":"held-1"}' ;;
    *'"session/load"'*) reply '{}' ;;
    *'"text":"first'*) prompt=$(id)
      echo '{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{"sessionId":"held-1","toolCall":{"toolCallId":"t1","title":"Run cargo test"},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}]}}' ;;
    *'"p1"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt" ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) reply '{}' ;;
  esac
done
"#;

fn adapter(log: &Path) -> AgentKind {
    crate::agents::tests::script("fake", ADAPTER, log)
}

/// `ADAPTER` as an agent that resumes sessions with `session/resume`,
/// which replays nothing, as flsh before 0.2.8 does.
fn resuming_adapter(log: &Path) -> AgentKind {
    let mut kind = adapter(log);
    kind.args[1] = kind.args[1].replace(
        r#""agentCapabilities":{"loadSession":true}"#,
        r#""agentCapabilities":{"sessionCapabilities":{"resume":{}}}"#,
    );
    kind
}

fn begin(prompt: &str) -> Begin {
    Begin {
        prompt: Some(prompt.into()),
        ..Begin::default()
    }
}

async fn until(live: &mut watch::Receiver<Live>, done: impl FnMut(&Live) -> bool) {
    timeout(Duration::from_secs(20), watched::wait_for(live, done))
        .await
        .expect("the session got there in time")
        .expect("the session is kept");
}

/// Queues a prompt while the first turn waits for an answer.
async fn queued_during_a_turn(agents: &Agents, kind: &AgentKind, cwd: &Path) -> Arc<Session> {
    let session = agents
        .starter
        .start(kind, Some(&cwd.to_string_lossy()), begin("first"))
        .await
        .expect("the session starts");
    let mut live = session.live.clone();
    until(&mut live, |live| live.status() == Status::Asking).await;
    session
        .order(Command::Prompt("after".to_owned().into()))
        .await
        .expect("the prompt is taken");
    session
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn an_update_restarts_once_the_busy_session_closes() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let kind = adapter(&dir.path().join("log"));
    let agents = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    let session = agents
        .starter
        .start(&kind, Some(&dir.path().to_string_lossy()), begin("first"))
        .await
        .expect("the session starts");
    let mut live = session.live.clone();
    until(&mut live, |live| live.status() == Status::Asking).await;
    let restarted = agents
        .reopen
        .restart_when_idle(Duration::from_secs(600), async {});
    tokio::pin!(restarted);
    assert!(
        futures::poll!(&mut restarted).is_pending(),
        "a turn waiting for an answer holds the restart"
    );
    session.close().await;
    timeout(Duration::from_secs(20), restarted)
        .await
        .expect("a closed session no longer holds the restart");
    agents.shutdown().await;
}

#[tokio::test]
async fn a_held_session_resumes_after_the_restart_with_its_prompt() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let log = dir.path().join("log");
    let kind = adapter(&log);
    let before = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    let _session = queued_during_a_turn(&before, &kind, dir.path()).await;
    before.shutdown().await;
    let stopped = before.reopen.open_sessions();
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].session, "held-1");
    assert_eq!(stopped[0].title.as_deref(), Some("first"));
    assert_eq!(
        stopped[0].held,
        [
            Prompt::from(crate::tags::context(CONTINUE)),
            Prompt::from("after".to_owned())
        ]
    );
    let read = std::fs::read_to_string(&log).expect("the adapter's log");
    assert!(!read.contains(r#""text":"after""#), "{read}");

    let after = Agents::new(Parts {
        kinds: vec![kind],
        ..Parts::default()
    });
    after.catalog.settings_arrived();
    after.starter.reopen(stopped).await;
    let session = after
        .sessions
        .get(&SessionId::from("held-1"))
        .expect("resumed under the agent's id");
    let mut live = session.live.clone();
    until(&mut live, |live| live.info.turns == 2).await;
    let read = std::fs::read_to_string(&log).expect("the adapter's log");
    assert!(read.contains("session/load"), "{read}");
    assert!(
        read.find(CONTINUE).expect("continued")
            < read.find(r#""text":"after""#).expect("queued prompt"),
        "{read}"
    );
    after.shutdown().await;
}

#[tokio::test]
async fn a_session_resumed_without_a_replay_keeps_its_transcript() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let log = dir.path().join("log");
    let kind = resuming_adapter(&log);
    let before = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    let session = before
        .starter
        .start(&kind, Some(&dir.path().to_string_lossy()), begin("hello"))
        .await
        .expect("the session starts");
    let mut live = session.live.clone();
    until(&mut live, |live| live.info.turns == 1).await;
    before.shutdown().await;
    let mut stopped = before.reopen.open_sessions();
    assert_eq!(stopped.len(), 1);
    stopped[0].started_at = 100;
    stopped[0].last_activity = 200;

    let after = Agents::new(Parts {
        kinds: vec![kind],
        ..Parts::default()
    });
    after.catalog.settings_arrived();
    after.starter.reopen(stopped).await;
    let resumed = after
        .sessions
        .get(&SessionId::from("held-1"))
        .expect("resumed under the agent's id");
    let mut live = resumed.live.clone();
    until(&mut live, |live| live.status() == Status::Idle).await;
    assert_eq!(watched::read(&live, |live| live.info.started_at), 100);
    assert_eq!(watched::read(&live, |live| live.info.last_activity), 200);
    let read = std::fs::read_to_string(&log).expect("the adapter's log");
    assert!(read.contains("session/resume"), "{read}");
    let shown: Vec<(EntryKind, String)> = watched::read(&live, |live| live.transcript(100))
        .0
        .into_iter()
        .map(|entry| (entry.kind, entry.text))
        .collect();
    assert_eq!(
        shown,
        [
            (EntryKind::Other, RESUMED.to_owned()),
            (EntryKind::User, "hello".to_owned()),
        ]
    );
    after.shutdown().await;
}

#[test]
fn a_new_note_reads_as_an_old_node_keeps_it() {
    /// `Reopen` as beep-node 0.7.12 reads it.
    #[derive(serde::Deserialize)]
    struct OldReopen {
        sessions: Vec<serde_json::Value>,
        terminals: Vec<serde_json::Value>,
        #[serde(default)]
        models: Vec<OldModel>,
        #[serde(default)]
        worktrees: Vec<OldWorktrees>,
    }
    #[derive(serde::Deserialize)]
    struct OldModel {
        session: String,
        model: ModelId,
    }
    #[derive(serde::Deserialize)]
    struct OldWorktrees {
        session: String,
        worktrees: Vec<String>,
    }

    let dir = tempfile::tempdir().expect("a temporary folder");
    let saved = SavedSession {
        info: SessionInfo {
            id: "s1".into(),
            model: Some(ModelId::new("deep")),
            worktrees: vec!["/srv/project/.worktrees/fix".into()],
            ..SessionInfo::default()
        },
        effort: None,
        fast: None,
        account: None,
        named: false,
        closed_by_user: false,
        closing_done: false,
    };
    Reopen::new(Vec::new(), Vec::new(), vec![saved])
        .save(dir.path())
        .expect("the note writes");

    let text = std::fs::read_to_string(dir.path().join("reopen.json")).expect("the note");
    let old: OldReopen = serde_json::from_str(&text).expect("an old node reads it");
    assert!(old.sessions.is_empty() && old.terminals.is_empty());
    assert_eq!(old.models.len(), 1);
    assert_eq!(
        (old.models[0].session.as_str(), &old.models[0].model),
        ("s1", &ModelId::new("deep"))
    );
    assert_eq!(old.worktrees.len(), 1);
    assert_eq!(old.worktrees[0].session, "s1");
    assert_eq!(
        old.worktrees[0].worktrees,
        vec!["/srv/project/.worktrees/fix".to_owned()]
    );
}

#[tokio::test]
async fn a_session_that_could_not_resume_is_noted_for_the_next_start() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let kind = adapter(&dir.path().join("log"));
    let before = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    queued_during_a_turn(&before, &kind, dir.path()).await;
    before.shutdown().await;
    let stopped = before.reopen.open_sessions();

    // Its agent is missing this time.
    let after = Agents::new(Parts::default());
    after.catalog.settings_arrived();
    after.starter.reopen(stopped.clone()).await;

    assert_eq!(after.reopen.open_sessions(), stopped);
    after.reopen.forget_saved(&stopped[0].session);
    assert!(after.reopen.open_sessions().is_empty());
}
