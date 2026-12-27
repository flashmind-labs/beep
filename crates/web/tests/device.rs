//! `beep-web` run as its own program, on a home and a data folder of its own, as a device of a
//! mesh with desktops and nodes made here. The devices talk on loopback alone: a test build of
//! the program binds `BEEP_TEST_BIND` with no relay and no discovery, and with
//! `BEEP_TEST_NO_INSTALLS` it fetches no tool from the network.
#![cfg(unix)]

mod common;
#[path = "../../app/src/tests/scratch_home.rs"]
mod scratch_home;

use beep_mesh::{DeviceKind, JOIN_ALPN, JoinTicket, Mesh, PEER_ALPN, PeerClient, transport_config};
use beep_node::link::{Offers, mount, peers::Peers};
use beep_proto::SessionId;
use beep_proto::node::{
    agent::{Event as AgentEvent, Request as AgentRequest},
    tools::{self, Approved, Reply as ToolReply, Request as ToolRequest, Tool},
};
use beep_proto::watched;
use common::{Browser, Page};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, SecretKey, TransportAddr,
    address_lookup::memory::MemoryLookup, endpoint::presets, protocol::Router,
};
use iroh_tickets::Ticket;
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt},
    sync::mpsc,
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(40);
const NAME: &str = "web-box";
/// The other desktop, by a name that is no kind of device.
const DESKTOP: &str = "studio-box";

/// An `opencode`, which speaks ACP itself, so the node installs nothing for it. It ends each
/// turn at once and keeps how its sessions were opened.
const AGENT: &str = r#"#!/bin/sh
[ "$1" = acp ] || { echo 1.0.0; exit 0; }
reply() {
    id=$(printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"
}
while read -r line; do
    case "$line" in
    *'"method":"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    *'"method":"session/new"'*)
        printf '%s\n' "$line" > "$HOME/agent-session.json"
        reply '{"sessionId":"s"}' ;;
    *'"method":"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"method":'*'"id":'*|*'"id":'*'"method":'*) reply '{}' ;;
    esac
done
"#;

/// The folders of a `beep-web`, kept over its restarts, and the address its mesh is on: any
/// port at first, the one it said from then on.
struct Folders {
    root: TempDir,
    udp: SocketAddr,
}

impl Folders {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a folder");

        for folder in ["home", "bin", "tmp", "assets", "projects", "elsewhere"] {
            std::fs::create_dir_all(root.path().join(folder)).expect("made");
        }

        for page in [
            "web.html",
            "login.html",
            "bridge.js",
            "login.js",
            "center.js",
        ] {
            std::fs::write(root.path().join("assets").join(page), "web").expect("written");
        }
        let agent = root.path().join("bin/opencode");
        std::fs::write(&agent, AGENT).expect("written");
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).expect("made");
        let udp = SocketAddr::from(([127, 0, 0, 1], 0));

        Self { root, udp }
    }

    /// On Linux longer than a Unix socket's address holds. Elsewhere such a folder is not
    /// served.
    fn data(&self) -> PathBuf {
        let name = if cfg!(target_os = "linux") {
            "data-".repeat(24)
        } else {
            "data".to_owned()
        };

        self.root.path().join(name)
    }
}

/// A running `beep-web` and a browser logged in to it.
struct Web {
    child: tokio::process::Child,
    folders: Folders,
    browser: Browser,
    cookie: String,
    page: Page,
    calls: u64,
    /// The call that has the page told of changes to the machines, once one does.
    watch: Option<u64>,
    log: Arc<Mutex<String>>,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.start_kill();

        if std::thread::panicking() {
            eprintln!("--- beep-web ---\n{}", self.log.lock().expect("the log"));
        }
    }
}

/// `beep-web` on `folders`, with its mesh bound to `udp`.
fn program(folders: &Folders, udp: SocketAddr) -> Command {
    let root = folders.root.path();
    let mut command = Command::new(env!("CARGO_BIN_EXE_beep-web"));
    command
        .env_clear()
        .env("HOME", root.join("home"))
        .env("SHELL", "/bin/sh")
        .env("TMPDIR", root.join("tmp"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("BEEP_WEB_DATA", folders.data())
        .env("BEEP_WEB_LISTEN", "127.0.0.1:0")
        .env("BEEP_WEB_ASSETS", root.join("assets"))
        .env("BEEP_WEB_NAME", NAME)
        .env("BEEP_WEB_PROJECTS", root.join("projects"))
        .env("BEEP_TEST_BIND", udp.to_string())
        .env("BEEP_TEST_NO_INSTALLS", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    command
}

/// The program, listening, with the setup code when it has no password.
async fn run(
    folders: &mut Folders,
) -> (
    tokio::process::Child,
    SocketAddr,
    Option<String>,
    Arc<Mutex<String>>,
) {
    let mut child = tokio::process::Command::from(program(folders, folders.udp))
        .kill_on_drop(true)
        .spawn()
        .expect("beep-web starts");
    let stderr = child.stderr.take().expect("piped");
    let log = Arc::new(Mutex::new(String::new()));
    let kept = log.clone();
    let (lines, mut read) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut said = tokio::io::BufReader::new(stderr).lines();
        while let Ok(Some(line)) = said.next_line().await {
            let mut log = kept.lock().expect("the log");
            log.push_str(&line);
            log.push('\n');
            let _ = lines.send(line);
        }
    });

    let has_password = folders.data().join("login.sqlite").exists();
    let (mut address, mut code, mut udp) = (None, None, None);
    timeout(LIMIT, async {
        while address.is_none() || udp.is_none() || (code.is_none() && !has_password) {
            let line = read.recv().await.unwrap_or_else(|| {
                panic!("beep-web ended:\n{}", log.lock().expect("the log"));
            });

            if let Some((_, at)) = line.split_once("test bind ") {
                udp = at.split_whitespace().next().and_then(|at| at.parse().ok());
            }
            if let Some((_, at)) = line.split_once("Beep web listens on ") {
                address = at.split_whitespace().next().and_then(|at| at.parse().ok());
            }
            if let Some((_, given)) = line.split_once("use the setup code: ") {
                code = Some(given.trim().to_owned());
            }
        }
    })
    .await
    .expect("it listens");
    folders.udp = udp.expect("its mesh's address");

    (child, address.expect("an address"), code, log)
}

impl Web {
    async fn start() -> Self {
        Self::start_in(Folders::new()).await
    }

    async fn start_in(mut folders: Folders) -> Self {
        let (child, address, code, log) = run(&mut folders).await;
        let browser = Browser::new(address);
        let answer = browser.set_up_with(&code.expect("a setup code")).await;
        let cookie = answer.cookie("beep_session");
        let page = browser.page(&cookie).await;

        Self {
            child,
            folders,
            browser,
            cookie,
            page,
            calls: 0,
            watch: None,
            log,
        }
    }

    /// SIGTERM, then the same folders again.
    async fn restart(&mut self) {
        let pid = self.child.id().expect("it runs").to_string();
        let asked = Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .expect("kill runs");
        assert!(asked.success());
        let ended = timeout(LIMIT, self.child.wait())
            .await
            .expect("it stops")
            .expect("waited");
        assert!(ended.success(), "{ended}");

        let (child, address, _, log) = run(&mut self.folders).await;
        self.child = child;
        self.log = log;
        self.browser = Browser::new(address);
        self.page = self.browser.page(&self.cookie).await;
        self.calls = 0;
        self.watch = None;
    }

    /// The page runs a command.
    async fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        self.calls += 1;
        self.page.call(self.calls, name, args).await;
        let (ok, value) = self.page.answer(self.calls).await;

        if ok {
            Ok(value.json())
        } else {
            Err(value.json().to_string())
        }
    }

    /// The machines the page lists, once `ready` holds of them: listed again each time the
    /// page is told they changed.
    async fn machines(&mut self, ready: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        if self.watch.is_none() {
            self.calls += 1;
            self.watch = Some(self.calls);
            let watch = json!({
                "id": "00000000-0000-4000-8000-000000000001",
                "topics": [{ "machine": null, "topic": "machines" }],
                "onEvent": "__CHANNEL__:1",
                "since": null,
            });
            self.page.call(self.calls, "mesh_watch", watch).await;
        }
        let mut last = Value::Null;
        let found = timeout(LIMIT, async {
            loop {
                self.calls += 1;
                self.page.call(self.calls, "list_machines", json!({})).await;
                // A change told before the answer may be one the answer does not hold.
                let mut changed = false;
                loop {
                    let frame = self.page.next().await;
                    match frame[0].number() {
                        2 => changed = true,
                        kind @ (0 | 1) if frame[2].number() == self.calls => {
                            assert_eq!(kind, 0, "{frame:?}");
                            last = frame[3].json();
                            break;
                        }
                        _ => {}
                    }
                }
                let machines = last.as_array().expect("machines");

                if ready(machines) {
                    return machines.clone();
                }
                while !changed {
                    changed = self.page.next().await[0].number() == 2;
                }
            }
        })
        .await;

        found.unwrap_or_else(|_| panic!("the machines never came: {last}"))
    }

    async fn join(&mut self, ticket: &str) -> Result<Value, String> {
        self.call("mesh_join", json!({ "ticket": ticket })).await
    }
}

async fn bind(lookup: Option<MemoryLookup>) -> Endpoint {
    let builder = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .transport_config(transport_config())
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .expect("loopback");
    let builder = match lookup {
        Some(lookup) => builder.address_lookup(lookup),
        None => builder,
    };

    builder.bind().await.expect("the endpoint binds")
}

/// A desktop of its own mesh, made here.
struct Desktop {
    mesh: Mesh,
    router: Router,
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
            router,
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

async fn until(mesh: &Mesh, ok: impl Fn(&Mesh) -> bool) {
    let mut updates = mesh.updates();
    timeout(LIMIT, async {
        loop {
            watched::read_and_update(&mut updates, |_| ());

            if ok(mesh) {
                return;
            }
            updates.changed().await.expect("the mesh is alive");
        }
    })
    .await
    .expect("the condition came true in time");
}

/// A node or companion that joins with `ticket`, which a page of `web` made.
async fn joins(web: &Folders, ticket: &str, name: &str) -> (Mesh, Peers, Router, TempDir) {
    let short = beep_mesh::ShortTicket::parse(ticket).expect("a short ticket");
    let lookup = MemoryLookup::new();
    lookup.add_endpoint_info(EndpointAddr::from_parts(
        short.desktop,
        [TransportAddr::Ip(web.udp)],
    ));
    let dir = TempDir::new().expect("a folder");
    let endpoint = bind(Some(lookup)).await;
    let invite: beep_mesh::Invitation = ticket.parse().expect("an invitation");
    let mesh = Mesh::join(dir.path(), endpoint.clone(), invite, name)
        .await
        .expect("joins the web's mesh");
    let peers = Peers::new(Offers::default().bound(&endpoint, dir.path(), name)).await;
    peers.install(mesh.clone());
    let router = mount(&peers, Router::builder(endpoint)).spawn();

    (mesh, peers, router, dir)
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

#[tokio::test]
async fn it_runs_an_agent_for_another_device() {
    let desktop = Desktop::new().await;
    // Turned off, as `state.json` keeps it: the web version is lent all the same.
    let folders = Folders::new();
    std::fs::create_dir_all(folders.data()).expect("made");
    std::fs::write(folders.data().join("state.json"), r#"{"mac_on":false}"#).expect("written");
    let mut web = Web::start_in(folders).await;
    let id = desktop.pair(&mut web).await;
    let view = web
        .call("set_mac_control", json!({ "enabled": false }))
        .await;
    let view = view.expect("answered");
    assert_eq!(
        (&view["enabled"], &view["always_on"]),
        (&json!(true), &json!(true))
    );

    let work = TempDir::new().expect("a folder");
    started(&desktop, id, work.path()).await;
}

#[tokio::test]
async fn it_can_start_a_mesh_and_invite_a_node() {
    let mut web = Web::start().await;
    let ticket = web
        .call("mesh_invite", json!({ "kind": "Node", "temporary": false }))
        .await
        .expect("a ticket");
    let token = ticket["token"].as_str().expect("a token");
    let (mesh, _peers, _router, _dir) = joins(&web.folders, token, "build-box").await;

    let machines = web.machines(|machines| online(machines, "build-box")).await;
    assert!(named(&machines, NAME).is_some(), "{machines:?}");
    let joined = mesh
        .devices()
        .into_iter()
        .find(|status| status.device.id == mesh.me())
        .expect("itself");
    assert_eq!(joined.device.kind, DeviceKind::Node);
    assert!(
        mesh.devices()
            .iter()
            .any(|status| status.device.name == NAME && status.device.kind == DeviceKind::Desktop)
    );
}

#[tokio::test]
async fn a_companion_lists_projects_through_it_with_no_other_desktop_online() {
    let mut web = Web::start().await;
    // A checkout on the web's machine, which is a project there is to list.
    let checkout = web.folders.root.path().join("projects/lantern");
    let git = |args: &[&str]| {
        let made = Command::new("git")
            .env_clear()
            .env("HOME", web.folders.root.path().join("home"))
            .env("PATH", "/usr/bin:/bin")
            .args(args)
            .status()
            .expect("git runs");
        assert!(made.success());
    };
    let folder = checkout.to_str().expect("a path");
    git(&["init", "--quiet", folder]);
    git(&[
        "-C",
        folder,
        "remote",
        "add",
        "origin",
        "https://example.com/acme/lantern.git",
    ]);
    let ticket = web
        .call(
            "mesh_invite",
            json!({ "kind": "Node", "temporary": false, "companion": true }),
        )
        .await
        .expect("a ticket");
    let token = ticket["token"].as_str().expect("a token");
    let (mesh, _peers, _router, _dir) = joins(&web.folders, token, "assistant").await;
    until(&mesh, |mesh| {
        mesh.devices()
            .iter()
            .any(|status| status.device.name == NAME && status.online)
    })
    .await;
    let desktop = mesh
        .devices()
        .into_iter()
        .find(|status| status.device.name == NAME)
        .expect("the web");
    let id = desktop.device.id;
    // What a companion looks for when it wants a desktop: here the web is the only one.
    let desktops: Vec<_> = mesh
        .devices()
        .into_iter()
        .filter(|status| status.device.kind == DeviceKind::Desktop && status.online)
        .filter(|status| !mesh.is_observer(status.device.id))
        .map(|status| status.device.id)
        .collect();
    assert_eq!(desktops, [id]);

    let request = ToolRequest {
        session: SessionId::from("companion"),
        tool: Tool::Projects,
        args: json!({ "action": "found" }).to_string(),
        approved: Approved::No,
    };
    let text = asked(&PeerClient::over(mesh, id), &request).await;
    let listed: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(listed["problems"], json!([]), "{text}");
    assert_eq!(listed["found"][0]["name"], "acme/lantern", "{text}");
}

/// The tool's answer to `request`. Two devices that just met may still be settling their
/// links, and a call then fails on its way. The companion gives that error to its agent, and
/// its next call dials again: so does this.
async fn asked(client: &PeerClient, request: &ToolRequest) -> String {
    let reply: ToolReply = timeout(LIMIT, async {
        loop {
            match client.call_within(LIMIT, tools::PROTOCOL, request).await {
                Err(e) if e.is_transport() => tokio::time::sleep(Duration::from_millis(100)).await,
                reply => return reply.expect("the web answers"),
            }
        }
    })
    .await
    .expect("the links settle");
    let ToolReply::Done { text, failed } = reply else {
        panic!("{reply:?}");
    };
    assert!(!failed, "{text}");

    text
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
async fn a_join_that_fails_says_why_and_can_be_tried_again() {
    let desktop = Desktop::new().await;
    let mut web = Web::start().await;
    let expired = desktop.ticket(DeviceKind::Desktop, Duration::ZERO).await;
    let said = web.join(&expired).await.expect_err("expired");
    assert!(said.contains("expired"), "{said}");

    let used = desktop.ticket(DeviceKind::Desktop, LIMIT).await;
    let _other = joins_desktop(&used).await;
    let said = web.join(&used).await.expect_err("used");
    assert!(said.contains("already used"), "{said}");

    let gone = Desktop::new().await;
    let unanswered = gone.ticket(DeviceKind::Desktop, LIMIT).await;
    gone.router.shutdown().await.expect("closed");
    let said = web.join(&unanswered).await.expect_err("no answer");
    assert!(said.contains("No answer"), "{said}");

    desktop.pair(&mut web).await;
}

#[tokio::test]
async fn reset_login_reaches_it_in_a_long_data_folder() {
    let web = Web::start().await;

    let reset = tokio::process::Command::new(env!("CARGO_BIN_EXE_beep-web"))
        .arg("reset-login")
        .env_clear()
        .env("BEEP_WEB_DATA", web.folders.data())
        .output()
        .await
        .expect("it runs");

    let said = String::from_utf8_lossy(&reset.stdout);
    assert!(said.contains("Setup code: "), "{said}");
    // Only the running server ends the sessions at once.
    let refused = web.browser.connect(&web.browser.local(), &web.cookie).await;
    assert_eq!(refused.err(), Some(401));
}

/// With beep-node's `cli` feature on, the program starts itself to keep its terminals.
#[tokio::test]
async fn a_terminal_of_its_own_runs_a_command() {
    let mut web = Web::start().await;
    web.call("mesh_invite", json!({ "kind": "Node", "temporary": false }))
        .await
        .expect("a mesh");
    let machines = web.machines(|machines| online(machines, NAME)).await;
    let id = &named(&machines, NAME).expect("itself")["id"];
    let work = TempDir::new().expect("a folder");

    let terminal = json!({ "project": "", "machineId": id, "name": "", "cwd": work.path(),
        "command": "echo ran >out && sleep 60", "cols": 80, "rows": 24 });
    let opened = web
        .call("terminal_open", json!({ "terminal": terminal }))
        .await
        .expect("a terminal");

    timeout(LIMIT, async {
        while std::fs::read_to_string(work.path().join("out"))
            .ok()
            .as_deref()
            != Some("ran\n")
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the command ran");
    // The host that keeps terminals ends by itself once it has none.
    web.call("terminal_close", json!({ "id": opened["id"] }))
        .await
        .expect("closed");
}

#[tokio::test]
async fn projects_go_where_the_host_says_until_the_user_chooses() {
    let mut web = Web::start().await;
    web.call("mesh_invite", json!({ "kind": "Node", "temporary": false }))
        .await
        .expect("a mesh");
    let machines = web.machines(|machines| online(machines, NAME)).await;
    let id = named(&machines, NAME).expect("itself")["id"].clone();
    let root = web.folders.root.path().to_owned();
    let asked = json!({ "machineId": id });

    let first = web.call("machine_search", asked.clone()).await;
    assert_eq!(first, Ok(json!(root.join("projects"))));

    let chosen = json!({ "machineId": id, "search": root.join("elsewhere") });
    web.call("set_machine_search", chosen).await.expect("saved");
    web.restart().await;
    web.machines(|machines| online(machines, NAME)).await;

    let kept = web.call("machine_search", asked).await;
    assert_eq!(kept, Ok(json!(root.join("elsewhere"))));
}

/// Spends a ticket a desktop minted.
async fn joins_desktop(ticket: &str) -> (Mesh, TempDir) {
    let dir = TempDir::new().expect("a folder");
    let invite: beep_mesh::Invitation = ticket.parse().expect("an invitation");
    let mesh = Mesh::join(dir.path(), bind(None).await, invite, "laptop")
        .await
        .expect("joins");

    (mesh, dir)
}

#[tokio::test]
async fn reading_the_settings_makes_no_folder() {
    let mut web = Web::start().await;
    let saves = web.folders.data().join("cache/downloads");
    let folders = || std::fs::read_dir(&saves).map_or(0, |entries| entries.count());

    for _ in 0..3 {
        let settings = web.call("settings", json!({})).await.expect("read");
        let folder = settings["save_folder"].as_str().expect("a folder");
        assert!(folder.ends_with("Downloads"), "{folder}");
    }
    assert_eq!(folders(), 0);

    // A save makes its own.
    let export = json!({ "name": "chart", "kind": "svg", "data": "PHN2Zy8+" });
    for saved in 1..=2 {
        let path = web
            .call("agent_preview_export", export.clone())
            .await
            .expect("saved");
        let path = PathBuf::from(path.as_str().expect("a path"));
        assert!(path.starts_with(&saves) && path.is_file(), "{path:?}");
        assert_eq!(folders(), saved);
    }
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

#[tokio::test]
async fn a_test_of_it_installs_no_tool() {
    let web = Web::start().await;

    let log = web.log.lock().expect("the log").clone();
    assert!(log.contains("tools are not installed"), "{log}");
}
