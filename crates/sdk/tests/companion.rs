//! End-to-end integration tests for `beep-sdk` and `beep-companion` MCP over a real in-process
//! iroh mesh (Desktop controller + `beep-node` + `beep_sdk::Companion`).

use beep_mesh::{DeviceKind, Invitation, JOIN_ALPN, Key, Mesh, PEER_ALPN};
use beep_node::link::{Offers, mount, peers::Peers};
use beep_proto::node::mesh_state::{Place, ProjectRecord, StateValue};
use beep_sdk::{AgentView, Companion, CompanionEvent, DeviceAction, RemoteRun, mcp};
use iroh::{Endpoint, SecretKey, endpoint::presets, protocol::Router};
use iroh_tickets::Ticket;
use serde_json::{Value, json};
use std::time::Duration;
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
        Peers::new(Offers::default().bound(&node_ep, node_dir.path(), "build-box")).await;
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
    assert!(!detail.protocols.is_empty());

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
async fn companion_mcp_server_handles_initialize_list_and_tool_calls() {
    let harness = start_mesh_and_node().await;
    let ticket = harness
        .desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion ticket");
    let comp_dir = TempDir::new().expect("companion dir");
    let companion = Companion::join(comp_dir.path(), &ticket.encode_string(), "mcp-client")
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

    async fn rpc(
        tx: &mut tokio::io::DuplexStream,
        lines: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>,
        req: Value,
    ) -> Value {
        let mut bytes = serde_json::to_vec(&req).expect("serialize request");
        bytes.push(b'\n');
        tx.write_all(&bytes).await.expect("write request");
        tx.flush().await.expect("flush request");
        let line = timeout(LIMIT, lines.next_line())
            .await
            .expect("mcp reply in time")
            .expect("read line")
            .expect("non-eof line");
        serde_json::from_str(&line).expect("valid json-rpc reply")
    }

    let init = rpc(
        &mut client_tx,
        &mut lines,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }),
    )
    .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "beep-companion");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    let listed = rpc(
        &mut client_tx,
        &mut lines,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    let tools = listed["result"]["tools"].as_array().expect("tools array");
    assert!(tools.iter().any(|t| t["name"] == "list_machines"));
    assert!(tools.iter().any(|t| t["name"] == "start_agent"));
    assert!(tools.iter().any(|t| t["name"] == "remote_run"));
    assert!(tools.iter().any(|t| t["name"] == "device_screenshot"));

    let machines = rpc(
        &mut client_tx,
        &mut lines,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "list_machines", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(machines["result"]["isError"], false);
    let body = machines["result"]["content"][0]["text"]
        .as_str()
        .expect("machines text");
    assert!(body.contains("build-box"));

    let ran = rpc(
        &mut client_tx,
        &mut lines,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "remote_run",
                "arguments": { "machine": "build-box", "command": "echo mcp-ok" }
            }
        }),
    )
    .await;
    assert_eq!(ran["result"]["isError"], false);
    let ran_text = ran["result"]["content"][0]["text"]
        .as_str()
        .expect("run text");
    assert!(ran_text.contains("mcp-ok"), "unexpected output: {ran_text}");

    let unknown = rpc(
        &mut client_tx,
        &mut lines,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "not_a_real_tool", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(unknown["result"]["isError"], true);

    // Oversized line (> 1 MiB) is rejected without closing the stream.
    let mut huge = vec![b'x'; 1024 * 1024 + 32];
    huge.push(b'\n');
    client_tx.write_all(&huge).await.expect("write huge line");
    client_tx.flush().await.expect("flush huge line");
    let huge_reply = timeout(LIMIT, lines.next_line())
        .await
        .expect("oversize error in time")
        .expect("read line")
        .expect("non-eof line");
    let huge_json: Value = serde_json::from_str(&huge_reply).expect("valid error json");
    assert_eq!(huge_json["error"]["code"], -32600);

    // Notifications (including notifications/cancelled) produce no response and keep stream healthy.
    client_tx
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":999}}\n")
        .await
        .expect("write cancel notification");
    client_tx.flush().await.expect("flush cancel notification");
    let ping = rpc(
        &mut client_tx,
        &mut lines,
        json!({ "jsonrpc": "2.0", "id": 6, "method": "ping" }),
    )
    .await;
    assert_eq!(ping["id"], 6);

    // Malformed JSON-RPC requests (missing method, or batch array) return -32600 instead of hanging.
    let missing_method = rpc(
        &mut client_tx,
        &mut lines,
        json!({ "jsonrpc": "2.0", "id": 7 }),
    )
    .await;
    assert_eq!(missing_method["id"], 7);
    assert_eq!(missing_method["error"]["code"], -32600);

    let batch = rpc(&mut client_tx, &mut lines, json!([])).await;
    assert_eq!(batch["error"]["code"], -32600);

    // arguments: null is normalized to {}, while unknown arguments fail deny_unknown_fields.
    let null_args = rpc(
        &mut client_tx,
        &mut lines,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "list_machines", "arguments": null }
        }),
    )
    .await;
    assert_eq!(null_args["result"]["isError"], false);

    let extra_args = rpc(
        &mut client_tx,
        &mut lines,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": { "name": "list_machines", "arguments": { "bogus": true } }
        }),
    )
    .await;
    assert_eq!(extra_args["result"]["isError"], true);

    // Invalid UTF-8 bytes return JSON-RPC -32700 parse error instead of replacing with U+FFFD.
    client_tx
        .write_all(&[0xff, 0xfe, b'\n'])
        .await
        .expect("write invalid utf8");
    client_tx.flush().await.expect("flush invalid utf8");
    let utf8_line = timeout(LIMIT, lines.next_line())
        .await
        .expect("utf8 error in time")
        .expect("read line")
        .expect("non-eof line");
    let utf8_json: Value = serde_json::from_str(&utf8_line).expect("valid error json");
    assert_eq!(utf8_json["error"]["code"], -32700);

    drop(client_tx);
    server
        .await
        .expect("mcp server task joined")
        .expect("mcp server clean exit");
    companion.close().await.expect("close companion");
}

#[tokio::test]
async fn companion_mcp_events_notifications_and_resources() {
    use beep_sdk::{EventFilter, RecordedEvent, SessionId, SessionStatus, SessionSummary};

    // RecordedEvent flattens CompanionEvent::SessionSettled cleanly and EventFilter matches it.
    let sample_id = SecretKey::generate().public();
    let settled = CompanionEvent::SessionSettled {
        session: SessionSummary {
            machine_id: sample_id,
            machine_name: "gpu-box".into(),
            id: SessionId::from("s-42"),
            agent: "codex".into(),
            title: "Build".into(),
            cwd: "/srv/project".into(),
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
    use beep_sdk::{CloneProjectArgs, CreateProjectArgs, LogsQuery, NewRepoArgs, ReviewArgs};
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
    assert_eq!(fake_tools.project_calls.lock().unwrap().len(), 5);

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
        .expect_err("review requires session, project, cwd, or id");
    assert!(
        missing_target
            .to_string()
            .contains("session, project, or cwd")
    );

    let no_agents = companion
        .review(ReviewArgs {
            machine: "build-box".into(),
            cwd: Some("/tmp".into()),
            ..ReviewArgs::default()
        })
        .await
        .expect_err("node with no harnesses refuses review cleanly");
    assert!(
        no_agents.to_string().contains("no coding agents"),
        "{no_agents}"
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
        "send_to_agent",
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

    drop(client_tx);
    server.await.unwrap().unwrap();
    companion.close().await.expect("close companion");
}

#[tokio::test]
async fn wait_hosts_settled_waits_for_all_online_code_hosts_on_reopen() {
    let harness = start_mesh_and_node().await;

    let companion_ticket = harness
        .desktop_mesh
        .invite_companion(Duration::from_secs(300))
        .await
        .expect("companion invite");
    let companion_dir = TempDir::new().expect("companion temp dir");
    let companion = Companion::join(
        companion_dir.path(),
        &companion_ticket.encode_string(),
        "multi-host-bot",
    )
    .await
    .expect("companion joins");

    // Wait until both desktop and build-box are known and synced before closing.
    let expected = [harness.desktop_mesh.me(), harness.node_id];
    assert!(
        companion
            .wait_hosts_settled(Some(&expected), LIMIT, Duration::from_secs(5))
            .await
    );
    companion.close().await.expect("close initial companion");

    // Reopen cold and verify wait_hosts_settled waits for both code hosts rather than
    // stopping at the first one, and exits well before the 5s settle ceiling once both connect.
    let reopened = Companion::open(companion_dir.path())
        .await
        .expect("reopen companion");
    let started = tokio::time::Instant::now();
    assert!(
        reopened
            .wait_hosts_settled(None, LIMIT, Duration::from_secs(5))
            .await
    );
    let online_ids: Vec<_> = reopened
        .code_hosts()
        .into_iter()
        .filter(|host| host.online)
        .map(|host| host.id)
        .collect();
    assert!(
        online_ids.contains(&harness.desktop_mesh.me()),
        "desktop should be online after wait_hosts_settled"
    );
    assert!(
        online_ids.contains(&harness.node_id),
        "build-box should be online after wait_hosts_settled"
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "wait_hosts_settled should return immediately once all hosts connect (took {:?})",
        started.elapsed()
    );

    reopened.close().await.expect("close reopened companion");
}
