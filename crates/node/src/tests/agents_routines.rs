use super::*;
use crate::agents::{
    Agents, Begin, Parts,
    session::{Command, Session},
};
use beep_proto::node::agent::Status;
use beep_proto::watched;
use chrono::Local;
use chrono::{Datelike, TimeZone, Timelike, Weekday};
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

fn sent(log: &Path) -> bool {
    std::fs::read_to_string(log)
        .expect("the adapter's log")
        .contains("check the logs")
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
async fn a_subagent_run_closes_its_child_once_the_chat_heard_it() {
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
    let past = u64::try_from(now.timestamp()).unwrap() - 10;
    let due = Routine {
        subagent: true,
        ..routine(&session, Schedule::Every(Duration::from_secs(3600)), past)
    };
    agents.routines.create(due.clone()).expect("it is kept");

    // Each run's child closes once its turn ended and the chat heard of it.
    for (run, turns) in [(1, 2), (2, 3)] {
        let due = agents.routines.all().remove(0);
        agents.starter.fire(due, now, &|_| false).await;
        let id = agents.routines.all()[0]
            .child
            .clone()
            .expect("the child is kept");
        let child = agents.sessions.get(&id).expect("the child runs here");
        until(&child, |live| live.status() == Status::Ended).await;
        until(&session, |live| live.info.turns == turns).await;

        let read = std::fs::read_to_string(&log).expect("the adapter's log");
        assert_eq!(
            read.matches(&format!("[child {id} finished]")).count(),
            run,
            "{read}"
        );
    }
    let read = std::fs::read_to_string(&log).expect("the adapter's log");
    assert!(read.contains(r#""method":"session/load""#), "{read}");
    agents.shutdown().await;
}

#[tokio::test]
async fn a_child_that_took_more_work_is_not_closed() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let log = dir.path().join("log");
    let kind = crate::agents::tests::script("fake", ADAPTER, &log);
    let agents = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    let session = agents
        .starter
        .start(
            &kind,
            Some(&dir.path().to_string_lossy()),
            Begin {
                prompt: Some("hold on".into()),
                ..Begin::default()
            },
        )
        .await
        .expect("the session starts");
    until(&session, |live| live.status() == Status::Working).await;

    let refused = session.order(Command::CloseAtRest).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(session.info().state.status, Status::Working);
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
fn a_cron_schedule_runs_at_the_next_local_time() {
    // A Wednesday.
    let now = Local.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap();
    let parse = |every, cron, at| Schedule::parse(every, cron, at, false, now);
    let schedule = parse(None, Some("0 9 * * mon"), None).expect("it parses");
    let next = schedule.next_after(now);
    let next = Local
        .timestamp_opt(i64::try_from(next).unwrap(), 0)
        .unwrap();

    assert_eq!(next.weekday(), Weekday::Mon);
    assert_eq!((next.hour(), next.minute()), (9, 0));
    assert!(parse(Some("30s"), None, None).is_err());
    assert!(parse(Some("400d"), None, None).is_err());
    assert!(parse(None, Some("* * * * * *"), None).is_err());
    assert!(parse(None, Some("0 0 30 2 *"), None).is_err());
    assert!(parse(Some("5h"), Some("0 9 * * *"), None).is_err());
    assert!(parse(Some("5h"), None, Some("2026-12-03 09:00")).is_err());
}

#[test]
fn a_once_schedule_keeps_only_its_next_time() {
    let now = Local.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap();
    let at = |text| Schedule::parse(None, None, Some(text), false, now);
    let tomorrow = Local.with_ymd_and_hms(2026, 12, 3, 9, 30, 0).unwrap();
    let tomorrow = u64::try_from(tomorrow.timestamp()).unwrap();

    assert_eq!(at("2026-12-03 09:30"), Ok(Schedule::At(tomorrow)));
    assert_eq!(at("2026-12-03T09:30:00"), Ok(Schedule::At(tomorrow)));
    assert!(at("2026-12-02 11:00").is_err());
    assert!(at("2028-01-01 09:00").is_err());
    assert!(at("tomorrow").is_err());

    let once = Schedule::parse(Some("90m"), None, None, true, now).expect("it parses");
    let start = u64::try_from(now.timestamp()).unwrap();
    assert_eq!(once, Schedule::At(start + 90 * 60));
    assert_eq!(once.next_after(now), start + 90 * 60);

    let once = Schedule::parse(None, Some("30 9 * * *"), None, true, now).expect("it parses");
    assert_eq!(once, Schedule::At(tomorrow));
    assert!(once.to_string().starts_with("once at 2026-12-03 09:30"));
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

#[tokio::test]
async fn a_busy_chat_waits_and_a_cancelled_routine_is_not_sent() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let log = dir.path().join("log");
    let kind = crate::agents::tests::script("fake", ADAPTER, &log);
    let agents = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    let session = agents
        .starter
        .start(
            &kind,
            Some(&dir.path().to_string_lossy()),
            Begin {
                prompt: Some("hold".into()),
                ..Begin::default()
            },
        )
        .await
        .expect("the session starts");
    until(&session, |live| {
        live.status() == Status::Working && live.agent_session.is_some()
    })
    .await;

    let now = Local::now();
    let at = u64::try_from(now.timestamp()).unwrap();
    let weekly = Schedule::Every(Duration::from_secs(7 * 24 * 3600));
    let busy = routine(&session, weekly, at - 10);
    agents.routines.create(busy.clone()).expect("it is kept");
    agents.starter.fire(busy.clone(), now, &|_| false).await;

    let held = &agents.routines.of(&session.link_name())[0];
    assert!(
        (at + 290..=at + 310).contains(&held.due_at),
        "{}",
        held.due_at
    );
    assert!(!sent(&log), "the routine's prompt went to a busy chat");

    // A routine cancelled while another fired is no longer kept: it does not run.
    assert!(agents.routines.cancel(&session.link_name(), &busy.id));
    assert!(!agents.routines.fired(&busy.id, now));
    agents.starter.fire(busy, now, &|_| false).await;
    assert!(!sent(&log));
    agents.shutdown().await;
}

#[test]
fn every_routine_is_listed_soonest_first_and_keeps_its_folder() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let events = crate::events::Hub::default();
    let routines = Routines::open(Some(dir.path()), events.clone());
    let new = |id: &str, session: &str, due_at: u64| Routine {
        id: RoutineId::new(id),
        session: SessionId::new(session),
        agent: "fake".to_owned(),
        prompt: "again".to_owned(),
        schedule: Schedule::Every(Duration::from_secs(3600)),
        due_at,
        created_at: 0,
        cwd: "/srv/project".to_owned(),
        subagent: false,
        child: None,
        retrying: false,
        harness: None,
        model: None,
    };
    routines.create(new("late", "one", 300)).unwrap();
    routines.create(new("soon", "two", 100)).unwrap();
    routines.create(new("mid", "one", 200)).unwrap();
    drop(routines);

    let routines = Routines::open(Some(dir.path()), events);
    let all = routines.all();
    let ids: Vec<_> = all.iter().map(|routine| routine.id.to_string()).collect();

    assert_eq!(ids, ["soon", "mid", "late"]);
    assert!(all.iter().all(|routine| routine.cwd == "/srv/project"));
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
fn a_failed_subagent_run_retries_once_then_keeps_its_period() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    std::fs::write(
        dir.path().join("routines.json"),
        r#"[{"id":"old","session":"held-1","agent":"fake","prompt":"again","schedule":{"secs":3600,"nanos":0},"due_at":10,"created_at":0}]"#,
    )
    .expect("the old file");
    let routines = Routines::open(Some(dir.path()), crate::events::Hub::default());
    let id = routines.all()[0].id.clone();
    let now = Local::now();
    let at = u64::try_from(now.timestamp()).unwrap();

    assert!(!routines.all()[0].retrying);

    routines.fired(&id, now);
    routines.retry(&id, now);
    let first = routines.all().remove(0);

    assert!(first.retrying);
    assert_eq!(first.due_at, at + BUSY_WAIT);

    // The retry fails too: `fired` runs again and nothing postpones it.
    routines.fired(&id, now);
    let second = routines.all().remove(0);

    assert!(!second.retrying);
    assert_eq!(second.due_at, at + 3600);
}

#[tokio::test]
async fn a_subagent_routine_runs_on_its_assigned_model_and_harness() {
    const MODEL_ADAPTER: &str = r#"
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}'
while read -r line; do
  log "$1"
  case "$line" in
    *'"session/new"'*) reply '{"sessionId":"s-'$$'","models":{"availableModels":[{"modelId":"fast"},{"modelId":"deep"}],"currentModelId":"fast"}}' ;;
    *'"session/load"'*) reply '{"models":{"availableModels":[{"modelId":"fast"},{"modelId":"deep"}],"currentModelId":"fast"}}' ;;
    *'"session/set_model"'*) reply '{}' ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) reply '{}' ;;
  esac
done
"#;
    let dir = tempfile::tempdir().expect("a temporary folder");
    let top_log = dir.path().join("top.log");
    let kid_log = dir.path().join("kid.log");
    let top = crate::agents::tests::script("top", MODEL_ADAPTER, &top_log);
    let kid = crate::agents::tests::script("kid", MODEL_ADAPTER, &kid_log);
    let agents = Agents::new(Parts {
        kinds: vec![top.clone(), kid],
        node_dir: Some(dir.path().to_path_buf()),
        ..Parts::default()
    });
    let parent = agents
        .starter
        .start(
            &top,
            Some(&dir.path().to_string_lossy()),
            Begin {
                prompt: Some("hello".into()),
                model: Some(ModelId::new("deep")),
                ..Begin::default()
            },
        )
        .await
        .expect("the parent starts");
    until(&parent, |live| {
        live.info.turns == 1 && live.info.model == Some(ModelId::new("deep"))
    })
    .await;

    let now = Local::now();
    let past = u64::try_from(now.timestamp()).unwrap() - 10;

    // Same harness, explicit model: runs on `fast`, not parent's `deep`, including after reopen.
    let same_harness = Routine {
        id: RoutineId::new("r11111"),
        subagent: true,
        model: Some(ModelId::new("fast")),
        ..routine(&parent, Schedule::Every(Duration::from_secs(3600)), past)
    };
    agents.routines.create(same_harness).expect("it is kept");
    for (run, turns) in [(1, 2), (2, 3)] {
        let due = agents
            .routines
            .of(&parent.link_name())
            .into_iter()
            .find(|r| r.id == RoutineId::new("r11111"))
            .unwrap();
        agents.starter.fire(due, now, &|_| false).await;
        let child_id = agents
            .routines
            .of(&parent.link_name())
            .into_iter()
            .find(|r| r.id == RoutineId::new("r11111"))
            .unwrap()
            .child
            .expect("the child is kept");
        let child = agents.sessions.get(&child_id).expect("the child runs here");
        until(&child, |live| live.status() == Status::Ended).await;
        assert_eq!(
            child.info().model,
            Some(ModelId::new("fast")),
            "run {run} should keep the assigned model"
        );
        until(&parent, |live| live.info.turns == turns).await;
    }

    // Different harness, omitted model: uses `kid`'s default (`fast`), not parent's `deep`.
    let other_harness = Routine {
        id: RoutineId::new("r22222"),
        subagent: true,
        harness: Some("kid".to_owned()),
        model: None,
        ..routine(&parent, Schedule::Every(Duration::from_secs(3600)), past)
    };
    agents
        .routines
        .create(other_harness.clone())
        .expect("it is kept");
    agents.starter.fire(other_harness, now, &|_| false).await;
    let kid_id = agents
        .routines
        .of(&parent.link_name())
        .into_iter()
        .find(|r| r.id == RoutineId::new("r22222"))
        .unwrap()
        .child
        .expect("the kid child is kept");
    let kid_child = agents.sessions.get(&kid_id).expect("the kid runs here");
    until(&kid_child, |live| live.status() == Status::Ended).await;
    assert_eq!(kid_child.agent, "kid");
    assert_eq!(kid_child.info().model, Some(ModelId::new("fast")));
    until(&parent, |live| live.info.turns == 4).await;

    // Different harness with explicit model: runs `kid` on `deep`.
    let other_model = Routine {
        id: RoutineId::new("r33333"),
        subagent: true,
        harness: Some("kid".to_owned()),
        model: Some(ModelId::new("deep")),
        ..routine(&parent, Schedule::Every(Duration::from_secs(3600)), past)
    };
    agents
        .routines
        .create(other_model.clone())
        .expect("it is kept");
    agents.starter.fire(other_model, now, &|_| false).await;
    let deep_id = agents
        .routines
        .of(&parent.link_name())
        .into_iter()
        .find(|r| r.id == RoutineId::new("r33333"))
        .unwrap()
        .child
        .expect("the deep kid child is kept");
    let deep_child = agents
        .sessions
        .get(&deep_id)
        .expect("the deep kid runs here");
    until(&deep_child, |live| live.status() == Status::Ended).await;
    assert_eq!(deep_child.agent, "kid");
    assert_eq!(deep_child.info().model, Some(ModelId::new("deep")));
    until(&parent, |live| live.info.turns == 5).await;

    agents.shutdown().await;
}
