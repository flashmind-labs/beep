use super::*;
use crate::agents::{Agents, Begin, Parts, session::Session};
use beep_proto::node::agent::Status;
use beep_proto::watched;
use chrono::Local;
use std::{path::Path, time::Duration};
use tokio::time::timeout;

/// An ACP adapter in shell that logs each line it reads to `$1`, names
/// its session after its process, can load it and ends every prompt at once.
const ADAPTER: &str = r#"
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}'
while read -r line; do
  log "$1"
  case "$line" in
    *'"session/new"'*) reply '{"sessionId":"s-'$$'"}' ;;
    *'"session/load"'*) reply '{}' ;;
    *'"text":"hold'*) ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) reply '{}' ;;
  esac
done
"#;

fn routine(session: &Session, schedule: Schedule, due_at: u64) -> Routine {
    Routine {
        id: RoutineId::new("a1b2c3"),
        session: session.link_name(),
        agent: session.agent.clone(),
        prompt: "check the logs".to_owned(),
        schedule,
        due_at,
        created_at: 0,
        cwd: String::new(),
        subagent: false,
        child: None,
        retrying: false,
        harness: None,
        model: None,
    }
}

async fn until(session: &Session, done: impl FnMut(&crate::agents::live::Live) -> bool) {
    timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut session.live.clone(), done),
    )
    .await
    .expect("the session got there in time")
    .expect("the session is kept");
}

fn prompts(log: &Path) -> usize {
    std::fs::read_to_string(log)
        .expect("the adapter's log")
        .matches(r#""method":"session/prompt""#)
        .count()
}

#[tokio::test]
async fn a_due_routine_prompts_its_session_and_reopens_an_ended_one() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let log = dir.path().join("log");
    let kind = crate::agents::tests::script("fake", ADAPTER, &log);
    let agents = Agents::new(Parts {
        kinds: vec![kind.clone()],
        node_dir: Some(dir.path().to_path_buf()),
        ..Parts::default()
    });
    let session = agents
        .starter
        .start(
            &kind,
            Some(&dir.path().to_string_lossy()),
            Begin {
                prompt: Some("hello".into()),
                ..Begin::default()
            },
        )
        .await
        .expect("the session starts");
    until(&session, |live| live.info.turns == 1).await;

    let now = Local::now();
    let at = u64::try_from(now.timestamp()).unwrap();
    let past = at - 10;
    let due = routine(&session, Schedule::Every(Duration::from_secs(3600)), past);
    agents.routines.create(due.clone()).expect("it is kept");
    assert_eq!(agents.routines.due(now).len(), 1);

    // A chat on its way to another machine is left alone, its slot kept.
    agents.starter.fire(due.clone(), now, &|_| true).await;
    assert_eq!(prompts(&log), 1, "only the chat's own prompt went");
    let held = agents.routines.of(&session.link_name())[0].due_at;
    assert!((at + 290..=at + 310).contains(&held), "{held}");

    agents.starter.fire(due.clone(), now, &|_| false).await;
    until(&session, |live| live.info.turns == 2).await;

    let read = std::fs::read_to_string(&log).expect("the adapter's log");
    assert!(read.contains("check the logs"), "{read}");
    assert!(
        read.contains("Routine a1b2c3 (every 1h) runs now"),
        "{read}"
    );
    let next = agents.routines.of(&session.link_name())[0].due_at;
    assert!(next > past + 3500, "{next}");

    session.close().await;
    until(&session, |live| live.status() == Status::Ended).await;
    agents.starter.fire(due, now, &|_| false).await;

    let reopened = agents
        .sessions
        .get(&session.link_name())
        .expect("the session is back");
    until(&reopened, |live| live.info.turns >= 1).await;
    let read = std::fs::read_to_string(&log).expect("the adapter's log");
    assert!(read.contains(r#""method":"session/load""#), "{read}");
    assert_eq!(prompts(&log), 3);
    agents.shutdown().await;
}

#[tokio::test]
async fn routines_survive_a_restart_and_a_missed_run_fires_once() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let events = crate::events::Hub::default();
    let routines = Routines::open(Some(dir.path()), events.clone());
    let session = SessionId::new("held-1");
    let hour = Schedule::Every(Duration::from_secs(3600));
    let now = Local::now();
    let at = u64::try_from(now.timestamp()).unwrap();
    let new = |id: &str, due_at: u64| Routine {
        id: RoutineId::new(id),
        session: session.clone(),
        agent: "fake".to_owned(),
        prompt: "again".to_owned(),
        schedule: hour.clone(),
        due_at,
        created_at: 0,
        cwd: String::new(),
        subagent: false,
        child: None,
        retrying: false,
        harness: None,
        model: None,
    };

    // Two hours missed, one hour ahead, and one cancelled.
    routines.create(new("missed", at - 7200)).unwrap();
    routines.create(new("ahead", at + 3600)).unwrap();
    routines.create(new("gone", at - 5)).unwrap();
    assert!(routines.cancel(&session, &RoutineId::new("gone")));
    drop(routines);

    let routines = Routines::open(Some(dir.path()), events);
    assert_eq!(routines.of(&session).len(), 2);
    let due = routines.due(now);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, RoutineId::new("missed"));

    routines.fired(&due[0].id, now);
    assert!(routines.due(now).is_empty());
    let saved = std::fs::read_to_string(dir.path().join("routines.json")).unwrap();
    assert!(saved.contains(&(at + 3600).to_string()), "{saved}");

    routines.forget(&session);
    assert!(routines.of(&session).is_empty());
}

#[test]
fn old_routines_load_in_chat_and_a_child_is_kept() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    std::fs::write(
        dir.path().join("routines.json"),
        r#"[{"id":"old","session":"held-1","agent":"fake","prompt":"again","schedule":3600,"due_at":10,"created_at":0}]"#,
    )
    .expect("the old file");
    let routines = Routines::open(Some(dir.path()), crate::events::Hub::default());
    let old = routines.all().remove(0);

    assert!(!old.subagent);
    assert_eq!(old.child, None);
    assert_eq!(old.harness, None);
    assert_eq!(old.model, None);

    routines.set_child(&old.id, SessionId::new("child-1"));
    drop(routines);

    let routines = Routines::open(Some(dir.path()), crate::events::Hub::default());

    assert_eq!(routines.all()[0].child, Some(SessionId::new("child-1")));
}

#[test]
fn a_once_routine_is_dropped_when_it_runs() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let routines = Routines::open(Some(dir.path()), crate::events::Hub::default());
    let session = SessionId::new("held-1");
    let now = Local::now();
    let at = u64::try_from(now.timestamp()).unwrap();
    routines
        .create(Routine {
            id: RoutineId::new("once"),
            session: session.clone(),
            agent: "fake".to_owned(),
            prompt: "remind".to_owned(),
            schedule: Schedule::At(at - 5),
            due_at: at - 5,
            created_at: 0,
            cwd: String::new(),
            subagent: false,
            child: None,
            retrying: false,
            harness: None,
            model: None,
        })
        .unwrap();
    drop(routines);

    let routines = Routines::open(Some(dir.path()), crate::events::Hub::default());
    let due = routines.due(now);
    assert_eq!(due.len(), 1);
    assert!(routines.fired(&due[0].id, now));
    assert!(routines.of(&session).is_empty());
    assert!(!routines.fired(&due[0].id, now));
}
