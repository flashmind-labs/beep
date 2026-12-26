use super::is_session_settled;
use crate::types::SessionSummary;
use beep_proto::SessionId;
use beep_proto::node::agent::Status;
use iroh::SecretKey;

fn summary(status: Status, turns: u32) -> SessionSummary {
    SessionSummary {
        machine_id: SecretKey::generate().public(),
        machine_name: "build-box".into(),
        id: SessionId::from("s1"),
        agent: "codex".into(),
        title: String::new(),
        cwd: "/srv/project".into(),
        status,
        turns,
        subagents: 0,
        last_message: None,
        doing: None,
        error: None,
        question: None,
        model: None,
        started_at: 1,
        last_activity: 2,
    }
}

#[test]
fn settled_fires_on_working_asking_and_fast_idle_turn_transitions() {
    assert!(is_session_settled(
        Some(&summary(Status::Starting, 0)),
        &summary(Status::Idle, 1)
    ));
    assert!(is_session_settled(
        Some(&summary(Status::Working, 0)),
        &summary(Status::Idle, 1)
    ));
    assert!(is_session_settled(
        Some(&summary(Status::Working, 0)),
        &summary(Status::Ended, 1)
    ));
    assert!(is_session_settled(
        Some(&summary(Status::Asking, 1)),
        &summary(Status::Idle, 1)
    ));
    assert!(is_session_settled(
        Some(&summary(Status::Asking, 1)),
        &summary(Status::Ended, 1)
    ));
    assert!(is_session_settled(
        Some(&summary(Status::Idle, 1)),
        &summary(Status::Idle, 2)
    ));
    assert!(is_session_settled(
        Some(&summary(Status::Idle, 1)),
        &summary(Status::Ended, 1)
    ));
    assert!(is_session_settled(None, &summary(Status::Idle, 1)));

    assert!(!is_session_settled(
        Some(&summary(Status::Idle, 1)),
        &summary(Status::Idle, 1)
    ));
    assert!(!is_session_settled(
        Some(&summary(Status::Ended, 1)),
        &summary(Status::Ended, 1)
    ));
    assert!(!is_session_settled(
        Some(&summary(Status::Working, 1)),
        &summary(Status::Asking, 1)
    ));
}
