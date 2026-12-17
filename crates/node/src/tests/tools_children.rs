use super::*;
use crate::agents::family::peer;
use beep_proto::node::agent::{Question, SessionInfo, State, Status, WorkPlace};
use std::time::Duration;
#[cfg(unix)]
use {
    crate::agents::{AgentKind, Begin, Parts, child_reach::show_children},
    beep_proto::{
        AgentSlug,
        node::agent::{Entry, EntryKind},
        watched,
    },
    serde_json::{Value, json},
    std::collections::BTreeMap,
};

fn endpoint() -> EndpointId {
    iroh::SecretKey::generate().public()
}

#[tokio::test]
async fn a_stop_is_sent_again_until_the_machine_answers_and_then_gives_up() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let sent = AtomicU32::new(0);
    // The machine is back on the third try.
    let up = peer::retrying(4, Duration::from_millis(1), || async {
        if sent.fetch_add(1, Ordering::Relaxed) < 2 {
            Err("did not answer".to_owned())
        } else {
            Ok(())
        }
    })
    .await;
    assert_eq!((up, sent.load(Ordering::Relaxed)), (Ok(()), 3));
    // One that never is, is tried a bounded number of times.
    sent.store(0, Ordering::Relaxed);
    let down = peer::retrying(4, Duration::from_millis(1), || async {
        sent.fetch_add(1, Ordering::Relaxed);
        Err::<(), _>("did not answer".to_owned())
    })
    .await;
    assert_eq!((down.is_err(), sent.load(Ordering::Relaxed)), (true, 4));
}

#[test]
fn a_child_is_started_in_the_same_project_on_the_other_machine() {
    let (me, there) = (endpoint(), endpoint());
    let spec = SyncSpec {
        ignored: Default::default(),
        folders: [
            (me, "/srv/game".to_owned()),
            (there, "/Users/box/game".to_owned()),
        ]
        .into(),
        paused: false,
        rules: String::new(),
    };
    assert_eq!(
        folder_on(
            std::slice::from_ref(&spec),
            me,
            Path::new("/srv/game/crates/core"),
            there
        )
        .as_deref(),
        Some("/Users/box/game/crates/core")
    );
    assert_eq!(folder_on(&[spec], me, Path::new("/srv/other"), there), None);
}

#[test]
fn what_an_agent_reads_of_a_child_says_when_it_waits_on_the_user() {
    let info = |status, turns, question: Option<&str>| SessionInfo {
        id: "c1".into(),
        agent: "codex".into(),
        turns,
        last_message: "Done.".into(),
        question: question.map(|text| Question {
            id: 1,
            text: text.into(),
            detail: None,
            options: Vec::new(),
        }),
        state: State {
            status,
            files_touched: vec!["a.rs".into(), "b.rs".into()],
            ..State::default()
        },
        ..SessionInfo::default()
    };
    let view = |info: &SessionInfo| ChildView::of(info, &SessionId::from("c1")).named("build-box");
    let working = view(&info(Status::Working, 0, None));
    assert_eq!(working.state, "working");
    assert_eq!(working.id, "c1@build-box");
    assert!(!working.settled());
    // Starting is working; a resumed session that waits for a prompt is idle
    // though its turn count started over.
    assert_eq!(view(&info(Status::Starting, 0, None)).state, "working");
    assert_eq!(view(&info(Status::Idle, 0, None)).state, "idle");
    let done = view(&info(Status::Idle, 1, None));
    assert_eq!((done.state.as_str(), done.files_changed), ("idle", 2));
    assert_eq!(done.last_message, "Done.");
    let asking = view(&info(Status::Asking, 1, Some("Run cargo test")));
    assert_eq!(asking.state, "waiting_on_user");
    assert_eq!(asking.question.as_deref(), Some("Run cargo test"));
    assert_eq!(view(&info(Status::Ended, 1, None)).state, "ended");
    // Naming a machine twice does not double it.
    assert_eq!(done.named("build-box").id, "c1@build-box");
}

#[test]
fn another_machine_reads_the_branch_a_session_works_on_from_its_listing() {
    let info = SessionInfo {
        id: "c1".into(),
        place: Some(WorkPlace {
            branch: Some("issue-52-fix".into()),
            ..WorkPlace::default()
        }),
        ..SessionInfo::default()
    };
    let listed = serde_json::to_string(&[ChildView::of(&info, &SessionId::from("c1"))]).unwrap();
    let read: Vec<ChildView> = serde_json::from_str(&listed).unwrap();
    assert_eq!(read[0].branch.as_deref(), Some("issue-52-fix"));

    // An older machine lists no branch.
    let older: Vec<ChildView> = serde_json::from_str(r#"[{"id":"c1","harness":"codex","machine":"","state":"idle","title":null,"last_message":"","files_changed":0,"question":null,"turns":0,"tokens":0,"cost_usd":null,"error":null}]"#).unwrap();
    assert_eq!(older[0].branch, None);
}

/// An ACP adapter in shell: it answers each prompt at once, except one that
/// starts with `hang`, which ends when the turn is cancelled.
#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
fn view(text: &str) -> ChildView {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[cfg(unix)]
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
    node.agents.shutdown().await;
    endpoint.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_thread_runs_on_its_chats_harness_unless_it_names_one() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top"), kind("kid")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = dir.path().to_string_lossy().into_owned();
    let chat = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".to_owned()),
                ..Begin::default()
            },
        )
        .await
        .expect("the chat starts");
    let mut live = chat.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .expect("the chat settles")
    .expect("the chat is kept");
    let chat = chat.link_name();

    // `start_thread` calls `start_agent` with what it takes: no harness.
    let (failed, text) = tool(
        &node,
        &chat,
        Tool::StartAgent,
        json!({ "title": "Pricing", "prompt": "work" }),
    )
    .await;
    assert!(!failed, "{text}");
    let thread = view(&text);
    assert_eq!(
        (thread.harness.as_ref(), thread.title.as_deref()),
        ("top", Some("Pricing"))
    );
    let (failed, text) = tool(
        &node,
        &chat,
        Tool::StartAgent,
        json!({ "title": "Legal", "prompt": "work", "harness": "kid" }),
    )
    .await;
    assert!(!failed, "{text}");
    assert_eq!(view(&text).harness, "kid");
    node.agents.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_thread_runs_as_a_persona_on_its_harness_when_this_machine_has_it() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let write = |rel: &str, text: &str| {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder made");
        std::fs::write(path, text).expect("file written");
    };
    write(
        ".codex/agents/researcher.toml",
        "name = \"researcher\"\ndeveloper_instructions = \"Cite sources.\"",
    );
    write(
        ".claude/agents/writer.md",
        "---\nname: writer\n---\nWrite plainly.",
    );
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top"), kind("codex")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = dir.path().to_string_lossy().into_owned();
    let chat = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".to_owned()),
                ..Begin::default()
            },
        )
        .await
        .expect("the chat starts");
    let mut live = chat.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .expect("the chat settles")
    .expect("the chat is kept");
    let chat = chat.link_name();
    let start = |persona: &str, harness: Option<&str>| {
        let mut args = json!({ "title": persona, "prompt": "work", "persona": persona });
        if let Some(harness) = harness {
            args["harness"] = json!(harness);
        }
        tool(&node, &chat, Tool::StartAgent, args)
    };

    // Its own harness, which this machine has.
    let (failed, text) = start("researcher", None).await;
    assert!(!failed, "{text}");
    let researcher = view(&text);
    assert_eq!(researcher.harness, "codex");
    let session = node
        .agents
        .sessions
        .get(&researcher.key)
        .expect("the thread runs here");
    assert_eq!(
        session
            .info()
            .persona
            .map(|persona| persona.name)
            .as_deref(),
        Some("researcher")
    );
    // A blank harness names none.
    let (failed, text) = start("researcher", Some("  ")).await;
    assert!(!failed, "{text}");
    assert_eq!(view(&text).harness, "codex");
    // Claude's, which it has not: the chat's.
    let (failed, text) = start("writer", None).await;
    assert!(!failed, "{text}");
    assert_eq!(view(&text).harness, "top");
    // The one named.
    let (failed, text) = start("Researcher", Some("top")).await;
    assert!(!failed, "{text}");
    assert_eq!(view(&text).harness, "top");

    let (failed, text) = start("nobody", None).await;
    assert!(failed);
    assert!(
        text.starts_with("There is no custom agent called nobody. There are: writer, researcher"),
        "{text}"
    );
    node.agents.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_starts_follows_messages_and_stops_its_own_child() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top"), kind("kid")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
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
    node.agents.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_in_a_restricted_mode_starts_a_child_of_another_harness() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    // The harness named `claude` has a full access mode of its own.
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("claude"), kind("kid")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = dir.path().to_string_lossy().into_owned();
    let parent = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".into()),
                mode: Some("plan".into()),
                ..Begin::default()
            },
        )
        .await
        .expect("a session starts");
    let mut live = parent.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .expect("the session settles")
    .expect("the session is kept");
    let id = parent.link_name();
    let (failed, text) = tool(
        &node,
        &id,
        Tool::StartAgent,
        json!({ "harness": "kid", "prompt": "go", "wait": true }),
    )
    .await;
    assert!(!failed, "{text}");
    let (failed, text) = tool(
        &node,
        &id,
        Tool::StartAgent,
        json!({ "harness": "claude", "prompt": "go", "wait": true }),
    )
    .await;
    assert!(!failed, "{text}");
    node.agents.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn another_machine_lists_the_sessions_ended_since_only_when_asked() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let agents = Agents::new(Parts {
        kinds: vec![kind("top")],
        ..Parts::default()
    });
    let cwd = dir.path().to_string_lossy().into_owned();
    let start = async || {
        let begin = Begin {
            prompt: Some("hello".to_owned()),
            ..Begin::default()
        };
        agents
            .starter
            .start(&agents.catalog.kinds()[0], Some(&cwd), begin)
            .await
            .expect("a session starts")
    };
    let (ended, running) = (start().await, start().await);

    for session in [&ended, &running] {
        let mut live = session.live.clone();
        tokio::time::timeout(
            Duration::from_secs(20),
            watched::wait_for(&mut live, |live| live.info.turns == 1),
        )
        .await
        .expect("the session settles")
        .expect("the session is kept");
    }
    ended.close().await;
    let ended_at = ended.info().last_activity;
    let names = |args: &str| {
        let Reply::Done { text, .. } = peer::listed(&agents.sessions, &agents.links, args) else {
            panic!("not done");
        };
        let views: Vec<ChildView> = serde_json::from_str(&text).expect("a list");
        let mut states: Vec<String> = views.into_iter().map(|view| view.state).collect();
        // Started in the same second, they list in either order.
        states.sort();
        states
    };

    assert_eq!(names("{}"), ["idle"]);
    assert_eq!(
        names(&format!(r#"{{"ended_since":{ended_at}}}"#)),
        ["ended", "idle"]
    );
    assert_eq!(
        names(&format!(r#"{{"ended_since":{}}}"#, ended_at + 1)),
        ["idle"]
    );
    agents.shutdown().await;
}

fn state(state: &str) -> ChildView {
    ChildView {
        id: "k0@box".into(),
        state: state.into(),
        ..ChildView::default()
    }
}

#[tokio::test(start_paused = true)]
async fn a_wait_on_a_remote_child_that_notes_every_settle_waits_for_its_wake_and_gives_up_at_the_cap()
 {
    let waiting =
        crate::agents::family::links::Waits::default().hold(&SessionId::from("p0"), "k0@box");
    let read = |_: String| std::future::ready(Ok(state("working")));
    let done = wait_for_settled(&waiting, None, state("working"), read).await;

    assert!(
        done.note
            .is_some_and(|note| note.starts_with("Still working"))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn an_idle_child_lists_as_working_while_its_grandchild_runs() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = dir.path().to_string_lossy().into_owned();
    let parent = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".to_owned()),
                ..Begin::default()
            },
        )
        .await
        .expect("parent starts");
    let mut parent_live = parent.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut parent_live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .expect("parent settles")
    .expect("parent kept");
    let parent_id = parent.link_name();

    let (failed, child_json) = tool(
        &node,
        &parent_id,
        Tool::StartAgent,
        json!({"harness": "top", "cwd": cwd, "prompt": "hello", "wait": true}),
    )
    .await;
    assert!(!failed, "{child_json}");
    let child_id = SessionId::from(view(&child_json).id);
    assert_eq!(view(&child_json).state, "idle");

    let (failed, grand_json) = tool(
        &node,
        &child_id,
        Tool::StartAgent,
        json!({"harness": "top", "cwd": cwd, "prompt": "hang", "wait": false}),
    )
    .await;
    assert!(!failed, "{grand_json}");
    let grand_id = view(&grand_json).id;

    let (failed, status_json) = tool(
        &node,
        &parent_id,
        Tool::AgentStatus,
        json!({"id": child_id.as_ref()}),
    )
    .await;
    assert!(!failed, "{status_json}");
    assert_eq!(view(&status_json).state, "working");

    let (failed, stopped) = tool(&node, &child_id, Tool::StopAgent, json!({"id": grand_id})).await;
    assert!(!failed, "{stopped}");

    let (failed, settled_json) = tool(
        &node,
        &parent_id,
        Tool::AgentStatus,
        json!({"id": child_id.as_ref()}),
    )
    .await;
    assert!(!failed, "{settled_json}");
    assert_eq!(view(&settled_json).state, "idle");

    node.agents.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn start_agent_defaults_to_the_parents_harness_and_model() {
    const MODEL_ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
while read -r line; do
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s-'$$'","models":{"availableModels":[{"modelId":"fast"},{"modelId":"deep"}],"currentModelId":"fast"}}' ;;
    *'"session/set_model"'*) reply '{}' ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;
    let model_kind = |name: &str| AgentKind {
        args: vec!["-c".into(), MODEL_ADAPTER.into(), "fake-adapter".into()],
        ..kind(name)
    };
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![model_kind("top"), model_kind("kid")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = dir.path().to_string_lossy().into_owned();
    let parent = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".to_owned()),
                model: Some(ModelId::new("deep")),
                ..Begin::default()
            },
        )
        .await
        .expect("parent starts");
    let mut live = parent.live.clone();
    tokio::time::timeout(
        Duration::from_secs(20),
        watched::wait_for(&mut live, |live| {
            live.agent_session.is_some() && live.info.turns == 1
        }),
    )
    .await
    .expect("parent settles")
    .expect("parent kept");
    assert_eq!(parent.info().model, Some(ModelId::new("deep")));
    let parent_id = parent.link_name();

    // Omitting both harness and model inherits the parent's harness and live model.
    let (failed, text) = tool(
        &node,
        &parent_id,
        Tool::StartAgent,
        json!({ "prompt": "work", "wait": true }),
    )
    .await;
    assert!(!failed, "{text}");
    let inherited = view(&text);
    assert_eq!(inherited.harness, "top");
    let session = node
        .agents
        .sessions
        .get(&inherited.key)
        .expect("child runs");
    assert_eq!(session.info().model, Some(ModelId::new("deep")));

    // Explicit model overrides the parent's model on the same harness.
    let (failed, text) = tool(
        &node,
        &parent_id,
        Tool::StartAgent,
        json!({ "prompt": "work", "model": "fast", "wait": true }),
    )
    .await;
    assert!(!failed, "{text}");
    let overridden = view(&text);
    assert_eq!(overridden.harness, "top");
    let session = node
        .agents
        .sessions
        .get(&overridden.key)
        .expect("child runs");
    assert_eq!(session.info().model, Some(ModelId::new("fast")));

    // Switching to another harness does not carry over the parent's model.
    let (failed, text) = tool(
        &node,
        &parent_id,
        Tool::StartAgent,
        json!({ "harness": "kid", "prompt": "work", "wait": true }),
    )
    .await;
    assert!(!failed, "{text}");
    let other = view(&text);
    assert_eq!(other.harness, "kid");
    let session = node.agents.sessions.get(&other.key).expect("child runs");
    assert_eq!(session.info().model, Some(ModelId::new("fast")));

    node.agents.shutdown().await;
}

#[test]
fn a_worktree_names_a_new_worktree_plan_on_that_branch() {
    assert_eq!(worktree_plan(None), Ok(None));
    assert_eq!(worktree_plan(Some("  ")), Ok(None));
    assert_eq!(
        worktree_plan(Some(" feature/api ")),
        Ok(Some(CheckoutPlan::NamedWorktree {
            base: None,
            branch: "feature/api".to_owned(),
        }))
    );
    assert!(worktree_plan(Some("bad branch")).is_err());
    assert!(worktree_plan(Some("HEAD")).is_err());
    assert!(worktree_plan(Some("-x")).is_err());
}

#[test]
fn an_order_from_a_node_before_worktrees_has_none() {
    let old = r#"{"harness":"codex","prompt":"p","cwd":null,"model":null,
        "parent":{"machine":null,"session":"p0","depth":1,"root_machine":null,"root":"p0","background":false}}"#;
    let order = serde_json::from_str::<PeerStart>(old);

    assert!(order.is_ok_and(|order| order.worktree.is_none()), "{old}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_worktree_child_starts_its_own_children_from_its_branch() {
    use crate::agents::checkout::tests::{repo, run};

    let (dir, work) = repo("grandchild");
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = work.to_string_lossy().into_owned();
    let parent = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".to_owned()),
                ..Begin::default()
            },
        )
        .await
        .expect("parent starts");

    let (failed, text) = tool(
        &node,
        &parent.link_name(),
        Tool::StartAgent,
        json!({ "prompt": "piece", "worktree": "piece" }),
    )
    .await;
    assert!(!failed, "{text}");
    let child = view(&text);
    assert_eq!(child.branch.as_deref(), Some("piece"));
    let tree = child.worktree.expect("its worktree");
    assert!(tree.ends_with(".worktrees/piece"), "{tree}");

    // The same name again gets the next one, which the view reports.
    let (_, text) = tool(
        &node,
        &parent.link_name(),
        Tool::StartAgent,
        json!({ "prompt": "again", "worktree": "piece" }),
    )
    .await;
    assert_eq!(view(&text).branch.as_deref(), Some("piece-2"));

    // Work in the child's worktree, then it starts a child of its own, with
    // and without a worktree.
    run(Path::new(&tree), &["commit", "--allow-empty", "-m", "work"]);
    let tip = run(Path::new(&tree), &["rev-parse", "HEAD"]);
    let first = node.agents.sessions.get(&child.key).expect("child runs");
    let (failed, text) = tool(
        &node,
        &first.link_name(),
        Tool::StartAgent,
        json!({ "prompt": "deeper", "worktree": "deeper" }),
    )
    .await;
    assert!(!failed, "{text}");
    assert_eq!(run(&work, &["rev-parse", "deeper"]), tip);

    let (failed, text) = tool(
        &node,
        &first.link_name(),
        Tool::StartAgent,
        json!({ "prompt": "beside" }),
    )
    .await;
    assert!(!failed, "{text}");
    let beside = node.agents.sessions.get(&view(&text).key).expect("runs");
    assert_eq!(beside.info().cwd, work.to_string_lossy());

    // The recorded branch outlives the worktree.
    let branch = || ChildView::of(&first.info(), &first.link_name()).branch;
    assert_eq!(branch().as_deref(), Some("piece"));
    run(&work, &["worktree", "remove", "--force", &tree]);
    assert_eq!(branch().as_deref(), Some("piece"));

    node.agents.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_worktree_without_a_checkout_is_refused_before_a_folder_is_made() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut node = Node::test(dir.path()).await;
    node.agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind("top")],
        mesh: node.mesh.clone(),
        ..Parts::default()
    }));
    let cwd = dir.path().to_string_lossy().into_owned();
    let parent = node
        .agents
        .starter
        .start(
            &node.agents.catalog.kinds()[0],
            Some(&cwd),
            Begin {
                prompt: Some("hello".to_owned()),
                ..Begin::default()
            },
        )
        .await
        .expect("parent starts");
    let before = std::fs::read_dir(dir.path()).unwrap().count();

    let (failed, text) = tool(
        &node,
        &parent.link_name(),
        Tool::StartAgent,
        json!({ "prompt": "piece", "worktree": "piece" }),
    )
    .await;

    assert!(failed && text.contains("git checkout"), "{text}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), before);
    node.agents.shutdown().await;
}

#[test]
fn the_refusal_of_a_node_from_before_the_tool_is_the_one_a_start_reads() {
    assert_eq!(UNKNOWN_TOOL, format!("does not serve {}", Tool::Unknown));
}

#[cfg(unix)]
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
