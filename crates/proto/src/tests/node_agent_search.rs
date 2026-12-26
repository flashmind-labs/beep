use super::*;

#[test]
fn search_metadata_extends_the_released_wire_format() {
    let legacy_row = (
        5_u64,
        SessionId::from("saved"),
        Some("retry".to_owned()),
        90_u64,
    );
    let wire = rmp_serde::to_vec(&legacy_row).expect("legacy row encodes");
    let indexed: IndexRow = crate::lenient::from_slice(&wire).expect("legacy row decodes");
    assert!(indexed.metadata.is_none());

    let metadata = SearchSession {
        agent: "codex".into(),
        cwd: "/path/to/work".into(),
        title: None,
        started_at: 1,
        managed: None,
    };
    let newer = IndexRow {
        metadata: Some(metadata.clone()),
        ..indexed
    };
    let wire = rmp_serde::to_vec(&newer).expect("new row encodes");
    let legacy: (u64, SessionId, Option<String>, u64) =
        crate::lenient::from_slice(&wire).expect("legacy fields decode");
    assert_eq!(legacy, legacy_row);

    let legacy_hit = (SessionId::from("saved"), 90_u64, vec!["retry".to_owned()]);
    let wire = rmp_serde::to_vec(&legacy_hit).expect("legacy hit encodes");
    let hit: SearchHit = crate::lenient::from_slice(&wire).expect("legacy hit decodes");
    assert!(hit.metadata.is_none());

    let newer = SearchHit {
        metadata: Some(metadata),
        ..hit
    };
    let wire = rmp_serde::to_vec(&newer).expect("new hit encodes");
    let legacy: (SessionId, u64, Vec<String>) =
        crate::lenient::from_slice(&wire).expect("legacy fields decode");
    assert_eq!(legacy, legacy_hit);
}

#[test]
fn fetch_upload_reads_back_and_leaves_older_requests_alone() {
    let from = EndpointAddr::new(iroh::SecretKey::from_bytes(&[7; 32]).public());
    let request = SessionsRequest::FetchUpload {
        from,
        hash: [9; 32],
        size: 12,
        root: "/path/to/work".into(),
        path: "a.png".into(),
        agent: "claude".into(),
        session: SessionId::from("saved"),
    };
    let wire = rmp_serde::to_vec(&request).expect("request encodes");
    let read: SessionsRequest = crate::lenient::from_slice(&wire).expect("request decodes");
    assert_eq!(read, request);

    let stop = SessionsRequest::StopContainer {
        session: SessionId::from("saved"),
        id: "box".into(),
    };
    let wire = rmp_serde::to_vec(&stop).expect("request encodes");
    let read: SessionsRequest = crate::lenient::from_slice(&wire).expect("older request decodes");
    assert_eq!(read, stop);
}

#[test]
fn timeline_messages_round_trip_and_skip_trailing_fields() {
    let req = SessionsRequest::Timeline {
        before: Some(2000),
        since: Some(1000),
        limit: 200,
    };
    let wire = rmp_serde::to_vec(&req).expect("request encodes");
    let decoded: SessionsRequest = crate::lenient::from_slice(&wire).expect("request decodes");
    assert_eq!(decoded, req);

    let turn = TimelineTurn {
        session: SessionId::from("sess-1"),
        agent: "claude".into(),
        cwd: "/srv/project".into(),
        title: Some("Fix test".into()),
        at: 1500,
        from: TurnFrom::User,
        text: "fix the flaky test".into(),
        ended_at: Some(1540),
        stop: Some(StopReason::EndTurn),
        tools: vec![3, 12],
        questions: vec![TurnQuestion {
            asked: 15,
            answered: Some(25),
        }],
        steers: vec![TurnSteer {
            at: 20,
            text: "keep it short".into(),
        }],
        reply: "Fixed the test.".into(),
    };
    let reply = SessionsReply::Timeline {
        turns: vec![turn.clone()],
        more: true,
    };
    let wire = rmp_serde::to_vec(&reply).expect("reply encodes");
    let decoded: SessionsReply = crate::lenient::from_slice(&wire).expect("reply decodes");
    assert_eq!(decoded, reply);

    // An older reader skips a trailing field appended to TimelineTurn.
    let extended = (
        &turn.session,
        &turn.agent,
        &turn.cwd,
        &turn.title,
        turn.at,
        turn.from,
        &turn.text,
        turn.ended_at,
        turn.stop,
        &turn.tools,
        &turn.questions,
        &turn.steers,
        &turn.reply,
        "future_field",
    );
    let wire = rmp_serde::to_vec(&extended).expect("extended turn encodes");
    let decoded: TimelineTurn = crate::lenient::from_slice(&wire).expect("extended turn decodes");
    assert_eq!(decoded, turn);
}

#[test]
fn search_request_folders_extends_the_released_wire_format() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Legacy {
        Search {
            query: String,
            sessions: Vec<SessionId>,
        },
    }

    let newer = SessionsRequest::Search {
        query: "vpn".into(),
        sessions: vec![SessionId::from("s1")],
        folders: vec!["/srv/project".into()],
    };
    let wire = rmp_serde::to_vec(&newer).expect("new search request encodes");
    let decoded: SessionsRequest = crate::lenient::from_slice(&wire).expect("new request decodes");
    assert_eq!(decoded, newer);

    // An older node skips the trailing `folders` field.
    let older_reads: Legacy =
        crate::lenient::from_slice(&wire).expect("older node decodes without folders");
    assert_eq!(
        older_reads,
        Legacy::Search {
            query: "vpn".into(),
            sessions: vec![SessionId::from("s1")],
        }
    );

    // A released client that omits `folders` decodes with an empty folder list.
    let legacy_wire = rmp_serde::to_vec(&older_reads).expect("legacy encodes");
    let round: SessionsRequest =
        crate::lenient::from_slice(&legacy_wire).expect("legacy search decodes");
    assert_eq!(
        round,
        SessionsRequest::Search {
            query: "vpn".into(),
            sessions: vec![SessionId::from("s1")],
            folders: Vec::new(),
        }
    );
}
