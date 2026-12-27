use super::*;
use beep_controller::{RowStatus, RowStatusFacts};
use std::sync::{Arc, Mutex, PoisonError};
use tempfile::TempDir;

#[derive(Default)]
struct RecordedEvents {
    items: Mutex<Vec<MobileAppEvent>>,
}

impl RecordedEvents {
    fn snapshot(&self) -> Vec<MobileAppEvent> {
        self.items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn clear(&self) {
        self.items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn push(&self, event: MobileAppEvent) {
        self.items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}

struct RecordingListener {
    shared: Arc<RecordedEvents>,
}

impl RecordingListener {
    fn pair() -> (Box<dyn MobileUiListener>, Arc<RecordedEvents>) {
        let shared = Arc::new(RecordedEvents::default());
        let listener = Box::new(Self {
            shared: Arc::clone(&shared),
        });
        (listener, shared)
    }
}

impl MobileUiListener for RecordingListener {
    fn on_event(&self, event: MobileAppEvent) {
        self.shared.push(event);
    }
}

#[test]
fn offline_preview_populates_snapshots_and_delivers_startup_events() {
    let dir = TempDir::new().expect("tempdir");
    let (listener, events) = RecordingListener::pair();
    let core =
        BeepMobileCore::start_offline_preview(dir.path().to_string_lossy().into_owned(), listener)
            .expect("offline preview core starts");

    assert_eq!(
        core.mesh_banner(),
        MobileMeshBanner::Ready {
            machine_name: "build-box".to_owned(),
            online_machines: 4,
        }
    );

    let machines = core.machines();
    assert_eq!(machines.len(), 6);
    assert_eq!(machines.iter().filter(|m| m.online).count(), 4);
    assert!(machines.iter().any(|m| m.is_local && m.online));

    let projects = core.projects();
    assert_eq!(projects.len(), 8);
    assert_eq!(projects[0].name, "acme/widget");
    assert!(projects[0].local_path.is_some());
    assert_eq!(projects[0].active_count, 2);
    assert_eq!(projects[0].needs_you_count, 1);

    let sessions = core.sessions();
    assert_eq!(sessions.len(), 26);

    let open = core.open_session().expect("initial open session");
    assert_eq!(open.load, MobileTranscriptLoad::Loaded);
    assert!(open.can_reply);
    assert!(open.pending_question.is_none());
    assert_eq!(open.entries.len(), 2);
    assert_eq!(open.todos.len(), 2);
    assert!(matches!(
        &open.entries[1].kind,
        MobileChatEntryKind::Assistant { tools, .. } if tools.len() == 2
    ));

    let diff = core.open_diff().expect("initial sample diff");
    assert_eq!(diff.branch.as_deref(), Some("feat/diff-pane"));
    assert_eq!(diff.files.len(), 1);
    assert_eq!(diff.total_additions, 1);
    assert_eq!(diff.total_deletions, 0);
    assert!(
        diff.files[0]
            .lines
            .iter()
            .any(|line| line.kind == MobileDiffLineKind::Added)
    );

    assert_eq!(core.models().len(), 5);

    let recorded = events.snapshot();
    assert!(recorded.iter().any(|ev| matches!(
        ev,
        MobileAppEvent::MeshStatusChanged {
            banner: MobileMeshBanner::Ready { .. }
        }
    )));
    assert!(recorded.contains(&MobileAppEvent::MachinesChanged));
    assert!(recorded.contains(&MobileAppEvent::ProjectsChanged));
    assert!(recorded.contains(&MobileAppEvent::SessionsChanged));
    assert!(
        recorded
            .iter()
            .any(|ev| matches!(ev, MobileAppEvent::TranscriptUpdated { .. }))
    );
    assert!(
        recorded
            .iter()
            .any(|ev| matches!(ev, MobileAppEvent::DiffUpdated { .. }))
    );
}

#[test]
fn single_slot_row_status_preserves_precedence_across_ffi() {
    let dir = TempDir::new().expect("tempdir");
    let (listener, _events) = RecordingListener::pair();
    let core =
        BeepMobileCore::start_offline_preview(dir.path().to_string_lossy().into_owned(), listener)
            .expect("offline preview core starts");

    let statuses: Vec<MobileRowStatus> = core.sessions().into_iter().map(|s| s.status).collect();
    assert_eq!(
        &statuses[..5],
        &[
            MobileRowStatus::Working,
            MobileRowStatus::NeedsYou,
            MobileRowStatus::Working,
            MobileRowStatus::NeedsYou,
            MobileRowStatus::Unread,
        ]
    );
    assert!(statuses[5..].iter().all(|s| *s == MobileRowStatus::Idle));

    // Precedence: NeedsYou > Working > Failed > Unread > Idle.
    let top = RowStatus::from_facts(RowStatusFacts {
        needs_you: true,
        working: true,
        failed: true,
        unread: true,
    });
    assert_eq!(MobileRowStatus::from(top), MobileRowStatus::NeedsYou);

    let failed = RowStatus::from_facts(RowStatusFacts {
        needs_you: false,
        working: false,
        failed: true,
        unread: true,
    });
    assert_eq!(MobileRowStatus::from(failed), MobileRowStatus::Failed);

    for status in [
        MobileRowStatus::NeedsYou,
        MobileRowStatus::Working,
        MobileRowStatus::Failed,
        MobileRowStatus::Unread,
        MobileRowStatus::Idle,
    ] {
        let domain = RowStatus::from(status);
        assert_eq!(MobileRowStatus::from(domain), status);
    }
}

#[test]
fn select_send_and_start_session_mutate_state_and_deliver_events() {
    let dir = TempDir::new().expect("tempdir");
    let (listener, events) = RecordingListener::pair();
    let core =
        BeepMobileCore::start_offline_preview(dir.path().to_string_lossy().into_owned(), listener)
            .expect("offline preview core starts");

    let target = core.sessions()[1].clone();
    assert_eq!(target.status, MobileRowStatus::NeedsYou);

    events.clear();
    core.select_session(target.machine_id.clone(), target.id.clone());

    let selected = core.open_session().expect("selected session open");
    assert_eq!(selected.row.id, target.id);
    assert_eq!(selected.load, MobileTranscriptLoad::Loaded);
    assert_eq!(selected.entries.len(), 2);
    assert!(
        events
            .snapshot()
            .contains(&MobileAppEvent::TranscriptUpdated {
                machine_id: target.machine_id.clone(),
                session_id: target.id.clone(),
            })
    );

    events.clear();
    core.send_prompt(
        target.machine_id.clone(),
        target.id.clone(),
        "Run cargo test -p beep-mobile-ffi".to_owned(),
    );

    let after_send = core.open_session().expect("session open after send");
    assert_eq!(after_send.entries.len(), 3);
    assert_eq!(after_send.entries[2].kind, MobileChatEntryKind::User);
    assert_eq!(
        after_send.entries[2].markdown,
        "Run cargo test -p beep-mobile-ffi"
    );
    assert_eq!(after_send.row.status, MobileRowStatus::Working);

    let send_events = events.snapshot();
    assert!(send_events.contains(&MobileAppEvent::SessionsChanged));
    assert!(send_events.contains(&MobileAppEvent::TranscriptUpdated {
        machine_id: target.machine_id.clone(),
        session_id: target.id.clone(),
    }));

    // Blank prompt emits MobileAppEvent::Error without adding an entry.
    events.clear();
    core.send_prompt(
        target.machine_id.clone(),
        target.id.clone(),
        "   ".to_owned(),
    );
    assert_eq!(core.open_session().expect("session open").entries.len(), 3);
    assert!(
        events
            .snapshot()
            .iter()
            .any(|ev| matches!(ev, MobileAppEvent::Error { .. }))
    );

    // Start a new session in the first project and verify optimistic state + events.
    let project_id = core.projects().first().map(|p| p.id.clone());
    let before_sessions = core.sessions().len();
    events.clear();

    core.start_session(
        target.machine_id.clone(),
        project_id.clone(),
        "claude".to_owned(),
        Some("claude-sonnet-4-6".to_owned()),
        "Build native mobile composer".to_owned(),
    );

    let updated_sessions = core.sessions();
    assert_eq!(updated_sessions.len(), before_sessions + 1);
    assert_eq!(updated_sessions[0].title, "Build native mobile composer");
    assert_eq!(updated_sessions[0].status, MobileRowStatus::Working);
    assert_eq!(updated_sessions[0].project_id, project_id);

    let started_detail = core.open_session().expect("started session active");
    assert_eq!(started_detail.row.id, updated_sessions[0].id);
    assert_eq!(started_detail.entries.len(), 1);
    assert_eq!(started_detail.entries[0].kind, MobileChatEntryKind::User);

    let start_events = events.snapshot();
    assert!(start_events.contains(&MobileAppEvent::SessionsChanged));
    assert!(start_events.contains(&MobileAppEvent::TranscriptUpdated {
        machine_id: target.machine_id,
        session_id: started_detail.row.id,
    }));
}

#[test]
fn validates_empty_data_dir_and_live_start_emits_opening_banner() {
    let (empty_listener, _empty_events) = RecordingListener::pair();
    let err = match BeepMobileCore::start_offline_preview("   ".to_owned(), empty_listener) {
        Ok(_) => panic!("expected InvalidDataDir error for blank data_dir"),
        Err(err) => err,
    };
    assert!(matches!(err, MobileError::InvalidDataDir { .. }));

    let dir = TempDir::new().expect("tempdir");
    let (listener, events) = RecordingListener::pair();
    let core = BeepMobileCore::start(dir.path().to_string_lossy().into_owned(), listener)
        .expect("live core starts immediately");

    assert!(
        events
            .snapshot()
            .contains(&MobileAppEvent::MeshStatusChanged {
                banner: MobileMeshBanner::Opening,
            })
    );
    drop(core);
}

#[test]
fn parse_openui_json_renders_fenced_blocks_and_forward_references() {
    let dir = TempDir::new().expect("tempdir");
    let (listener, _events) = RecordingListener::pair();
    let core =
        BeepMobileCore::start_offline_preview(dir.path().to_string_lossy().into_owned(), listener)
            .expect("offline preview core starts");

    let block = "\
```openui
root = Stack([head, acts])
head = Heading(\"Mobile bridge ready\", \"2 platforms\")
acts = Actions([btn])
btn = Button(\"Ship build\", @ToAssistant(\"Run release checks.\"), \"primary\")
```";

    let json = core
        .parse_openui_json(block.to_owned())
        .expect("valid openui json");
    assert!(json.contains("\"kind\":\"stack\""));
    assert!(json.contains("\"title\":\"Mobile bridge ready\""));
    assert!(json.contains("\"prompt\":\"Run release checks.\""));
    assert!(json.contains("\"variant\":\"primary\""));

    assert_eq!(
        parse_openui_json(block.to_owned()).as_deref(),
        Some(json.as_str())
    );
    assert!(core.parse_openui_json("   ".to_owned()).is_none());
    assert!(
        core.parse_openui_json("not an openui block".to_owned())
            .is_none()
    );
}

#[test]
fn answers_preview_pending_question_and_clears_needs_you_state() {
    let dir = TempDir::new().expect("tempdir");
    let (listener, events) = RecordingListener::pair();
    let core =
        BeepMobileCore::start_offline_preview(dir.path().to_string_lossy().into_owned(), listener)
            .expect("offline preview core starts");

    assert_eq!(core.projects()[0].needs_you_count, 1);

    let target = core
        .sessions()
        .into_iter()
        .find(|s| s.status == MobileRowStatus::NeedsYou)
        .expect("preview seed includes a NeedsYou session");

    core.select_session(target.machine_id.clone(), target.id.clone());

    let detail = core.open_session().expect("NeedsYou session open");
    let question = detail
        .pending_question
        .expect("NeedsYou session exposes pending_question");
    assert_eq!(question.id, "1");
    assert_eq!(question.text, "Run cargo test --workspace");
    assert_eq!(
        question.detail.as_deref(),
        Some("cargo test --workspace --no-fail-fast")
    );
    assert!(question.allow_free_text);
    assert_eq!(question.options.len(), 3);
    assert_eq!(question.options[0].id, "allow_once");

    // Blank answer emits MobileAppEvent::Error and leaves pending_question intact.
    events.clear();
    core.answer_question(
        target.machine_id.clone(),
        target.id.clone(),
        question.id.clone(),
        "   ".to_owned(),
    );
    assert!(
        events
            .snapshot()
            .iter()
            .any(|ev| matches!(ev, MobileAppEvent::Error { .. }))
    );
    assert!(
        core.open_session()
            .expect("still open")
            .pending_question
            .is_some()
    );

    events.clear();
    core.answer_question(
        target.machine_id.clone(),
        target.id.clone(),
        question.id,
        question.options[0].id.clone(),
    );

    let updated = core.open_session().expect("session remains open");
    assert!(updated.pending_question.is_none());
    assert_eq!(updated.row.status, MobileRowStatus::Working);
    assert_eq!(core.projects()[0].needs_you_count, 0);
    assert_eq!(
        updated
            .entries
            .last()
            .map(|e| (&e.kind, e.markdown.as_str())),
        Some((&MobileChatEntryKind::SystemNote, "Answered: allow_once"))
    );

    let answer_events = events.snapshot();
    assert!(answer_events.contains(&MobileAppEvent::SessionsChanged));
    assert!(answer_events.contains(&MobileAppEvent::TranscriptUpdated {
        machine_id: target.machine_id,
        session_id: target.id,
    }));
}
