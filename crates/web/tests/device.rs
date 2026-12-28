//! `beep-web` run as its own program, on a home and a data folder of its own, as a device of a
//! mesh with desktops made here. The devices talk on loopback alone: a test build of
//! the program binds `BEEP_TEST_BIND` with no relay and no discovery, and with
//! `BEEP_TEST_NO_INSTALLS` it fetches no tool from the network.
#![cfg(unix)]

mod common;
#[path = "common/program.rs"]
mod program;
#[path = "../../app/src/tests/scratch_home.rs"]
mod scratch_home;

use beep_mesh::{DeviceKind, JOIN_ALPN, JoinTicket, Mesh, PEER_ALPN, PeerClient};
use beep_proto::SessionId;
use beep_proto::node::agent::{Event as AgentEvent, Request as AgentRequest};
use beep_proto::report::Receipt;
use common::{Browser, PASSWORD};
use iroh::{EndpointId, protocol::Router};
use iroh_tickets::Ticket;
use program::{Folders, LIMIT, NAME, Web, bind, program, until};
use serde_json::{Value, json};
use std::{
    io::{Cursor, Read},
    net::SocketAddr,
    os::unix::fs::symlink,
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt},
    sync::mpsc,
    time::timeout,
};

/// The other desktop, by a name that is no kind of device.
const DESKTOP: &str = "studio-box";

/// A desktop of its own mesh, made here.
struct Desktop {
    mesh: Mesh,
    _router: Router,
    _dir: TempDir,
}

impl Desktop {
    async fn new() -> Self {
        let dir = TempDir::new().expect("a folder");
        let endpoint = bind(None).await;
        let mesh = Mesh::create(dir.path(), endpoint.clone(), DESKTOP)
            .await
            .expect("a mesh");
        let (peer, join) = mesh.protocols();
        let router = Router::builder(endpoint)
            .accept(PEER_ALPN, peer)
            .accept(JOIN_ALPN, join)
            .spawn();

        Self {
            mesh,
            _router: router,
            _dir: dir,
        }
    }

    async fn ticket(&self, kind: DeviceKind, lasts: Duration) -> String {
        let ticket: JoinTicket = self.mesh.invite(kind, lasts).await.expect("a ticket");
        ticket.encode_string()
    }

    /// A ticket the web joins with, and its id once it is online here.
    async fn pair(&self, web: &mut Web) -> EndpointId {
        let ticket = self.ticket(DeviceKind::Desktop, LIMIT).await;
        web.join(&ticket).await.expect("joined");
        until(&self.mesh, |mesh| {
            mesh.code_hosts()
                .iter()
                .any(|host| host.device.name == NAME && host.online)
        })
        .await;

        self.mesh
            .code_hosts()
            .into_iter()
            .find(|host| host.device.name == NAME)
            .expect("the web")
            .device
            .id
    }
}

/// A session on the web's agent that `request` asks for over `client`, up to `done`.
async fn agent<T>(
    client: &PeerClient,
    request: AgentRequest,
    done: impl Fn(AgentEvent) -> Option<T>,
) -> T {
    timeout(LIMIT, async {
        let (mut tx, mut rx) = client.open("opencode/1").await.expect("opencode/1 opens");
        tx.send(&request).await.expect("sent");

        loop {
            match rx.recv::<AgentEvent>().await.expect("an event") {
                Some(AgentEvent::Ended { reason }) => panic!("the session ended: {reason}"),
                Some(event) => {
                    if let Some(found) = done(event) {
                        return found;
                    }
                }
                None => panic!("the stream closed"),
            }
        }
    })
    .await
    .expect("the agent answers in time")
}

/// Starts an agent on the web from `desktop`, waits for its turn to end and gives its id.
async fn started(desktop: &Desktop, web: EndpointId, folder: &std::path::Path) -> SessionId {
    let client = PeerClient::over(desktop.mesh.clone(), web);
    let start = AgentRequest::Start {
        cwd: Some(folder.display().to_string()),
        prompt: "go".to_owned(),
        model: None,
        effort: None,
        fast: None,
        checkout: None,
        images: Vec::new(),
        assistant: false,
        continues: None,
    };
    let session = Mutex::new(None);

    agent(&client, start, |event| match event {
        AgentEvent::Attached { session: attached } => {
            *session.lock().expect("kept") = Some(attached.id);
            None
        }
        AgentEvent::TurnDone { .. } => session.lock().expect("kept").clone(),
        _ => None,
    })
    .await
}

fn named<'a>(machines: &'a [Value], name: &str) -> Option<&'a Value> {
    machines.iter().find(|machine| machine["name"] == name)
}

fn online(machines: &[Value], name: &str) -> bool {
    named(machines, name).is_some_and(|machine| machine["online"] == true)
}

#[tokio::test]
async fn it_joins_a_desktops_mesh_as_a_desktop() {
    let desktop = Desktop::new().await;
    let mut web = Web::start().await;
    let id = desktop.pair(&mut web).await;
    let joined = desktop
        .mesh
        .devices()
        .into_iter()
        .find(|status| status.device.id == id)
        .expect("a member");

    assert_eq!(joined.device.kind, DeviceKind::Desktop);
    assert_eq!(joined.device.name, NAME);
    assert!(!desktop.mesh.is_observer(id));
    web.machines(|machines| online(machines, DESKTOP)).await;
}

/// Speaks MCP with the server the agent was given, as an agent does.
async fn mcp(web: &Web) -> Value {
    let asked = std::fs::read_to_string(web.folders.root.path().join("home/agent-session.json"))
        .expect("the agent opened a session");
    let asked: Value = serde_json::from_str(&asked).expect("JSON");
    let beep = asked["params"]["mcpServers"]
        .as_array()
        .expect("MCP servers")
        .iter()
        .find(|server| server["name"] == "beep")
        .expect("the Beep server");
    let command = beep["command"].as_str().expect("a command");
    assert_eq!(command, env!("CARGO_BIN_EXE_beep-web"));
    let args = beep["args"].as_array().expect("args");
    let env = beep["env"].as_array().expect("env");
    let mut server = tokio::process::Command::new(command)
        .args(args.iter().filter_map(Value::as_str))
        .env_clear()
        .envs(
            env.iter()
                .filter_map(|var| Some((var["name"].as_str()?, var["value"].as_str()?))),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("the server starts");
    let mut stdin = server.stdin.take().expect("piped");
    let mut lines = tokio::io::BufReader::new(server.stdout.take().expect("piped")).lines();

    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "list_machines", "arguments": {}}}),
    ] {
        stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .expect("sent");
    }

    timeout(LIMIT, async {
        loop {
            let line = lines
                .next_line()
                .await
                .expect("read")
                .expect("the server answers");
            let message: Value = serde_json::from_str(&line).expect("JSON");

            if message["id"] == 2 {
                return message;
            }
        }
    })
    .await
    .expect("in time")
}

#[tokio::test]
async fn an_agent_in_it_can_call_the_beep_tools() {
    let desktop = Desktop::new().await;
    let mut web = Web::start().await;
    let id = desktop.pair(&mut web).await;
    let work = TempDir::new().expect("a folder");
    started(&desktop, id, work.path()).await;

    let listed = mcp(&web).await;

    assert!(
        !listed["result"]["isError"].as_bool().unwrap_or(false),
        "{listed}"
    );
    let text = listed["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains(NAME) && text.contains(DESKTOP), "{text}");
}

#[tokio::test]
async fn stopping_it_keeps_the_mesh_and_the_open_sessions() {
    let desktop = Desktop::new().await;
    let mut web = Web::start().await;
    let id = desktop.pair(&mut web).await;
    let work = TempDir::new().expect("a folder");
    let session = started(&desktop, id, work.path()).await;

    web.restart().await;

    web.machines(|machines| online(machines, DESKTOP)).await;
    until(&desktop.mesh, |mesh| {
        mesh.code_hosts()
            .iter()
            .any(|host| host.device.id == id && host.online)
    })
    .await;
    assert_eq!(desktop.mesh.devices().len(), 2);
    let client = PeerClient::over(desktop.mesh.clone(), id);
    // It opens again in the background: until then the node knows no such session.
    timeout(LIMIT, async {
        while !open(&client, &session).await {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the session opens again");
}

/// Whether the node at `client` holds `session` open.
async fn open(client: &PeerClient, session: &SessionId) -> bool {
    let (mut tx, mut rx) = client.open("opencode/1").await.expect("opencode/1 opens");
    let attach = AgentRequest::Attach {
        session: session.clone(),
    };
    tx.send(&attach).await.expect("sent");

    matches!(
        rx.recv::<AgentEvent>().await,
        Ok(Some(AgentEvent::Attached { session: found })) if found.id == *session
    )
}

#[tokio::test]
async fn a_second_server_on_one_data_folder_is_refused() {
    let web = Web::start().await;
    let mut second =
        tokio::process::Command::from(program(&web.folders, SocketAddr::from(([127, 0, 0, 1], 0))));
    second.kill_on_drop(true);

    let ended = timeout(LIMIT, second.output())
        .await
        .expect("it gives up")
        .expect("it ran");

    let said = String::from_utf8_lossy(&ended.stderr);
    assert!(!ended.status.success(), "{said}");
    assert!(said.contains("Another beep-web already runs on"), "{said}");
}

/// A request to `/mcp` in the form of `version`, and the message that answers it.
async fn asked(
    browser: &Browser,
    token: &str,
    version: &str,
    method: &str,
    mut params: Value,
) -> Value {
    let mut request = browser
        .client
        .post(format!("http://{}/mcp", browser.address))
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream");
    if version == "2026-07-28" {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        });
        request = request.header("mcp-method", method);
        if let Some(name) = params["name"].as_str() {
            request = request.header("mcp-name", name);
        }
    }
    if method != "initialize" {
        request = request.header("mcp-protocol-version", version);
    }
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let answer = timeout(LIMIT, async {
        let answer = request.json(&body).send().await.expect("an answer");
        let status = answer.status();
        let text = answer.text().await.expect("a body");
        assert_eq!(status, 200, "{method}: {text}");
        text
    })
    .await
    .expect("in time");
    let message = answer
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .find_map(|data| serde_json::from_str::<Value>(data).ok())
        .unwrap_or_else(|| panic!("no message: {answer}"));

    message
        .get("result")
        .unwrap_or_else(|| panic!("{message}"))
        .clone()
}

/// The text a tool gave, and whether it is an error.
async fn tool(browser: &Browser, token: &str, name: &str, args: Value) -> (bool, String) {
    let params = json!({ "name": name, "arguments": args });
    let result = asked(browser, token, "2026-07-28", "tools/call", params).await;
    let text = result["content"][0]["text"].as_str().expect("text");

    (result["isError"] == true, text.to_owned())
}

#[tokio::test]
async fn an_assistant_removes_a_project_and_leaves_its_files() {
    let mut web = Web::start().await;
    let token = web.assistant("control").await;
    let (_, machines) = tool(&web.browser, &token, "list_machines", json!({})).await;
    let machines: Vec<Value> = serde_json::from_str(&machines).expect("JSON");
    let id = &named(&machines, NAME).expect("the web")["id"];
    let create = json!({ "name": "notes", "repository": null, "machineIds": [id] });
    let created = web.call("create_project", create).await.expect("created");

    let remove = json!({ "project": created["project"] });
    let (failed, removed) = tool(&web.browser, &token, "projects_remove", remove.clone()).await;
    assert!(!failed, "{removed}");
    // The assistant's copy of the mesh hears of it a moment later.
    timeout(LIMIT, async {
        let list = || tool(&web.browser, &token, "list_projects", json!({}));
        while list().await != (false, "[]".to_owned()) {}
    })
    .await
    .expect("the project leaves the list");
    assert!(web.folders.root.path().join("home/notes/.git").exists());

    let (failed, why) = tool(&web.browser, &token, "projects_remove", remove).await;
    assert!(failed && why.contains("There is no project"), "{why}");
}

#[tokio::test]
async fn an_assistant_uses_the_mesh_as_far_as_it_was_allowed() {
    let desktop = Desktop::new().await;
    let mut web = Web::start().await;
    let at = web.browser.local();
    // Its companion is out of the way of the join, and its grant ends with the mesh.
    let early = web.assistant("read").await;
    let (failed, machines) = tool(&web.browser, &early, "list_machines", json!({})).await;
    assert!(!failed && machines.contains(NAME), "{machines}");
    let id = desktop.pair(&mut web).await;
    assert_eq!(web.browser.call_mcp(&at, &early).await, 401);

    let read = web.assistant("read").await;
    let hello = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": { "name": "test", "version": "1" },
    });
    let hello = asked(&web.browser, &read, "2025-06-18", "initialize", hello).await;
    assert_eq!(hello["protocolVersion"], "2025-06-18");
    let listed = asked(&web.browser, &read, "2025-06-18", "tools/list", json!({})).await;
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"list_machines") && names.contains(&"beep_settings"));
    assert!(!names.contains(&"remote_run") && !names.contains(&"start_agent"));
    let (failed, machines) = tool(&web.browser, &read, "list_machines", json!({})).await;
    assert!(!failed && machines.contains(DESKTOP), "{machines}");
    let create = json!({ "name": "notes", "repository": null, "machineIds": [id.to_string()] });
    let created = web.call("create_project", create).await.expect("created");
    let checkout = web.folders.root.path().join("home/notes");
    std::fs::write(checkout.join("notes.txt"), "first line\n").expect("written");
    let file = json!({ "project": created["project"], "path": "notes.txt" });
    let (failed, text) = tool(&web.browser, &read, "read_file", file).await;
    assert!(!failed && text == "first line\n", "{text}");
    let run = json!({ "machine": NAME, "command": "true" });
    let (failed, why) = tool(&web.browser, &read, "remote_run", run).await;
    assert!(failed && why.contains("allow Control"), "{why}");

    let control = web.assistant("control").await;
    let start = json!({
        "machine": NAME, "project": created["project"], "harness": "opencode",
        "model": "default", "prompt": "go",
    });
    let (failed, started) = tool(&web.browser, &control, "start_agent", start).await;
    assert!(!failed, "{started}");
    let started: Value = serde_json::from_str(&started).expect("JSON");
    let session = json!({ "machine": NAME, "session": started["id"] });
    let (failed, settled) = tool(&web.browser, &control, "wait_for_session", session).await;
    assert!(!failed && settled.contains("Idle"), "{settled}");

    // Removed on the desktop while a call runs: the call ends, and so does the grant.
    until(&desktop.mesh, |mesh| {
        mesh.devices()
            .iter()
            .any(|status| status.device.name == "Assistants" && mesh.is_companion(status.device.id))
    })
    .await;
    let companion = desktop
        .mesh
        .devices()
        .into_iter()
        .find(|status| status.device.name == "Assistants")
        .expect("the companion")
        .device
        .id;
    assert_ne!(companion, id);
    let browser = Browser::new(web.browser.address);
    let token = control.clone();
    let held = tokio::spawn(async move {
        let run = json!({ "machine": NAME, "command": "sleep 30" });
        tool(&browser, &token, "remote_run", run).await
    });
    web.said("calls remote_run").await;
    desktop.mesh.remove(companion).await.expect("removed");
    let (failed, why) = held.await.expect("it ends");
    assert!(failed, "{why}");
    web.said("the Assistants device was removed from the mesh")
        .await;
    assert_eq!(web.browser.call_mcp(&at, &control).await, 401);

    // `reset-login` with the server stopped cannot reach the mesh: the next start takes the
    // companion out.
    let last = web.assistant("read").await;
    let (failed, machines) = tool(&web.browser, &last, "list_machines", json!({})).await;
    assert!(!failed, "{machines}");
    let assistants = |mesh: &Mesh| {
        mesh.devices()
            .iter()
            .any(|status| status.device.name == "Assistants")
    };
    until(&desktop.mesh, assistants).await;
    web.stop().await;
    let mut reset = tokio::process::Command::from(program(&web.folders, web.folders.udp));
    reset.arg("reset-login").kill_on_drop(true);
    let reset = timeout(LIMIT, reset.output())
        .await
        .expect("in time")
        .expect("it ran");
    assert!(reset.status.success(), "{reset:?}");
    web.spawn().await;
    until(&desktop.mesh, |mesh| !assistants(mesh)).await;
}

/// The files of a zip, by name.
fn unzipped(bytes: Vec<u8>) -> Vec<(String, String)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("a zip");

    (0..zip.len())
        .map(|at| {
            let mut file = zip.by_index(at).expect("an entry");
            let mut text = String::new();
            file.read_to_string(&mut text).expect("text");

            (file.name().expect("a name").into_owned(), text)
        })
        .collect()
}

#[tokio::test]
async fn a_report_and_the_log_hold_no_login_secret() {
    let (sent, mut received) = mpsc::unbounded_channel();
    let receiver = axum::Router::new().route(
        "/v1/reports",
        axum::routing::post(move |body: bytes::Bytes| async move {
            sent.send(body.to_vec()).expect("the test waits");
            rmp_serde::to_vec(&Receipt {
                reference: "R-TEST".into(),
            })
            .expect("a receipt")
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let url = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move { axum::serve(listener, receiver).await });
    let mut folders = Folders::new();
    folders.env.push(("BEEP_REPORT_URL", url));
    let mut web = Web::start_in(folders).await;
    let token = web.assistant("read").await;
    let session = web.cookie.split_once('=').expect("a cookie").1.to_owned();
    let secrets = [
        PASSWORD,
        session.as_str(),
        token.as_str(),
        "setup code",
        "Setup code",
    ];

    let draft = web
        .call("report_collect", json!({ "period": "today" }))
        .await
        .expect("collected");
    assert_eq!(draft["manifest"]["app"], "web", "{draft}");
    let answer = web
        .call("report_send", json!({ "draft": draft, "text": "it broke" }))
        .await
        .expect("sent");
    assert_eq!(answer["reference"], "R-TEST");

    let report = unzipped(received.recv().await.expect("received"));
    // A downloaded log is redacted as a report is.
    let logs = web.folders.data().join("logs");
    std::fs::write(logs.join("beep.2000-01-01.log"), "api_key=sk-not-a-key\n").expect("a log");
    let (name, log) = web.download("open_log", json!({})).await;
    assert_eq!(name, "beep-web.log");
    let log = String::from_utf8(log).expect("text");
    let logged = report
        .iter()
        .find(|(name, _)| name.ends_with("/log.txt"))
        .expect("its log");

    for text in [&log, &logged.1] {
        assert!(text.contains("Beep web listens on"), "{text}");
    }
    assert!(log.contains("api_key=[redacted]"), "{log}");
    for (name, text) in report.iter().chain([&(name, log.clone())]) {
        for secret in secrets {
            assert!(!text.contains(secret), "{name} holds {secret}");
        }
    }
}

#[tokio::test]
async fn a_folder_downloads_as_a_zip_with_nothing_from_outside_it() {
    let desktop = Desktop::new().await;
    let mut web = Web::start().await;
    let id = desktop.pair(&mut web).await;
    let root = web.folders.root.path().join("home/work");
    let outside = web.folders.root.path().join("tmp/outside");
    std::fs::create_dir_all(root.join("top/nested")).expect("made");
    std::fs::create_dir_all(&outside).expect("made");
    std::fs::write(root.join("top/nested/file.txt"), "inside").expect("written");
    std::fs::write(outside.join("secret.txt"), "outside").expect("written");
    symlink(outside.join("secret.txt"), root.join("top/link.txt")).expect("linked");
    symlink(&outside, root.join("top/nested/folder")).expect("linked");
    // The node reads a folder a session works in.
    started(&desktop, id, &root).await;

    // Asked for by name, the machine refuses to read through the link.
    let link = json!({ "machineId": id, "root": root, "path": "top/link.txt" });
    let refused = web
        .call("agent_tree_save", link)
        .await
        .expect_err("refused");
    assert!(refused.contains("leads outside"), "{refused}");
    // A save that stops halfway leaves nothing.
    let half = json!({ "machineId": id, "root": root, "paths": ["top", "missing"] });
    web.call("agent_tree_save_many", half)
        .await
        .expect_err("no such file");
    let save = json!({ "machineId": id, "root": root, "paths": ["top"] });
    let (name, bytes) = web.download("agent_tree_save_many", save).await;

    assert_eq!(name, "Files.zip");
    let mut files = unzipped(bytes);
    files.sort();
    assert_eq!(
        files,
        [
            ("top/".to_owned(), String::new()),
            ("top/nested/".to_owned(), String::new()),
            ("top/nested/file.txt".to_owned(), "inside".to_owned()),
        ]
    );
    let saves = web.folders.data().join("cache/downloads");
    assert_eq!(std::fs::read_dir(&saves).expect("saves").count(), 0);
}
