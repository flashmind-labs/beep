use super::*;
use crate::{NullSink, controller::AppController, paths::AppPaths, status::RowStatus};
use beep_proto::node::{
    agent::{Presence, Status},
    events::{SessionsDelta, Snapshot},
};
use tempfile::TempDir;

const MACHINE: &str = "build-box";

fn host() -> Host {
    Host {
        id: MACHINE.into(),
        name: MACHINE.into(),
    }
}

fn session(id: &str, status: Status) -> SessionInfo {
    let mut info = SessionInfo {
        id: id.into(),
        agent: "codex".into(),
        cwd: "/srv/project".into(),
        ..SessionInfo::default()
    };
    info.state.status = status;
    info
}

fn said(query: Option<u64>, revision: u64, value: Value) -> Reply {
    Reply::Snapshot(Box::new(Snapshot {
        topic: Topic::new("agents"),
        query,
        revision,
        value,
    }))
}

fn whole(revision: u64, sessions: Vec<SessionInfo>) -> Reply {
    let sessions = SessionsReply::Sessions { sessions };
    said(None, revision, Value::Sessions(Box::new(sessions)))
}

fn delta(revision: u64, delta: SessionsDelta) -> Reply {
    said(None, revision, Value::SessionsDelta(Box::new(delta)))
}

fn show(controller: &AppController, lists: &MachineLists) {
    let mut batch = super::super::MachineSessionBatch::default();
    for (session, parent, queued) in lists.collected(&host()).expect("a list") {
        assert!(queued.is_empty());
        batch.rows.push(transcript::session_row(
            &session,
            parent.as_ref(),
            &[],
            &[],
            false,
            0,
        ));
    }

    apply_machine_session_rows(&controller.inner, MACHINE, batch, lists.complete(), 0);
}

fn status(controller: &AppController, id: &str) -> Option<RowStatus> {
    controller
        .sessions()
        .into_iter()
        .find(|row| row.machine_id == MACHINE && row.id == id)
        .map(|row| row.status)
}

fn preview(dir: &TempDir) -> crate::controller::ControllerHandle {
    AppController::start_offline_preview(
        AppPaths::new(dir.path().to_path_buf()).expect("paths"),
        Arc::new(NullSink),
        tokio::runtime::Handle::current(),
    )
    .expect("a controller")
}

#[tokio::test]
async fn a_session_that_ends_its_turn_elsewhere_stops_showing_as_working() {
    let dir = TempDir::new().expect("a folder");
    let controller = preview(&dir);
    let mut lists = MachineLists::default();

    lists
        .hear(whole(1, vec![session("s1", Status::Working)]))
        .expect("the list");
    show(&controller, &lists);
    assert_eq!(status(&controller, "s1"), Some(RowStatus::Working));

    lists
        .hear(delta(
            2,
            SessionsDelta {
                after: 1,
                changed: vec![session("s1", Status::Idle)],
                removed: Vec::new(),
            },
        ))
        .expect("the change");
    show(&controller, &lists);
    assert_eq!(status(&controller, "s1"), Some(RowStatus::Idle));
}

#[tokio::test]
async fn sessions_stay_listed_until_every_list_answered() {
    let dir = TempDir::new().expect("a folder");
    let controller = preview(&dir);
    let mut lists = MachineLists {
        history_read: true,
        ..MachineLists::default()
    };
    lists
        .hear(whole(
            1,
            vec![session("s1", Status::Idle), session("s2", Status::Idle)],
        ))
        .expect("the list");
    show(&controller, &lists);

    // The machine connects again. Its first answer cannot tell what the others will list.
    let mut lists = MachineLists {
        history_read: true,
        ..MachineLists::default()
    };
    lists
        .hear(whole(1, vec![session("s1", Status::Idle)]))
        .expect("the list");
    show(&controller, &lists);
    assert!(status(&controller, "s2").is_some());

    for query in MachineLists::queries() {
        let none = SessionsReply::External {
            sessions: Vec::new(),
        };
        lists
            .hear(said(
                Some(query.id),
                query.id + 1,
                Value::Sessions(Box::new(none)),
            ))
            .expect("an outside list");
    }
    show(&controller, &lists);
    assert!(status(&controller, "s1").is_some());
    assert_eq!(status(&controller, "s2"), None);
}

#[test]
fn a_missed_change_ends_the_stream_and_a_closed_session_reads_the_history_again() {
    let mut lists = MachineLists::default();
    lists
        .hear(whole(1, vec![session("s1", Status::Idle)]))
        .expect("the list");
    assert!(!lists.history_due);

    lists
        .hear(delta(
            2,
            SessionsDelta {
                after: 1,
                changed: Vec::new(),
                removed: vec!["s1".into()],
            },
        ))
        .expect("the change");
    assert!(lists.history_due);

    let skipped = SessionsDelta {
        after: 7,
        ..SessionsDelta::default()
    };
    assert!(lists.hear(delta(8, skipped)).is_err());
}

#[test]
fn an_outside_session_that_stops_reads_the_history_again() {
    let outside = |presence| ExternalSession {
        id: "cli".into(),
        agent: "claude".into(),
        presence,
        ..ExternalSession::default()
    };
    let scanned = |revision, sessions| {
        let reply = SessionsReply::External { sessions };
        said(Some(1), revision, Value::Sessions(Box::new(reply)))
    };
    let mut lists = MachineLists::default();
    lists
        .hear(scanned(1, vec![outside(Presence::Working)]))
        .expect("a list");
    assert!(!lists.history_due);
    lists.hear(scanned(2, Vec::new())).expect("a list");
    assert!(lists.history_due);
}

#[test]
fn one_agent_that_cannot_be_scanned_leaves_the_rest_of_the_list() {
    let mut lists = MachineLists::default();
    let failed = SessionsReply::Error {
        message: "no such folder".into(),
    };
    assert!(
        lists
            .hear(said(Some(1), 1, Value::Sessions(Box::new(failed))))
            .expect("the stream goes on")
    );
    assert!(lists.outside.contains_key(&1));
}

fn past(id: &str, last_activity: u64) -> MachineSession {
    let mut info = session(id, Status::Ended);
    info.last_activity = last_activity;
    beep_mesh::machine::listing::beep_session(&host(), info)
}

fn page(rows: Vec<MachineSession>, next: Option<u64>) -> Option<HistoryPage> {
    let next = next.map(|last_activity| HistoryCursor {
        last_activity,
        agent: "codex".to_owned(),
        id: "last".into(),
    });
    Some(HistoryPage { rows, next })
}

fn past_ids(lists: &MachineLists) -> Vec<&str> {
    let mut ids: Vec<&str> = lists.history.iter().map(|past| past.id.as_ref()).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn a_history_that_cannot_be_read_does_not_count_as_empty_at_once() {
    let mut lists = MachineLists::default();

    assert!(lists.hear_history(None, None));
    assert!(!lists.history_read);
    assert!(!lists.hear_history(None, page(Vec::new(), None)));
    assert!(lists.history_read);

    let mut lists = MachineLists::default();
    let tries = (1..=HISTORY_TRIES)
        .filter(|_| lists.hear_history(None, None))
        .count();
    assert_eq!(tries + 1, HISTORY_TRIES as usize);
    assert!(lists.history_read);
}

#[test]
fn each_page_of_a_long_history_shows_at_once_and_a_failed_one_loses_nothing() {
    let mut lists = MachineLists {
        history_due: true,
        ..MachineLists::default()
    };

    assert_eq!(lists.history_ask(), Some(None));
    lists.hear_history(None, page(vec![past("new", 30)], Some(30)));
    assert_eq!(past_ids(&lists), ["new"]);
    assert!(!lists.history_read, "older pages are still to come");

    let older = lists
        .history_ask()
        .expect("the next page")
        .expect("a cursor");
    assert_eq!(older.last_activity, 30);
    assert!(
        lists.hear_history(Some(&older), None),
        "the page is asked again"
    );
    assert_eq!(past_ids(&lists), ["new"]);
    lists.hear_history(Some(&older), page(vec![past("old", 10)], None));
    assert_eq!(past_ids(&lists), ["new", "old"]);
    assert!(lists.history_read);
    assert_eq!(lists.history_ask(), None);

    // Read again: what an older page may still hold stays until that page says otherwise.
    lists.hear_history(None, page(vec![past("newer", 40)], Some(40)));
    assert_eq!(past_ids(&lists), ["new", "newer", "old"]);
    let older = lists.history_ask().flatten().expect("a cursor");
    lists.hear_history(Some(&older), page(vec![past("new", 30)], None));
    assert_eq!(past_ids(&lists), ["new", "newer"]);
}

#[tokio::test]
async fn a_pushed_list_leaves_waiting_messages_alone() {
    let dir = TempDir::new().expect("a folder");
    let controller = preview(&dir);
    let key = (MACHINE.to_owned(), "s1".to_owned());
    controller
        .inner
        .write_snapshot()
        .queued_messages_mut()
        .insert(key.clone(), vec!["and then this".into()]);
    let mut lists = MachineLists::default();
    lists
        .hear(whole(1, vec![session("s1", Status::Working)]))
        .expect("the list");
    show(&controller, &lists);

    let snap = controller.inner.read_snapshot();
    assert_eq!(snap.queued_messages.get(&key).map(Vec::len), Some(1));
}

fn said_by(kind: EntryKind, text: &str) -> Entry {
    Entry::new(kind, text.into())
}

fn cursor(next: u64) -> SessionCursor {
    SessionCursor {
        start: 0,
        next,
        fingerprint: String::new(),
        prefix_next: 0,
        prefix_fingerprint: String::new(),
    }
}

#[test]
fn a_transcript_grows_by_patches_and_older_pages() {
    let mut held = Transcript::default();
    assert!(!held.splice(4, vec![said_by(EntryKind::User, "go")]));

    let touched = held
        .patch(SessionPatch {
            source: None,
            cursor: cursor(6),
            ops: vec![
                EntryPatch::Replace {
                    index: 5,
                    entry: said_by(EntryKind::Agent, "On"),
                },
                EntryPatch::AppendText {
                    index: 5,
                    text: " it".into(),
                },
            ],
            fields: Vec::new(),
        })
        .expect("a patch");
    assert_eq!(touched, 5);
    assert_eq!(held.entries[1].text, "On it");

    let page = |earlier, texts: &[&str], at_start| TranscriptPage {
        entries: texts
            .iter()
            .map(|text| said_by(EntryKind::Agent, text))
            .collect(),
        earlier,
        at_start,
    };
    // A node that ignores the cursor answers with the newest page again.
    assert!(!held.prepend(page(4, &["go", "On it"], false)));
    assert!(held.prepend(page(1, &["b", "c", "d"], true)));
    assert_eq!((held.start, held.end()), (1, 6));

    let wrong = SessionPatch {
        source: None,
        cursor: cursor(9),
        ops: Vec::new(),
        fields: Vec::new(),
    };
    assert!(held.patch(wrong).is_err());
}

#[test]
fn a_sent_message_shows_until_the_session_records_it() {
    let entry = |id: &str, text: &str| ChatEntry {
        id: id.into(),
        kind: ChatEntryKind::User,
        markdown: text.into(),
        timestamp_label: None,
    };
    let open = [entry("entry-3", "go"), entry("local-a", "go")];

    // The turn before used the same words: it is not the new message.
    assert_eq!(
        unrecorded(&open, &[entry("entry-3", "go")]),
        [open[1].clone()]
    );
    assert!(unrecorded(&open, &[entry("entry-3", "go"), entry("entry-6", "go")]).is_empty());

    let unanchored = [entry("local-a", "new")];
    assert_eq!(
        unrecorded(&unanchored, &[entry("entry-3", "old")]),
        unanchored
    );
    assert!(
        unrecorded(
            &unanchored,
            &[entry("entry-3", "old"), entry("entry-4", "new")]
        )
        .is_empty()
    );

    let two = [
        entry("entry-3", "go"),
        entry("local-a", "one"),
        entry("local-b", "two"),
    ];
    assert_eq!(
        unrecorded(&two, &[entry("entry-6", "one")]),
        [two[2].clone()]
    );
}

#[tokio::test]
async fn a_side_conversation_follows_without_touching_the_open_one() {
    let dir = TempDir::new().expect("a folder");
    let controller = preview(&dir);
    let row = controller.sessions_arc()[0].clone();
    let open = controller.open_session_arc();
    let (side, shown) = watch::channel(SideChat::default());
    let mut chat = Chat {
        side: Some(side.clone()),
        machine_id: row.machine_id.clone(),
        host: host(),
        row,
        source: None,
        cursor: None,
        transcript: Transcript::default(),
        drawn: None,
        work: None,
        running_from: None,
    };
    let words = |shown: &watch::Receiver<SideChat>| {
        watched::read(shown, |shown| {
            shown
                .entries
                .iter()
                .map(|entry| entry.markdown.clone())
                .collect::<Vec<_>>()
        })
    };

    chat.transcript.splice(
        0,
        vec![
            said_by(EntryKind::User, "go"),
            said_by(EntryKind::Agent, "On"),
        ],
    );
    chat.publish_side(&side, 0);
    assert_eq!(words(&shown), ["go", "On"]);

    chat.transcript
        .splice(1, vec![said_by(EntryKind::Agent, "On it")]);
    chat.publish_side(&side, 1);
    assert_eq!(words(&shown), ["go", "On it"]);
    assert_eq!(controller.open_session_arc(), open);
}

#[tokio::test]
async fn running_tool_calls_stay_running_across_followup_messages_until_turn_ends() {
    let dir = TempDir::new().expect("a folder");
    let controller = preview(&dir);
    let row = controller.sessions_arc()[0].clone();
    let (side, shown) = watch::channel(SideChat::default());
    let mut info = session("s1", Status::Working);
    info.turns = 1;
    let mut chat = Chat {
        side: Some(side.clone()),
        machine_id: row.machine_id.clone(),
        host: host(),
        row,
        source: Some(SessionSource::Owned(Box::new(info.clone()))),
        cursor: None,
        transcript: Transcript::default(),
        drawn: None,
        work: None,
        running_from: None,
    };

    let running_tools = |shown: &watch::Receiver<SideChat>| {
        watched::read(shown, |shown| {
            shown
                .entries
                .iter()
                .filter_map(|entry| match &entry.kind {
                    ChatEntryKind::Assistant { tools, .. } => Some(tools),
                    _ => None,
                })
                .flatten()
                .filter(|step| step.running)
                .map(|step| step.label.clone())
                .collect::<Vec<_>>()
        })
    };

    // Turn 1 starts a tool, and the user sends a follow-up message while it is still running.
    chat.transcript.splice(
        0,
        vec![
            said_by(EntryKind::User, "run tests"),
            said_by(EntryKind::Tool, "cargo test [in_progress]"),
            said_by(EntryKind::User, "also check clippy"),
        ],
    );
    chat.publish_side(&side, 0);
    assert_eq!(running_tools(&shown), ["cargo test"]);

    // Another message sent meanwhile still keeps the running tool visible.
    chat.transcript
        .splice(3, vec![said_by(EntryKind::User, "and fmt")]);
    chat.publish_side(&side, 3);
    assert_eq!(running_tools(&shown), ["cargo test"]);

    // Once the node's turn ends (`turns` grows), the unfinished call stops showing as running.
    info.turns = 2;
    info.state.status = Status::Idle;
    chat.source = Some(SessionSource::Owned(Box::new(info)));
    chat.publish_side(&side, u64::MAX);
    assert!(running_tools(&shown).is_empty());
}
