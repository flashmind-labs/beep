use super::*;
use beep_proto::AgentStatus;
use iroh::SecretKey;
use std::time::SystemTime;

fn machine(seed: u8) -> EndpointId {
    SecretKey::from_bytes(&[seed; 32]).public()
}

fn session(id: &str) -> MachineSession {
    MachineSession {
        reply: None,
        changes: None,
        machine_id: "build-box".into(),
        machine_name: "build-box".into(),
        id: id.into(),
        agent: "codex".into(),
        title: None,
        cwd: "/srv/project".into(),
        status: AgentStatus::Idle {},
        doing: None,
        started_at: SystemTime::UNIX_EPOCH,
        last_activity: SystemTime::UNIX_EPOCH,
        external: false,
        question: None,
        subagents: 0,
        model: None,
        assistant: false,
        account: None,
        persona: None,
        place: None,
        continues: None,
    }
}

fn ids(rows: &[MachineSession]) -> Vec<String> {
    rows.iter().map(|row| row.id.to_string()).collect()
}

fn page(rows: Vec<MachineSession>, next: Option<HistoryCursor>) -> Option<HistoryPage> {
    Some(HistoryPage { rows, next })
}

fn cursor(id: &str, last_activity: u64) -> HistoryCursor {
    HistoryCursor {
        last_activity,
        agent: "codex".into(),
        id: id.into(),
    }
}

fn keys(moved: &[Asked]) -> Vec<MachineFolders> {
    moved.iter().map(|asked| asked.key.clone()).collect()
}

/// A list waits for every machine, sends once per change, and keeps a failing machine's rows.
#[test]
fn a_list_holds_until_every_machine_answered_and_keeps_rows_on_failure() {
    let me = machine(1);
    let other = machine(2);
    let local = (me, vec!["/srv/project".to_owned()]);
    let remote = (other, vec!["/srv/project".to_owned()]);
    let list = ListId::Project("project".into());
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let now = Instant::now();

    let (rows, moved) = lists.want(
        list.clone(),
        "main",
        vec![local.clone(), remote.clone()],
        now,
        keep,
    );
    assert!(rows.is_none());
    assert_eq!(keys(&moved.fetch), [local.clone(), remote.clone()]);
    let (mine, theirs) = (moved.fetch[0].clone(), moved.fetch[1].clone());

    // This Mac answers first: nothing is sent while the other machine is still asked.
    assert!(
        lists
            .answered(mine, page(vec![session("mine")], None), now, keep)
            .sent
            .is_empty()
    );
    let sent = lists
        .answered(theirs, page(vec![session("theirs")], None), now, keep)
        .sent;
    assert_eq!(sent.len(), 1);
    assert_eq!(ids(&sent[0].1.rows), ["mine", "theirs"]);
    assert!(sent[0].1.unanswered.is_empty());

    // A read asks this Mac again, not the fresh machine, and gets the whole list.
    let (rows, moved) = lists.want(list, "main", vec![local.clone(), remote.clone()], now, keep);
    assert_eq!(keys(&moved.fetch), [local]);
    assert_eq!(
        ids(&rows.map(|sent| sent.rows).unwrap_or_default()),
        ["mine", "theirs"]
    );

    // The other machine fails: its rows stay and nothing changed, so nothing is sent.
    let moved = lists.stale(other);
    assert_eq!(keys(&moved.fetch), [remote]);
    assert!(
        lists
            .answered(moved.fetch[0].clone(), None, now, keep)
            .sent
            .is_empty()
    );

    let sent = lists.forget(other, &"theirs".into(), keep).sent;
    assert_eq!(sent.len(), 1);
    assert_eq!(ids(&sent[0].1.rows), ["mine"]);
}

/// A machine whose read failed does not hold the list back, names itself in `unanswered` so the
/// window keeps its cached rows, and is asked again at the next want or reconnect.
#[test]
fn a_failed_answer_is_asked_again_while_the_other_machine_stays_fresh() {
    let me = machine(1);
    let other = machine(2);
    let local = (me, vec!["/srv/project".to_owned()]);
    let remote = (other, vec!["/srv/project".to_owned()]);
    let list = ListId::Project("project".into());
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let now = Instant::now();

    let (_, moved) = lists.want(
        list.clone(),
        "main",
        vec![local.clone(), remote.clone()],
        now,
        keep,
    );
    let (mine, theirs) = (moved.fetch[0].clone(), moved.fetch[1].clone());

    assert!(
        lists
            .answered(mine, page(vec![session("mine")], None), now, keep)
            .sent
            .is_empty()
    );

    // The remote machine did not answer: the list draws with this Mac's rows and marks it unanswered.
    let sent = lists.answered(theirs, None, now, keep).sent;
    assert_eq!(sent.len(), 1);
    assert_eq!(ids(&sent[0].1.rows), ["mine"]);
    assert_eq!(sent[0].1.unanswered, [other.to_string()]);

    // Within `FRESH`, `want` returns `None` while `other` is unanswered and asks it again.
    let (rows, moved) = lists.want(
        list.clone(),
        "main",
        vec![local.clone(), remote.clone()],
        now,
        keep,
    );
    assert!(rows.is_none());
    assert_eq!(keys(&moved.fetch), [local, remote]);
    let (mine_again, theirs_again) = (moved.fetch[0].clone(), moved.fetch[1].clone());
    lists.answered(mine_again, page(vec![session("mine")], None), now, keep);

    // Even an empty real answer clears `unanswered` and sends the settled list.
    let sent = lists
        .answered(theirs_again, page(Vec::new(), None), now, keep)
        .sent;
    assert_eq!(sent.len(), 1);
    assert_eq!(ids(&sent[0].1.rows), ["mine"]);
    assert!(sent[0].1.unanswered.is_empty());
}

/// Coming back online asks listed machines waiting on a failed or stale read, not fresh ones.
#[test]
fn coming_online_asks_only_machines_waiting_on_a_failed_or_stale_answer() {
    let me = machine(1);
    let offline = machine(2);
    let healthy = machine(3);
    let remote_off = (offline, vec!["/srv/project".to_owned()]);
    let remote_ok = (healthy, vec!["/srv/project".to_owned()]);
    let list = ListId::Project("project".into());
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let now = Instant::now();

    let (_, moved) = lists.want(
        list,
        "main",
        vec![remote_off.clone(), remote_ok.clone()],
        now,
        keep,
    );
    let (ask_off, ask_ok) = (moved.fetch[0].clone(), moved.fetch[1].clone());
    lists.answered(ask_off, None, now, keep);
    lists.answered(ask_ok, page(vec![session("ok")], None), now, keep);

    assert!(lists.online(&HashSet::from([me, healthy])).fetch.is_empty());
    let moved = lists.online(&HashSet::from([me, offline, healthy]));
    assert_eq!(keys(&moved.fetch), [remote_off]);
}

/// An answer asked before a session was deleted is dropped and the machine asked again.
#[test]
fn an_answer_from_before_a_delete_is_asked_again() {
    let me = machine(1);
    let other = machine(2);
    let remote = (other, vec!["/srv/project".to_owned()]);
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let now = Instant::now();

    let (_, moved) = lists.want(ListId::Home, "main", vec![remote.clone()], now, keep);
    let first = moved.fetch[0].clone();
    let sent = lists
        .answered(
            first,
            page(vec![session("kept"), session("gone")], None),
            now,
            keep,
        )
        .sent;
    assert_eq!(ids(&sent[0].1.rows), ["kept", "gone"]);

    let moved = lists.stale(other);
    let before = moved.fetch[0].clone();
    assert_eq!(
        ids(&lists.forget(other, &"gone".into(), keep).sent[0].1.rows),
        ["kept"]
    );

    let moved = lists.answered(
        before,
        page(vec![session("kept"), session("gone")], None),
        now,
        keep,
    );
    assert!(moved.sent.is_empty());
    assert_eq!(keys(&moved.fetch), [remote]);
}

/// A move asks again only the answers that hold the session or cover its new folder.
#[test]
fn a_move_asks_only_the_answers_it_can_change() {
    let me = machine(1);
    let other = machine(2);
    let holds = (other, vec!["/srv/old".to_owned()]);
    let target = (other, vec!["/srv/new".to_owned()]);
    let apart = (other, vec!["/srv/apart".to_owned()]);
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let now = Instant::now();

    for key in [&holds, &target, &apart] {
        let (_, moved) = lists.want(ListId::Home, "main", vec![key.clone()], now, keep);
        lists.answered(
            moved.fetch[0].clone(),
            page(
                if *key == holds {
                    vec![session("moving")]
                } else {
                    Vec::new()
                },
                None,
            ),
            now,
            keep,
        );
    }
    // Home holds one list at a time here: list all three.
    lists.want(
        ListId::Home,
        "main",
        vec![holds.clone(), target.clone(), apart],
        now,
        keep,
    );

    let moved = lists.relocated(other, &"moving".into(), "/srv/new");
    let asked = keys(&moved.fetch);
    assert_eq!(asked.len(), 2);
    assert!(asked.contains(&holds) && asked.contains(&target));
}

/// A list is dropped when the last window showing it lets go, never while one still shows it,
/// however long that is. Home stays.
#[test]
fn a_list_goes_with_its_last_window_and_never_while_one_shows_it() {
    let me = machine(1);
    let other = machine(2);
    let key = |folder: &str| (other, vec![folder.to_owned()]);
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let now = Instant::now();
    let list = ListId::Project("acme/widget".into());

    let (_, moved) = lists.want(list.clone(), "main", vec![key("/srv/a")], now, keep);
    let asked = moved.fetch[0].clone();
    lists.drop_list(&list, "main");
    assert!(lists.answers.is_empty());
    // The answer that was out comes back to nothing.
    let moved = lists.answered(asked, page(vec![session("late")], None), now, keep);
    assert!(moved.sent.is_empty() && moved.fetch.is_empty());
    assert!(lists.answers.is_empty());

    // Two windows show it: one letting go, or closing, leaves the list to the other.
    lists.want(list.clone(), "main", vec![key("/srv/a")], now, keep);
    lists.want(list.clone(), "second", vec![key("/srv/a")], now, keep);
    lists.drop_list(&list, "main");
    assert_eq!(lists.lists.len(), 1);
    lists.closed("main");
    assert_eq!(lists.lists.len(), 1);
    lists.closed("second");
    assert!(lists.lists.is_empty() && lists.answers.is_empty());

    // An open page keeps its list without asking again, and so does Home.
    lists.want(list, "main", vec![key("/srv/a")], now, keep);
    lists.want(ListId::Home, "main", vec![key("/srv/b")], now, keep);
    let later = now + Duration::from_secs(24 * 3600);
    lists.want(ListId::Home, "main", vec![key("/srv/b")], later, keep);
    assert_eq!(lists.lists.len(), 2);
    lists.closed("main");
    assert_eq!(lists.lists.len(), 1);
    assert_eq!(lists.answers.len(), 1);
}

/// A project's Beep rows are the mirror's: its status now, and the sessions only it has.
#[test]
fn beep_rows_come_from_the_mirror_over_the_answers() {
    let other = machine(2);
    let key = (other, vec!["/srv/project".to_owned()]);
    let held = |id: &str, status: AgentStatus, cwd: &str| MachineSession {
        machine_id: other.to_string(),
        status,
        cwd: cwd.into(),
        ..session(id)
    };
    let mirrored = Rows::kept(vec![
        held("busy", AgentStatus::Working {}, "/srv/project"),
        held("new", AgentStatus::Working {}, "/srv/project/sub"),
        held("elsewhere", AgentStatus::Working {}, "/srv/other"),
    ]);
    let answered = vec![
        held("busy", AgentStatus::Idle {}, "/srv/project"),
        MachineSession {
            external: true,
            ..held("outside", AgentStatus::Ended {}, "/srv/project")
        },
    ];

    let rows = with_mirrored(answered, &mirrored, &[key]);
    let status = |id: &str| rows.iter().find(|row| row.id == id).map(|row| row.status);

    assert_eq!(status("busy"), Some(AgentStatus::Working {}));
    assert_eq!(status("outside"), Some(AgentStatus::Ended {}));
    assert!(status("new").is_some());
    assert!(status("elsewhere").is_none());
}

/// Only the machines whose Beep rows differ make their lists draw again.
#[test]
fn only_a_machine_whose_rows_changed_redraws_its_lists() {
    let (a, b) = (machine(2), machine(3));
    let held = |machine: EndpointId, status: AgentStatus| MachineSession {
        machine_id: machine.to_string(),
        status,
        ..session("s1")
    };
    let before = Rows::kept(vec![
        held(a, AgentStatus::Working {}),
        held(b, AgentStatus::Working {}),
    ]);
    let after = Rows::kept(vec![
        held(a, AgentStatus::Idle {}),
        held(b, AgentStatus::Working {}),
    ]);

    assert_eq!(after.changed_since(&before), HashSet::from([a]));
    assert!(after.changed_since(&after).is_empty());
}

/// A machine that pushes its history is not read again when a window asks, however old the
/// answer, and a push replaces the rows; one that stops pushing is read again.
#[test]
fn a_machine_that_pushes_its_history_is_not_read_on_each_ask() {
    let me = machine(1);
    let other = machine(2);
    let remote = (other, vec!["/srv/project".to_owned()]);
    let list = ListId::Project("project".into());
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let long_ago = Instant::now();

    let (rows, moved) = lists.want(list.clone(), "main", vec![remote.clone()], long_ago, keep);
    assert!(rows.is_none());
    let sent = lists
        .answered(
            moved.fetch[0].clone(),
            page(vec![session("old")], None),
            long_ago,
            keep,
        )
        .sent;
    assert_eq!(ids(&sent[0].1.rows), ["old"]);

    let sent = lists
        .fed(remote.clone(), vec![session("new")], None, keep)
        .sent;
    assert_eq!(ids(&sent[0].1.rows), ["new"]);

    // Long past `FRESH`, a read of the list asks nobody.
    let later = long_ago + FRESH * 4;
    let (rows, moved) = lists.want(list.clone(), "main", vec![remote.clone()], later, keep);
    assert!(moved.fetch.is_empty());
    assert_eq!(
        ids(&rows.map(|sent| sent.rows).unwrap_or_default()),
        ["new"]
    );

    // The push ends: the machine is read now, and again when asked.
    assert_eq!(lists.unfed(&remote).fetch.len(), 1);
    let (_, moved) = lists.want(list, "main", vec![remote.clone()], later, keep);
    assert!(
        moved.fetch.is_empty(),
        "the read already out is not asked twice"
    );
}

/// Paginating loads older pages on demand, preserves them across live pushes, retries failed
/// page reads, and clears `more` once every machine reaches the end.
#[test]
fn paginating_appends_older_pages_and_keeps_them_across_top_pushes() {
    let me = machine(1);
    let other = machine(2);
    let remote = (other, vec!["/srv/project".to_owned()]);
    let list = ListId::Project("project".into());
    let keep = |_: &[MachineFolders], rows: Vec<MachineSession>| rows;
    let mut lists = Lists::new(me);
    let now = Instant::now();

    let (_, moved) = lists.want(list.clone(), "main", vec![remote.clone()], now, keep);
    let sent = lists
        .answered(
            moved.fetch[0].clone(),
            page(
                vec![session("p1-a"), session("p1-b")],
                Some(cursor("p1-b", 100)),
            ),
            now,
            keep,
        )
        .sent;
    assert_eq!(ids(&sent[0].1.rows), ["p1-a", "p1-b"]);
    assert!(sent[0].1.more);

    // Asking for more returns one page request and deduplicates concurrent asks.
    let fetch = lists.more(&list);
    assert_eq!(fetch.len(), 1);
    assert_eq!(fetch[0].before, cursor("p1-b", 100));
    assert!(lists.more(&list).is_empty());

    // A failed page read leaves the cursor intact for a retry.
    assert!(
        lists
            .more_answered(fetch[0].clone(), None, keep)
            .sent
            .is_empty()
    );
    let retry = lists.more(&list);
    assert_eq!(retry, fetch);

    let sent = lists
        .more_answered(
            retry[0].clone(),
            page(
                vec![session("p2-a"), session("p2-b")],
                Some(cursor("p2-b", 50)),
            ),
            keep,
        )
        .sent;
    assert_eq!(ids(&sent[0].1.rows), ["p1-a", "p1-b", "p2-a", "p2-b"]);
    assert!(sent[0].1.more);

    // A live push updates the top page without discarding older pages or resetting the cursor,
    // and deduplicates a session that became active again. The row it pushed out stays listed.
    let sent = lists
        .fed(
            remote.clone(),
            vec![session("p2-a"), session("p1-a")],
            Some(cursor("p1-a", 90)),
            keep,
        )
        .sent;
    assert_eq!(ids(&sent[0].1.rows), ["p2-a", "p1-a", "p1-b", "p2-b"]);
    assert!(sent[0].1.more);

    // Deleting a session removes it from loaded older pages too.
    let sent = lists.forget(other, &"p2-b".into(), keep).sent;
    assert_eq!(ids(&sent[0].1.rows), ["p2-a", "p1-a", "p1-b"]);

    // Loading the final page clears `more`.
    let last = lists.more(&list);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].before, cursor("p2-b", 50));
    let sent = lists
        .more_answered(last[0].clone(), page(vec![session("p3-a")], None), keep)
        .sent;
    assert_eq!(ids(&sent[0].1.rows), ["p2-a", "p1-a", "p1-b", "p3-a"]);
    assert!(!sent[0].1.more);
    assert!(lists.more(&list).is_empty());
}

/// `top_page` truncates an extra probe row and sets a cursor only when more history exists.
#[test]
fn top_page_sets_cursor_only_when_extra_row_proves_more_history() {
    let host = listing::Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };
    let make = |n: usize| -> Vec<ExternalSession> {
        (0..n)
            .map(|i| ExternalSession {
                id: SessionId::from(format!("s-{i:02}")),
                agent: "codex".into(),
                cwd: "/srv/project".into(),
                last_activity: 1000 - u64::try_from(i).unwrap(),
                ..ExternalSession::default()
            })
            .collect()
    };

    let mut exact = make(PROJECT_HISTORY_PAGE);
    let (rows, next) = top_page(&host, &mut exact);
    assert_eq!(rows.len(), PROJECT_HISTORY_PAGE);
    assert!(next.is_none());

    let mut more = make(PROJECT_HISTORY_PAGE + 1);
    let (rows, next) = top_page(&host, &mut more);
    assert_eq!(rows.len(), PROJECT_HISTORY_PAGE);
    assert_eq!(
        next,
        Some(HistoryCursor {
            last_activity: 1000 - u64::try_from(PROJECT_HISTORY_PAGE - 1).unwrap(),
            agent: "codex".into(),
            id: SessionId::from(format!("s-{:02}", PROJECT_HISTORY_PAGE - 1)),
        })
    );
}
