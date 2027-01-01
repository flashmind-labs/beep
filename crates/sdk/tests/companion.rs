//! End-to-end integration tests for `beep-sdk` and `beep-companion` MCP over a real in-process
//! iroh mesh (Desktop controller + `beep-node` + `beep_sdk::Companion`).

use beep_mesh::{DeviceKind, Invitation, JOIN_ALPN, Key, Mesh, PEER_ALPN, PeerClient};
use beep_node::{
    agents::{AgentKind, Parts},
    link::{Offers, mount, peers::Peers},
    machine::provision::Provision,
};
use beep_proto::node::{
    agent::{SessionsReply, SessionsRequest, WORK_PROTOCOL},
    mesh_state::{Place, ProjectRecord, StateValue},
};
use beep_sdk::{
    AgentView, Companion, CompanionEvent, DEFAULT_MODEL, DeviceAction, RemoteRun, StartAgent, mcp,
};
use iroh::{Endpoint, SecretKey, endpoint::presets, protocol::Router};
use iroh_tickets::Ticket;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command, time::Duration};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(30);

struct Harness {
    desktop_mesh: Mesh,
    _desktop_router: Router,
    _desktop_dir: TempDir,
    node_id: iroh::EndpointId,
    _node_peers: Peers,
    _node_router: Router,
    _node_dir: TempDir,
}

async fn bind_minimal() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("minimal iroh endpoint binds")
}

async fn start_mesh_and_node() -> Harness {
    let desktop_dir = TempDir::new().expect("desktop temp dir");
    let desktop_ep = bind_minimal().await;
    let desktop_mesh = Mesh::create(desktop_dir.path(), desktop_ep.clone(), "desktop")
        .await
        .expect("desktop mesh creates");
    let (peer, join) = desktop_mesh.protocols();
    let desktop_router = Router::builder(desktop_ep)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn();

    let node_ticket = desktop_mesh
        .invite(DeviceKind::Node, Duration::from_secs(300))
        .await
        .expect("node invite");
    let node_dir = TempDir::new().expect("node temp dir");
    let node_ep = bind_minimal().await;
    let node_id = node_ep.id();
    let node_invite: Invitation = node_ticket
        .encode_string()
        .parse()
        .expect("parse node invite");
    let node_mesh = Mesh::join(node_dir.path(), node_ep.clone(), node_invite, "build-box")
        .await
        .expect("node joins mesh");
    let node_peers =
        Peers::new(scripted_agent(node_dir.path()).bound(&node_ep, node_dir.path(), "build-box"))
            .await;
    node_peers.install(node_mesh);
    let node_router = mount(&node_peers, Router::builder(node_ep)).spawn();

    wait_until(&desktop_mesh, |mesh| {
        mesh.code_hosts()
            .iter()
            .any(|host| host.device.id == node_id && host.online)
    })
    .await;

    Harness {
        desktop_mesh,
        _desktop_router: desktop_router,
        _desktop_dir: desktop_dir,
        node_id,
        _node_peers: node_peers,
        _node_router: node_router,
        _node_dir: node_dir,
    }
}

/// A node with a scripted agent, which needs no model, under a name Beep
/// does not know and one it does.
fn scripted_agent(dir: &Path) -> Offers {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../node/testdata/fake_acp.py");
    let parts = Parts {
        kinds: ["fake", "flsh"]
            .map(|name| AgentKind {
                name: name.to_owned(),
                program: "python3".to_owned(),
                args: vec![script.to_owned()],
                ..AgentKind::default()
            })
            .into(),
        ..Parts::default()
    };

    Offers::local(parts, Provision::new(dir))
}

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .current_dir(folder)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(done.status.success(), "{args:?}: {done:?}");
}

async fn wait_until(mesh: &Mesh, predicate: impl Fn(&Mesh) -> bool) {
    let mut updates = mesh.updates();
    let mut changes = mesh.changes();
    timeout(LIMIT, async {
        while !predicate(mesh) {
            tokio::select! {
                _ = updates.changed() => {}
                _ = changes.recv() => {}
            }
        }
    })
    .await
    .expect("condition settled within timeout");
}

#[tokio::test]
async fn companion_pairs_reads_mesh_runs_commands_and_cannot_mutate_mesh() {
    let harness = start_mesh_and_node().await;

    // Register a project and a checkout place on build-box.
    let project = ProjectRecord {
        url: "https://example.test/org/demo".to_owned(),
        display_name: Some("Demo".to_owned()),
        harnesses: None,
        ..ProjectRecord::default()
    };
    let place = Place {
        folder: "/srv/org/demo".to_owned(),
        imported_ms: 1,
        fork: None,
    };
    harness
        .desktop_mesh
        .set(
            Key::Project("org/demo".to_owned()),
            Some(project.to_bytes().expect("encode project")),
        )
        .await
        .expect("save project");
    harness
        .desktop_mesh
        .set(
            Key::Project(format!("org/demo/{}", harness.node_id)),
            Some(place.to_bytes().expect("encode place")),
        )
        .await
        .expect("save place");

    let ticket = harness
        .desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion ticket");
    let encoded = ticket.encode_string();

    let comp_dir = TempDir::new().expect("companion dir");
    let companion = Companion::join(comp_dir.path(), &encoded, "ext-assistant")
        .await
        .expect("companion joins");
    let comp_id = companion.me();
    assert!(harness.desktop_mesh.is_companion(comp_id));
    assert!(companion.wait_online(LIMIT).await);

    wait_until(companion.mesh(), |mesh| {
        mesh.code_hosts()
            .iter()
            .any(|host| host.device.id == harness.node_id && host.online)
            && mesh.get(&Key::Project("org/demo".to_owned())).is_some()
    })
    .await;

    // Machines and projects replicate cleanly.
    let machines = companion.machines();
    assert!(
        machines
            .iter()
            .any(|m| m.id == comp_id && m.kind == "companion" && !m.can_host)
    );
    assert!(
        machines
            .iter()
            .any(|m| m.id == harness.node_id && m.name == "build-box" && m.online && m.can_host)
    );

    let projects = companion.projects();
    let demo = projects
        .iter()
        .find(|p| p.name == "org/demo")
        .expect("org/demo replicated");
    assert_eq!(demo.display_name.as_deref(), Some("Demo"));
    assert_eq!(demo.checkouts.len(), 1);
    assert_eq!(demo.checkouts[0].folder, "/srv/org/demo");

    // Companion has no mesh-admin rights.
    assert!(companion.mesh().remove(harness.node_id).await.is_err());
    assert!(
        companion
            .mesh()
            .set(Key::Group("unauthorized".into()), Some(b"x".to_vec()))
            .await
            .is_err()
    );

    // Live machine status and remote command execution work directly over iroh.
    let detail = companion
        .machine_status("build-box")
        .await
        .expect("machine status");
    assert_eq!(detail.id, harness.node_id);
    assert_eq!(detail.harnesses, ["flsh"]);

    let output = companion
        .remote_run(RemoteRun {
            machine: "build-box".to_owned(),
            command: "echo hello-from-companion".to_owned(),
            cwd: None,
            background: false,
            timeout_secs: Some(30),
        })
        .await
        .expect("remote_run");
    assert!(
        output.contains("hello-from-companion"),
        "unexpected remote_run output: {output}"
    );

    // A command that outlasts a transport's longest wait ends with how to go on.
    let short = mcp::Tools::new(companion.clone()).with_longest_wait(Duration::from_millis(1900));
    let cut = short
        .call(
            "remote_run",
            json!({ "machine": "build-box", "command": "sleep 3", "timeout_secs": 30 }),
        )
        .await;
    let next = cut["content"][1]["text"].as_str().unwrap_or_default();
    assert!(next.contains("background: true"), "{cut}");
    drop(short);

    // Reading sessions over peer-subscriptions/1 works cleanly.
    let sessions = companion
        .list_sessions(Some("build-box"), None)
        .await
        .expect("list_sessions");
    assert!(sessions.is_empty());

    // Unknown project in list_sessions returns InvalidArgument instead of empty vec.
    let bad_project = companion
        .list_sessions(None, Some("does-not-exist"))
        .await
        .expect_err("unknown project rejected");
    assert!(
        bad_project.to_string().contains("unknown project"),
        "{bad_project}"
    );

    // Mismatched @other-host suffix is rejected cleanly.
    let bad_suffix = companion
        .agent_status("build-box", "s1@other-host")
        .await
        .expect_err("mismatched suffix rejected");
    assert!(
        bad_suffix.to_string().contains("other-host"),
        "{bad_suffix}"
    );

    // Zero timeout on remote_run is rejected cleanly.
    let zero_timeout = companion
        .remote_run(RemoteRun {
            machine: "build-box".to_owned(),
            command: "echo hi".to_owned(),
            cwd: None,
            background: false,
            timeout_secs: Some(0),
        })
        .await
        .expect_err("zero timeout rejected");
    assert!(
        zero_timeout.to_string().contains("at least 1"),
        "{zero_timeout}"
    );

    // wait_for_session fails fast on an unknown session id instead of timing out.
    let missing = companion
        .wait_for_session("build-box", "nonexistent-session", Duration::from_secs(30))
        .await
        .expect_err("unknown session fails fast");
    assert!(missing.to_string().contains("no session"), "{missing}");

    // AgentView accepts a null title from ChildView.
    let untitled: AgentView = serde_json::from_value(json!({
        "id": "s1@build-box",
        "key": "k1",
        "harness": "codex",
        "machine": "build-box",
        "state": "idle",
        "title": null,
        "last_message": "Done.",
        "files_changed": 0,
        "question": null,
        "turns": 1,
        "error": null
    }))
    .expect("AgentView deserializes null title");
    assert_eq!(untitled.title, None);

    // Push event stream emits initial sessions snapshot and project updates.
    let mut events = companion.subscribe();
    let mut saw_snapshot = false;
    timeout(LIMIT, async {
        while !saw_snapshot {
            if let Some(CompanionEvent::SessionsSnapshot { machine_id, .. }) = events.next().await
                && machine_id == harness.node_id
            {
                saw_snapshot = true;
            }
        }
    })
    .await
    .expect("received pushed SessionsSnapshot");
    drop(events);

    // Out-of-range device coordinates are rejected before hitting the node.
    let bad_tap = companion
        .device(
            "build-box",
            DeviceAction::Tap {
                id: beep_sdk::DeviceId("emu-1".to_owned()),
                x: 540.0,
                y: 0.5,
            },
        )
        .await
        .expect_err("pixel coordinates rejected");
    assert!(bad_tap.to_string().contains("0.0 and 1.0"), "{bad_tap}");

    // Concurrent open on the same state directory is refused cleanly by companion.lock.
    let dup = Companion::open(comp_dir.path())
        .await
        .err()
        .expect("concurrent open refused");
    assert!(
        dup.to_string().contains("already using"),
        "unexpected lock error: {dup}"
    );

    // Closing and reopening preserves identity and mesh membership.
    companion.close().await.expect("close companion");
    let reopened = Companion::open(comp_dir.path())
        .await
        .expect("reopen companion");
    assert_eq!(reopened.me(), comp_id);
    assert!(reopened.wait_online(LIMIT).await);
    reopened.close().await.expect("close reopened companion");

    // Leaving removes membership, key, and blob store cleanly.
    Companion::leave(comp_dir.path())
        .await
        .expect("leave companion");
    assert!(!comp_dir.path().join("key").exists());
    assert!(!comp_dir.path().join("blobs").exists());
}

#[tokio::test]
async fn companion_reads_the_files_and_changes_of_a_project_and_of_a_session() {
    let harness = start_mesh_and_node().await;
    let dir = TempDir::new().expect("a folder");
    let dir = dir.path().canonicalize().expect("a real folder");
    let checkout = dir.join("notes");
    let worktree = dir.join("notes-work");
    fs::create_dir_all(checkout.join("src")).expect("made");
    fs::write(checkout.join("src/notes.txt"), "first line\n").expect("written");
    git(&checkout, &["init", "-b", "main"]);
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "-m", "Notes"]);
    let work = worktree.to_str().expect("UTF-8");
    git(&checkout, &["worktree", "add", "-b", "work", work]);
    fs::write(checkout.join("src/notes.txt"), "first line\nby hand\n").expect("written");
    fs::write(worktree.join("src/notes.txt"), "first line\nby an agent\n").expect("written");
    fs::write(dir.join("secret"), "outside the project").expect("written");

    let record = ProjectRecord {
        url: "https://example.test/org/notes".to_owned(),
        ..ProjectRecord::default()
    };
    let place = Place {
        folder: checkout.to_str().expect("UTF-8").to_owned(),
        imported_ms: 1,
        fork: None,
    };
    let place_key = Key::Project(format!("org/notes/{}", harness.node_id));
    for (key, value) in [
        (Key::Project("org/notes".to_owned()), record.to_bytes()),
        (place_key.clone(), place.to_bytes()),
    ] {
        let value = Some(value.expect("encodes"));
        harness.desktop_mesh.set(key, value).await.expect("saved");
    }

    let ticket = harness
        .desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion ticket");
    let comp_dir = TempDir::new().expect("companion dir");
    let companion = Companion::join(comp_dir.path(), &ticket.encode_string(), "reader")
        .await
        .expect("companion joins");
    wait_until(companion.mesh(), |mesh| {
        mesh.get(&place_key).is_some()
            && mesh
                .code_hosts()
                .iter()
                .any(|host| host.device.id == harness.node_id && host.online)
    })
    .await;
    let tools = mcp::Tools::new(companion.clone());
    let ask = async |tool: &str, args: Value| {
        let result = tools.call(tool, args).await;
        let text = result["content"][0]["text"].as_str().expect("a text");
        (text.to_owned(), result["isError"] == true)
    };
    let project = "org/notes";

    let (text, failed) = ask("list_files", json!({ "project": project, "path": "src" })).await;
    assert!(
        !failed && text.contains("src/notes.txt  19 [modified]"),
        "{text}"
    );
    let file = json!({ "project": project, "path": "src/notes.txt" });
    let (text, failed) = ask("read_file", file).await;
    assert_eq!((text.as_str(), failed), ("first line\nby hand\n", false));
    let (text, failed) = ask("work_diff", json!({ "project": project })).await;
    assert!(!failed && text.contains("+by hand"), "{text}");

    // A start names its project, harness and model: none falls back unseen.
    let start = json!({
        "machine": "build-box", "project": project, "harness": "fake", "model": DEFAULT_MODEL,
        "prompt": "hello",
    });
    for missing in ["project", "harness", "model"] {
        let mut start = start.clone();
        start.as_object_mut().expect("object").remove(missing);
        let (text, failed) = ask("start_agent", start).await;
        assert!(failed && text.contains(missing), "{text}");
    }
    let mut elsewhere = start.clone();
    elsewhere["cwd"] = json!("/tmp");
    let (text, failed) = ask("start_agent", elsewhere).await;
    assert!(failed && text.contains("cwd"), "{text}");
    let mut unknown = start.clone();
    unknown["project"] = json!("org/unknown");
    let (text, failed) = ask("start_agent", unknown).await;
    assert!(failed && text.contains("projects_import"), "{text}");

    // A session runs in the checkout and is read where it works: the worktree made at its start,
    // then the one its agent was last seen in.
    let started = companion
        .start_agent(StartAgent {
            machine: "build-box".to_owned(),
            harness: "fake".to_owned(),
            model: DEFAULT_MODEL.to_owned(),
            prompt: "hello".to_owned(),
            project: project.to_owned(),
            worktree: Some("at-start".to_owned()),
            title: None,
            persona: None,
            account: None,
            wait: false,
        })
        .await
        .expect("the agent starts");
    let made = checkout.join(".worktrees/at-start/src/notes.txt");
    fs::write(made, "first line\nat its start\n").expect("written");
    let session = json!({ "session": started.id, "uncommitted": true });
    let (text, failed) = ask("work_diff", session.clone()).await;
    assert!(
        !failed && text.contains("+at its start") && !text.contains("by hand"),
        "{text}"
    );

    let mut events = companion.subscribe();
    let go = format!("workdir={work}");
    companion
        .send_to_agent("build-box", &started.id, &go)
        .await
        .expect("sent");
    timeout(LIMIT, async {
        while !companion
            .list_sessions(None, Some(project))
            .await
            .expect("sessions")
            .iter()
            .any(|row| row.works_in.as_deref() == Some(work))
        {
            events.next().await;
        }
    })
    .await
    .expect("the agent is seen in the worktree");
    let (text, failed) = ask("work_diff", session).await;
    assert!(!failed && text.contains("+by an agent"), "{text}");
    // Its worktree gone after a merge, it is read in the checkout.
    git(&checkout, &["worktree", "remove", "--force", work]);
    let gone = json!({ "session": format!("{}@build-box", started.id) });
    let (text, failed) = ask("work_diff", gone).await;
    assert!(!failed && text.contains("+by hand"), "{text}");

    for path in ["../secret", "/etc/passwd", ".git/config"] {
        let (text, failed) = ask("read_file", json!({ "project": project, "path": path })).await;
        assert!(failed, "{path}: {text}");
    }

    // Only companions read this way: the apps have their own, wider reads.
    let refused = PeerClient::over(harness.desktop_mesh.clone(), harness.node_id)
        .call_within::<_, SessionsReply>(LIMIT, WORK_PROTOCOL, &SessionsRequest::List {})
        .await
        .expect_err("a desktop is refused");
    assert!(
        refused.to_string().contains("only a companion"),
        "{refused}"
    );

    // A message to a settled session says which turn to wait past, and a start whose agent
    // still works how to wait for it.
    let settled = companion
        .wait_for_session("build-box", &started.id, LIMIT)
        .await
        .expect("settled");
    let noted = async |tool: &str, args: Value| {
        let result = tools.call(tool, args).await;
        let note = result["content"][1]["text"].as_str().map(str::to_owned);
        note.unwrap_or_else(|| panic!("no note: {result}"))
    };
    let message = json!({ "machine": "build-box", "session": started.id, "text": "wait" });
    let note = noted("send_to_agent", message).await;
    assert!(
        note.contains("wait_for_session")
            && note.contains(&format!(r#""after_turn":{}"#, settled.turns)),
        "{note}"
    );
    // A session Beep does not run has no status: the message still reaches the node.
    let outside = json!({ "machine": "build-box",
        "session": "a7ecc910-d29a-4e9c-91a0-8d08a7cc07f4", "text": "hello" });
    let reply = tools.call("send_to_agent", outside).await;
    assert!(reply.to_string().contains("Codex's app server"), "{reply}");
    let mut start = start;
    start["prompt"] = json!("wait");
    let note = noted("start_agent", start).await;
    assert!(
        note.contains(r#""machine":"build-box""#) && !note.contains("after_turn"),
        "{note}"
    );

    // Companion selects options on elicitation forms and non-rejecting choices via `answer_agent`,
    // while permission prompts remain user-only.
    let form_session = companion
        .start_agent(StartAgent {
            machine: "build-box".to_owned(),
            harness: "fake".to_owned(),
            model: DEFAULT_MODEL.to_owned(),
            prompt: "form".to_owned(),
            project: project.to_owned(),
            worktree: None,
            title: None,
            persona: None,
            account: None,
            wait: false,
        })
        .await
        .expect("form agent starts");
    let waiting_form = companion
        .wait_for_session("build-box", &form_session.id, LIMIT)
        .await
        .expect("form pauses on question");
    assert_eq!(waiting_form.status, beep_sdk::SessionStatus::Asking);
    let status_view = companion
        .agent_status("build-box", &form_session.id)
        .await
        .expect("agent_status shows open_question");
    let open_form = status_view
        .open_question
        .expect("open_question in agent_status");
    assert_eq!(open_form.options.len(), 3);
    assert_eq!(open_form.options[1].name, "Publish a patch release");

    let (wrong_q, wrong_failed) = ask(
        "answer_agent",
        json!({
            "machine": "build-box",
            "session": form_session.id,
            "question": open_form.id + 99,
            "reply": "2"
        }),
    )
    .await;
    assert!(wrong_failed && wrong_q.contains("is not open"), "{wrong_q}");

    let (answered_json, ans_failed) = ask(
        "answer_agent",
        json!({
            "machine": "build-box",
            "session": form_session.id,
            "question": open_form.id,
            "reply": "2",
            "wait": true
        }),
    )
    .await;
    assert!(!ans_failed, "{answered_json}");
    let answered_summary: beep_sdk::SessionSummary =
        serde_json::from_str(&answered_json).expect("SessionSummary json");
    assert_eq!(answered_summary.status, beep_sdk::SessionStatus::Idle);
    assert_eq!(
        answered_summary.last_message.as_deref(),
        Some("Form: publish")
    );

    // Non-rejecting choice (`pick`) refuses an invalid option string without cancelling, then accepts option 1.
    let pick_waiting = companion
        .send_to_agent_and_wait("build-box", &form_session.id, "pick", LIMIT)
        .await
        .expect("pick pauses");
    assert_eq!(pick_waiting.status, beep_sdk::SessionStatus::Asking);
    let (bad_pick, bad_pick_failed) = ask(
        "answer_agent",
        json!({
            "machine": "build-box",
            "session": form_session.id,
            "reply": "not-an-option"
        }),
    )
    .await;
    assert!(
        bad_pick_failed && bad_pick.contains("does not match any option"),
        "{bad_pick}"
    );
    let picked = companion
        .answer_agent_and_wait("build-box", &form_session.id, "1", None, LIMIT)
        .await
        .expect("pick option 1");
    assert_eq!(picked.status, beep_sdk::SessionStatus::Idle);
    assert_eq!(picked.last_message.as_deref(), Some("Edited notes.txt"));

    // Permission request with a rejecting option (`forbid`) is refused for companions.
    let forbid_waiting = companion
        .send_to_agent_and_wait("build-box", &form_session.id, "forbid", LIMIT)
        .await
        .expect("forbid pauses");
    assert_eq!(forbid_waiting.status, beep_sdk::SessionStatus::Asking);
    let (forbid_err, forbid_failed) = ask(
        "answer_agent",
        json!({
            "machine": "build-box",
            "session": form_session.id,
            "reply": "1"
        }),
    )
    .await;
    assert!(
        forbid_failed && forbid_err.contains("permission prompts"),
        "{forbid_err}"
    );

    drop(tools);
    companion.close().await.expect("close companion");
}

#[tokio::test]
async fn companion_mcp_events_notifications_and_resources() {
    use beep_sdk::{EventFilter, RecordedEvent, SessionId, SessionStatus, SessionSummary};

    // RecordedEvent flattens CompanionEvent::SessionSettled cleanly and EventFilter matches it.
    let sample_id = SecretKey::generate().public();
    let settled = CompanionEvent::SessionSettled {
        session: SessionSummary {
            outside: false,
            machine_id: sample_id,
            machine_name: "gpu-box".into(),
            id: SessionId::from("s-42"),
            agent: "codex".into(),
            title: "Build".into(),
            cwd: "/srv/project".into(),
            works_in: None,
            status: SessionStatus::Idle,
            turns: 1,
            subagents: 0,
            last_message: Some("Build passed.".into()),
            doing: None,
            error: None,
            question: None,
            model: None,
            started_at: 1,
            last_activity: 2,
        },
    };
    let recorded = RecordedEvent {
        seq: 7,
        ts_ms: 12345,
        event: settled.clone(),
    };
    let encoded = serde_json::to_value(&recorded).expect("serialize RecordedEvent");
    assert_eq!(encoded["seq"], 7);
    assert_eq!(encoded["event"], "session_settled");
    assert_eq!(encoded["session"]["id"], "s-42");

    let filter = EventFilter {
        machine_id: Some(sample_id),
        machine_name: Some("gpu-box".into()),
        session_ids: vec!["s-42".into()],
        events: EventFilter::validate_events(Some(vec!["session_settled".into()])).unwrap(),
    };
    assert!(filter.matches(&settled));
    assert!(EventFilter::validate_events(Some(vec!["bogus_event".into()])).is_err());

    let harness = start_mesh_and_node().await;
    let ticket = harness
        .desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion ticket");
    let comp_dir = TempDir::new().expect("companion dir");
    let companion = Companion::join(comp_dir.path(), &ticket.encode_string(), "mcp-events")
        .await
        .expect("companion joins");

    wait_until(companion.mesh(), |mesh| {
        mesh.code_hosts()
            .iter()
            .any(|host| host.device.id == harness.node_id && host.online)
    })
    .await;

    let (mut client_tx, server_rx) = tokio::io::duplex(64 * 1024);
    let (server_tx, client_rx) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn({
        let companion = companion.clone();
        async move { mcp::serve(companion, BufReader::new(server_rx), server_tx).await }
    });
    let mut lines = BufReader::new(client_rx).lines();

    async fn send_json(tx: &mut tokio::io::DuplexStream, req: Value) {
        let mut bytes = serde_json::to_vec(&req).expect("serialize request");
        bytes.push(b'\n');
        tx.write_all(&bytes).await.expect("write request");
        tx.flush().await.expect("flush request");
    }

    async fn next_json(lines: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) -> Value {
        let line = timeout(LIMIT, lines.next_line())
            .await
            .expect("mcp line in time")
            .expect("read line")
            .expect("non-eof line");
        serde_json::from_str(&line).expect("valid json-rpc")
    }

    async fn call_id(
        tx: &mut tokio::io::DuplexStream,
        lines: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>,
        id: u64,
        req: Value,
    ) -> (Value, Vec<Value>) {
        send_json(tx, req).await;
        let mut notes = Vec::new();
        loop {
            let msg = next_json(lines).await;
            if msg.get("id") == Some(&json!(id)) {
                return (msg, notes);
            }
            notes.push(msg);
        }
    }

    // Initialize advertises logging and subscribable resources.
    let (init, notes) = call_id(
        &mut client_tx,
        &mut lines,
        1,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }),
    )
    .await;
    assert!(notes.is_empty());
    assert!(init["result"]["capabilities"]["logging"].is_object());
    assert_eq!(
        init["result"]["capabilities"]["resources"]["subscribe"],
        true
    );

    // List and read resources.
    let (res_list, _) = call_id(
        &mut client_tx,
        &mut lines,
        2,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/list" }),
    )
    .await;
    let uris: Vec<&str> = res_list["result"]["resources"]
        .as_array()
        .expect("resources array")
        .iter()
        .filter_map(|item| item["uri"].as_str())
        .collect();
    assert!(uris.contains(&"beep://events"));
    assert!(uris.contains(&"beep://machines"));
    assert!(uris.contains(&"beep://projects"));

    let (read_machines, _) = call_id(
        &mut client_tx,
        &mut lines,
        3,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": "beep://machines" }
        }),
    )
    .await;
    let machines_text = read_machines["result"]["contents"][0]["text"]
        .as_str()
        .expect("machines text");
    assert!(machines_text.contains("build-box"));

    // Enable MCP logging notifications and subscribe to beep://events and beep://projects.
    let (set_lvl, _) = call_id(
        &mut client_tx,
        &mut lines,
        4,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "logging/setLevel",
            "params": { "level": "info" }
        }),
    )
    .await;
    assert!(set_lvl["result"].is_object());

    let (sub_ev, _) = call_id(
        &mut client_tx,
        &mut lines,
        5,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "resources/subscribe",
            "params": { "uri": "beep://events" }
        }),
    )
    .await;
    assert!(sub_ev["result"].is_object());

    let (sub_proj, _) = call_id(
        &mut client_tx,
        &mut lines,
        6,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "resources/subscribe",
            "params": { "uri": "beep://projects" }
        }),
    )
    .await;
    assert!(sub_proj["result"].is_object());

    // Capture current event cursor via read_events, then start wait_for_event for projects_changed.
    let (read_ev, _) = call_id(
        &mut client_tx,
        &mut lines,
        7,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": { "name": "read_events", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(read_ev["result"]["isError"], false);
    let read_body: Value =
        serde_json::from_str(read_ev["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let cursor = read_body["cursor"].as_u64().expect("cursor u64");

    // Send wait_for_event before triggering a project update on the desktop mesh.
    send_json(
        &mut client_tx,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "wait_for_event",
                "arguments": {
                    "since": cursor,
                    "events": ["projects_changed"],
                    "timeout_secs": 20
                }
            }
        }),
    )
    .await;

    let project = ProjectRecord {
        url: "https://example.test/org/live".to_owned(),
        display_name: Some("Live".to_owned()),
        harnesses: None,
        ..ProjectRecord::default()
    };
    harness
        .desktop_mesh
        .set(
            Key::Project("org/live".to_owned()),
            Some(project.to_bytes().expect("encode project")),
        )
        .await
        .expect("save project");

    // Expect wait_for_event reply plus pushed notifications/message and resources/updated notices.
    let mut saw_wait_reply = false;
    let mut saw_log_note = false;
    let mut saw_events_uri = false;
    let mut saw_projects_uri = false;
    timeout(LIMIT, async {
        while !(saw_wait_reply && saw_log_note && saw_events_uri && saw_projects_uri) {
            let msg = next_json(&mut lines).await;
            if msg.get("id") == Some(&json!(8)) {
                assert_eq!(msg["result"]["isError"], false);
                let body: Value =
                    serde_json::from_str(msg["result"]["content"][0]["text"].as_str().unwrap())
                        .unwrap();
                assert_eq!(body["timed_out"], false);
                assert_eq!(body["dropped"], false);
                assert!(
                    body["events"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|ev| ev["event"] == "projects_changed")
                );
                saw_wait_reply = true;
            } else if msg.get("method") == Some(&json!("notifications/message"))
                && msg["params"]["data"]["event"] == "projects_changed"
            {
                saw_log_note = true;
            } else if msg.get("method") == Some(&json!("notifications/resources/updated")) {
                match msg["params"]["uri"].as_str() {
                    Some("beep://events") => saw_events_uri = true,
                    Some("beep://projects") => saw_projects_uri = true,
                    _ => {}
                }
            }
        }
    })
    .await
    .expect("received wait_for_event reply and push notifications");

    // resolve_event_filter validates empty machine, rejects mismatched @host, and resolves non-host devices.
    assert!(
        companion
            .resolve_event_filter(Some("   "), None, None)
            .await
            .is_err()
    );
    let mismatch = companion
        .resolve_event_filter(Some("build-box"), Some("s1@other-host"), None)
        .await
        .expect_err("mismatched @host rejected");
    assert!(mismatch.to_string().contains("other-host"), "{mismatch}");
    let self_filter = companion
        .resolve_event_filter(Some("mcp-events"), None, None)
        .await
        .expect("non-host companion resolves by name");
    assert_eq!(self_filter.machine_id, Some(companion.me()));

    drop(client_tx);
    server
        .await
        .expect("mcp server task joined")
        .expect("mcp server clean exit");
    companion.close().await.expect("close companion");
}

#[tokio::test]
async fn companion_projects_settings_diagnostics_and_mcp_parity() {
    use beep_node::tools::ProjectTools;
    use beep_proto::FlshSettings;
    use beep_proto::node::tools::Reply as ToolReply;
    use beep_sdk::{
        Access, CloneProjectArgs, CreateProjectArgs, LogsQuery, NewRepoArgs, ReviewArgs, access,
        tool_catalog,
    };
    use futures::future::BoxFuture;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct FakeDesktopTools {
        project_calls: Mutex<Vec<Value>>,
        setting_calls: Mutex<Vec<Value>>,
    }

    impl ProjectTools for FakeDesktopTools {
        fn call(&self, args: String) -> BoxFuture<'_, ToolReply> {
            let parsed: Value = serde_json::from_str(&args).expect("valid project json");
            let action = parsed["action"].as_str().unwrap_or_default().to_owned();
            self.project_calls.lock().unwrap().push(parsed.clone());
            let body = match action.as_str() {
                "hosts" => json!([{ "host": "github.com", "owners": ["org"] }]),
                "create" => json!({ "name": parsed["name"], "created": true }),
                "clone" => json!({ "cloned": [{ "url": parsed["url"] }] }),
                "found" => {
                    json!([{ "project": "org/found-app", "remote": "https://example.test/org/found-app.git" }])
                }
                "import" => json!({ "imported": parsed["projects"], "skipped": [], "failed": [] }),
                "remove" => json!({ "removed": parsed["project"] }),
                other => {
                    let text = format!("unexpected action {other}");
                    return Box::pin(async move { ToolReply::Done { text, failed: true } });
                }
            };
            Box::pin(async move {
                ToolReply::Done {
                    text: body.to_string(),
                    failed: false,
                }
            })
        }

        fn settings(&self, args: String) -> BoxFuture<'_, ToolReply> {
            let parsed: Value = serde_json::from_str(&args).expect("valid settings json");
            let key = parsed["key"].as_str().unwrap_or_default().to_owned();
            self.setting_calls.lock().unwrap().push(parsed);
            Box::pin(async move {
                ToolReply::Done {
                    text: format!("Set {key}."),
                    failed: false,
                }
            })
        }

        fn import_keys(&self, _args: String) -> BoxFuture<'_, ToolReply> {
            Box::pin(async {
                ToolReply::Done {
                    text: "unused".into(),
                    failed: true,
                }
            })
        }

        fn import_pi_settings(&self, _args: String) -> BoxFuture<'_, ToolReply> {
            Box::pin(async {
                ToolReply::Done {
                    text: "unused".into(),
                    failed: true,
                }
            })
        }
    }

    let desktop_dir = TempDir::new().expect("desktop dir");
    let desktop_ep = bind_minimal().await;
    let desktop_mesh = Mesh::create(desktop_dir.path(), desktop_ep.clone(), "studio-desktop")
        .await
        .expect("desktop mesh");
    let fake_tools = Arc::new(FakeDesktopTools::default());
    let now_ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let desktop_log_path = desktop_dir.path().join("desktop.log");
    std::fs::write(
        &desktop_log_path,
        format!("{now_ts} INFO desktop boot token=sk-secret1234567890abcdef\n"),
    )
    .expect("write desktop log");
    let mut desktop_offers = Offers::default();
    desktop_offers.project_tools = Some(fake_tools.clone());
    desktop_offers.log = desktop_log_path.into();
    let desktop_peers =
        Peers::new(desktop_offers.bound(&desktop_ep, desktop_dir.path(), "studio-desktop")).await;
    desktop_peers.install(desktop_mesh.clone());
    let (peer, join) = desktop_mesh.protocols();
    let _desktop_router = mount(
        &desktop_peers,
        Router::builder(desktop_ep)
            .accept(PEER_ALPN, peer)
            .accept(JOIN_ALPN, join),
    )
    .spawn();

    // Seed shared flsh settings in the mesh so `settings_get` sees replicated state.
    let flsh = FlshSettings {
        zdr: Some(true),
        ..FlshSettings::default()
    };
    desktop_mesh
        .set(
            Key::Flsh,
            Some(flsh.to_bytes().expect("encode flsh settings")),
        )
        .await
        .expect("set flsh");

    let node_ticket = desktop_mesh
        .invite(DeviceKind::Node, Duration::from_secs(300))
        .await
        .expect("node invite");
    let node_dir = TempDir::new().expect("node dir");
    let node_ep = bind_minimal().await;
    let node_id = node_ep.id();
    let node_invite: Invitation = node_ticket.encode_string().parse().expect("node invite");
    let node_mesh = Mesh::join(node_dir.path(), node_ep.clone(), node_invite, "build-box")
        .await
        .expect("node joins");
    let node_log_path = node_dir.path().join("node.log");
    std::fs::write(&node_log_path, format!("{now_ts} INFO build-box ready\n"))
        .expect("write node log");
    let mut node_offers = Offers::default();
    node_offers.log = node_log_path.into();
    let node_peers = Peers::new(node_offers.bound(&node_ep, node_dir.path(), "build-box")).await;
    node_peers.install(node_mesh);
    let _node_router = mount(&node_peers, Router::builder(node_ep)).spawn();

    let comp_ticket = desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion ticket");
    let comp_dir = TempDir::new().expect("companion dir");
    let companion = Companion::join(comp_dir.path(), &comp_ticket.encode_string(), "bot-comp")
        .await
        .expect("companion joins");

    wait_until(companion.mesh(), |mesh| {
        mesh.code_hosts()
            .iter()
            .any(|h| h.device.id == node_id && h.online)
            && mesh
                .code_hosts()
                .iter()
                .any(|h| h.device.name == "studio-desktop" && h.online)
            && mesh.get(&Key::Flsh).is_some()
    })
    .await;

    // 1. Desktop project tools work end-to-end over `tools/1`.
    let hosts = companion.projects_hosts().await.expect("projects_hosts");
    assert_eq!(hosts[0]["host"], "github.com");

    let created = companion
        .projects_create(CreateProjectArgs {
            name: "org/created".into(),
            machines: vec!["build-box".into()],
            folder: None,
            repository: Some(NewRepoArgs {
                host: "github.com".into(),
                owner: "org".into(),
                private: Some(true),
            }),
        })
        .await
        .expect("projects_create");
    assert_eq!(created["created"], true);

    let cloned = companion
        .projects_clone(CloneProjectArgs {
            url: "https://example.test/org/cloned.git".into(),
            machines: vec!["build-box".into()],
            name: Some("org/cloned".into()),
            folder: None,
        })
        .await
        .expect("projects_clone");
    assert_eq!(
        cloned["cloned"][0]["url"],
        "https://example.test/org/cloned.git"
    );

    let found = companion
        .projects_found(vec!["build-box".into()])
        .await
        .expect("projects_found");
    assert_eq!(found[0]["project"], "org/found-app");

    let imported = companion
        .projects_import(vec!["org/found-app".into()], vec!["build-box".into()])
        .await
        .expect("projects_import");
    assert_eq!(imported["imported"][0], "org/found-app");
    companion
        .projects_import(vec!["org/found-app".into()], Vec::new())
        .await
        .expect_err("an import names its machines");

    let removed = companion
        .projects_remove("org/found-app")
        .await
        .expect("projects_remove");
    assert_eq!(removed["removed"], "org/found-app");
    assert_eq!(fake_tools.project_calls.lock().unwrap().len(), 6);

    // 2. Settings `get` reads replicated mesh settings; `set` validates locally and writes via Desktop.
    let got = companion
        .settings_get(Some("flsh."))
        .expect("settings_get flsh.");
    assert_eq!(got["settings"]["flsh.zdr"], true);
    assert!(got["keys"]["flsh.zdr"].is_string());

    assert!(
        companion
            .settings_set("not.a.setting", json!(true), None)
            .await
            .is_err()
    );
    let set_reply = companion
        .settings_set("flsh.zdr", json!(false), None)
        .await
        .expect("settings_set flsh.zdr");
    assert_eq!(set_reply, "Set flsh.zdr.");
    {
        let calls = fake_tools.setting_calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["key"], "flsh.zdr");
        assert_eq!(calls[0]["before"], true);
        assert_eq!(calls[0]["value"], false);
    }

    // 3. Diagnostics (`beep_status` and `beep_logs`) collect across machines and redact secrets.
    let status_report = companion.beep_status().await.expect("beep_status");
    assert!(status_report.contains("studio-desktop"), "{status_report}");
    assert!(status_report.contains("build-box"), "{status_report}");

    let desktop_logs = companion
        .beep_logs(LogsQuery {
            machine: Some("studio-desktop".into()),
            minutes: Some(60),
            ..LogsQuery::default()
        })
        .await
        .expect("beep_logs");
    assert!(desktop_logs.contains("desktop boot"), "{desktop_logs}");
    assert!(
        !desktop_logs.contains("sk-secret1234567890abcdef"),
        "secret leaked in beep_logs: {desktop_logs}"
    );

    // 4. `review` validates arguments and reaches `peer_tools` over `tools/1`.
    let missing_target = companion
        .review(ReviewArgs {
            machine: "build-box".into(),
            ..ReviewArgs::default()
        })
        .await
        .expect_err("review requires session, project or id");
    assert!(missing_target.to_string().contains("session or project"));

    let place = Place {
        folder: "/tmp".to_owned(),
        imported_ms: 1,
        fork: None,
    };
    let place_key = Key::Project(format!("org/reviewed/{node_id}"));
    let record = ProjectRecord::default();
    for (key, value) in [
        (Key::Project("org/reviewed".to_owned()), record.to_bytes()),
        (place_key.clone(), place.to_bytes()),
    ] {
        let value = Some(value.expect("encodes"));
        desktop_mesh.set(key, value).await.expect("saved");
    }
    wait_until(companion.mesh(), |mesh| mesh.get(&place_key).is_some()).await;
    let of_project = ReviewArgs {
        machine: "build-box".into(),
        project: Some("org/reviewed".into()),
        ..ReviewArgs::default()
    };
    let unnamed = companion
        .review(of_project.clone())
        .await
        .expect_err("a project's review names its harness and model");
    assert!(
        unnamed.to_string().contains("harness and model"),
        "{unnamed}"
    );
    let no_agents = companion
        .review(ReviewArgs {
            harness: Some("codex".into()),
            model: Some(DEFAULT_MODEL.into()),
            ..of_project.clone()
        })
        .await
        .expect_err("node with no harnesses refuses review cleanly");
    assert!(
        no_agents.to_string().contains("no codex agent"),
        "{no_agents}"
    );

    // A project that is on another machine alone says where it is.
    let not_there = companion
        .review(ReviewArgs {
            machine: "studio-desktop".into(),
            ..of_project
        })
        .await
        .expect_err("the project is not there");
    assert!(
        not_there.to_string().contains("It is on: build-box"),
        "{not_there}"
    );

    // 5. MCP `initialize` instructions and `list_agents` alias work over JSON-RPC.
    let (mut client_tx, server_rx) = tokio::io::duplex(64 * 1024);
    let (server_tx, client_rx) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn({
        let companion = companion.clone();
        async move { mcp::serve(companion, BufReader::new(server_rx), server_tx).await }
    });
    let mut lines = BufReader::new(client_rx).lines();
    let init = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
    });
    let mut init_bytes = serde_json::to_vec(&init).unwrap();
    init_bytes.push(b'\n');
    client_tx.write_all(&init_bytes).await.unwrap();
    client_tx.flush().await.unwrap();
    let init_line = timeout(LIMIT, lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let init_json: Value = serde_json::from_str(&init_line).unwrap();
    let instructions = init_json["result"]["instructions"]
        .as_str()
        .expect("initialize instructions");
    for expected in [
        "chat",
        "thread",
        "list_sessions",
        "wait_for_session",
        "send_to_agent",
        "answer_agent",
        "wait: true",
        "last_message",
        "assistant_only",
        "stop_agent",
        "read_session_transcript",
        "beep_settings",
        "beep_report",
    ] {
        assert!(
            instructions.contains(expected),
            "initialize instructions missing {expected:?}: {instructions}"
        );
    }

    // Some clients cut longer ones.
    assert!(instructions.len() <= 2048, "{}", instructions.len());

    let call = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "list_agents", "arguments": { "all": true } }
    });
    let mut bytes = serde_json::to_vec(&call).unwrap();
    bytes.push(b'\n');
    client_tx.write_all(&bytes).await.unwrap();
    client_tx.flush().await.unwrap();
    let reply_line = timeout(LIMIT, lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let reply_json: Value = serde_json::from_str(&reply_line).unwrap();
    assert_eq!(reply_json["result"]["isError"], false);

    // 6. Each tool is classed: these only read, `beep_settings` by its action.
    let reads = [
        "list_machines",
        "machine_status",
        "list_projects",
        "projects_hosts",
        "projects_found",
        "harness_info",
        "list_sessions",
        "list_agents",
        "agent_status",
        "wait_for_session",
        "read_events",
        "wait_for_event",
        "read_session_transcript",
        "work_diff",
        "list_files",
        "read_file",
        "device_list",
        "beep_status",
        "beep_logs",
        "beep_metrics",
    ];
    let catalog = tool_catalog();
    for tool in &catalog {
        let name = tool["name"].as_str().expect("tool name");
        let read = reads.contains(&name);
        let class = if read { Access::Read } else { Access::Control };
        assert_eq!(access(name, &json!({})), Some(class), "{name}");
        assert_eq!(tool["annotations"]["readOnlyHint"], read, "{name}");
        assert_eq!(tool["annotations"]["destructiveHint"], !read, "{name}");
    }
    for name in reads {
        assert!(catalog.iter().any(|tool| tool["name"] == name), "{name}");
    }
    assert_eq!(
        access("beep_settings", &json!({ "action": "get" })),
        Some(Access::Read)
    );
    assert_eq!(
        access("beep_settings", &json!({ "action": "set" })),
        Some(Access::Control)
    );
    assert_eq!(access("no_such_tool", &json!({})), None);

    drop(client_tx);
    server.await.unwrap().unwrap();
    companion.close().await.expect("close companion");
}
