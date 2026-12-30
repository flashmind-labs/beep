use super::*;

#[test]
fn live_queries_only_accept_reads() {
    assert!(
        Read::Sessions(Box::new(agent::SessionsRequest::ListAll {}))
            .topic()
            .is_some()
    );
    assert!(
        Read::Sessions(Box::new(agent::SessionsRequest::WriteFile {
            root: "/srv/project".into(),
            path: "file".into(),
            offset: 0,
            size: 0,
            data: vec![]
        }))
        .topic()
        .is_none()
    );
    assert!(
        Read::Process(process::Request::Start {
            command: "false".into(),
            cwd: None
        })
        .topic()
        .is_none()
    );
    assert!(
        Read::Sessions(Box::new(agent::SessionsRequest::FollowPresence {}))
            .topic()
            .is_none()
    );
}

/// A request from a newer app: its operation is one this build lacks.
#[derive(Serialize)]
enum NewerRequest {
    #[allow(dead_code)]
    Watch {},
    Call {
        id: u64,
        operation: NewerOperation,
    },
}

#[derive(Serialize)]
enum NewerOperation {
    #[allow(dead_code)]
    Agent {},
    #[allow(dead_code)]
    Sessions {},
    #[allow(dead_code)]
    Process {},
    Teleport {
        to: String,
    },
}

#[test]
fn a_call_with_a_newer_operation_keeps_its_id() {
    let call = NewerRequest::Call {
        id: 7,
        operation: NewerOperation::Teleport {
            to: "build-box".into(),
        },
    };
    let frame = rmp_serde::to_vec(&call).unwrap();
    assert!(matches!(
        Incoming::read(&frame),
        Ok(Incoming::Unread { id: 7, .. })
    ));
}
