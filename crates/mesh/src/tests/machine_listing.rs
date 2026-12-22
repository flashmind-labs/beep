use super::*;
use beep_proto::SessionId;

#[test]
fn native_open_and_close_override_a_stale_scan_without_duplicating_owned_sessions() {
    let host = Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };
    let mut native = ExternalSession {
        id: "session_a".into(),
        agent: "flsh".into(),
        cwd: "/srv/project".into(),
        presence: Presence::Running,
        ..ExternalSession::default()
    };
    let mut sessions = vec![];
    apply_presence(&host, &[native.clone()], &mut sessions);
    assert_eq!(sessions.len(), 1);
    sessions[0].title = Some("Stored title".into());
    apply_presence(&host, &[native.clone()], &mut sessions);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].title.as_deref(), Some("Stored title"));
    native.presence = Presence::Stopped;
    apply_presence(&host, &[native.clone()], &mut sessions);
    assert!(sessions.is_empty());
    native.presence = Presence::Running;
    native.taken_over = Some("owned-session".into());
    apply_presence(&host, &[native], &mut sessions);
    assert!(sessions.is_empty());
}

#[test]
fn an_idle_session_with_running_subagents_lists_as_working() {
    let host = Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };
    let mut info = SessionInfo {
        id: "a3f9c1".into(),
        agent: "codex".into(),
        ..SessionInfo::default()
    };
    info.state.status = Status::Idle;
    info.state.subagents = 1;
    let view = beep_view(&host, info.clone());
    assert_eq!(view.session.status, AgentStatus::Working {});

    info.state.subagents = 0;
    assert_eq!(beep_session(&host, info).status, AgentStatus::Idle {});
}

/// The node's `agents` list holds rows only (`SessionInfo::row`), and a desktop lists a session
/// from whichever it gets: every field a list shows must survive the cut.
#[test]
fn a_listed_session_is_the_same_from_its_row() {
    let host = Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };
    let info = SessionInfo {
        id: "a3f9c1".into(),
        agent: "claude".into(),
        cwd: "/srv/project".into(),
        title: Some("Fix the build".into()),
        started_at: 1_700_000_000,
        last_activity: 1_700_000_500,
        state: State {
            status: Status::Idle,
            summary: "Edit src/main.rs".into(),
            subagents: 2,
            files_touched: vec!["src/main.rs".into()],
            queued: 1,
            queued_messages: vec!["next".into()],
            error: Some("slow".into()),
            ..State::default()
        },
        question: Some(Question {
            id: 3,
            text: "Run cargo test".into(),
            detail: Some("cargo test".into()),
            options: Vec::new(),
        }),
        last_message: "\n  First line\nsecond line".into(),
        tokens: 900,
        turns: 4,
        assistant: true,
        model: Some("gpt-5".into()),
        account: Some("work".parse().expect("a valid account name")),
        persona: Some(beep_proto::node::agent::Persona {
            name: "reviewer".into(),
            color: Some("blue".into()),
        }),
        changes: Some(beep_proto::node::agent::LineChanges {
            additions: 3,
            deletions: 1,
        }),
        place: Some(beep_proto::node::agent::WorkPlace {
            folder: "/srv/project".into(),
            main: "/srv/project".into(),
            linked: false,
            branch: Some("main".into()),
            origin: String::new(),
        }),
        reviewer: true,
        ..SessionInfo::default()
    };

    assert_eq!(
        beep_session(&host, info.clone()),
        beep_session(&host, info.row())
    );
}

#[tokio::test]
async fn project_history_hides_background_children_only() {
    use crate::MeshError;
    use crate::machine::sessions::Reading;
    use beep_proto::node::agent::{SessionsReply, SessionsRequest};

    struct Node;

    impl Sessions for Node {
        async fn sessions(
            &self,
            request: SessionsRequest,
            _: Reading,
            _: Duration,
        ) -> Result<SessionsReply, MeshError> {
            match request {
                SessionsRequest::ListAll {} => {
                    let parent = SessionInfo {
                        id: "parent".into(),
                        agent: "codex".into(),
                        ..SessionInfo::default()
                    };
                    let mut child = parent.clone();
                    child.id = "child".into();
                    child.parent = Some(ParentLink {
                        machine: None,
                        session: "missing-parent".into(),
                        key: SessionId::default(),
                        root_machine: None,
                        root: "missing-parent".into(),
                        depth: 1,
                        others: 0,
                        agent: "codex".into(),
                        mode: None,
                        background: true,
                    });
                    let mut front = child.clone();
                    front.id = "front".into();
                    front.parent = child.parent.clone().map(|link| ParentLink {
                        background: false,
                        ..link
                    });
                    Ok(SessionsReply::Sessions {
                        sessions: vec![parent, child, front],
                    })
                }
                SessionsRequest::InFoldersPage { .. } => {
                    Err(MeshError::Link(anyhow::anyhow!("unsupported request")))
                }
                SessionsRequest::InFolders { .. } => Ok(SessionsReply::External {
                    sessions: ["parent", "child", "front", "outside"]
                        .into_iter()
                        .map(|id| ExternalSession {
                            id: id.into(),
                            agent: "codex".into(),
                            cwd: "/srv/project".into(),
                            taken_over: (id != "outside").then(|| SessionId::from(id)),
                            ..ExternalSession::default()
                        })
                        .collect(),
                }),
                other => panic!("unexpected request: {other:?}"),
            }
        }
    }

    let host = Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };
    let sessions = merge_owned(
        project_history_rows(&Node, &host, vec!["/srv/project".into()])
            .await
            .unwrap(),
        listed_sessions(&Node, &host, true).await.unwrap(),
    );
    assert_eq!(
        sessions
            .iter()
            .map(|session| session.id.as_ref())
            .collect::<Vec<_>>(),
        ["parent", "front", "outside"]
    );
}

#[tokio::test]
async fn project_history_reads_every_metadata_page_without_transcripts() {
    use crate::MeshError;
    use crate::machine::sessions::Reading;
    use beep_proto::node::agent::{HistoryCursor, SessionPage, SessionsReply, SessionsRequest};

    struct Node;
    impl Sessions for Node {
        async fn sessions(
            &self,
            request: SessionsRequest,
            _: Reading,
            _: Duration,
        ) -> Result<SessionsReply, MeshError> {
            match request {
                SessionsRequest::InFoldersPage { limit, before, .. } => {
                    let start =
                        before.map_or(0, |cursor| cursor.id.as_ref().parse::<usize>().unwrap() + 1);
                    let end = (start + usize::try_from(limit).unwrap()).min(125);
                    Ok(SessionsReply::SessionPage {
                        page: SessionPage {
                            sessions: (start..end)
                                .map(|i| ExternalSession {
                                    id: SessionId::from(i.to_string()),
                                    agent: "codex".into(),
                                    title: Some(format!("Session {i}")),
                                    last_activity: 1000 - u64::try_from(i).unwrap(),
                                    presence: Presence::Stopped,
                                    ..ExternalSession::default()
                                })
                                .collect(),
                            next: (end < 125).then(|| HistoryCursor {
                                id: SessionId::from((end - 1).to_string()),
                                agent: "codex".into(),
                                last_activity: 1000 - u64::try_from(end - 1).unwrap(),
                            }),
                        },
                    })
                }
                other => panic!("history must only request metadata: {other:?}"),
            }
        }
    }
    let host = Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };
    let listed = project_history_rows(&Node, &host, vec!["/srv/project".into()])
        .await
        .unwrap();
    assert_eq!(listed.len(), 125);
    assert!(listed.iter().all(|s| s.status == AgentStatus::Ended {}));
    assert_eq!(listed.last().unwrap().title.as_deref(), Some("Session 124"));
}

#[tokio::test]
async fn history_continues_after_filtered_pages_and_rejects_stuck_cursors() {
    use crate::MeshError;
    use crate::machine::sessions::Reading;
    use beep_proto::node::agent::{HistoryCursor, SessionPage, SessionsReply, SessionsRequest};

    struct Node {
        stuck: bool,
    }
    impl Sessions for Node {
        async fn sessions(
            &self,
            request: SessionsRequest,
            _: Reading,
            _: Duration,
        ) -> Result<SessionsReply, MeshError> {
            let SessionsRequest::InFoldersPage { before, .. } = request else {
                panic!("only metadata pages are expected");
            };
            let done = before.is_some() && !self.stuck;
            Ok(SessionsReply::SessionPage {
                page: SessionPage {
                    sessions: if done {
                        vec![ExternalSession {
                            id: "older".into(),
                            ..ExternalSession::default()
                        }]
                    } else {
                        vec![]
                    },
                    next: (!done).then(|| HistoryCursor {
                        last_activity: 100,
                        agent: "codex".into(),
                        id: "filtered".into(),
                    }),
                },
            })
        }
    }
    let found = project_metadata(&Node { stuck: false }, vec![], 50)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert!(
        project_metadata(&Node { stuck: true }, vec![], 50)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn project_history_page_reads_one_page_at_a_time_and_advances_cursor() {
    use crate::MeshError;
    use crate::machine::sessions::Reading;
    use beep_proto::node::agent::{HistoryCursor, SessionPage, SessionsReply, SessionsRequest};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Node {
        calls: AtomicUsize,
    }
    impl Sessions for Node {
        async fn sessions(
            &self,
            request: SessionsRequest,
            _: Reading,
            _: Duration,
        ) -> Result<SessionsReply, MeshError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let SessionsRequest::InFoldersPage { limit, before, .. } = request else {
                panic!("only metadata pages are expected");
            };
            let start = before.map_or(0, |cursor| cursor.id.as_ref().parse::<usize>().unwrap() + 1);
            let end = (start + usize::try_from(limit).unwrap()).min(45);
            Ok(SessionsReply::SessionPage {
                page: SessionPage {
                    sessions: (start..end)
                        .map(|i| ExternalSession {
                            id: SessionId::from(i.to_string()),
                            agent: "codex".into(),
                            title: Some(format!("Session {i}")),
                            last_activity: 1000 - u64::try_from(i).unwrap(),
                            presence: Presence::Stopped,
                            ..ExternalSession::default()
                        })
                        .collect(),
                    next: (end < 45).then(|| HistoryCursor {
                        id: SessionId::from((end - 1).to_string()),
                        agent: "codex".into(),
                        last_activity: 1000 - u64::try_from(end - 1).unwrap(),
                    }),
                },
            })
        }
    }

    let node = Node {
        calls: AtomicUsize::new(0),
    };
    let host = Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };

    let first = project_history_page(&node, &host, vec!["/srv/project".into()], 20, None)
        .await
        .unwrap();
    assert_eq!(node.calls.load(Ordering::SeqCst), 1);
    assert_eq!(first.rows.len(), 20);
    assert_eq!(first.rows[0].id.as_ref(), "0");
    assert_eq!(first.rows[19].id.as_ref(), "19");
    assert!(first.next.is_some());

    let second = project_history_page(&node, &host, vec!["/srv/project".into()], 20, first.next)
        .await
        .unwrap();
    assert_eq!(node.calls.load(Ordering::SeqCst), 2);
    assert_eq!(second.rows.len(), 20);
    assert_eq!(second.rows[0].id.as_ref(), "20");
    assert!(second.next.is_some());

    let third = project_history_page(&node, &host, vec!["/srv/project".into()], 20, second.next)
        .await
        .unwrap();
    assert_eq!(node.calls.load(Ordering::SeqCst), 3);
    assert_eq!(third.rows.len(), 5);
    assert!(third.next.is_none());
}

#[test]
fn owned_rows_replace_only_their_own_machines_history() {
    let past = |machine: &str, id: &str| {
        let host = Host {
            id: machine.into(),
            name: machine.into(),
        };
        past_session(
            &host,
            ExternalSession {
                id: id.into(),
                agent: "codex".into(),
                taken_over: Some(id.into()),
                ..ExternalSession::default()
            },
        )
    };
    let linked = |machine: &str, id: &str, background: bool| {
        let mut session = past(machine, id);
        session.status = AgentStatus::Working {};
        Linked {
            session,
            parent: background.then(|| ParentLink {
                machine: None,
                session: "parent".into(),
                key: SessionId::default(),
                root_machine: None,
                root: "parent".into(),
                depth: 1,
                others: 0,
                agent: "codex".into(),
                mode: None,
                background: true,
            }),
            reviewer: false,
        }
    };

    let rows = merge_owned(
        vec![past("machine-a", "moved"), past("machine-a", "kept")],
        vec![
            linked("machine-b", "moved", true),
            linked("machine-b", "kept", false),
        ],
    );

    // Machine B's rows of the same ids neither hide nor replace machine A's.
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.machine_id == "machine-a"));

    // No owned row of machine A says they run, so they show as ended.
    assert!(rows.iter().all(|row| row.status == AgentStatus::Ended {}));
}

#[test]
fn owned_rows_replace_history_scanned_before_takeover_was_noted() {
    let host = Host {
        id: "machine-a".into(),
        name: "build-box".into(),
    };
    let stale = past_session(
        &host,
        ExternalSession {
            id: "s1".into(),
            agent: "claude".into(),
            presence: Presence::Running,
            last_activity: 10,
            taken_over: None,
            ..ExternalSession::default()
        },
    );
    assert!(stale.external);

    let mut named = stale.clone();
    named.external = false;
    named.title = Some("Fix the build".into());
    named.status = AgentStatus::Working {};
    let rows = merge_owned(
        vec![stale],
        vec![Linked {
            session: named,
            parent: None,
            reviewer: false,
        }],
    );

    assert_eq!(rows.len(), 1);
    assert!(!rows[0].external);
    assert_eq!(rows[0].title.as_deref(), Some("Fix the build"));
    assert_eq!(rows[0].status, AgentStatus::Working {});
}
