use super::*;
use crate::RowStatus;

fn row(machine: &str, id: &str, title: &str, updated_ms: i64) -> SessionRow {
    SessionRow {
        manager: false,
        id: id.into(),
        machine_id: machine.into(),
        machine_name: machine.into(),
        project_id: Some("project".into()),
        project_name: Some("org/project".into()),
        parent_id: None,
        title: title.into(),
        agent: "claude".into(),
        model: None,
        status: RowStatus::Idle,
        doing: None,
        updated_label: String::new(),
        updated_ms,
        changed_files: 0,
        cwd: Some("/srv/project".into()),
        branch: None,
        last_message_preview: None,
        last_command: None,
        is_running: false,
        is_idle: false,
    }
}

fn cursor(id: &str) -> HistoryCursor {
    HistoryCursor {
        last_activity: 1,
        agent: "claude".into(),
        id: id.into(),
    }
}

fn page(
    machine: &str,
    answer: Result<(Vec<SessionRow>, Option<HistoryCursor>), MachineFailure>,
) -> MachinePage {
    MachinePage {
        machine_id: machine.into(),
        machine_name: machine.into(),
        answer,
    }
}

fn ids(rows: &[SessionRow]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

#[test]
fn load_more_keeps_rows_that_arrived_meanwhile_and_has_no_duplicates() {
    let mut history = ProjectHistory::default();
    assert!(history.load_more().is_none(), "the first read is under way");

    let first = row("box", "b", "B", 20);
    history.apply(vec![page(
        "box",
        Ok((vec![first.clone()], Some(cursor("b")))),
    )]);
    assert!(history.has_more());

    let requests = history.load_more().expect("a page to read");
    assert_eq!(
        requests,
        vec![HistoryRequest {
            machine_id: "box".into(),
            before: Some(cursor("b")),
        }]
    );
    assert_eq!(history.window(), 2 * PROJECT_HISTORY_PAGE);
    assert!(history.load_more().is_none(), "one read at a time");

    let arrived = row("box", "new", "New", 30);
    let mut running = first.clone();
    running.is_running = true;
    let older = row("box", "a", "A", 10);
    history.apply(vec![page("box", Ok((vec![first, older], None)))]);
    let merged = history.merged(&[&arrived, &running]);

    assert_eq!(ids(&merged), ["new", "b", "a"]);
    assert!(merged[1].is_running, "the live row wins");
    assert!(!history.has_more());
}

#[test]
fn a_failed_page_keeps_its_rows_and_cursor() {
    let mut history = ProjectHistory::default();
    history.apply(vec![
        page(
            "box",
            Ok((vec![row("box", "a", "A", 1)], Some(cursor("a")))),
        ),
        page("away", Err(MachineFailure::Offline)),
    ]);
    assert_eq!(
        problem_line(&history.problems()).as_deref(),
        Some("away is offline.")
    );

    history.load_more();
    history.apply(vec![page("box", Err(MachineFailure::NoAnswer))]);
    let requests = history.load_more().expect("the page is asked again");

    assert!(requests.contains(&HistoryRequest {
        machine_id: "box".into(),
        before: Some(cursor("a")),
    }));
    assert_eq!(ids(&history.merged(&[])), ["a"]);
}

#[test]
fn answers_to_an_older_query_are_dropped() {
    let mut search = SessionSearch::default();
    assert_eq!(search.edit("r"), None, "too short for the machines");
    let old = search.edit("re").expect("asked");
    let new = search.edit("retry").expect("asked");
    assert_eq!(search.edit(" retry "), None, "the same query");

    let reply = |id: &str| SearchReply {
        hits: vec![SessionHit {
            row: row("box", id, "T", 1),
            snippet: None,
        }],
        problems: Vec::new(),
    };
    assert!(!search.answer(old, reply("stale")));
    assert!(search.searching());
    assert!(search.answer(new, reply("fresh")));
    assert!(!search.searching());
    assert_eq!(search.results(&[])[0].row.id, "fresh");

    search.edit("");
    assert!(!search.active());
    assert!(!search.answer(new, reply("late")));
}

#[test]
fn results_join_loaded_and_remote_sessions_once() {
    let loaded = [
        row("box", "one", "Fix the retry", 10),
        row("box", "two", "Other", 20),
    ];
    let mut search = SessionSearch::default();
    let version = search.edit("retry fix").expect("asked");
    assert_eq!(search.results(&loaded).len(), 1);

    search.answer(
        version,
        SearchReply {
            hits: vec![
                SessionHit {
                    row: row("box", "one", "Stale title", 5),
                    snippet: Some("retry".into()),
                },
                SessionHit {
                    row: row("lab", "three", "Review", 30),
                    snippet: None,
                },
            ],
            problems: Vec::new(),
        },
    );
    let results = search.results(&loaded);

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].row.id, "three");
    assert_eq!(results[1].row.title, "Fix the retry");
    assert_eq!(results[1].snippet.as_deref(), Some("retry"));
}

#[test]
fn saved_titles_match_every_word_on_the_project_machines() {
    let machine = iroh::SecretKey::from_bytes(&[3; 32]).public();
    let elsewhere = iroh::SecretKey::from_bytes(&[4; 32]).public();
    let saved = |machine: EndpointId, title: &str| SavedTitle {
        machine_id: machine.to_string(),
        agent: "claude".into(),
        session: "s".into(),
        title: title.into(),
    };
    let titles = [
        saved(machine, "Review #12"),
        saved(machine, "Review #3"),
        saved(elsewhere, "Review #12"),
    ];
    let machines = BTreeMap::from([(machine, vec!["/srv/project".to_owned()])]);
    let matched: Vec<_> = title_matches(&titles, "review #12", &machines).collect();

    assert_eq!(matched, [(machine, &titles[0])]);
}

#[test]
fn snippets_drop_file_mentions() {
    let texts = vec!["see @src/retry.rs for the retry loop".to_owned()];

    assert_eq!(
        snippet(&texts, "retry").as_deref(),
        Some("see for the retry loop")
    );
    assert_eq!(snippet(&texts, "absent"), None);
}

#[test]
fn history_pages_hold_only_the_project_sessions() {
    let mut other = row("box", "other", "Other", 2);
    other.project_id = Some("elsewhere".into());
    let read = page("box", Ok((vec![row("box", "a", "A", 1), other], None)));
    let (rows, _) = read.of_project("project").answer.expect("a page");

    assert_eq!(ids(&rows), ["a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adopted_session_opens_after_a_list_push_dropped_it() {
    let root = tempfile::tempdir().expect("a folder");
    let paths = crate::AppPaths::new(root.path().to_owned()).expect("paths");
    let controller = AppController::start_offline_preview(
        paths,
        Arc::new(crate::NullSink),
        tokio::runtime::Handle::current(),
    )
    .expect("a preview");
    let mut found = row("box", "found", "Found", 1);
    found.agent = "codex".into();

    controller.adopt_session(found);
    controller.inner.write_snapshot().set_sessions(Vec::new());
    controller.select_session("box".into(), "found".into());

    let open = controller.open_session().expect("open");
    assert_eq!(open.row.agent, "codex");
    assert_eq!(controller.sessions().len(), 1);
}
