use super::*;
use crate::logs::found::{Agent, Seen};
use {
    crate::agents::{AgentKind, Begin, Parts, child_reach::show_children},
    beep_proto::{
        AgentSlug,
        node::agent::{Entry, EntryKind, Status},
        watched,
    },
    serde_json::{Value, json},
    std::{collections::BTreeMap, time::Duration},
};

fn endpoint() -> EndpointId {
    iroh::SecretKey::generate().public()
}

/// An ACP adapter in shell: it answers each prompt at once, except one that
/// starts with `hang`, which ends when the turn is cancelled.
const ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
while read -r line; do
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s-'$$'"}' ;;
    *'"text":"hang'*) prompt=$(id) ;;
    *'"session/cancel"'*) [ -n "$prompt" ] && printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt" ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;

fn kind(name: &str) -> AgentKind {
    AgentKind {
        name: name.into(),
        program: "sh".into(),
        args: vec!["-c".into(), ADAPTER.into(), "fake-adapter".into()],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

async fn tool(node: &Node, session: &SessionId, tool: Tool, args: Value) -> (bool, String) {
    let request = Request {
        session: session.clone(),
        tool,
        args: args.to_string(),
        approved: Default::default(),
    };

    match call(node, &request).await {
        Reply::Done { text, failed } => (failed, text),
        other => panic!("not done: {other:?}"),
    }
}

fn view(text: &str) -> ChildView {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[tokio::test]
async fn a_project_child_uses_its_checkout_and_accepts_followups() {
    use beep_mesh::Key;
    use beep_proto::node::mesh_state::{Place, ProjectRecord, StateValue};
    use iroh::{Endpoint, endpoint::presets};

    let dir = tempfile::tempdir().unwrap();
    let endpoint = Endpoint::builder(presets::Minimal).bind().await.unwrap();
    let mesh = Mesh::create(&dir.path().join("mesh"), endpoint.clone(), "build-box")
        .await
        .unwrap();
    let checkout = dir.path().join("app");
    std::fs::create_dir(&checkout).unwrap();
    mesh.set(
        Key::Project(format!("example/app/{}", mesh.me())),
        Some(
            Place {
                folder: checkout.display().to_string(),
                imported_ms: 0,
                fork: None,
            }
            .to_bytes()
            .unwrap(),
        ),
    )
    .await
    .unwrap();
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top"), kind("kid")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    node.mesh.set(mesh);
    let parent = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(dir.path().to_str().unwrap()),
            Begin {
                prompt: Some("hello".into()),
                ..Begin::default()
            },
        )
        .await
        .unwrap();
    let mut live = parent.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .unwrap()
    .unwrap();
    let parent_id = parent.link_name();

    for args in [
        json!({"harness":"kid", "prompt":"work", "project":"missing"}),
        json!({"harness":"kid", "prompt":"work", "project":"example/app", "cwd":"/srv/other"}),
    ] {
        let (failed, text) = tool(&node, &parent_id, Tool::StartAgent, args).await;
        assert!(failed, "{text}");
    }

    // A project limited to one harness refuses a session of another.
    let limit = |harnesses: Option<Vec<AgentSlug>>| {
        let mesh = node.mesh.get().unwrap();
        async move {
            mesh.set(
                Key::Project("example/app".to_owned()),
                Some(
                    ProjectRecord {
                        harnesses,
                        ..ProjectRecord::default()
                    }
                    .to_bytes()
                    .unwrap(),
                ),
            )
            .await
            .unwrap();
        }
    };
    limit(Some(vec![AgentSlug::new("top")])).await;
    let (failed, text) = tool(
        &node,
        &parent_id,
        Tool::StartAgent,
        json!({"harness":"kid", "prompt":"work", "project":"example/app"}),
    )
    .await;
    assert!(failed && text.contains("allows only top"), "{text}");
    limit(Some(vec![AgentSlug::new("top"), AgentSlug::new("kid")])).await;

    let (failed, text) = tool(
        &node,
        &parent_id,
        Tool::StartAgent,
        json!({"harness":"kid", "prompt":"work", "project":"example/app", "wait":true}),
    )
    .await;
    assert!(!failed, "{text}");
    let done = view(&text);
    let who = node.agents.family.caller(&parent_id).unwrap().1;
    let child = node
        .agents
        .sessions
        .child_of(&who, &ChildId::from(done.id.as_str()).session)
        .unwrap();
    assert_eq!(child.info().cwd, checkout.display().to_string());
    let mut child_live = child.live.clone();
    let (failed, text) = tool(
        &node,
        &parent_id,
        Tool::SendToAgent,
        json!({"id":done.id, "text":"continue"}),
    )
    .await;
    assert!(!failed, "{text}");
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut child_live, |live| {
            live.info.turns == 2 && live.info.state.status == Status::Idle
        }),
    )
    .await
    .unwrap()
    .unwrap();
    let (failed, text) = tool(&node, &parent_id, Tool::AgentStatus, json!({"id":done.id})).await;
    assert!(!failed, "{text}");
    assert_eq!(view(&text).turns, 2);

    // A child in another project is not closed with its parent, and is then a
    // chat of its own. One in the parent's folder tree ends with it.
    let elsewhere = tempfile::tempdir().unwrap();
    let (failed, text) = tool(
        &node,
        &parent_id,
        Tool::StartAgent,
        json!({"harness":"kid", "prompt":"work", "cwd":elsewhere.path(), "wait":true, "background":true}),
    )
    .await;
    assert!(!failed, "{text}");
    let other = node
        .agents
        .sessions
        .child_of(&who, &ChildId::from(view(&text).id.as_str()).session)
        .unwrap();
    let link = other.info().parent.expect("a link");
    assert!(link.independent && !link.background);
    assert!(!child.info().parent.expect("a link").independent);

    let seen = |session: &Session| Seen {
        agent: Agent::Claude,
        id: session.link_name(),
        cwd: dir.path().to_path_buf(),
        started_at: 0,
        last_activity: 0,
        title: None,
        file: None,
    };
    let mut history = vec![seen(&child), seen(&other)];
    node.agents.listings.drop_subagents(&mut history);
    assert_eq!(history, []);

    parent.close().await;
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut child_live, |live| live.status() == Status::Ended),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(other.info().state.status, Status::Idle);
    let mut history = vec![seen(&child), seen(&other)];
    node.agents.listings.drop_subagents(&mut history);
    assert_eq!(history, [seen(&other)]);
    node.agents.shutdown().await;
    endpoint.close().await;
}

#[tokio::test]
async fn an_agent_starts_follows_messages_and_stops_its_own_child() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    // As `kid`, but it can load a session it ran before.
    let mut resumes = kind("resumes");
    resumes.args[1] = ADAPTER.replace(
        r#""agentCapabilities":{}"#,
        r#""agentCapabilities":{"loadSession":true}"#,
    );
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top"), kind("kid"), resumes],
        close_after: Some(Duration::from_millis(200)),
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    // No restart to wait for.
    node.agents.starter.reopen(Vec::new()).await;
    let cwd = dir.path().to_string_lossy().into_owned();
    let start = async |name: &str| {
        node.agents
            .starter
            .start(
                &node.agents.catalog.kinds()[0],
                Some(&cwd),
                Begin {
                    prompt: Some(format!("hello {name}")),
                    ..Begin::default()
                },
            )
            .await
            .expect("a session starts")
    };
    let (mine, theirs) = (start("mine").await, start("theirs").await);

    for session in [&mine, &theirs] {
        let mut live = session.live.clone();
        tokio::time::timeout(
            Duration::from_secs(20),
            watched::wait_for(&mut live, |live| {
                live.agent_session.is_some() && live.info.turns == 1
            }),
        )
        .await
        .expect("the session settles")
        .expect("the session is kept");
    }

    let (mine, theirs) = (mine.link_name(), theirs.link_name());

    // `wait` returns the answer once the child's turn ends.
    let (failed, text) = tool(
        &node,
        &mine,
        Tool::StartAgent,
        json!({ "harness": "kid", "prompt": "work", "wait": true }),
    )
    .await;
    assert!(!failed, "{text}");
    let done = view(&text);
    assert_eq!(
        (done.state.as_str(), done.harness.as_ref()),
        ("idle", "kid")
    );
    assert_eq!(done.turns, 1);
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.contains("stop_agent"))
    );

    // A child that is still working returns at once without `wait`.
    let (failed, text) = tool(
        &node,
        &mine,
        Tool::StartAgent,
        json!({ "harness": "kid", "prompt": "hang about" }),
    )
    .await;
    assert!(!failed, "{text}");
    let busy = view(&text);
    assert_eq!(busy.state, "working");

    // A child still waiting for ACP counts towards limits but has no id to list.
    let (parent, who) = node.agents.family.caller(&mine).unwrap();
    let mut unnamed_kind = kind("kid");
    unnamed_kind.args = vec!["-c".into(), "cat > /dev/null".into()];
    let unnamed = node
        .agents
        .starter
        .start(
            &unnamed_kind,
            Some(&cwd),
            Begin {
                parent: Some(node.agents.family.link_for(&parent, &who).unwrap()),
                ..Begin::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(node.agents.sessions.children_of(&who).len(), 3);
    let (_, text) = tool(&node, &mine, Tool::ListAgents, json!({})).await;
    let listed: Vec<ChildView> = serde_json::from_str(&text).expect("a list");
    assert_eq!(listed.len(), 2, "{text}");
    unnamed.close().await;

    // Another agent neither checks nor stops them, and lists none as its own.
    for tool_name in [Tool::AgentStatus, Tool::StopAgent] {
        let (failed, text) = tool(&node, &theirs, tool_name, json!({ "id": done.id })).await;
        assert!(failed && text.starts_with("You have no agent"), "{text}");
    }

    let (_, text) = tool(&node, &theirs, Tool::ListAgents, json!({})).await;
    assert_eq!(text, "[]");

    // It finds them among every agent and messages one.
    let (_, text) = tool(&node, &theirs, Tool::ListAgents, json!({ "all": true })).await;
    let everyone: Vec<ChildView> = serde_json::from_str(&text).expect("a list");
    assert!(everyone.iter().any(|view| view.id == done.id), "{text}");
    let (failed, text) = tool(
        &node,
        &theirs,
        Tool::SendToAgent,
        json!({ "id": done.id, "text": "hi" }),
    )
    .await;
    assert!(!failed, "{text}");

    // Its own agent takes a message and reads its answer.
    let (failed, text) = tool(
        &node,
        &mine,
        Tool::SendToAgent,
        json!({ "id": done.id, "text": "once more" }),
    )
    .await;
    assert!(!failed, "{text}");
    let (_, text) = tool(&node, &mine, Tool::AgentStatus, json!({ "id": done.id })).await;
    assert!(view(&text).turns >= 1);

    // Stopping one child leaves the other; the parent leaves neither.
    let (failed, _) = tool(&node, &mine, Tool::StopAgent, json!({ "id": busy.id })).await;
    assert!(!failed);
    let (_, text) = tool(&node, &mine, Tool::AgentStatus, json!({ "id": busy.id })).await;
    assert_eq!(view(&text).state, "ended");
    let (_, text) = tool(&node, &mine, Tool::AgentStatus, json!({ "id": done.id })).await;
    assert_ne!(view(&text).state, "ended");

    // A child its parent no longer has shows as ended, not as it started.
    let machine = busy.id.split_once('@').map_or("", |(_, machine)| machine);
    let gone = ChildView {
        id: format!("gone@{machine}"),
        ..busy
    };
    let call = format!(
        "Beep: Start kid agent: hang about [completed]\n{}",
        serde_json::to_string(&gone).unwrap()
    );
    let mut entries = [Entry::new(EntryKind::Tool, call)];
    show_children(&node.agents.family, &parent, &mut entries);
    assert!(
        entries[0]
            .text
            .contains(&format!("[child] {} ended", gone.id)),
        "{}",
        entries[0].text
    );

    // A child whose agent can resume closes once its answer is with the
    // parent, and a message opens it again with its conversation.
    let (failed, text) = tool(
        &node,
        &mine,
        Tool::StartAgent,
        json!({ "harness": "resumes", "prompt": "work", "wait": true }),
    )
    .await;
    assert!(!failed, "{text}");
    let closing = view(&text);
    let session = ChildId::from(closing.id.as_str()).session;
    let child = node.agents.sessions.child_of(&who, &session).unwrap();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut child.live.clone(), |live| {
            live.status() == Status::Ended
        }),
    )
    .await
    .expect("the done child closes")
    .unwrap();
    let (_, text) = tool(&node, &mine, Tool::AgentStatus, json!({ "id": closing.id })).await;
    let closed = view(&text);
    assert!(
        closed.state == "ended" && closed.note.is_some_and(|note| note.contains("reopens it")),
        "{text}"
    );
    // One whose agent cannot resume stays open.
    let (_, text) = tool(&node, &mine, Tool::AgentStatus, json!({ "id": done.id })).await;
    assert_eq!(view(&text).state, "idle");

    let (failed, text) = tool(
        &node,
        &mine,
        Tool::SendToAgent,
        json!({ "id": closing.id, "text": "once more" }),
    )
    .await;
    assert!(!failed, "{text}");
    let reopened = node.agents.sessions.child_of(&who, &session).unwrap();
    assert!(!Arc::ptr_eq(&child, &reopened));
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut reopened.live.clone(), |live| live.info.turns == 1),
    )
    .await
    .expect("the reopened child finishes a turn")
    .unwrap();

    // The parent may not reopen a child the user closed.
    let session = ChildId::from(done.id.as_str()).session;
    crate::agents::send_session(
        &node.agents,
        "kid",
        &session,
        beep_proto::node::agent::Request::Close {},
    )
    .await
    .expect("the user closes it");
    let (failed, text) = tool(
        &node,
        &mine,
        Tool::SendToAgent,
        json!({ "id": done.id, "text": "again" }),
    )
    .await;
    assert!(failed && text.contains("The user closed"), "{text}");
    // Kept for after a restart, and no stop: its work was done.
    assert!(node.agents.reopen.saved(&session).unwrap().closed_by_user);
    let closed = node.agents.sessions.child_of(&who, &session).unwrap();
    assert!(!watched::read(&closed.live, |live| live.stopped_by_user));
    node.agents.shutdown().await;
}

#[tokio::test]
async fn a_paired_companion_starts_standalone_sessions_and_controls_them() {
    use beep_mesh::{JOIN_ALPN, PEER_ALPN};
    use iroh::{Endpoint, endpoint::presets, protocol::Router};

    let dir = tempfile::tempdir().expect("temp dir");
    let desktop_ep = Endpoint::builder(presets::Minimal)
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("desktop endpoint");
    let desktop_mesh = Mesh::create(&dir.path().join("desktop"), desktop_ep.clone(), "desktop")
        .await
        .expect("desktop mesh");
    let (peer_proto, join_proto) = desktop_mesh.protocols();
    let desktop_router = Router::builder(desktop_ep.clone())
        .accept(PEER_ALPN, peer_proto)
        .accept(JOIN_ALPN, join_proto)
        .spawn();

    let comp_ticket = desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion ticket");
    let comp_ep = Endpoint::builder(presets::Minimal)
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("companion endpoint");
    let comp_id = comp_ep.id();
    let comp_mesh = Mesh::join(
        &dir.path().join("companion"),
        comp_ep.clone(),
        &comp_ticket,
        "ext-companion",
    )
    .await
    .expect("companion joins");
    assert!(desktop_mesh.is_companion(comp_id));

    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("kid")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    node.mesh.set(desktop_mesh.clone());

    let cwd = dir.path().to_string_lossy().into_owned();
    let start_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::StartAgent,
        args: serde_json::to_string(&PeerStart {
            harness: "kid".into(),
            prompt: "hello".into(),
            cwd: Some(cwd.clone()),
            model: None,
            parent: ParentLink {
                machine: Some(comp_id),
                session: SessionId::from("companion"),
                key: SessionId::from("companion"),
                root_machine: Some(comp_id),
                root: SessionId::from("companion"),
                depth: 0,
                others: 0,
                agent: "companion".into(),
                mode: None,
                background: false,
                independent: false,
                reopens: false,
            },
            account: None,
            title: None,
            worktree: None,
            standalone: true,
            persona: None,
        })
        .unwrap(),
        approved: Default::default(),
    };

    // Start a regular user session so we can check companion isolation against it.
    let user_session = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("user task".into()),
                ..Begin::default()
            },
        )
        .await
        .expect("user session starts");
    let mut user_live = user_session.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut user_live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .expect("user session settles")
    .expect("user live open");
    let user_link = user_session.link_name();

    // A non-companion peer cannot use standalone bypass (and mismatched parent fails).
    let non_companion = endpoint();
    assert!(
        serve_peer(&node.agents, non_companion, &start_req)
            .await
            .is_err()
    );

    // Companion can inspect, message, and stop a visible user-started session.
    let user_status_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::AgentStatus,
        args: json!({ "id": user_link }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &user_status_req)
        .await
        .expect("companion inspects user session")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");

    let user_send_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::SendToAgent,
        args: json!({ "id": user_link, "text": "check status" }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &user_send_req)
        .await
        .expect("companion messages user session")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut user_live, |live| {
            live.info.turns == 2 && live.info.state.status == Status::Idle
        }),
    )
    .await
    .expect("user session finishes companion turn")
    .expect("user live open");

    let user_stop_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::StopAgent,
        args: json!({ "id": user_link }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &user_stop_req)
        .await
        .expect("companion stops user session")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");
    assert_eq!(user_session.info().state.status, Status::Ended);

    // Companion cannot bypass standalone with standalone: false or empty prompt.
    let non_standalone = Request {
        session: SessionId::from("companion"),
        tool: Tool::StartAgent,
        args: serde_json::to_string(&PeerStart {
            harness: "kid".into(),
            prompt: "hello".into(),
            cwd: Some(cwd.clone()),
            model: None,
            parent: ParentLink {
                machine: Some(comp_id),
                session: SessionId::from("companion"),
                key: SessionId::from("companion"),
                root_machine: Some(comp_id),
                root: SessionId::from("companion"),
                depth: 1,
                others: 0,
                agent: "companion".into(),
                mode: None,
                background: true,
                independent: false,
                reopens: false,
            },
            account: None,
            title: None,
            worktree: None,
            standalone: false,
            persona: None,
        })
        .unwrap(),
        approved: Default::default(),
    };
    let err = serve_peer(&node.agents, comp_id, &non_standalone)
        .await
        .expect_err("companion cannot start non-standalone child");
    assert!(err.contains("only start standalone"), "{err}");

    let empty_prompt = Request {
        session: SessionId::from("companion"),
        tool: Tool::StartAgent,
        args: serde_json::to_string(&PeerStart {
            harness: "kid".into(),
            prompt: "   ".into(),
            cwd: Some(cwd.clone()),
            model: None,
            parent: ParentLink {
                machine: Some(comp_id),
                session: SessionId::from("standalone"),
                key: SessionId::from("standalone"),
                root_machine: Some(comp_id),
                root: SessionId::from("standalone"),
                depth: 1,
                others: 0,
                agent: "companion".into(),
                mode: None,
                background: false,
                independent: false,
                reopens: false,
            },
            account: None,
            title: None,
            worktree: None,
            standalone: true,
            persona: None,
        })
        .unwrap(),
        approved: Default::default(),
    };
    assert!(
        serve_peer(&node.agents, comp_id, &empty_prompt)
            .await
            .is_err()
    );

    // The paired companion starts a top-level standalone session (no parent link, null title).
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &start_req)
        .await
        .expect("companion starts standalone")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");
    let started = view(&text);
    let session = node
        .agents
        .sessions
        .get(&started.key)
        .expect("session running");
    assert!(session.info().parent.is_none());

    let mut live = session.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.agent_session.is_some()
                && live.info.turns == 1
                && live.info.state.status == Status::Idle
        }),
    )
    .await
    .expect("turn 1 finishes")
    .expect("live open");
    let link_id = session.link_name();

    // Companion inspects status, sends a follow-up, and stops the session.
    let status_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::AgentStatus,
        args: json!({ "id": link_id }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &status_req)
        .await
        .expect("companion status")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");
    assert_eq!(view(&text).turns, 1);

    let send_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::SendToAgent,
        args: json!({ "id": link_id, "text": "follow up" }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &send_req)
        .await
        .expect("companion send")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.info.turns == 2 && live.info.state.status == Status::Idle
        }),
    )
    .await
    .expect("turn 2 finishes")
    .expect("live open");

    // Companion attaches a device via `AgentStatus` (`device_show`) and inspects it.
    let show_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::AgentStatus,
        args: json!({
            "id": link_id,
            "device": {
                "machine": comp_id,
                "device": "emulator-5554"
            }
        })
        .to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &show_req)
        .await
        .expect("companion attaches device")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");
    assert_eq!(
        session.info().device.as_ref().map(|d| d.device.0.as_str()),
        Some("emulator-5554")
    );

    // Companion runs `Tool::Review` on the session and reads its standing by review id.
    let review_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::Review,
        args: json!({ "session": link_id, "focus": "edge cases" }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text: rev_text, .. } =
        crate::tools::review::answer_peer(&node.agents, comp_id, None, &review_req).await
    else {
        panic!("expected Reply::Done");
    };
    let rev_json: Value = serde_json::from_str(&rev_text).expect("review json");
    let rev_id = rev_json["id"].as_str().expect("review id").to_owned();
    let rev_status_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::AgentStatus,
        args: json!({ "id": rev_id }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done {
        text: rev_standing, ..
    } = serve_peer(&node.agents, comp_id, &rev_status_req)
        .await
        .expect("companion reads review standing")
    else {
        panic!("expected Reply::Done");
    };
    let standing_json: Value = serde_json::from_str(&rev_standing).expect("standing json");
    assert_eq!(standing_json["id"], rev_id);

    // Companion starts a standalone session with empty `harness` and node picks `auto_harness`.
    let auto_start_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::StartAgent,
        args: serde_json::to_string(&PeerStart {
            harness: String::new(),
            prompt: "auto harness check".into(),
            cwd: Some(cwd.clone()),
            model: None,
            parent: ParentLink {
                machine: Some(comp_id),
                session: SessionId::from("companion"),
                key: SessionId::from("companion"),
                root_machine: Some(comp_id),
                root: SessionId::from("companion"),
                depth: 0,
                others: 0,
                agent: "companion".into(),
                mode: None,
                background: false,
                independent: false,
                reopens: false,
            },
            account: None,
            title: None,
            worktree: None,
            standalone: true,
            persona: None,
        })
        .unwrap(),
        approved: Default::default(),
    };
    let Reply::Done {
        text: auto_text,
        failed: auto_failed,
    } = serve_peer(&node.agents, comp_id, &auto_start_req)
        .await
        .expect("companion auto harness start")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!auto_failed, "{auto_text}");
    assert_eq!(view(&auto_text).harness, "kid");

    // Non-companion peers cannot call `Tool::AnswerAgent`.
    let non_comp_answer = Request {
        session: SessionId::from("companion"),
        tool: Tool::AnswerAgent,
        args: json!({ "id": link_id, "reply": "1" }).to_string(),
        approved: Default::default(),
    };
    assert!(
        serve_peer(&node.agents, non_companion, &non_comp_answer)
            .await
            .is_err()
    );

    // Companion answers an `ask_user` question (`AskingKind::Question`), while a node approval
    // prompt (`AskingKind::Approval`) stays user-only.
    let ask_session_id = session.id.clone();
    let ask_agents = node.agents.clone();
    let ask_handle = tokio::spawn(async move {
        ask_agents
            .sessions
            .ask(
                &ask_session_id,
                crate::agents::Asking {
                    text: "Which release scope?".into(),
                    detail: None,
                    options: vec![
                        beep_proto::node::agent::AnswerOption {
                            id: "1".into(),
                            name: "Local".into(),
                            kind: beep_proto::node::agent::OptionKind::Other,
                        },
                        beep_proto::node::agent::AnswerOption {
                            id: "2".into(),
                            name: "Publish".into(),
                            kind: beep_proto::node::agent::OptionKind::Other,
                        },
                    ],
                    kind: crate::agents::AskingKind::Question,
                },
            )
            .await
    });
    tokio::time::timeout(
        Duration::from_secs(5),
        watched::wait_for(&mut live, |live| live.info.state.status == Status::Asking),
    )
    .await
    .expect("ask_user opens")
    .expect("live open");

    let asking_status = serve_peer(&node.agents, comp_id, &status_req)
        .await
        .expect("status while asking");
    let Reply::Done {
        text: asking_json, ..
    } = asking_status
    else {
        panic!("expected Reply::Done");
    };
    let asking_view = view(&asking_json);
    let open_q = asking_view.open_question.expect("open_question present");
    assert_eq!(open_q.options.len(), 2);

    let answer_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::AnswerAgent,
        args: json!({ "id": link_id, "question": open_q.id, "reply": "2" }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done {
        text: ans_text,
        failed: ans_failed,
    } = serve_peer(&node.agents, comp_id, &answer_req)
        .await
        .expect("companion answers ask_user")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!ans_failed, "{ans_text}");
    let picked = ask_handle
        .await
        .expect("ask_user join")
        .expect("ask_user answered");
    assert!(
        matches!(&picked, crate::agents::Answered::Picked(opt) if opt.name == "Publish"),
        "{picked:?}"
    );

    let approval_session_id = session.id.clone();
    let approval_agents = node.agents.clone();
    let approval_handle = tokio::spawn(async move {
        approval_agents
            .sessions
            .ask(
                &approval_session_id,
                crate::agents::Asking {
                    text: "Join the team for org/repo?".into(),
                    detail: None,
                    options: vec![
                        beep_proto::node::agent::AnswerOption {
                            id: "join".into(),
                            name: "Join".into(),
                            kind: beep_proto::node::agent::OptionKind::AllowOnce,
                        },
                        beep_proto::node::agent::AnswerOption {
                            id: "cancel".into(),
                            name: "Cancel".into(),
                            kind: beep_proto::node::agent::OptionKind::RejectOnce,
                        },
                    ],
                    kind: crate::agents::AskingKind::Approval,
                },
            )
            .await
    });
    tokio::time::timeout(
        Duration::from_secs(5),
        watched::wait_for(&mut live, |live| live.info.state.status == Status::Asking),
    )
    .await
    .expect("approval prompt opens")
    .expect("live open");

    let approval_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::AnswerAgent,
        args: json!({ "id": link_id, "reply": "1" }).to_string(),
        approved: Default::default(),
    };
    let err = serve_peer(&node.agents, comp_id, &approval_req)
        .await
        .expect_err("companion cannot approve node approval prompt");
    assert!(err.contains("permission prompts"), "{err}");
    approval_handle.abort();

    let stop_req = Request {
        session: SessionId::from("companion"),
        tool: Tool::StopAgent,
        args: json!({ "id": link_id }).to_string(),
        approved: Default::default(),
    };
    let Reply::Done { text, failed } = serve_peer(&node.agents, comp_id, &stop_req)
        .await
        .expect("companion stop")
    else {
        panic!("expected Reply::Done");
    };
    assert!(!failed, "{text}");
    assert_eq!(session.info().state.status, Status::Ended);

    node.agents.shutdown().await;
    drop(desktop_router);
    let _ = comp_mesh.close().await;
    let _ = desktop_mesh.close().await;
    comp_ep.close().await;
    desktop_ep.close().await;
}
