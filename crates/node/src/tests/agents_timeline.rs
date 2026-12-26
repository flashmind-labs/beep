use super::*;
use beep_proto::node::agent::EntryKind;
use tempfile::tempdir;

fn meta(session: &str) -> TurnMeta {
    TurnMeta {
        session: SessionId::from(session),
        agent: "claude".into(),
        cwd: "/srv/project".into(),
        title: Some("Fix flaky test".into()),
    }
}

#[test]
fn prompt_tools_question_steer_and_turn_end_persist_across_reopen() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("timeline.jsonl");
    let now = unix_now();
    let at = now - 60;

    {
        let log = TimelineLog::open(Some(path.clone()));
        assert!(log.is_fresh());
        log.prompt_started(meta("s1"), at, "fix the flaky test\nin CI");
        log.tool_started(&SessionId::from("s1"), at, at + 4);
        log.question_asked(&SessionId::from("s1"), at, at + 10);
        log.question_answered(&SessionId::from("s1"), at, at + 22);
        log.steered(&SessionId::from("s1"), at, at + 25, "keep it minimal");
        log.turn_ended(
            &SessionId::from("s1"),
            at,
            at + 40,
            StopReason::EndTurn,
            Some("Flaky test fixed"),
            "Moved the lock drop before await.",
        );
        log.flush();
    }

    let reopened = TimelineLog::open(Some(path));
    assert!(!reopened.is_fresh());
    let (turns, more) = reopened.query(None, None, 100);
    assert!(!more);
    assert_eq!(turns.len(), 1);
    let t = &turns[0];
    assert_eq!(t.session, SessionId::from("s1"));
    assert_eq!(t.from, TurnFrom::User);
    assert_eq!(t.text, "fix the flaky test in CI");
    assert_eq!(t.title.as_deref(), Some("Flaky test fixed"));
    assert_eq!(t.ended_at, Some(at + 40));
    assert_eq!(t.stop, Some(StopReason::EndTurn));
    assert_eq!(t.tools, vec![4]);
    assert_eq!(
        t.questions,
        vec![TurnQuestion {
            asked: 10,
            answered: Some(22)
        }]
    );
    assert_eq!(
        t.steers,
        vec![TurnSteer {
            at: 25,
            text: "keep it minimal".into()
        }]
    );
    assert_eq!(t.reply, "Moved the lock drop before await.");
}

#[test]
fn query_respects_window_limit_and_keeps_running_turns_when_before_is_none() {
    let log = TimelineLog::open(None);
    let now = unix_now();
    // Old running turn before `since`, plus three finished turns.
    log.prompt_started(meta("running"), now - 500, "still going");
    for i in 1..=3 {
        let at = now - (4 - i) * 60;
        log.prompt_started(meta("s1"), at, &format!("prompt {i}"));
        log.turn_ended(
            &SessionId::from("s1"),
            at,
            at + 10,
            StopReason::EndTurn,
            None,
            "done",
        );
    }

    // Window with `since` and `before: None` still includes the running turn.
    let (turns, more) = log.query(None, Some(now - 200), 10);
    assert!(!more);
    assert_eq!(turns.len(), 4);
    assert!(turns.iter().any(|t| t.session == "running"));

    // Limit cuts older turns and sets `more = true`.
    let (page, more) = log.query(None, None, 2);
    assert!(more);
    assert_eq!(page.len(), 2);
    assert!(page[0].at >= page[1].at);

    // Paging with `before` excludes running turns when outside window.
    let (older, _) = log.query(Some(now - 100), None, 10);
    assert!(older.iter().all(|t| t.at < now - 100));
}

#[test]
fn delete_removes_turns_from_memory_and_disk_and_resumed_turns_coexist() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("timeline.jsonl");
    let now = unix_now();

    let log = TimelineLog::open(Some(path.clone()));
    log.prompt_started(meta("tmp-1"), now - 120, "first prompt");
    log.rename_session(&SessionId::from("tmp-1"), &SessionId::from("agent-1"));
    log.turn_ended(
        &SessionId::from("agent-1"),
        now - 120,
        now - 100,
        StopReason::EndTurn,
        None,
        "reply 1",
    );
    // Resumed session adds a new turn without replacing the old one.
    log.prompt_started(meta("agent-1"), now - 40, "second prompt");
    log.prompt_started(meta("other"), now - 30, "keep me");
    log.flush();

    let (before_del, _) = log.query(None, None, 10);
    assert_eq!(before_del.len(), 3);

    log.delete_session(&SessionId::from("agent-1"));
    log.flush();

    let reopened = TimelineLog::open(Some(path));
    let (after_del, _) = reopened.query(None, None, 10);
    assert_eq!(after_del.len(), 1);
    assert_eq!(after_del[0].session, SessionId::from("other"));
}

#[test]
fn classifies_non_user_prompts_and_ignores_parent_or_reviewer_seeds() {
    assert_eq!(
        classify_prompt("<beep-child id=\"1\" name=\"kid\" state=\"done\">ok</beep-child>"),
        (TurnFrom::Agent, String::new())
    );
    assert_eq!(
        classify_prompt("<from-session id=\"2\" name=\"peer\">hi</from-session>"),
        (TurnFrom::Agent, String::new())
    );
    assert_eq!(
        classify_prompt("<beep-context>The node restarted.</beep-context>"),
        (TurnFrom::Node, String::new())
    );
    assert_eq!(
        classify_prompt("<beep-context>rules</beep-context>\n  hello   world "),
        (TurnFrom::User, "hello world".into())
    );

    let log = TimelineLog::open(None);
    let child_info = SessionInfo {
        id: SessionId::from("child"),
        parent: Some(beep_proto::node::agent::ParentLink {
            machine: None,
            session: SessionId::from("parent"),
            key: SessionId::from("parent"),
            root_machine: None,
            root: SessionId::from("parent"),
            depth: 1,
            others: 0,
            agent: "claude".into(),
            mode: None,
            background: false,
        }),
        ..SessionInfo::default()
    };
    let mut entry = Entry::new(EntryKind::User, "secret".into());
    entry.sent_at = Some(unix_now());
    log.seed_from_entries(&child_info, &[entry]);
    assert!(log.query(None, None, 10).0.is_empty());
}

#[test]
fn a_write_cut_inside_a_character_loses_only_its_own_line() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("timeline.jsonl");
    let now = unix_now();
    let log = TimelineLog::open(Some(path.clone()));
    log.prompt_started(meta("s1"), now - 60, "first");
    log.flush();
    drop(log);

    let mut journal = fs::read(&path).expect("the journal");
    let whole = String::from_utf8(journal.clone()).expect("text");
    journal.extend_from_slice(b"{\"cut\":\"\xc3\n");
    journal.extend_from_slice(whole.replace("s1", "s2").as_bytes());
    fs::write(&path, journal).expect("written");

    let (turns, _) = read_journal(&path);
    let sessions: Vec<&str> = turns.iter().map(|turn| turn.session.as_ref()).collect();
    assert_eq!(sessions, ["s1", "s2"]);
}
