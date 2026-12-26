use super::*;
use crate::{NullSink, controller::AppController, paths::AppPaths, status::RowStatus};
use beep_proto::node::{
    agent::Status,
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
