//! Real `beep-node` processes with no server, throwaway state folders and
//! relays off. The test process plays the desktop: it creates the mesh,
//! mints tickets and calls the nodes over `beep-peer/1`, the way the real
//! desktop does. A node cannot create a mesh, so none of these tests could
//! start one in a node.
//!
//! Waits ride on the nodes' log lines, the mesh's `updates()` and channels,
//! each under a generous outer timeout; nothing sleeps. Child processes use
//! two runtime workers so parallel tests do not start a pool per CPU.

#![cfg_attr(windows, allow(dead_code, unused_imports))]

use beep_mesh::{DeviceKind, JOIN_ALPN, JoinTicket, Key, Mesh, PEER_ALPN};
use beep_node::agents::{AgentKind, Parts, detect};
use beep_node::link::{Bound, Offers, peers::Peers};
use beep_node::machine::provision::Provision;
use beep_proto::SessionId;
use beep_proto::node::{
    LinkRx, LinkTx, Open, Opened,
    agent::{
        AlertKind, Detail, Entry, EntryKind, Event as AgentEvent, FollowSession, MovePhase,
        Request as AgentRequest, SESSION_FOLLOW_PROTOCOL, SESSIONS_PROTOCOL, SessionInfo,
        SessionUpdate, SessionsReply, SessionsRequest, Status,
    },
    device::{Reply as DeviceReply, Request as DeviceRequest},
    link,
    process::{Reply as ProcessReply, Request as ProcessRequest},
    shell::{Event as ShellEvent, PROTOCOL as SHELL, Request as ShellRequest},
    sign_in::{self, State as SignInState},
    status::{PROTOCOL as STATUS, Report},
    tools::{PROTOCOL as TOOLS, Reply, Request as ToolRequest, Tool},
};
use beep_proto::port::NODE_PORT;
use beep_proto::watched;
use beep_proto::{
    SecretText, Upload,
    node::{
        EnvSecret,
        mesh_state::{Credential, Place, SessionMove, StateValue, SyncSpec},
        sync::{PROTOCOL as SYNC, Reply as SyncReply, Request as SyncRequest},
        usage::SpendCursor,
    },
};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::presets, protocol::Router};
use iroh_tickets::Ticket;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::mpsc,
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(45);
const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
/// What the node logs once its control socket takes commands.
const READY: &str = "taking mesh commands";

/// A desktop-side or client-side member living in the test process.
struct Member {
    mesh: Mesh,
    _router: Router,
    _dir: TempDir,
}

impl Member {
    fn id(&self) -> EndpointId {
        self._router.endpoint().id()
    }
}

async fn bind(key: &SecretKey) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(key.clone())
        .transport_config(beep_mesh::transport_config())
        .bind()
        .await
        .expect("an endpoint binds")
}

fn router(endpoint: Endpoint, mesh: &Mesh) -> Router {
    let (peer, join) = mesh.protocols();
    Router::builder(endpoint)
        .accept(PEER_ALPN, peer)
        .accept(JOIN_ALPN, join)
        .spawn()
}

async fn desktop() -> Member {
    let key = SecretKey::generate();
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = bind(&key).await;
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .expect("the mesh is created");
    Member {
        _router: router(endpoint, &mesh),
        mesh,
        _dir: dir,
    }
}

/// A node-kind member in this process, to play another node.
async fn peer_node(from: &Member) -> Member {
    joined(&from.ticket(DeviceKind::Node).await, "other node").await
}

/// A member in this process that joined with `ticket`.
async fn joined(ticket: &JoinTicket, name: &str) -> Member {
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = bind(&SecretKey::generate()).await;
    let mesh = Mesh::join(dir.path(), endpoint.clone(), ticket, name)
        .await
        .expect("the member joins");
    Member {
        _router: router(endpoint, &mesh),
        mesh,
        _dir: dir,
    }
}

impl Member {
    async fn ticket(&self, kind: DeviceKind) -> JoinTicket {
        self.mesh
            .invite(kind, Duration::from_secs(3600))
            .await
            .expect("a ticket is minted")
    }

    /// Waits until `id` is online here, then returns the way to open streams to it.
    async fn reach(&self, id: EndpointId) -> Link {
        let mut updates = self.mesh.updates();
        timeout(LIMIT, async {
            loop {
                watched::read_and_update(&mut updates, |_| ());

                if self
                    .mesh
                    .devices()
                    .iter()
                    .any(|d| d.device.id == id && d.online)
                    && self.mesh.peer(id).is_some()
                {
                    return Link {
                        mesh: self.mesh.clone(),
                        id,
                    };
                }

                updates.changed().await.expect("the mesh is alive");
            }
        })
        .await
        .expect("the node came online in time")
    }
}

/// A member of the mesh, reached through `Mesh::open_bi`, which follows a
/// link that replaced the one it was handed.
struct Link {
    mesh: Mesh,
    id: EndpointId,
}

/// A `beep-node run` process: its folder, its fake home and its log lines.
struct Node {
    /// Kills the process when dropped.
    _child: Child,
    id: EndpointId,
    dir: TempDir,
    home: TempDir,
    lines: mpsc::UnboundedReceiver<String>,
    /// Every line logged so far.
    log: Vec<String>,
    /// Environment the process runs with besides the test's own.
    env: Vec<(&'static str, String)>,
}

#[derive(Default)]
struct Config {
    /// Environment variables for the process.
    env: Vec<(&'static str, String)>,
    agent: Option<(String, Vec<String>)>,
    name: Option<&'static str>,
    /// Folders the node shares for files and sync.
    files: Vec<PathBuf>,
    /// The UDP port to bind; random when unset.
    port: Option<u16>,
    /// Starts on an empty folder: no key and no settings written for it.
    fresh: bool,
}

impl Node {
    async fn start(config: Config) -> Self {
        let dir = TempDir::new().expect("a temp folder");
        let home = TempDir::new().expect("a temp folder");
        // The agents' stores exist, as on a machine that has run them.
        for store in [".claude/projects", ".codex/sessions", ".pi/agent/sessions"] {
            fs::create_dir_all(home.path().join(store)).expect("a store folder");
        }

        if config.fresh {
            let unknown = SecretKey::generate().public();
            let mut node = Self::run(dir, home, unknown, config.env).await;
            let key = fs::read(node.dir.path().join("key")).expect("the node made a key");
            node.id = SecretKey::from_bytes(&key.try_into().expect("32 bytes")).public();
            return node;
        }

        let key = SecretKey::generate();
        let key_file = dir.path().join("key");
        fs::write(&key_file, key.to_bytes()).expect("the key is written");
        restrict(&key_file);
        // A random port, so no node here takes the live service's.
        let mut settings =
            json!({ "name": config.name.unwrap_or("box-a"), "port": config.port.unwrap_or(0) });
        if !config.files.is_empty() {
            settings["files"] = json!(config.files);
        }

        if let Some((program, args)) = config.agent {
            settings["agents"] = json!([{ "name": "codex", "program": program, "args": args }]);
        }

        let text = toml::to_string(&toml::Value::try_from(settings).expect("settings are toml"))
            .expect("settings encode");
        fs::write(dir.path().join("node.toml"), text).expect("settings are written");

        Self::run(dir, home, key.public(), config.env).await
    }

    /// Stops the process; `Stopped::start` runs it again on the same folder.
    async fn stop(self) -> Stopped {
        let Self {
            mut _child,
            id,
            dir,
            home,
            env,
            ..
        } = self;
        _child.kill().await.expect("the node stops");
        Stopped { dir, home, id, env }
    }

    /// Stops the process and starts it again on the same folder.
    async fn restart(self) -> Self {
        let Self {
            mut _child,
            id,
            dir,
            home,
            env,
            ..
        } = self;
        _child.kill().await.expect("the node stops");
        Self::run(dir, home, id, env).await
    }

    async fn run(
        dir: TempDir,
        home: TempDir,
        id: EndpointId,
        env: Vec<(&'static str, String)>,
    ) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_beep-node"))
            .env("TOKIO_WORKER_THREADS", "2")
            // The system's programs only: the node would find and run the coding agents installed here.
            .env("PATH", SYSTEM_PATH)
            .envs(env.iter().map(|(name, value)| (name, value)))
            .arg("--dir")
            .arg(dir.path())
            .arg("run")
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("XDG_DATA_HOME", home.path().join("data"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("BEEP_NODE_TEST", "1")
            // The agents' session stores stay in the fake home.
            .env("CLAUDE_CONFIG_DIR", home.path().join(".claude"))
            .env("CODEX_HOME", home.path().join(".codex"))
            .env(
                "PI_CODING_AGENT_SESSION_DIR",
                home.path().join(".pi/agent/sessions"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("the node starts");
        let stderr = child.stderr.take().expect("stderr is piped");
        let (send, lines) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();

            while let Ok(Some(line)) = reader.next_line().await {
                if send.send(line).is_err() {
                    return;
                }
            }
        });
        let mut node = Self {
            _child: child,
            id,
            dir,
            home,
            lines,
            log: Vec::new(),
            env,
        };
        node.logged(READY).await;
        node
    }

    /// Waits for a log line containing `text`.
    async fn logged(&mut self, text: &str) -> String {
        timeout(LIMIT, async {
            while let Some(line) = self.lines.recv().await {
                self.log.push(line.clone());

                if line.contains(text) {
                    return line;
                }
            }

            panic!("the node ended before logging {text:?}");
        })
        .await
        .unwrap_or_else(|_| {
            let tail: Vec<_> = self.log.iter().rev().take(40).rev().collect();
            panic!("the node did not log {text:?} in time; it logged {tail:#?}")
        })
    }

    /// `beep-node mesh join -`, with the ticket on stdin.
    async fn join(&self, ticket: &JoinTicket) {
        self.join_with(ticket, &[]).await;
    }

    /// `beep-node mesh leave`.
    async fn leave(&self) {
        let out = Command::new(env!("CARGO_BIN_EXE_beep-node"))
            .env("TOKIO_WORKER_THREADS", "2")
            .args(["mesh", "leave", "--dir"])
            .arg(self.dir.path())
            .kill_on_drop(true)
            .output();
        let out = timeout(LIMIT, out)
            .await
            .expect("the command finished in time")
            .expect("the command ran");
        assert!(
            out.status.success(),
            "leave failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// `join` with more arguments for the command.
    async fn join_with(&self, ticket: &JoinTicket, more: &[&str]) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_beep-node"))
            .env("TOKIO_WORKER_THREADS", "2")
            .args(["mesh", "join", "-", "--dir"])
            .arg(self.dir.path())
            .args(more)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("the command starts");
        let mut stdin = cmd.stdin.take().expect("stdin is piped");
        let text = ticket.encode_string();
        stdin
            .write_all(text.as_bytes())
            .await
            .expect("stdin takes it");
        drop(stdin);
        let out = timeout(LIMIT, cmd.wait_with_output())
            .await
            .expect("the join finished in time")
            .expect("the command ran");
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "join failed: {shown}");
        assert!(!shown.contains(&text), "the ticket was printed");
    }
}

#[cfg(unix)]
fn restrict(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("the key is private");
}

#[cfg(not(unix))]
fn restrict(_: &Path) {}

struct Stream {
    tx: LinkTx,
    rx: LinkRx,
}

/// Opens `protocol` on `conn`; the node's answer comes with the stream.
async fn open(conn: &Link, protocol: &str) -> (Stream, Opened) {
    let (send, recv) = conn.mesh.open_bi(conn.id).await.expect("a stream opens");
    let (mut tx, mut rx) = link(send, recv);
    tx.send(&Open {
        protocol: protocol.to_owned(),
        compress: false,
    })
    .await
    .expect("the open is sent");
    let opened = timeout(LIMIT, rx.recv::<Opened>())
        .await
        .expect("the node answered in time")
        .expect("the answer reads")
        .expect("the node answered");
    (Stream { tx, rx }, opened)
}

async fn ready(conn: &Link, protocol: &str) -> Stream {
    match open(conn, protocol).await {
        (stream, Opened::Ready {}) => stream,
        (_, other) => panic!("{protocol} was not opened: {other:?}"),
    }
}

async fn tool(conn: &Link, tool: Tool, args: serde_json::Value) -> Reply {
    try_tool(conn, tool, args)
        .await
        .unwrap_or_else(|e| panic!("the call failed: {e}"))
}

/// `tool`, with a failure to reach the node as an error: a link to a node
/// that restarted may be the old one for a moment.
async fn try_tool(conn: &Link, tool: Tool, args: serde_json::Value) -> Result<Reply, String> {
    let fail = |e: &dyn std::fmt::Display| e.to_string();
    let (send, recv) = conn.mesh.open_bi(conn.id).await.map_err(|e| fail(&e))?;
    let (mut tx, mut rx) = link(send, recv);
    tx.send(&Open {
        protocol: TOOLS.to_owned(),
        compress: false,
    })
    .await
    .map_err(|e| fail(&e))?;

    match timeout(LIMIT, rx.recv::<Opened>())
        .await
        .expect("the node answered in time")
        .map_err(|e| fail(&e))?
    {
        Some(Opened::Ready {}) => {}
        other => return Err(format!("{TOOLS} was not opened: {other:?}")),
    }

    tx.send(&ToolRequest {
        session: SessionId::from("a3f9c1").to_owned(),
        tool,
        args: args.to_string(),
        approved: Default::default(),
    })
    .await
    .map_err(|e| fail(&e))?;
    timeout(LIMIT, rx.recv::<Reply>())
        .await
        .expect("the call answered in time")
        .map_err(|e| fail(&e))?
        .ok_or_else(|| "the node closed the call".to_owned())
}

const ADAPTER: &str = r#"
log() { printf '%s\n' "$line" >> "$1"; }
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line; log "$1"
reply '{"sessionId":"s"}'
read -r line; log "$1"
reply '{"stopReason":"end_turn"}'
cat > /dev/null
"#;

#[tokio::test]
async fn a_desktop_asks_a_node_about_its_sign_ins() {
    let bin = TempDir::new().expect("a temp bin folder");
    let agy_bin = bin.path().join("agy");
    let token_marker = bin.path().join("agy-signed-in");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Fake `agy` matching 1.6.6: `login --no-browser` prints the Google
        // link and reads a code; `logout` removes the token file and exits 1
        // (simulating headless Linux with no keyring service); `login --status`
        // reports whether the token marker exists.
        let script = format!(
            "#!/bin/sh\n\
             marker=\"{}\"\n\
             case \"$1 $2\" in\n\
               \"--version \") echo \"1.6.6\" ;;\n\
               \"login --no-browser\")\n\
                 echo \"Open this URL in a browser to sign in with Google:\"\n\
                 echo \"  https://accounts.google.com/o/oauth2/auth?state=test\"\n\
                 IFS= read -r code\n\
                 if [ -n \"$code\" ]; then : > \"$marker\"; exit 0; fi\n\
                 echo \"Error: login cancelled\" >&2; exit 1 ;;\n\
               \"logout \")\n\
                 rm -f \"$marker\"\n\
                 echo \"Error: failed to remove saved credentials: org.freedesktop.secrets\" >&2\n\
                 exit 1 ;;\n\
               \"login --status\")\n\
                 if [ -f \"$marker\" ]; then echo \"Signed in as test@example.com\"; exit 0; fi\n\
                 echo \"Error: not signed in; run 'agy login' to sign in\" >&2; exit 1 ;;\n\
               \"models \")\n\
                 [ -f \"$marker\" ] ;;\n\
               *) exit 1 ;;\n\
             esac\n",
            token_marker.display()
        );
        fs::write(&agy_bin, script).expect("fake agy script");
        let mut perms = fs::metadata(&agy_bin).expect("script meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&agy_bin, perms).expect("script executable");
    }

    let desktop = desktop().await;
    let mut node = Node::start(Config {
        env: vec![("PATH", format!("{}:{SYSTEM_PATH}", bin.path().display()))],
        ..Default::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let conn = desktop.reach(node.id).await;
    let mut stream = ready(&conn, sign_in::PROTOCOL).await;
    let mut ask = async |request: sign_in::Request| {
        stream.tx.send(&request).await.expect("the request is sent");
        timeout(LIMIT, stream.rx.recv::<SignInState>())
            .await
            .expect("the node answered in time")
            .expect("the answer reads")
            .expect("the node answered")
    };
    let idle = ask(sign_in::Request::State {
        tool: "codex".into(),
    })
    .await;
    assert_eq!(idle, SignInState::Idle {});
    let refused = ask(sign_in::Request::Start {
        tool: "example".into(),
    })
    .await;
    assert!(matches!(refused, SignInState::Failed { .. }), "{refused:?}");
    let sign_out_refused = ask(sign_in::Request::SignOut {
        tool: "example".into(),
    })
    .await;
    assert!(
        matches!(sign_out_refused, SignInState::Failed { .. }),
        "{sign_out_refused:?}"
    );

    #[cfg(unix)]
    {
        let waiting = ask(sign_in::Request::Start { tool: "agy".into() }).await;
        assert_eq!(
            waiting,
            SignInState::Waiting {
                url: "https://accounts.google.com/o/oauth2/auth?state=test".into(),
                code: None,
                asks_code: true,
            }
        );
        let _ = ask(sign_in::Request::Answer {
            tool: "agy".into(),
            text: "auth-code-123".into(),
        })
        .await;
        node.logged("agy sign-in ended: signed in").await;
        let state = ask(sign_in::Request::State { tool: "agy".into() }).await;
        assert_eq!(state, SignInState::SignedIn {});
        assert!(token_marker.exists(), "agy login created its token marker");

        // Signing out removes the token marker and succeeds even when `agy logout`
        // exits 1 on a missing keyring service.
        let signed_out = ask(sign_in::Request::SignOut { tool: "agy".into() }).await;
        assert_eq!(signed_out, SignInState::Idle {});
        assert!(
            !token_marker.exists(),
            "agy logout removed its token marker"
        );
    }
}

#[tokio::test]
async fn a_stranger_gets_no_shell() {
    let desktop = desktop().await;
    let node = Node::start(Config::default()).await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    desktop.reach(node.id).await;
    let addr = desktop
        .mesh
        .devices()
        .into_iter()
        .find(|d| d.device.id == node.id)
        .and_then(|d| d.addr)
        .expect("the desktop knows where the node is");
    let stranger = bind(&SecretKey::generate()).await;

    for alpn in [PEER_ALPN, JOIN_ALPN] {
        let conn = stranger
            .connect(addr.clone(), alpn)
            .await
            .expect("the node accepts the connection before it decides");
        // The node closes it without serving anything.
        timeout(LIMIT, conn.closed())
            .await
            .expect("the node closed the stranger's connection");
    }
    // A member still gets in.
    assert!(desktop.mesh.peer(node.id).is_some());
}

#[cfg(unix)]
#[tokio::test]
async fn codex_lists_visible_cached_models_when_the_adapter_cannot_start() {
    let desktop = desktop().await;
    let node = Node::start(Config {
        agent: Some(("/usr/bin/false".to_owned(), vec![])),
        ..Config::default()
    })
    .await;
    fs::write(
        node.home.path().join(".codex/models_cache.json"),
        json!({"models": [
            {"slug": "hidden", "visibility": "hide"},
            {"slug": "visible", "display_name": "Visible", "visibility": "list",
             "supported_reasoning_levels": [{"effort": "high"}], "additional_speed_tiers": ["fast"]}
        ]})
        .to_string(),
    )
    .unwrap();
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let conn = desktop.reach(node.id).await;
    let Reply::Done { text, failed } =
        tool(&conn, Tool::HarnessInfo, json!({"harness": "codex"})).await
    else {
        panic!("no harness reply");
    };
    assert!(!failed, "{text}");
    let answer: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(answer["model_selection"], "Listed");
    let models = answer["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0]["id"], "visible");
    assert_eq!(models[0]["name"], "Visible");
    assert_eq!(models[0]["efforts"], json!(["high"]));
    assert_eq!(models[0]["fast"], true);
}

#[cfg(unix)]
#[tokio::test]
async fn a_companion_starts_an_agent_installed_after_the_node_started() {
    use std::os::unix::fs::PermissionsExt;

    let desktop = desktop().await;
    let ticket = desktop
        .mesh
        .invite_companion(LIMIT)
        .await
        .expect("a companion ticket");
    let companion = joined(&ticket, "companion").await;
    let node = Node::start(Config::default()).await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let conn = companion.reach(node.id).await;
    let mut status = ready(&conn, STATUS).await;
    let Some(Report::Offers(offers)) = status.rx.recv().await.expect("offers") else {
        panic!("no offers");
    };
    assert!(
        !offers
            .iter()
            .any(|name| beep_proto::node::agent::agent_of(name).is_some())
    );

    let bin = node.home.path().join(".local/bin");
    fs::create_dir_all(&bin).expect("a bin folder");
    let install = |name: &str, script: &str| {
        let cli = bin.join(name);
        fs::write(&cli, format!("#!/bin/sh\n{script}")).expect("a scripted agent");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).expect("an executable CLI");
    };
    install(
        "opencode",
        &format!("set -- \"$HOME/sent\" own\n{TURNS_ADAPTER}"),
    );

    let start = json!({
        "harness": "", "prompt": "go", "cwd": node.home.path(), "standalone": true,
        "parent": { "session": "companion", "root": "companion", "depth": 0 }
    });
    let Reply::Done { text, failed } = tool(&conn, Tool::StartAgent, start).await else {
        panic!("no start reply");
    };
    assert!(!failed, "{text}");
    let session: serde_json::Value = serde_json::from_str(&text).expect("a session");
    assert_eq!(session["harness"], "opencode");

    // A named miss also refreshes a nonempty catalog. A hit keeps the cached models.
    install("flsh", "echo example/model");
    let info = json!({ "harness": "flsh" });
    let Reply::Done { text, failed } = tool(&conn, Tool::HarnessInfo, info.clone()).await else {
        panic!("no harness reply");
    };
    assert!(!failed && text.contains("example/model"), "{text}");
    fs::remove_file(bin.join("flsh")).expect("remove the CLI");
    assert!(matches!(tool(&conn, Tool::HarnessInfo, info).await,
        Reply::Done { failed: false, text: cached } if cached == text));

    let review = json!({ "harness": "missing", "cwd": node.home.path() });
    let Reply::Done { text, failed } = tool(&conn, Tool::Review, review).await else {
        panic!("no review reply");
    };
    assert!(failed);
    assert_eq!(text, "This machine has no missing agent. It has: opencode.");
}

#[tokio::test]
async fn another_node_gets_no_shell_but_can_use_agent_tools() {
    let desktop = desktop().await;
    let node = Node::start(Config {
        agent: Some(("sh".to_owned(), vec!["-c".to_owned(), "true".to_owned()])),
        ..Config::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let other = peer_node(&desktop).await;
    let conn = other.reach(node.id).await;
    let refused = [
        SHELL,
        "process/1",
        "agents/1",
        beep_proto::node::events::PROTOCOL,
        beep_proto::node::agent::SESSION_FOLLOW_PROTOCOL,
        "files/1",
        "terminal/1",
        "codex/1",
        "desktop/1",
        sign_in::PROTOCOL,
    ];

    for protocol in refused {
        match open(&conn, protocol).await {
            (_, Opened::Refused { .. }) => {}
            (_, other) => panic!("a node got {protocol}: {other:?}"),
        }
    }

    let Reply::Done { text, failed } = tool(
        &conn,
        Tool::RunOn,
        json!({ "machine": "box-a", "command": "echo agent-tool" }),
    )
    .await
    else {
        panic!("not done");
    };
    assert!(!failed, "{text}");
    assert!(text.contains("agent-tool"), "{text:?}");
    // The tools that are not between machines stay refused.
    let Reply::Done { failed, .. } = tool(&conn, Tool::Remember, json!({})).await else {
        panic!("not done");
    };
    assert!(failed);
    let mut report = ready(&conn, STATUS).await;

    match timeout(LIMIT, report.rx.recv::<Report>())
        .await
        .expect("the status came in time")
        .expect("a report reads")
    {
        Some(Report::Offers(offers)) => assert!(offers.iter().any(|o| o == SHELL)),
        other => panic!("not the offers: {other:?}"),
    }
}

/// The job id a background `remote_run` reports.
fn job_id(text: &str) -> String {
    let rest = text.split("Job id: ").nth(1).expect("a job id is named");
    rest.chars().take_while(char::is_ascii_digit).collect()
}

async fn run_background(conn: &Link, command: &str) -> Reply {
    tool(
        conn,
        Tool::RunOn,
        json!({ "machine": "box-a", "command": command, "background": true }),
    )
    .await
}

#[tokio::test]
async fn a_node_peer_cannot_fill_the_desktops_tasks_or_read_its_jobs() {
    let desktop = desktop().await;
    let node = Node::start(Config::default()).await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let first = peer_node(&desktop).await;
    let second = peer_node(&desktop).await;
    let from_desktop = desktop.reach(node.id).await;
    let from_first = first.reach(node.id).await;
    let from_second = second.reach(node.id).await;
    // The desktop's own job, which a node peer must not see.
    let mut process = ready(&from_desktop, "process/1").await;
    process
        .tx
        .send(&ProcessRequest::Start {
            command: "sleep 30".to_owned(),
            cwd: None,
        })
        .await
        .expect("the start is sent");
    let Some(ProcessReply::Started { id: desktop_job }) = process
        .rx
        .recv::<ProcessReply>()
        .await
        .expect("a reply reads")
    else {
        panic!("the desktop's job did not start");
    };

    for tool_call in [Tool::JobStatus, Tool::Cancel] {
        let Reply::Done { failed, text } = tool(
            &from_first,
            tool_call,
            json!({ "id": desktop_job.to_string() }),
        )
        .await
        else {
            panic!("not done");
        };
        assert!(failed && text.contains("No background process"), "{text}");
    }
    // One node peer's job is not another's.
    let Reply::Done { text, failed } = run_background(&from_first, "sleep 30").await else {
        panic!("not done");
    };
    assert!(!failed, "{text}");
    let Reply::Done { failed, text } = tool(
        &from_second,
        Tool::JobStatus,
        json!({ "id": job_id(&text) }),
    )
    .await
    else {
        panic!("not done");
    };
    assert!(failed && text.contains("No background process"), "{text}");
    // Running past 32 peer jobs leaves both the peer's jobs and the desktop's
    // `process/1` working.
    for _ in 0..35 {
        let Reply::Done { failed, text } = run_background(&from_first, "sleep 30").await else {
            panic!("not done");
        };
        assert!(!failed, "{text}");
    }
    process
        .tx
        .send(&ProcessRequest::Start {
            command: "echo still-works".to_owned(),
            cwd: None,
        })
        .await
        .expect("the start is sent");
    assert!(matches!(
        process
            .rx
            .recv::<ProcessReply>()
            .await
            .expect("a reply reads"),
        Some(ProcessReply::Started { .. })
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn the_control_socket_is_private_and_the_ticket_stays_out_of_the_log() {
    use std::os::unix::fs::PermissionsExt;
    let desktop = desktop().await;
    let mut node = Node::start(Config::default()).await;
    let ticket = desktop.ticket(DeviceKind::Node).await;
    node.join(&ticket).await;
    desktop.reach(node.id).await;
    let mode = fs::metadata(node.dir.path().join("mesh.sock"))
        .expect("the socket exists")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    node.logged("joined a mesh").await;
    let text = ticket.encode_string();

    while let Ok(line) = node.lines.try_recv() {
        node.log.push(line);
    }

    assert!(node.log.iter().all(|line| !line.contains(&text)));
}

#[tokio::test]
async fn a_node_leaves_its_mesh_and_joins_another() {
    let first = desktop().await;
    let second = desktop().await;
    let node = Node::start(Config::default()).await;
    node.join(&first.ticket(DeviceKind::Node).await).await;
    first.reach(node.id).await;
    node.leave().await;
    node.join(&second.ticket(DeviceKind::Node).await).await;
    second.reach(node.id).await;
}

#[tokio::test]
async fn a_desktop_removed_mid_session_loses_its_stream() {
    let first = desktop().await;
    let node = Node::start(Config::default()).await;
    node.join(&first.ticket(DeviceKind::Node).await).await;
    // A second desktop joins through the first.
    let ticket = first.ticket(DeviceKind::Desktop).await;
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = bind(&SecretKey::generate()).await;
    let mesh = Mesh::join(dir.path(), endpoint.clone(), &ticket, "second")
        .await
        .expect("the desktop joins");
    let second = Member {
        _router: router(endpoint, &mesh),
        mesh,
        _dir: dir,
    };
    let conn = second.reach(node.id).await;
    let mut shell = ready(&conn, SHELL).await;
    shell
        .tx
        .send(&ShellRequest::Run {
            command: "echo before".to_owned(),
            timeout_secs: 30,
        })
        .await
        .expect("the run is sent");
    while !matches!(
        shell.rx.recv::<ShellEvent>().await.expect("an event reads"),
        Some(ShellEvent::Done { .. })
    ) {}
    first
        .mesh
        .remove(second.id())
        .await
        .expect("the removal is signed");
    // The shell stream ends, and the shell with it.
    timeout(LIMIT, async {
        loop {
            let sent = shell
                .tx
                .send(&ShellRequest::Run {
                    command: "echo after".to_owned(),
                    timeout_secs: 30,
                })
                .await;
            match shell.rx.recv::<ShellEvent>().await {
                Ok(Some(_)) if sent.is_ok() => {}
                _ => return,
            }
        }
    })
    .await
    .expect("the removed desktop kept its stream");
}

async fn set_credential(from: &Member, id: &str, name: &str, value: &str) {
    let credential = Credential::Env(EnvSecret {
        name: name.to_owned(),
        value: SecretText::new(value),
    });
    from.mesh
        .set(
            Key::Credential(id.to_owned()),
            Some(credential.to_bytes().expect("a credential encodes")),
        )
        .await
        .expect("the credential is written");
}

/// What a command on the node sees of these env vars, as `got[a][b]`.
async fn env_seen(conn: &Link, names: [&str; 2]) -> String {
    let command = format!(
        "printf 'got[%s][%s]\\n' \"${}\" \"${}\"",
        names[0], names[1]
    );
    let Reply::Done { text, failed } = tool(
        conn,
        Tool::RunOn,
        json!({ "machine": "box-a", "command": command }),
    )
    .await
    else {
        panic!("not done");
    };
    assert!(!failed, "{text}");
    text.lines()
        .find(|line| line.starts_with("got["))
        .unwrap_or_else(|| panic!("no output in {text:?}"))
        .to_owned()
}

async fn sync_call(conn: &Link, request: SyncRequest) -> SyncReply {
    let mut stream = ready(conn, SYNC).await;
    stream.tx.send(&request).await.expect("the request is sent");
    timeout(LIMIT, stream.rx.recv::<SyncReply>())
        .await
        .expect("sync answered in time")
        .expect("the reply reads")
        .expect("sync replied")
}

async fn sync_names(conn: &Link) -> Vec<String> {
    let SyncReply::Status { projects } = sync_call(conn, SyncRequest::Status {}).await else {
        panic!("not a status");
    };
    let mut names: Vec<String> = projects.into_iter().map(|p| p.name).collect();
    names.sort();
    names
}

/// The reason a start was turned down, or `None` when the session started.
async fn start_refusal(conn: &Link, cwd: &Path) -> Option<String> {
    started(conn, cwd).await.err()
}

/// The id of the session a start made, or the reason it was turned down.
async fn started(conn: &Link, cwd: &Path) -> Result<SessionId, String> {
    let mut agent = ready(conn, "codex/1").await;
    agent
        .tx
        .send(&AgentRequest::Start {
            cwd: Some(cwd.display().to_string()),
            prompt: "go".to_owned(),
            model: None,
            effort: None,
            fast: None,
            checkout: None,
            images: Vec::new(),
            assistant: false,
            continues: None,
        })
        .await
        .expect("the start is sent");
    timeout(LIMIT, async {
        loop {
            match agent.rx.recv::<AgentEvent>().await {
                Ok(Some(AgentEvent::Attached { session })) => return Ok(session.id),
                Ok(Some(AgentEvent::Ended { reason })) => return Err(reason),
                Ok(Some(_)) => {}
                Ok(None) => return Err("the stream closed".to_owned()),
                Err(e) => return Err(format!("{e:#}")),
            }
        }
    })
    .await
    .expect("the start answered in time")
}

fn adapter(log: &Path) -> (String, Vec<String>) {
    adapter_of(ADAPTER, log)
}

/// Two nodes of one mesh that keep the project `proj` in step, each with
/// the folder under a root it shares.
struct Pair {
    desktop: Member,
    a: Node,
    b: Node,
    a_folder: PathBuf,
    b_folder: PathBuf,
    roots: [TempDir; 2],
    /// Where the fake agent on `a` logs what it was sent.
    work: TempDir,
}

async fn synced_pair() -> Pair {
    synced_pair_with_agent(false).await
}

/// `a` runs the fake coding agent when `agent` is set.
async fn synced_pair_with_agent(agent: bool) -> Pair {
    synced_pair_with(agent.then_some(ADAPTER), None).await
}

/// Waits for `path` to hold `text`, woken by the folder's file events; the
/// outer limit is the only clock.
async fn has_text(path: &Path, text: &str) {
    use notify::{RecursiveMode, Watcher};
    let (send, mut events) = mpsc::unbounded_channel();
    let mut watcher = notify::recommended_watcher(move |_| {
        send.send(()).ok();
    })
    .expect("a watcher starts");
    watcher
        .watch(
            path.parent().expect("a folder"),
            RecursiveMode::NonRecursive,
        )
        .expect("the folder is watched");
    timeout(LIMIT, async {
        // Checked after the watch starts, so no change falls between.
        while !fs::read_to_string(path).is_ok_and(|have| have == text) {
            events.recv().await.expect("the watcher lives");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{} never held {text:?}", path.display()));
}

/// Two nodes that share no folders, each with a project folder of its own,
/// and what the desktop writes to sync them.
struct Bare {
    desktop: Member,
    a: Node,
    b: Node,
    a_folder: PathBuf,
    b_folder: PathBuf,
    _roots: [TempDir; 2],
}

/// The node `a` is started by the caller, who can set its Syncthing up first.
async fn bare_nodes(a: Node, a_root: TempDir, a_folder: PathBuf) -> Bare {
    let desktop = desktop().await;
    let b_root = TempDir::new().expect("a temp folder");
    let b_folder = b_root.path().join("proj");
    fs::create_dir(&b_folder).expect("a project folder");
    let b = Node::start(Config {
        name: Some("box-b"),
        ..Config::default()
    })
    .await;
    a.join(&desktop.ticket(DeviceKind::Node).await).await;
    b.join(&desktop.ticket(DeviceKind::Node).await).await;
    Bare {
        desktop,
        a,
        b,
        a_folder,
        b_folder,
        _roots: [a_root, b_root],
    }
}

async fn bare_node() -> (Node, TempDir, PathBuf) {
    let root = TempDir::new().expect("a temp folder");
    let folder = root.path().join("proj");
    fs::create_dir(&folder).expect("a project folder");
    let node = Node::start(Config {
        name: Some("box-a"),
        ..Config::default()
    })
    .await;
    (node, root, folder)
}

impl Bare {
    /// Writes the record, and waits for each node to take it.
    async fn sync(&mut self) {
        let spec = SyncSpec {
            ignored: Default::default(),
            folders: [
                (self.a.id, self.a_folder.display().to_string()),
                (self.b.id, self.b_folder.display().to_string()),
            ]
            .into(),
            paused: false,
            rules: String::new(),
        };
        checkouts(&self.desktop.mesh, &spec).await;
        self.desktop
            .mesh
            .set(
                Key::Sync("proj".to_owned()),
                Some(spec.to_bytes().expect("a spec encodes")),
            )
            .await
            .expect("the spec is written");
        self.a.logged("from the mesh: sync proj").await;
        self.b.logged("from the mesh: sync proj").await;
    }
}

/// Each machine `spec` names has its checkout of `proj`, as every writer of a sync record
/// leaves it: a node acts on the record only where it has one.
async fn checkouts(mesh: &Mesh, spec: &SyncSpec) {
    for (machine, folder) in &spec.folders {
        record(mesh, "proj", *machine, Some(Path::new(folder))).await;
    }
}

/// What `conn`'s node says of the project.
async fn proj_status(conn: &Link) -> Option<beep_proto::node::sync::ProjectStatus> {
    let SyncReply::Status { projects } = sync_call(conn, SyncRequest::Status {}).await else {
        panic!("not a status");
    };
    projects.into_iter().find(|p| p.name == "proj")
}

/// Asks `conn`'s node until `done` holds of the project. A sync status has
/// nothing to wait on from outside; the outer limit is the only clock.
async fn until_status(conn: &Link, done: impl Fn(&beep_proto::node::sync::ProjectStatus) -> bool) {
    timeout(LIMIT, async {
        while !proj_status(conn).await.as_ref().is_some_and(&done) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the status came in time");
}

async fn asked(conn: &Link, request: SessionsRequest) -> SessionsReply {
    let mut stream = ready(conn, SESSIONS_PROTOCOL).await;
    stream.tx.send(&request).await.expect("sent");

    timeout(LIMIT, stream.rx.recv::<SessionsReply>())
        .await
        .expect("the node answered in time")
        .expect("the answer reads")
        .expect("the node answered")
}

#[tokio::test]
async fn native_history_finds_claude_after_large_file_snapshots() {
    let desktop = desktop().await;
    let node = Node::start(Config::default()).await;
    let project = node.home.path().join(".claude/projects/-srv-widget");
    fs::create_dir_all(&project).expect("a project folder");
    let id = "a7ecc910-d29a-4e9c-91a0-8d08a7cc07f4";
    let snapshot = json!({"type":"file-history-snapshot", "snapshot":"x".repeat(110_000)});
    let line = json!({"type":"user","cwd":"/srv/widget","sessionId":id,
        "message":{"role":"user","content":"Read the notebook"}});
    fs::write(
        project.join(format!("{id}.jsonl")),
        format!("{snapshot}\n{line}\n"),
    )
    .expect("a Claude log");

    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let conn = desktop.reach(node.id).await;
    let SessionsReply::SessionPage { page } =
        asked(&conn, SessionsRequest::NativeHistory { before: None }).await
    else {
        panic!("expected a page of native sessions");
    };
    assert!(
        page.sessions
            .iter()
            .any(|row| row.agent == "claude" && row.id.as_ref() == id && row.cwd == "/srv/widget")
    );
}

#[tokio::test]
async fn native_codex_follows_the_current_segment_after_a_turn() {
    let desktop = desktop().await;
    let node = Node::start(Config::default()).await;
    let id = "a7ecc910-d29a-4e9c-91a0-8d08a7cc07f4";
    let first = rollout_on(&node, node.home.path(), id);
    fs::File::open(&first)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(100))
        .unwrap();
    let current = first.with_file_name(format!("rollout-2026-11-05T00-00-00-{id}_second.jsonl"));
    fs::copy(&first, &current).unwrap();
    let mut writer = fs::OpenOptions::new().append(true).open(&current).unwrap();
    use std::io::Write;
    writeln!(
        writer,
        "{}",
        json!({"type":"event_msg","payload":{"type":"task_started"}})
    )
    .unwrap();
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let conn = desktop.reach(node.id).await;
    let SessionsReply::SessionPage { page } =
        asked(&conn, SessionsRequest::NativeHistory { before: None }).await
    else {
        panic!("missing history")
    };
    assert_eq!(
        page.sessions.iter().filter(|s| s.id.as_ref() == id).count(),
        1
    );
    let mut follow = ready(&conn, SESSION_FOLLOW_PROTOCOL).await;
    follow
        .tx
        .send(&FollowSession {
            agent: "codex".into(),
            session: id.into(),
            last: 100,
            after: None,
            patches: false,
            shown: true,
            detail: Detail::Full,
        })
        .await
        .unwrap();
    use beep_proto::node::agent::{Presence, SessionSource};
    let status = |update: &SessionUpdate| match update {
        SessionUpdate::Snapshot(page) | SessionUpdate::Delta(page) => match &page.source {
            SessionSource::External(row) => Some(row.presence),
            _ => None,
        },
        _ => None,
    };
    let mut log = Followed::default();
    let initial = follow
        .rx
        .recv::<SessionUpdate>()
        .await
        .unwrap()
        .expect("initial snapshot");
    assert_eq!(status(&initial), Some(Presence::Working));
    log.apply(initial);
    writeln!(writer, "{}", json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Turn finished"}]}})).unwrap();
    writeln!(
        writer,
        "{}",
        json!({"type":"event_msg","payload":{"type":"task_complete"}})
    )
    .unwrap();
    timeout(LIMIT, async {
        loop {
            let update = follow
                .rx
                .recv::<SessionUpdate>()
                .await
                .unwrap()
                .expect("follow update");
            let ready = status(&update) == Some(Presence::Waiting);
            log.apply(update);
            if ready && log.entries.iter().any(|e| e.text.contains("Turn finished")) {
                break;
            }
        }
    })
    .await
    .expect("updated without reopening");
}

async fn read_in(conn: &Link, root: &str, path: &str) -> SessionsReply {
    let read = SessionsRequest::ReadFile {
        root: root.to_owned(),
        path: path.to_owned(),
        offset: 0,
        len: 1024,
    };
    asked(conn, read).await
}

/// Writes or removes where `project` is on `machine`.
async fn record(mesh: &Mesh, project: &str, machine: EndpointId, folder: Option<&Path>) {
    let place = folder.map(|folder| {
        let place = Place {
            folder: folder.display().to_string(),
            imported_ms: 1,
            fork: None,
        };
        place.to_bytes().expect("encodes")
    });
    mesh.set(Key::Project(format!("{project}/{machine}")), place)
        .await
        .expect("the checkout is written");
}

/// Reads until the node gives the file, or refuses it: a record takes a moment to reach it.
async fn until_read(conn: &Link, root: &str, path: &str, given: bool) {
    timeout(LIMIT, async {
        while matches!(read_in(conn, root, path).await, SessionsReply::File { .. }) != given {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{root}/{path} given: {}", !given))
}

#[tokio::test]
async fn a_project_syncs_on_nodes_that_share_no_folders_and_after_a_restart() {
    let (a, root, folder) = bare_node().await;
    let mut pair = bare_nodes(a, root, folder).await;
    pair.sync().await;
    fs::write(pair.a_folder.join("from-a.txt"), "made on a").expect("a file");
    has_text(&pair.b_folder.join("from-a.txt"), "made on a").await;
    fs::write(pair.b_folder.join("from-b.txt"), "made on b").expect("a file");
    has_text(&pair.a_folder.join("from-b.txt"), "made on b").await;

    // A desktop reads a project's folder that the node neither shares nor works in, and
    // writes nothing there. `device/1`, which other nodes open too, stays refused.
    let conn = pair.desktop.reach(pair.a.id).await;
    let inside = pair.a_folder.display().to_string();
    let read = read_in(&conn, &inside, "from-b.txt").await;
    assert!(matches!(read, SessionsReply::File { .. }), "{read:?}");
    let write = SessionsRequest::WriteFile {
        root: inside.clone(),
        path: "from-desktop.txt".to_owned(),
        offset: 0,
        size: 1,
        data: vec![b'x'],
    };
    let written = asked(&conn, write).await;
    assert!(
        matches!(written, SessionsReply::Error { .. }),
        "{written:?}"
    );
    let mut device = ready(&conn, beep_proto::node::device::PROTOCOL).await;
    let platforms = DeviceRequest::Platforms { root: inside };
    device.tx.send(&platforms).await.expect("sent");
    let answer = timeout(LIMIT, device.rx.recv::<DeviceReply>())
        .await
        .expect("the node answered in time")
        .expect("the answer reads");
    assert!(
        matches!(answer, Some(DeviceReply::Failed { .. })),
        "{answer:?}"
    );

    // A project counts as soon as the mesh names it and no longer once it is taken off. A
    // record that names the home folder or the node's own opens neither.
    let added = TempDir::new().expect("a temp folder");
    fs::write(added.path().join("added.txt"), "added").expect("a file");
    fs::write(pair.a.home.path().join("private.txt"), "private").expect("a file");
    let own = [("home", pair.a.home.path()), ("node", pair.a.dir.path())];
    for (project, folder) in own.into_iter().chain([("added", added.path())]) {
        record(&pair.desktop.mesh, project, pair.a.id, Some(folder)).await;
    }
    let root = added.path().display().to_string();
    until_read(&conn, &root, "added.txt", true).await;
    let own = pair.a.dir.path().display().to_string();
    until_read(&conn, &own, "node.toml", false).await;
    let home = pair.a.home.path().display().to_string();
    until_read(&conn, &home, "private.txt", false).await;
    record(&pair.desktop.mesh, "added", pair.a.id, None).await;
    until_read(&conn, &root, "added.txt", false).await;

    // The saved list keeps to `files`; the mesh names the project again.
    pair.a = pair.a.restart().await;
    pair.a.has_logged("from the mesh: sync proj").await;
    fs::write(pair.b_folder.join("after.txt"), "after a restart").expect("a file");
    has_text(&pair.a_folder.join("after.txt"), "after a restart").await;
}

#[tokio::test]
async fn a_removed_machine_stops_syncing_at_once() {
    let mut pair = synced_pair().await;
    fs::write(pair.a_folder.join("before.txt"), "before").expect("a file");
    has_text(&pair.b_folder.join("before.txt"), "before").await;
    pair.desktop
        .mesh
        .remove(pair.b.id)
        .await
        .expect("the removal is signed");
    pair.a.logged("from the mesh: sync proj with 0 peers").await;
    let conn_a = pair.desktop.reach(pair.a.id).await;
    let before = proj_status(&conn_a).await.expect("a syncs it").files;
    fs::write(pair.a_folder.join("after.txt"), "after").expect("a file");
    // a has the new file on its list; the removed machine never gets it.
    until_status(&conn_a, |status| status.files > before).await;
    assert!(!pair.b_folder.join("after.txt").exists());
}

/// The Beep MCP server as a coding agent on the node has it: the command
/// the node handed the agent, run with the env the node gave it.
struct Mcp {
    _child: Child,
    stdin: ChildStdin,
    out: Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Mcp {
    /// Runs the server entry in the agent's `session/new`, the second line
    /// the fake adapter logged.
    async fn start(sent: &Path) -> Self {
        let text = fs::read_to_string(sent).expect("the adapter logged what it got");
        let new: serde_json::Value =
            serde_json::from_str(text.lines().nth(1).expect("a session/new")).expect("JSON");
        let server = &new["params"]["mcpServers"][0];
        let mut command = Command::new(server["command"].as_str().expect("a command"));

        for arg in server["args"].as_array().expect("arguments") {
            command.arg(arg.as_str().expect("an argument"));
        }

        for var in server["env"].as_array().expect("env vars") {
            command.env(
                var["name"].as_str().expect("a name"),
                var["value"].as_str().expect("a value"),
            );
        }

        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("the MCP server starts");
        let stdin = child.stdin.take().expect("stdin is piped");
        let out = BufReader::new(child.stdout.take().expect("stdout is piped")).lines();
        let mut mcp = Self {
            _child: child,
            stdin,
            out,
            next: 0,
        };
        mcp.request("initialize", json!({ "protocolVersion": "2025-06-18" }))
            .await;
        mcp
    }

    async fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.next += 1;
        let line = json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params });
        self.stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the request is written");
        let answer = timeout(LIMIT, self.out.next_line())
            .await
            .expect("the MCP server answered in time")
            .expect("a line reads")
            .expect("the MCP server answered");
        serde_json::from_str(&answer).expect("the answer is JSON")
    }

    /// The text of the call and whether it failed.
    async fn call(&mut self, name: &str, args: serde_json::Value) -> (String, bool) {
        let answer = self
            .request("tools/call", json!({ "name": name, "arguments": args }))
            .await;
        let result = &answer["result"];
        (
            result["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            result["isError"].as_bool().unwrap_or(true),
        )
    }
}

/// Starts an agent session on the node, over the mesh, and waits for its
/// first turn; the MCP server of that session after it.
async fn agent_mcp(desktop: &Member, node: &Node, work: &Path, sent: &Path) -> Mcp {
    let conn = desktop.reach(node.id).await;
    assert_eq!(start_refusal(&conn, work).await, None);
    Mcp::start(sent).await
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_sends_files_between_machines_that_share_no_folders() {
    let desktop = desktop().await;
    let work = TempDir::new().expect("a temp folder");
    let sent = work.path().join("sent.jsonl");
    let a = Node::start(Config {
        name: Some("box-a"),
        agent: Some(adapter(&sent)),
        ..Config::default()
    })
    .await;
    let b = Node::start(Config {
        name: Some("box-b"),
        ..Config::default()
    })
    .await;
    a.join(&desktop.ticket(DeviceKind::Node).await).await;
    b.join(&desktop.ticket(DeviceKind::Node).await).await;
    desktop.reach(b.id).await;
    let mut mcp = agent_mcp(&desktop, &a, work.path(), &sent).await;
    timeout(LIMIT, async {
        while !mcp
            .call("list_machines", json!({}))
            .await
            .0
            .contains("box-b: online")
        {}
    })
    .await
    .expect("box-b came online in time");
    let note = work.path().join("note.txt");
    fs::write(&note, "for b").expect("a file");
    let dest = work.path().join("landed");
    let (text, failed) = mcp
        .call(
            "send_files",
            json!({
                "machine": "box-b",
                "paths": [note.display().to_string()],
                "dest": dest.display().to_string(),
            }),
        )
        .await;
    assert!(!failed, "{text}");
    assert_eq!(
        fs::read_to_string(dest.join("note.txt")).expect("the file landed"),
        "for b"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_runs_a_command_on_another_machine_with_no_server() {
    let desktop = desktop().await;
    let work = TempDir::new().expect("a temp folder");
    let sent = work.path().join("sent.jsonl");
    let a = Node::start(Config {
        name: Some("box-a"),
        agent: Some(adapter(&sent)),
        ..Config::default()
    })
    .await;
    let b = Node::start(Config {
        name: Some("box-b"),
        ..Config::default()
    })
    .await;
    a.join(&desktop.ticket(DeviceKind::Node).await).await;
    b.join(&desktop.ticket(DeviceKind::Node).await).await;
    desktop.reach(b.id).await;
    let mut mcp = agent_mcp(&desktop, &a, work.path(), &sent).await;
    // The link to the other node may still be coming up.
    let listed = timeout(LIMIT, async {
        loop {
            let (listed, failed) = mcp.call("list_machines", json!({})).await;
            assert!(!failed, "{listed}");
            // Each machine says what it is, from its own status report, which comes after the link.
            let os_lines = listed
                .lines()
                .filter(|line| line.contains(std::env::consts::OS))
                .count();
            if listed.contains("box-b: online") && os_lines >= 2 {
                return listed;
            }
        }
    })
    .await
    .expect("box-b came online and reported in time");
    assert!(
        listed.contains("box-a") && listed.contains("box-b"),
        "{listed}"
    );
    let (text, failed) = mcp
        .call(
            "remote_run",
            json!({ "machine": "box-b", "command": "printenv HOME" }),
        )
        .await;
    assert!(!failed, "{text}");
    let there = b.home.path().display().to_string();
    assert!(text.contains(&there), "{text}");
    // The job it starts there is found again by the id the call gave.
    let (text, failed) = mcp
        .call(
            "remote_run",
            json!({ "machine": "box-b", "command": "sleep 300", "background": true }),
        )
        .await;
    assert!(!failed, "{text}");
    let id = text
        .split("Job id: ")
        .nth(1)
        .and_then(|rest| rest.split(". ").next())
        .expect("a job id")
        .to_owned();
    let (text, failed) = mcp.call("remote_run_cancel", json!({ "id": id })).await;
    assert!(!failed, "{text}");
    // This machine, by name or id, is refused and nothing runs.
    let marker = a.home.path().join("ran-here");
    let command = format!("touch {}", marker.display());

    for machine in ["box-a".to_owned(), a.id.to_string()] {
        let (text, failed) = mcp
            .call(
                "remote_run",
                json!({ "machine": machine, "command": command }),
            )
            .await;
        assert!(failed, "{text}");
        assert_eq!(
            text,
            "remote_run runs a command on another machine; box-a is this machine. Run the \
             command here with your own shell tool."
        );
    }

    assert!(!marker.exists());
}

/// A desktop with its node in this process, as the Mac app runs it with Let
/// Beep use this Mac on: it creates the mesh and serves its streams through
/// `Peers`, the offers it was given answering them.
async fn desktop_with_node(agents: &[AgentKind]) -> (Member, Bound) {
    let dir = TempDir::new().expect("a temp folder");
    let endpoint = bind(&SecretKey::generate()).await;
    let mesh = Mesh::create(dir.path(), endpoint.clone(), "desktop")
        .await
        .expect("the mesh is created");
    let provision = Provision::new(dir.path());
    let parts = Parts {
        kinds: detect(agents, Some(dir.path())),
        ..Parts::default()
    };
    let offers = Offers::local(parts, provision).bound(&endpoint, dir.path(), "desktop");
    let peers = Peers::new(offers.clone()).await;
    let router = Router::builder(endpoint)
        .accept(PEER_ALPN, peers.peer_handler())
        .accept(JOIN_ALPN, peers.join_handler())
        .spawn();
    peers.install(mesh.clone());
    let member = Member {
        mesh,
        _router: router,
        _dir: dir,
    };
    (member, offers)
}

/// Issue #390: a node's agent ran remote_run on the desktop Mac, which was online with its node
/// on, and was turned away. It runs there like on any node, and with the setting off it says so.
#[cfg(unix)]
#[tokio::test]
async fn an_agent_runs_a_command_on_a_desktop_that_lends_itself() {
    let (desktop, offers) = desktop_with_node(&[]).await;
    let work = TempDir::new().expect("a temp folder");
    let sent = work.path().join("sent.jsonl");
    let node = Node::start(Config {
        name: Some("box-a"),
        agent: Some(adapter(&sent)),
        ..Config::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let mut mcp = agent_mcp(&desktop, &node, work.path(), &sent).await;
    let call = json!({ "machine": "desktop", "command": "echo ran-on-the-mac" });
    let (text, failed) = timeout(LIMIT, async {
        loop {
            let (text, failed) = mcp.call("remote_run", call.clone()).await;
            // The node's link to the desktop may still be coming up.
            if !text.contains("Could not reach") {
                return (text, failed);
            }
        }
    })
    .await
    .expect("the desktop answered in time");
    assert!(!failed && text.contains("ran-on-the-mac"), "{text}");
    offers.lend_to_peers(false);
    let (text, failed) = mcp.call("remote_run", call).await;
    assert!(failed, "{text}");
    assert_eq!(
        text,
        "desktop doesn't run commands: Let Beep use this computer is off in its Settings."
    );
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_starts_a_child_on_a_desktop_that_shares_the_machine() {
    let work = TempDir::new().expect("a temp folder");
    let sent = work.path().join("sent.jsonl");
    let child_sent = work.path().join("child.jsonl");
    let (program, args) = adapter(&child_sent);
    let (desktop, offers) = desktop_with_node(&[AgentKind {
        name: "desktop-agent".to_owned(),
        program,
        args,
        env: Default::default(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }])
    .await;
    let node = Node::start(Config {
        agent: Some(adapter(&sent)),
        ..Config::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let mut mcp = agent_mcp(&desktop, &node, work.path(), &sent).await;
    let call = json!({
        "machine": "desktop",
        "harness": "desktop-agent",
        "cwd": work.path(),
        "prompt": "Reply from the desktop.",
        "wait": true,
    });
    let (text, failed) = mcp.call("start_agent", call.clone()).await;
    assert!(!failed, "{text}");
    let child: serde_json::Value = serde_json::from_str(&text).expect("a child session");
    assert_eq!(child["machine"], "desktop");
    assert_eq!(child["turns"], 1);

    offers.lend_to_peers(false);
    let (text, failed) = mcp.call("start_agent", call).await;
    assert!(
        failed && text.contains("Let Beep use this computer is off"),
        "{text}"
    );
}

/// A fake agent that ends a turn for every prompt it is sent. Its session is
/// `s`, or one of its own when `$2` is `own`.
const TURNS_ADAPTER: &str = r#"
log() { printf '%s\n' "$line" >> "$1"; }
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line; log "$1"
sid=s
[ "$2" = own ] && sid="beep-own-$$"
reply '{"sessionId":"'"$sid"'"}'
while read -r line; do
  log "$1"
  case "$line" in
    *'"method":"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"'"$sid"'","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done.\nSecond line."}}}}'
      reply '{"stopReason":"end_turn"}' ;;
  esac
done
"#;

/// A transcript as a follow stream builds it from its updates.
#[derive(Default)]
struct Followed {
    first: u64,
    entries: Vec<Entry>,
}

impl Followed {
    fn apply(&mut self, update: SessionUpdate) {
        match update {
            SessionUpdate::Snapshot(snapshot) => {
                self.first = snapshot.earlier;
                self.entries = snapshot.entries;
            }
            SessionUpdate::Delta(delta) => {
                let keep = usize::try_from(delta.earlier.saturating_sub(self.first))
                    .expect("an index fits");
                self.entries.truncate(keep);
                self.entries.extend(delta.entries);
            }
            SessionUpdate::Error { reason } => panic!("the follow failed: {reason}"),
            SessionUpdate::KeepAlive | SessionUpdate::Patch(_) => {}
        }
    }
}

/// Files under `dir` whose bytes hold `needle`.
fn files_holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_owned()];

    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();

            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind) if kind.is_file() => {
                    let bytes = fs::read(&path).unwrap_or_default();
                    if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                        found.push(path.strip_prefix(dir).expect("under dir").to_owned());
                    }
                }
                _ => {}
            }
        }
    }

    found
}

#[cfg(unix)]
#[tokio::test]
async fn a_deleted_credential_disappears_from_every_node_and_one_copy_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let desktop = desktop().await;
    let mut a = Node::start(Config::default()).await;
    let mut b = Node::start(Config {
        name: Some("box-b"),
        ..Config::default()
    })
    .await;
    a.join(&desktop.ticket(DeviceKind::Node).await).await;
    b.join(&desktop.ticket(DeviceKind::Node).await).await;
    let (from_a, from_b) = (desktop.reach(a.id).await, desktop.reach(b.id).await);
    set_credential(&desktop, "gh", "MESH_VAR", "kept-in-one-place").await;
    a.logged("from the mesh: 1 credentials").await;
    b.logged("from the mesh: 1 credentials").await;

    for conn in [&from_a, &from_b] {
        assert_eq!(
            env_seen(conn, ["MESH_VAR", "NOT_SET"]).await,
            "got[kept-in-one-place][]"
        );
    }
    // The mesh's state file is the only copy on disk, and it is private.
    for node in [&a, &b] {
        assert_eq!(
            files_holding(node.dir.path(), "kept-in-one-place"),
            [PathBuf::from("mesh2/state.log")]
        );
        let mode = fs::metadata(node.dir.path().join("mesh2/state.log"))
            .expect("the state file exists")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // No log line holds it either.
    for node in [&a, &b] {
        assert!(
            node.log
                .iter()
                .all(|line| !line.contains("kept-in-one-place"))
        );
    }

    desktop
        .mesh
        .set(Key::Credential("gh".to_owned()), None)
        .await
        .expect("the credential is deleted");
    a.logged("from the mesh: 0 credentials").await;
    b.logged("from the mesh: 0 credentials").await;

    for conn in [&from_a, &from_b] {
        assert_eq!(env_seen(conn, ["MESH_VAR", "NOT_SET"]).await, "got[][]");
    }
}

fn free_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .expect("a free port")
        .local_addr()
        .expect("its address")
        .port()
}

/// What a command on the restarted node sees of `MESH_VAR`, as `got[..]`.
/// The desktop may hold the old process's link for a moment; this asks
/// again on the new one.
async fn env_after_restart(desktop: &Member, node: &Node) -> String {
    let mut updates = desktop.mesh.updates();
    timeout(LIMIT, async {
        loop {
            watched::read_and_update(&mut updates, |_| ());
            let conn = desktop.reach(node.id).await;
            let call = try_tool(
                &conn,
                Tool::RunOn,
                json!({ "command": "printf 'got[%s]\\n' \"$MESH_VAR\"" }),
            )
            .await;

            if let Ok(Reply::Done { text, .. }) = call {
                return text;
            }

            updates.changed().await.expect("the mesh is alive");
        }
    })
    .await
    .expect("the restarted node answered in time")
}

#[cfg(unix)]
#[tokio::test]
async fn credentials_come_back_after_a_restart_and_a_deleted_one_stays_gone() {
    let desktop = desktop().await;
    // The same port after the restart, so the desktop finds the node again
    // with no discovery.
    let mut node = Node::start(Config {
        port: Some(free_port()),
        ..Config::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    set_credential(&desktop, "gh", "MESH_VAR", "still-here").await;
    node.logged("from the mesh: 1 credentials").await;
    let mut node = node.restart().await;
    // Nothing reaches it from a desktop: the state file is what it has. The
    // line may have come before the node was ready.
    let applied = "from the mesh: 1 credentials";

    if !node.log.iter().any(|line| line.contains(applied)) {
        node.logged(applied).await;
    }

    let seen = env_after_restart(&desktop, &node).await;
    assert!(seen.contains("got[still-here]"), "{seen}");

    desktop
        .mesh
        .set(Key::Credential("gh".to_owned()), None)
        .await
        .expect("the credential is deleted");
    node.logged("from the mesh: 0 credentials").await;
    let mut node = node.restart().await;
    // The deleted key is still held, so the family is the mesh's and empty.
    let applied = "from the mesh: 0 credentials";

    if !node.log.iter().any(|line| line.contains(applied)) {
        node.logged(applied).await;
    }

    let seen = env_after_restart(&desktop, &node).await;
    assert!(seen.contains("got[]"), "{seen}");
}

#[tokio::test]
async fn a_sync_spec_that_stops_reading_keeps_its_last_good_value() {
    let mut pair = synced_pair().await;
    pair.desktop
        .mesh
        .set(Key::Sync("proj".to_owned()), Some(b"not a spec".to_vec()))
        .await
        .expect("the entry is written");
    pair.a.logged("ignored sync/proj in the mesh").await;
    let conn = pair.desktop.reach(pair.a.id).await;
    assert_eq!(sync_names(&conn).await, ["proj"]);
}

/// A node that was stopped: its folder and fake home are kept.
struct Stopped {
    dir: TempDir,
    home: TempDir,
    id: EndpointId,
    env: Vec<(&'static str, String)>,
}

impl Stopped {
    async fn start(self) -> Node {
        Node::run(self.dir, self.home, self.id, self.env).await
    }
}

fn adapter_of(script: &str, log: &Path) -> (String, Vec<String>) {
    (
        "sh".to_owned(),
        vec![
            "-c".to_owned(),
            script.to_owned(),
            "fake-adapter".to_owned(),
            log.display().to_string(),
        ],
    )
}

/// `a` and `b` run a fake coding agent, the script given; each logs to
/// `sent.jsonl` and `sent-b.jsonl` in `work`.
async fn synced_pair_with(agent: Option<&str>, agent_b: Option<&str>) -> Pair {
    synced_pair_env(agent, agent_b, &[]).await
}

/// As `synced_pair_with`, both nodes running with `env` as well.
async fn synced_pair_env(
    agent: Option<&str>,
    agent_b: Option<&str>,
    env: &[(&'static str, String)],
) -> Pair {
    let work = TempDir::new().expect("a temp folder");
    let desktop = desktop().await;
    let roots = [
        TempDir::new().expect("a temp folder"),
        TempDir::new().expect("a temp folder"),
    ];
    let sent = work.path().join("sent.jsonl");
    let mut a = Node::start(Config {
        name: Some("box-a"),
        files: vec![roots[0].path().to_owned()],
        agent: agent.map(|script| adapter_of(script, &sent)),
        env: env.to_vec(),
        // The same port after a restart, as a machine keeps, so the other node finds it at once.
        port: Some(free_port()),
        ..Config::default()
    })
    .await;
    let mut b = Node::start(Config {
        name: Some("box-b"),
        files: vec![roots[1].path().to_owned()],
        agent: agent_b.map(|script| adapter_of(script, &work.path().join("sent-b.jsonl"))),
        env: env.to_vec(),
        ..Config::default()
    })
    .await;
    a.join(&desktop.ticket(DeviceKind::Node).await).await;
    b.join(&desktop.ticket(DeviceKind::Node).await).await;
    let a_folder = roots[0].path().join("proj");
    let b_folder = roots[1].path().join("proj");
    fs::create_dir(&a_folder).expect("a project folder");
    fs::create_dir(&b_folder).expect("a project folder");
    let spec = SyncSpec {
        ignored: Default::default(),
        folders: [
            (a.id, a_folder.display().to_string()),
            (b.id, b_folder.display().to_string()),
        ]
        .into(),
        paused: false,
        rules: String::new(),
    };
    checkouts(&desktop.mesh, &spec).await;
    desktop
        .mesh
        .set(
            Key::Sync("proj".to_owned()),
            Some(spec.to_bytes().expect("a spec encodes")),
        )
        .await
        .expect("the spec is written");
    a.logged("from the mesh: sync proj").await;
    b.logged("from the mesh: sync proj").await;
    Pair {
        desktop,
        a,
        b,
        a_folder,
        b_folder,
        roots,
        work,
    }
}

/// A coding agent in shell that can load sessions and logs each line it is
/// sent to `$1`.
const MOVE_ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
while read -r line; do
  printf '%s\n' "$line" >> "$1"
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s"}' ;;
    *'"session/load"'*) reply '{}' ;;
    *'"session/prompt"'*) reply '{"stopReason":"end_turn"}' ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) reply '{}' ;;
  esac
done
"#;

const MOVED_ID: &str = "s";

const ROLLOUT: &str = "rollout-2026-11-04T09-30-00-s.jsonl";

/// Codex's rollout for session `id` as it lies on a node that ran it in `folder`.
fn rollout_on(node: &Node, folder: &Path, id: &str) -> PathBuf {
    let path = node
        .home
        .path()
        .join(".codex/sessions/2026/11/04")
        .join(ROLLOUT.replace("-s.jsonl", &format!("-{id}.jsonl")));
    fs::create_dir_all(path.parent().expect("a folder")).expect("the day's folder");
    let cwd = folder.display().to_string();
    fs::write(
        &path,
        format!(
            "{}\n{}\n{}\n",
            json!({"timestamp":"2026-11-04T09:30:00.000Z","type":"session_meta","payload":{"id":id,"cwd":cwd,"runtime_workspace_roots":[cwd]}}),
            json!({"timestamp":"2026-11-04T09:30:01.000Z","type":"turn_context","payload":{"cwd":cwd,"model":"m"}}),
            json!({"timestamp":"2026-11-04T09:30:02.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":format!("look at {cwd}/main.rs")}]}}),
        ),
    )
    .expect("a rollout");
    path
}

/// What the desktop writes to move session `s` from `a` to `b`.
async fn ask_to_move(desktop: &Member, from: EndpointId, to: EndpointId, stop: bool) {
    ask_to_move_in(desktop, from, to, stop, "", Vec::new()).await;
}

/// As `ask_to_move`, for a session in `path` below the project's folder
/// that made the linked `worktrees`.
async fn ask_to_move_in(
    desktop: &Member,
    from: EndpointId,
    to: EndpointId,
    stop: bool,
    path: &str,
    worktrees: Vec<String>,
) {
    let record = SessionMove {
        agent: "codex".into(),
        id: SessionId::from(MOVED_ID),
        from,
        to,
        project: "proj".to_owned(),
        path: path.to_owned(),
        mode: None,
        model: None,
        stop,
        at: 1_793_696_400_000,
        worktree: None,
        worktrees,
        conversation: None,
    };
    desktop
        .mesh
        .set(
            Key::SessionMove(SessionId::from(MOVED_ID)),
            Some(record.to_bytes().expect("a record encodes")),
        )
        .await
        .expect("the record is written");
}

/// How session `s`'s move stands, as the node it moves to says.
async fn progress_on(conn: &Link) -> Option<beep_proto::node::agent::MoveProgress> {
    let mut asked = ready(conn, SESSIONS_PROTOCOL).await;
    asked
        .tx
        .send(&SessionsRequest::MoveProgress {
            session: SessionId::from(MOVED_ID),
        })
        .await
        .expect("the request is sent");
    match timeout(LIMIT, asked.rx.recv::<SessionsReply>())
        .await
        .expect("the node answered in time")
        .expect("the answer reads")
    {
        Some(SessionsReply::Moving { progress }) => progress,
        other => panic!("not a move answer: {other:?}"),
    }
}

/// Waits for the fake agent to have been sent a line containing `text`.
async fn line_sent(log: &Path, text: &str) -> String {
    timeout(LIMIT, async {
        loop {
            let read = fs::read_to_string(log).unwrap_or_default();

            if let Some(line) = read.lines().find(|line| line.contains(text)) {
                return line.to_owned();
            }

            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the agent was never sent {text:?}"))
}

/// Waits until the move of `s` stands where `done` says.
async fn until_progress(
    conn: &Link,
    what: &str,
    done: impl Fn(&beep_proto::node::agent::MoveProgress) -> bool,
) {
    let mut last = None;
    timeout(LIMIT, async {
        loop {
            last = progress_on(conn).await;

            if last.as_ref().is_some_and(&done) {
                return;
            }

            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the move never reached: {what}; last progress: {last:?}"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_running_session_moves_to_the_other_machine_with_its_conversation() {
    use std::os::unix::fs::PermissionsExt;
    let mut pair = synced_pair_with(Some(MOVE_ADAPTER), Some(MOVE_ADAPTER)).await;
    let conn_a = pair.desktop.reach(pair.a.id).await;
    let conn_b = pair.desktop.reach(pair.b.id).await;
    // The session runs on `a`, in its checkout.
    let mut agent = ready(&conn_a, "codex/1").await;
    agent
        .tx
        .send(&AgentRequest::Start {
            cwd: Some(pair.a_folder.display().to_string()),
            prompt: "go".to_owned(),
            model: None,
            effort: None,
            fast: None,
            checkout: None,
            images: Vec::new(),
            assistant: false,
            continues: None,
        })
        .await
        .expect("the start is sent");
    timeout(LIMIT, async {
        loop {
            match agent.rx.recv::<AgentEvent>().await.expect("an event reads") {
                Some(AgentEvent::TurnDone { .. }) => return,
                Some(AgentEvent::Ended { reason }) => panic!("the session ended: {reason}"),
                Some(_) => {}
                None => panic!("the stream closed"),
            }
        }
    })
    .await
    .expect("the turn finished in time");
    let source_rollout = rollout_on(&pair.a, &pair.a_folder, MOVED_ID);

    ask_to_move(&pair.desktop, pair.a.id, pair.b.id, false).await;
    pair.a
        .logged("the move of session s is done on this side")
        .await;
    pair.b.logged("took over codex session s").await;

    // The target stores the conversation for its own checkout, privately,
    // with every other byte as the source had it.
    let b_rollout = pair
        .b
        .home
        .path()
        .join(".codex/sessions/2026/11/04")
        .join(ROLLOUT);
    let moved = fs::read_to_string(&b_rollout).expect("the transcript is in the store");
    let (from, to) = (
        pair.a_folder.display().to_string(),
        pair.b_folder.display().to_string(),
    );
    let original = fs::read_to_string(&source_rollout).expect("the source keeps its own");
    assert!(original.contains(&from) && !original.contains(&to));
    assert!(moved.contains(&to));
    assert_eq!(
        moved.lines().last(),
        original.lines().last(),
        "a line with no folder field is as it was"
    );
    assert!(
        !moved.lines().take(2).any(|line| line.contains(&from)),
        "{moved}"
    );
    assert_eq!(
        fs::metadata(&b_rollout)
            .expect("it exists")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    // It resumed the session in its own checkout.
    let load = line_sent(&pair.work.path().join("sent-b.jsonl"), "session/load").await;
    assert!(
        load.contains(r#""sessionId":"s""#) && load.contains(&to),
        "{load}"
    );
    assert!(!load.contains(&from), "{load}");
    until_progress(&conn_b, "done", |p| p.phase == MovePhase::Done).await;
    // The source ended it, and keeps the transcript.
    let mut list = ready(&conn_a, SESSIONS_PROTOCOL).await;
    list.tx.send(&SessionsRequest::List {}).await.expect("sent");

    match timeout(LIMIT, list.rx.recv::<SessionsReply>())
        .await
        .expect("answered")
        .expect("reads")
    {
        Some(SessionsReply::Sessions { sessions }) => {
            assert!(
                sessions.iter().all(|s| s.state.status == Status::Ended),
                "{sessions:?}"
            );
        }
        other => panic!("not a list: {other:?}"),
    }

    assert!(source_rollout.exists());
    // The first prompt tells the agent the session moved, between which
    // machines and from which folder.
    let mut follow = ready(&conn_b, "codex/1").await;
    follow
        .tx
        .send(&AgentRequest::Attach {
            session: SessionId::from(MOVED_ID),
        })
        .await
        .expect("the attach is sent");
    follow
        .tx
        .send(&AgentRequest::Prompt {
            text: "continue".to_owned(),
        })
        .await
        .expect("the prompt is sent");
    timeout(LIMIT, async {
        loop {
            if let Some(AgentEvent::TurnDone { .. }) = follow
                .rx
                .recv::<AgentEvent>()
                .await
                .expect("an event reads")
            {
                return;
            }
        }
    })
    .await
    .expect("the turn finished in time");
    let log = fs::read_to_string(pair.work.path().join("sent-b.jsonl")).expect("the agent's log");
    let prompt = log
        .lines()
        .find(|line| line.contains("session/prompt") && line.contains("continue"))
        .expect("the prompt reached the agent");
    assert!(
        prompt.contains("moved from another machine, box-a, and now runs on box-b")
            && prompt.contains(&from),
        "{prompt}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_move_waits_for_a_source_that_is_offline_and_goes_on_when_it_returns() {
    let Pair {
        desktop,
        a,
        mut b,
        a_folder,
        b_folder,
        work,
        roots: _roots,
    } = synced_pair_with(None, Some(MOVE_ADAPTER)).await;
    fs::write(a_folder.join("main.rs"), "fn main() {}\n").expect("a file");
    rollout_on(&a, &a_folder, MOVED_ID);
    has_text(&b_folder.join("main.rs"), "fn main() {}\n").await;
    let conn_b = desktop.reach(b.id).await;
    let (a_id, b_id) = (a.id, b.id);
    let down = a.stop().await;

    ask_to_move(&desktop, a_id, b_id, false).await;
    until_progress(&conn_b, "waiting for the source", |p| {
        p.phase == MovePhase::Waiting && p.source_away
    })
    .await;
    let b_rollout = b
        .home
        .path()
        .join(".codex/sessions/2026/11/04")
        .join(ROLLOUT);
    assert!(
        !b_rollout.exists(),
        "nothing is stored before the source answers"
    );
    let log = work.path().join("sent-b.jsonl");
    assert!(
        !fs::read_to_string(&log).is_ok_and(|log| log.contains("session/load")),
        "the session did not start on a guess"
    );

    let _a = down.start().await;
    b.logged("took over codex session s").await;
    let moved = fs::read_to_string(&b_rollout).expect("the transcript is in the store");
    let header: Vec<_> = moved.lines().take(2).collect();
    assert!(
        header
            .iter()
            .all(|line| line.contains(&b_folder.display().to_string()))
    );
    assert!(
        !header
            .iter()
            .any(|line| line.contains(&a_folder.display().to_string()))
    );
    until_progress(&conn_b, "done", |p| p.phase == MovePhase::Done).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_machine_that_cannot_take_the_session_leaves_it_running_where_it_was() {
    // `b` has no folder for the session: it gives up the move before `a`
    // ends anything.
    let mut pair = synced_pair_with(Some(MOVE_ADAPTER), None).await;
    let conn_a = pair.desktop.reach(pair.a.id).await;
    let mut agent = ready(&conn_a, "codex/1").await;
    agent
        .tx
        .send(&AgentRequest::Start {
            cwd: Some(pair.a_folder.display().to_string()),
            prompt: "go".to_owned(),
            model: None,
            effort: None,
            fast: None,
            checkout: None,
            images: Vec::new(),
            assistant: false,
            continues: None,
        })
        .await
        .expect("the start is sent");
    timeout(LIMIT, async {
        loop {
            match agent.rx.recv::<AgentEvent>().await.expect("an event reads") {
                Some(AgentEvent::TurnDone { .. }) => return,
                Some(AgentEvent::Ended { reason }) => panic!("the session ended: {reason}"),
                Some(_) => {}
                None => panic!("the stream closed"),
            }
        }
    })
    .await
    .expect("the turn finished in time");
    rollout_on(&pair.a, &pair.a_folder, MOVED_ID);

    ask_to_move_in(
        &pair.desktop,
        pair.a.id,
        pair.b.id,
        false,
        "missing",
        Vec::new(),
    )
    .await;
    pair.a.logged("the move of session s did not finish").await;
    // `a` still runs the session, and takes a message again.
    let mut follow = ready(&conn_a, "codex/1").await;
    follow
        .tx
        .send(&AgentRequest::Attach {
            session: SessionId::from(MOVED_ID),
        })
        .await
        .expect("the attach is sent");
    follow
        .tx
        .send(&AgentRequest::Prompt {
            text: "carry on".to_owned(),
        })
        .await
        .expect("the prompt is sent");
    line_sent(&pair.work.path().join("sent.jsonl"), "carry on").await;
    let mut list = ready(&conn_a, SESSIONS_PROTOCOL).await;
    list.tx.send(&SessionsRequest::List {}).await.expect("sent");

    match timeout(LIMIT, list.rx.recv::<SessionsReply>())
        .await
        .expect("answered")
        .expect("reads")
    {
        Some(SessionsReply::Sessions { sessions }) => {
            assert!(
                sessions.iter().any(|s| s.state.status != Status::Ended),
                "{sessions:?}"
            );
        }
        other => panic!("not a list: {other:?}"),
    }

    let conn_b = pair.desktop.reach(pair.b.id).await;
    until_progress(&conn_b, "failed", |p| {
        p.phase == MovePhase::Failed
            && p.reason
                .as_deref()
                .is_some_and(|reason| reason.contains("no checkout"))
    })
    .await;
}

/// Starts a session on the node at `conn`, in `cwd`, and waits for its turn.
async fn run_session_in(conn: &Link, cwd: &Path) -> SessionId {
    let mut agent = ready(conn, "codex/1").await;
    agent
        .tx
        .send(&AgentRequest::Start {
            cwd: Some(cwd.display().to_string()),
            prompt: "go".to_owned(),
            model: None,
            effort: None,
            fast: None,
            checkout: None,
            images: Vec::new(),
            assistant: false,
            continues: None,
        })
        .await
        .expect("the start is sent");
    timeout(LIMIT, async {
        let mut id = None;

        loop {
            match agent.rx.recv::<AgentEvent>().await.expect("an event reads") {
                Some(AgentEvent::Attached { session }) => id = Some(session.id),
                Some(AgentEvent::TurnDone { .. }) => return id.expect("attached first"),
                Some(AgentEvent::Ended { reason }) => panic!("the session ended: {reason}"),
                Some(_) => {}
                None => panic!("the stream closed"),
            }
        }
    })
    .await
    .expect("the turn finished in time")
}

/// Two nodes of one mesh running the move adapter, with no `files` and no
/// `sync/proj` record: each has `proj` only in its place record, as a project
/// imported on one machine at a time does.
async fn placed_pair() -> Pair {
    let work = TempDir::new().expect("a temp folder");
    let desktop = desktop().await;
    let roots = [
        TempDir::new().expect("a temp folder"),
        TempDir::new().expect("a temp folder"),
    ];
    let mut a = Node::start(Config {
        name: Some("box-a"),
        agent: Some(adapter_of(MOVE_ADAPTER, &work.path().join("sent.jsonl"))),
        ..Config::default()
    })
    .await;
    let mut b = Node::start(Config {
        name: Some("box-b"),
        agent: Some(adapter_of(MOVE_ADAPTER, &work.path().join("sent-b.jsonl"))),
        ..Config::default()
    })
    .await;
    a.join(&desktop.ticket(DeviceKind::Node).await).await;
    b.join(&desktop.ticket(DeviceKind::Node).await).await;
    let a_folder = roots[0].path().join("proj");
    let b_folder = roots[1].path().join("proj");

    for (node, folder) in [(&a, &a_folder), (&b, &b_folder)] {
        fs::create_dir(folder).expect("a project folder");
        let place = Place {
            folder: folder.display().to_string(),
            imported_ms: 0,
            fork: None,
        };
        desktop
            .mesh
            .set(
                Key::Project(format!("proj/{}", node.id)),
                Some(place.to_bytes().expect("a place encodes")),
            )
            .await
            .expect("the place is written");
    }
    // Written after the places, so a node that logs it has them too.
    set_credential(&desktop, "placed", "PLACED", "yes").await;
    a.logged("from the mesh: 1 credentials").await;
    b.logged("from the mesh: 1 credentials").await;
    Pair {
        desktop,
        a,
        b,
        a_folder,
        b_folder,
        roots,
        work,
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_session_moves_with_its_worktree_once_the_checkouts_match() {
    let mut pair = placed_pair().await;
    let conn_a = pair.desktop.reach(pair.a.id).await;
    let conn_b = pair.desktop.reach(pair.b.id).await;
    // `b` is a clone of `a`; `a` has a commit more, and a worktree the
    // session made, with a commit of its own and an untracked file.
    git(&pair.a_folder, &["init", "-q", "--initial-branch=main"]);
    fs::write(pair.a_folder.join("a.txt"), "one\n").expect("a file");
    git(&pair.a_folder, &["add", "."]);
    git(&pair.a_folder, &["commit", "-q", "-m", "first"]);
    fs::remove_dir(&pair.b_folder).expect("the empty folder goes");
    git(
        pair.roots[1].path(),
        &["clone", "-q", &pair.a_folder.display().to_string(), "proj"],
    );
    fs::write(pair.a_folder.join("a.txt"), "two\n").expect("a change");
    git(&pair.a_folder, &["commit", "-q", "-am", "second"]);
    git(
        &pair.a_folder,
        &["worktree", "add", "-q", "-b", "feat", ".worktrees/feat"],
    );
    let feat = pair.a_folder.join(".worktrees/feat");
    fs::write(feat.join("b.txt"), "branch\n").expect("a file");
    git(&feat, &["add", "b.txt"]);
    git(&feat, &["commit", "-q", "-m", "on feat"]);
    fs::write(feat.join("new.txt"), "untracked\n").expect("a file");
    run_session_in(&conn_a, &pair.a_folder).await;
    rollout_on(&pair.a, &pair.a_folder, MOVED_ID);

    ask_to_move_in(
        &pair.desktop,
        pair.a.id,
        pair.b.id,
        false,
        "",
        vec![feat.display().to_string()],
    )
    .await;
    until_progress(&conn_b, "the wait for the checkouts", |p| {
        p.phase == MovePhase::Files
            && p.reason
                .as_deref()
                .is_some_and(|why| why.starts_with("Waiting for checkouts to match: box-a at "))
    })
    .await;
    git(
        &pair.b_folder,
        &["pull", "-q", "--ff-only", "origin", "main"],
    );

    pair.b.logged("took over codex session s").await;
    let moved = pair.b_folder.join(".worktrees/feat");
    assert_eq!(git(&moved, &["symbolic-ref", "--short", "HEAD"]), "feat");
    assert_eq!(
        fs::read_to_string(moved.join("b.txt")).expect("committed"),
        "branch\n"
    );
    assert_eq!(
        fs::read_to_string(moved.join("new.txt")).expect("uncommitted"),
        "untracked\n"
    );
    pair.a
        .logged("the move of session s is done on this side")
        .await;
    // `a` let its worktree go: the branch is `b`'s now.
    let detached = std::process::Command::new("git")
        .args(["symbolic-ref", "-q", "HEAD"])
        .current_dir(&feat)
        .status()
        .expect("git runs");
    assert!(
        !detached.success(),
        "the source's worktree is still on feat"
    );
}

/// Runs git in `dir` with a fixed author, and what it printed.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A fake agent that resumes sessions, replaying nothing, and holds the first
/// turn of a new one inside a tool call. It ends that turn on `session/cancel`, or once a line
/// comes on the pipe `$2`, and every later turn at once.
const HELD_ADAPTER: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
ended() { printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"%s"}}\n' "$held" "$1"; }
held= loaded=
while read -r line; do
  printf '%s\n' "$line" >> "$1"
  case "$line" in
    *'"method":"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}' ;;
    *'"method":"session/new"'*) reply '{"sessionId":"s"}' ;;
    *'"method":"session/resume"'*) loaded=1; reply '{}' ;;
    *'"method":"session/cancel"'*) ended cancelled ;;
    *'"method":"session/prompt"'*)
      if [ -z "$held$loaded" ]; then
        held=$(id)
        echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Running tests","status":"in_progress"}}}'
        [ -n "$2" ] && { read -r _ < "$2"; ended end_turn; } &
      else
        reply '{"stopReason":"end_turn"}'
      fi ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) reply '{}' ;;
  esac
done
"#;

/// The first event on an agent stream that `pick` takes.
async fn event<T>(agent: &mut Stream, mut pick: impl FnMut(AgentEvent) -> Option<T>) -> T {
    timeout(LIMIT, async {
        loop {
            let event = agent.rx.recv::<AgentEvent>().await.expect("an event reads");

            if let Some(found) = pick(event.expect("the stream stays open")) {
                return found;
            }
        }
    })
    .await
    .expect("the event came in time")
}

/// A new agent stream on `session`, and the session as the node has it now.
async fn attach(conn: &Link, session: &SessionId) -> (Stream, SessionInfo) {
    let mut agent = ready(conn, "codex/1").await;
    agent
        .tx
        .send(&AgentRequest::Attach {
            session: session.clone(),
        })
        .await
        .expect("the attach is sent");
    let info = event(&mut agent, |event| match event {
        AgentEvent::Attached { session } => Some(*session),
        other => panic!("not attached: {other:?}"),
    })
    .await;
    (agent, info)
}

/// Sends `request` on an agent stream and gives the error its answer holds.
async fn ordered(agent: &mut Stream, request: AgentRequest) -> Option<String> {
    agent.tx.send(&request).await.expect("the order is sent");
    event(agent, |event| match event {
        AgentEvent::Ack { error } => Some(error),
        _ => None,
    })
    .await
}

async fn sessions_reply(sessions: &mut Stream) -> SessionsReply {
    timeout(LIMIT, sessions.rx.recv::<SessionsReply>())
        .await
        .expect("answered in time")
        .expect("the answer reads")
        .expect("the stream stays open")
}

/// The ids of the sessions the node lists.
async fn listed(conn: &Link) -> Vec<SessionId> {
    let mut list = ready(conn, SESSIONS_PROTOCOL).await;
    list.tx.send(&SessionsRequest::List {}).await.expect("sent");
    let SessionsReply::Sessions { sessions } = sessions_reply(&mut list).await else {
        panic!("not a list");
    };
    sessions.into_iter().map(|listed| listed.id).collect()
}

async fn transcript(conn: &Link, session: SessionId) -> Vec<Entry> {
    let mut stream = ready(conn, SESSIONS_PROTOCOL).await;
    stream
        .tx
        .send(&SessionsRequest::Transcript {
            session,
            last: 100,
            thoughts: false,
            before: None,
            detail: Detail::Full,
            call: 0,
        })
        .await
        .expect("sent");
    let SessionsReply::Transcript { entries, .. } = sessions_reply(&mut stream).await else {
        panic!("not a transcript");
    };
    entries
}

#[cfg(unix)]
#[tokio::test]
async fn a_question_reaches_two_desktops_and_the_first_answer_ends_it() {
    let first = desktop().await;
    let work = TempDir::new().expect("a temp folder");
    let sent = work.path().join("sent.jsonl");
    let release = work.path().join("release");
    let made = std::process::Command::new("mkfifo").arg(&release).status();
    assert!(made.expect("mkfifo runs").success());
    let (program, mut args) = adapter_of(HELD_ADAPTER, &sent);
    args.push(release.display().to_string());
    let node = Node::start(Config {
        agent: Some((program, args)),
        ..Config::default()
    })
    .await;
    node.join(&first.ticket(DeviceKind::Node).await).await;
    let second = joined(&first.ticket(DeviceKind::Desktop).await, "second").await;
    let conn = first.reach(node.id).await;
    let other = second.reach(node.id).await;
    let session = started(&conn, work.path()).await.expect("it starts");
    line_sent(&sent, "session/prompt").await;
    let (mut follow, _) = attach(&conn, &session).await;
    let mut alerts = Vec::new();

    for conn in [&conn, &other] {
        let mut stream = ready(conn, SESSIONS_PROTOCOL).await;
        stream
            .tx
            .send(&SessionsRequest::FollowAlerts {})
            .await
            .expect("the follow is sent");
        alerts.push(stream);
    }

    // The agent asks in the middle of its turn.
    let mut mcp = Mcp::start(&sent).await;
    let ask = tokio::spawn(async move {
        let args = json!({ "question": "Which branch?", "options": ["main", "release"] });
        mcp.call("ask_user", args).await
    });
    let question = event(&mut follow, |event| match event {
        AgentEvent::Question { question } => Some(question),
        _ => None,
    })
    .await;
    assert_eq!(question.text, "Which branch?");
    let names: Vec<_> = question.options.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["main", "release"]);

    for stream in &mut alerts {
        // The stream may bring other alerts first.
        let asked = loop {
            if let SessionsReply::Alert { alert } = sessions_reply(stream).await
                && let AlertKind::Asks { question } = alert.kind
            {
                break (alert.session, question);
            }
        };
        assert_eq!(asked, (session.clone(), question.clone()));
    }

    let answer = |reply: &str| AgentRequest::Answer {
        question: question.id,
        reply: reply.to_owned(),
    };
    let (mut seconds, shown) = attach(&other, &session).await;
    assert_eq!(shown.question, Some(question.clone()));
    assert_eq!(ordered(&mut seconds, answer("2")).await, None);
    let answered = timeout(LIMIT, ask)
        .await
        .expect("the call answered in time")
        .expect("the call ran");
    assert_eq!(answered, ("The user picked: release".to_owned(), false));

    let status = event(&mut follow, |event| match event {
        AgentEvent::State { state } if state.status != Status::Asking => Some(state.status),
        _ => None,
    })
    .await;
    assert_eq!(status, Status::Working);

    for conn in [&conn, &other] {
        assert_eq!(attach(conn, &session).await.1.question, None);
    }

    assert_eq!(
        ordered(&mut follow, answer("1")).await.as_deref(),
        Some("there is no open question")
    );
    tokio::task::spawn_blocking(move || fs::write(release, "go\n"))
        .await
        .expect("the pipe task ran")
        .expect("the turn is released");
    event(&mut follow, |event| {
        matches!(event, AgentEvent::TurnDone { .. }).then_some(())
    })
    .await;
    assert_eq!(attach(&conn, &session).await.1.state.status, Status::Idle);
    // Neither answer went to the agent as a prompt.
    let log = fs::read_to_string(&sent).expect("the adapter's log");
    assert_eq!(
        log.matches(r#""method":"session/prompt""#).count(),
        1,
        "{log}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_steer_a_queued_prompt_and_a_stop_reach_the_agent_once_each() {
    let desktop = desktop().await;
    let work = TempDir::new().expect("a temp folder");
    let sent = work.path().join("sent.jsonl");
    let node = Node::start(Config {
        agent: Some(adapter_of(HELD_ADAPTER, &sent)),
        ..Config::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let conn = desktop.reach(node.id).await;
    let session = started(&conn, work.path()).await.expect("it starts");
    line_sent(&sent, "session/prompt").await;
    let (mut agent, _) = attach(&conn, &session).await;
    let mut follow = ready(&conn, SESSION_FOLLOW_PROTOCOL).await;
    follow
        .tx
        .send(&FollowSession {
            agent: "codex".into(),
            session: session.clone(),
            last: 100,
            after: None,
            patches: false,
            shown: true,
            detail: Detail::Full,
        })
        .await
        .expect("the follow is sent");

    let mislabelled = AgentRequest::PromptImages {
        text: "look".into(),
        images: vec![Upload {
            name: "shot.png".into(),
            mime: "image/png".into(),
            data: b"GIF89a, not a PNG".to_vec(),
        }],
    };
    assert_eq!(
        ordered(&mut agent, mislabelled).await.as_deref(),
        Some("shot.png is not the image/png it says it is.")
    );
    let steer = AgentRequest::Steer {
        text: "use the other file".into(),
        images: Vec::new(),
    };
    assert_eq!(ordered(&mut agent, steer).await, None);
    assert_eq!(ordered(&mut agent, AgentRequest::Cancel {}).await, None);
    let turn_ends = |turns: u32| {
        move |event| match event {
            AgentEvent::TurnDone { turn, .. } if turn >= turns => Some(()),
            AgentEvent::Ended { reason } => panic!("the session ended: {reason}"),
            _ => None,
        }
    };
    event(&mut agent, turn_ends(2)).await;
    let prompt = AgentRequest::Prompt {
        text: "and then this".into(),
    };
    assert_eq!(ordered(&mut agent, prompt).await, None);
    event(&mut agent, turn_ends(3)).await;

    let log = fs::read_to_string(&sent).expect("the adapter's log");
    let orders: Vec<_> = log
        .lines()
        .filter_map(|line| {
            let line: serde_json::Value = serde_json::from_str(line).expect("JSON");
            match line["method"].as_str()? {
                "session/cancel" => Some("cancel".to_owned()),
                // The last block is the message; Beep's own notes go before it.
                "session/prompt" => {
                    let blocks = line["params"]["prompt"].as_array()?;
                    Some(blocks.last()?["text"].as_str()?.to_owned())
                }
                _ => None,
            }
        })
        .collect();
    assert_eq!(
        orders,
        ["go", "cancel", "use the other file", "and then this"],
        "{log}"
    );
    let mut seen = Followed::default();
    let said = timeout(LIMIT, async {
        loop {
            let said: Vec<_> = seen
                .entries
                .iter()
                .filter(|entry| entry.kind == EntryKind::User)
                .map(|entry| entry.text.clone())
                .collect();

            if said.iter().any(|text| text == "and then this") {
                return said;
            }

            let update = follow.rx.recv::<SessionUpdate>().await;
            seen.apply(update.expect("an update reads").expect("it stays open"));
        }
    })
    .await
    .expect("the transcript followed");
    assert_eq!(said, ["go", "use the other file", "and then this"]);
    let (_, info) = attach(&conn, &session).await;
    assert_eq!(info.state.status, Status::Idle);
    assert_eq!(info.state.queued, 0);
}

#[cfg(unix)]
#[tokio::test]
async fn a_fresh_node_makes_its_key_once_and_stays_in_the_mesh_after_a_restart() {
    use std::os::unix::fs::PermissionsExt;
    // A node with no settings binds the fixed port. Held here, or by the
    // service of this machine, it takes a random one.
    let _held = std::net::UdpSocket::bind(("0.0.0.0", NODE_PORT));
    let desktop = desktop().await;
    let node = Node::start(Config {
        fresh: true,
        ..Config::default()
    })
    .await;
    let key_file = node.dir.path().join("key");
    let key = fs::read(&key_file).expect("a key");
    let mode = fs::metadata(&key_file)
        .expect("it exists")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let settings = node.dir.path().join("node.toml");
    let written = fs::read_to_string(&settings).expect("settings are written");
    // The same port after the restart, so the desktop finds the node again
    // with no discovery.
    fs::write(&settings, format!("{written}port = {}\n", free_port())).expect("a port is set");
    let node = node.restart().await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let echo = json!({ "command": "echo still-here" });
    let conn = desktop.reach(node.id).await;
    let said = tool(&conn, Tool::RunOn, echo).await;
    assert!(
        matches!(&said, Reply::Done { text, .. } if text.contains("still-here")),
        "{said:?}"
    );

    let node = node.restart().await;
    assert_eq!(fs::read(&key_file).expect("the key stays"), key);
    let endpoint = format!("node key {}", node.id);
    assert!(
        node.log.iter().any(|line| line.contains(&endpoint)),
        "{:?}",
        node.log
    );
    let seen = env_after_restart(&desktop, &node).await;
    assert!(seen.contains("got[]"), "{seen}");
    let nodes: Vec<_> = desktop
        .mesh
        .devices()
        .into_iter()
        .filter(|member| member.device.kind == DeviceKind::Node)
        .map(|member| member.device.id)
        .collect();
    assert_eq!(nodes, [node.id]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_deleted_session_leaves_the_lists_and_the_disk_and_nothing_else_goes() {
    let desktop = desktop().await;
    let work = TempDir::new().expect("a temp folder");
    let notes = work.path().join("notes.txt");
    fs::write(&notes, "keep me").expect("a work file");
    let (program, mut args) = adapter_of(TURNS_ADAPTER, &work.path().join("sent.jsonl"));
    args.push("own".to_owned());
    let node = Node::start(Config {
        agent: Some((program, args)),
        port: Some(free_port()),
        ..Config::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let conn = desktop.reach(node.id).await;
    let gone = run_session_in(&conn, work.path()).await;
    let kept = run_session_in(&conn, work.path()).await;
    let gone_rollout = rollout_on(&node, work.path(), gone.as_ref());
    let kept_rollout = rollout_on(&node, work.path(), kept.as_ref());
    let (mut agent, _) = attach(&conn, &gone).await;
    agent
        .tx
        .send(&AgentRequest::Close {})
        .await
        .expect("the close is sent");
    event(&mut agent, |event| {
        matches!(event, AgentEvent::Ended { .. }).then_some(())
    })
    .await;

    let mut sessions = ready(&conn, SESSIONS_PROTOCOL).await;
    sessions
        .tx
        .send(&SessionsRequest::DeleteSession {
            agent: "codex".into(),
            session: gone.clone(),
        })
        .await
        .expect("the delete is sent");
    let deleted = sessions_reply(&mut sessions).await;
    assert!(matches!(deleted, SessionsReply::Deleted {}), "{deleted:?}");
    let mut sessions = ready(&conn, SESSIONS_PROTOCOL).await;
    sessions
        .tx
        .send(&SessionsRequest::DeleteSession {
            agent: "codex".into(),
            session: SessionId::from("../x"),
        })
        .await
        .expect("the delete is sent");
    let refused = sessions_reply(&mut sessions).await;
    assert!(
        matches!(&refused, SessionsReply::Error { message } if message.contains("is not a session id")),
        "{refused:?}"
    );

    assert_eq!(listed(&conn).await, std::slice::from_ref(&kept));
    // A killed node has only the files it last wrote to start from.
    let written = ["reopen.json", "timeline.jsonl"].map(|name| node.dir.path().join(name));
    let holding =
        |file: &PathBuf| fs::read_to_string(file).is_ok_and(|text| text.contains(gone.as_ref()));
    // Short, so a file that is never rewritten fails quickly.
    let dropped = timeout(Duration::from_secs(3), async {
        while written.iter().any(holding) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        dropped.is_ok(),
        "still holding the deleted session: {:?}",
        written
            .iter()
            .filter(|file| holding(file))
            .collect::<Vec<_>>()
    );
    let node = node.restart().await;
    env_after_restart(&desktop, &node).await;
    let conn = desktop.reach(node.id).await;
    assert_eq!(listed(&conn).await, std::slice::from_ref(&kept));

    for dir in [node.dir.path(), node.home.path()] {
        // The search index keeps the id on purpose, as the row that tells
        // its readers the session is gone.
        let holding: Vec<_> = files_holding(dir, gone.as_ref())
            .into_iter()
            .filter(|file| !file.to_string_lossy().starts_with("search.sqlite"))
            .collect();
        assert_eq!(holding, Vec::<PathBuf>::new());
    }

    assert!(!gone_rollout.exists());
    assert!(kept_rollout.exists());
    assert!(!transcript(&conn, kept).await.is_empty());
    assert_eq!(fs::read_to_string(&notes).expect("it stays"), "keep me");
}

impl Node {
    /// Like `logged`, for a line that may have come before the last one
    /// waited for.
    async fn has_logged(&mut self, text: &str) {
        if !self.log.iter().any(|line| line.contains(text)) {
            self.logged(text).await;
        }
    }
}

mod topic_streams {
    use super::*;
    use beep_mesh::PeerClient;
    use beep_proto::node::events::{self, CallReply, Operation, Topic, Value};

    async fn receive(rx: &mut LinkRx) -> events::Reply {
        loop {
            let reply = timeout(LIMIT, rx.recv::<events::Reply>())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            if !matches!(reply, events::Reply::Pong { id: 0 }) {
                return reply;
            }
        }
    }

    async fn subscribe(client: &PeerClient, topics: Vec<Topic>) -> Stream {
        let (tx, mut rx) = client
            .open_sending(
                events::PROTOCOL,
                &events::Request::Watch {
                    id: 1,
                    topics,
                    queries: vec![],
                },
            )
            .await
            .expect("the first attempt opens the topic stream");
        assert_eq!(receive(&mut rx).await, events::Reply::Ready);
        assert_eq!(receive(&mut rx).await, events::Reply::Watching { id: 1 });
        Stream { tx, rx }
    }

    async fn snapshot(rx: &mut LinkRx, topic: &Topic) -> events::Snapshot {
        loop {
            match receive(rx).await {
                events::Reply::Snapshot(state) if &state.topic == topic => return *state,
                events::Reply::Snapshot(_) => {}
                other => panic!("expected current state: {other:?}"),
            }
        }
    }

    fn has_file(value: &Value, name: &str) -> bool {
        matches!(value, Value::Sessions(reply) if match reply.as_ref() {
            beep_proto::node::agent::SessionsReply::Tree { tree, .. } => tree.folders.iter().any(|folder| folder.entries.iter().any(|entry| entry.name == name)),
            beep_proto::node::agent::SessionsReply::Folder { folder } => folder.entries.iter().any(|entry| entry.name == name),
            _ => false,
        })
    }

    #[tokio::test]
    async fn first_subscription_streams_state_and_accepts_concurrent_commands() {
        let root = TempDir::new().unwrap();
        let desktop = desktop().await;
        let node = Node::start(Config {
            files: vec![root.path().to_owned()],
            ..Config::default()
        })
        .await;
        node.join(&desktop.ticket(DeviceKind::Node).await).await;
        let conn = desktop.reach(node.id).await;
        let client = PeerClient::over(conn.mesh, conn.id);
        let files = Topic::keyed("files", root.path().to_str().unwrap());
        let mut stream = subscribe(&client, vec![files.clone(), Topic::new("processes")]).await;
        snapshot(&mut stream.rx, &files).await;
        stream
            .tx
            .send(&events::Request::Call {
                id: 2,
                operation: Box::new(Operation::Process(ProcessRequest::Start {
                    command: "echo duplex-output".into(),
                    cwd: None,
                })),
            })
            .await
            .unwrap();
        stream
            .tx
            .send(&events::Request::Call {
                id: 3,
                operation: Box::new(Operation::Process(ProcessRequest::List {})),
            })
            .await
            .unwrap();
        fs::write(root.path().join("example.txt"), "changed").unwrap();
        let (mut started, mut listed, mut updated) = (false, false, false);
        let mut revision = 0;

        while !(started && listed && updated) {
            match receive(&mut stream.rx).await {
                events::Reply::Result { id: 2, reply } => {
                    assert!(matches!(
                        *reply,
                        CallReply::Process(ProcessReply::Started { .. })
                    ));
                    started = true;
                }
                events::Reply::Result { id: 3, reply } => {
                    assert!(matches!(
                        *reply,
                        CallReply::Process(ProcessReply::Tasks { .. })
                    ));
                    listed = true;
                }
                events::Reply::Snapshot(state) => {
                    assert!(state.revision > revision);
                    revision = state.revision;
                    updated |= state.topic == files && has_file(&state.value, "example.txt");
                }
                other => panic!("unexpected duplex reply: {other:?}"),
            }
        }
    }
}

/// The next report on a usage stream: its session, tokens and place.
async fn next_spend(usage: &mut Stream) -> (String, u64, SpendCursor) {
    loop {
        if let SessionsReply::SessionSpend { usage, at } = sessions_reply(usage).await {
            let tokens = usage.hours.iter().map(|hour| hour.tokens()).sum();
            return (
                usage.session.to_string(),
                tokens,
                at.expect("the node keeps a record"),
            );
        }
    }
}

async fn follow_usage(conn: &Link, after: SpendCursor) -> Stream {
    let mut usage = ready(conn, SESSIONS_PROTOCOL).await;
    usage
        .tx
        .send(&SessionsRequest::FollowUsage {
            history: true,
            after: Some(after),
        })
        .await
        .expect("the node takes it");
    usage
}

#[cfg(unix)]
#[tokio::test]
async fn usage_outlives_the_logs_and_goes_on_from_where_the_caller_was() {
    let desktop = desktop().await;
    let node = Node::start(Config::default()).await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let project = node.home.path().join(".claude/projects/-srv-widget");
    fs::create_dir_all(&project).expect("a project folder");
    let turn = |session: &str, message: &str, tokens: u64| {
        let line = json!({
            "type": "assistant", "sessionId": session, "cwd": "/srv/widget",
            "timestamp": "2026-03-06T09:10:00.000Z", "requestId": message,
            "message": { "id": message, "model": "claude-opus-5-6", "usage": { "input_tokens": tokens, "output_tokens": 0 } },
        });
        format!("{line}\n")
    };
    let (gone, kept) = (project.join("s1.jsonl"), project.join("s2.jsonl"));
    fs::write(&gone, turn("s1", "m1", 100)).expect("a log");
    fs::write(&kept, turn("s2", "m2", 20)).expect("a log");

    let conn = desktop.reach(node.id).await;
    let mut usage = follow_usage(&conn, SpendCursor::default()).await;
    let first = next_spend(&mut usage).await;
    let last = next_spend(&mut usage).await;
    let mut seen = [(first.0, first.1), (last.0, last.1)];
    seen.sort();
    assert_eq!(seen, [("s1".to_owned(), 100), ("s2".to_owned(), 20)]);

    let id = node.id;
    let link = desktop.mesh.peer(id).expect("a link");
    let stopped = node.stop().await;
    // Now, rather than once the dead process is given up on.
    link.close(0u32.into(), b"stopped");
    fs::remove_file(&gone).expect("the agent deletes a log");
    fs::write(&kept, turn("s2", "m2", 20) + &turn("s2", "m3", 5)).expect("a log");
    let _node = stopped.start().await;
    let conn = desktop.reach(id).await;
    let mut usage = follow_usage(&conn, last.2).await;
    let next = next_spend(&mut usage).await;
    assert_eq!((next.0.as_str(), next.1), ("s2", 25));
    // Another caller still hears of the session whose log is gone.
    let mut usage = follow_usage(&conn, SpendCursor::default()).await;
    let old = next_spend(&mut usage).await;
    assert_eq!((old.0.as_str(), old.1), ("s1", 100));
}

#[cfg(unix)]
#[tokio::test]
async fn a_coding_session_uses_the_saved_github_account_of_its_repository() {
    let work = TempDir::new().expect("a temp folder");
    let script = r#"
printf '%s,%s,%s' "$GH_TOKEN" "$BEEP_GH_TOKEN_OCTO_TWO" "$BEEP_GH_TOKEN_ACME_LABS" > "$PWD/seen-env"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
read -r line
reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line
reply "{\"sessionId\":\"s-$$\"}"
read -r line
reply '{"stopReason":"end_turn"}'
cat > /dev/null
"#;
    let desktop = desktop().await;
    let mut node = Node::start(Config {
        files: vec![work.path().to_owned()],
        agent: Some(adapter_of(script, &work.path().join("sent.jsonl"))),
        ..Config::default()
    })
    .await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    set_credential(&desktop, "gh.1.octo-one", "GH_TOKEN", "default-token").await;
    set_credential(
        &desktop,
        "gh.2.octo-two",
        "BEEP_GH_TOKEN_OCTO_TWO",
        "two-token",
    )
    .await;
    set_credential(
        &desktop,
        "gh.2.octo-two~acme-labs",
        "BEEP_GH_TOKEN_ACME_LABS",
        "two-token",
    )
    .await;
    node.logged("from the mesh: 3 credentials").await;

    let make_repo = |name: &str, remotes: &[(&str, &str)]| {
        let dir = work.path().join(name);
        fs::create_dir(&dir).expect("a repo folder");
        git(&dir, &["init", "-q", "--initial-branch=main"]);
        for (remote, url) in remotes {
            git(&dir, &["remote", "add", remote, url]);
        }
        dir
    };
    let acme = make_repo(
        "acme",
        &[("origin", "https://github.com/acme-labs/widget.git")],
    );
    let mirror = make_repo(
        "mirror",
        &[
            ("origin", "https://git.example.com/team/widget.git"),
            ("github", "git@github.com:octo-two/widget.git"),
        ],
    );
    let other = make_repo(
        "other",
        &[("origin", "https://github.com/other-org/widget.git")],
    );

    let conn = desktop.reach(node.id).await;
    for (dir, expected) in [
        (&acme, "two-token,two-token,two-token"),
        (&mirror, "two-token,two-token,two-token"),
        (&other, "default-token,two-token,two-token"),
    ] {
        run_session_in(&conn, dir).await;
        assert_eq!(
            fs::read_to_string(dir.join("seen-env")).expect("the session wrote its env"),
            expected,
            "{}",
            dir.display()
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_companion_messages_an_idle_codex_chat_started_outside_beep() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let desktop = desktop().await;
    let ticket = desktop
        .mesh
        .invite_companion(LIMIT)
        .await
        .expect("a companion ticket");
    let companion = joined(&ticket, "companion").await;
    let node = Node::start(Config::default()).await;
    node.join(&desktop.ticket(DeviceKind::Node).await).await;
    let control = node.home.path().join(".codex/app-server-control");
    fs::create_dir_all(&control).expect("a folder");
    let app_server = tokio::net::UnixListener::bind(control.join("app-server-control.sock"))
        .expect("a fake Codex app server");
    let id = "a7ecc910-d29a-4e9c-91a0-8d08a7cc07f4";
    let conn = companion.reach(node.id).await;

    // Answers Codex's app server calls until the message arrives, and gives its text.
    let codex = async {
        let (stream, _) = app_server.accept().await.expect("the node connects");
        let mut socket = tokio_tungstenite::accept_async(stream)
            .await
            .expect("a websocket");
        loop {
            let frame = socket.next().await.expect("a call").expect("a frame");
            let call: serde_json::Value =
                serde_json::from_str(frame.to_text().expect("text")).expect("JSON");
            let method = call["method"].as_str().expect("a method");
            let result = match method {
                "initialize" => json!({}),
                "initialized" => continue,
                "thread/loaded/list" => json!({"data": [id]}),
                "thread/read" => {
                    json!({"thread": {"id": id, "source": "cli", "status": {"type": "idle"}}})
                }
                "turn/start" => json!({"turn": {"id": "turn"}}),
                other => panic!("unexpected call {other}"),
            };
            let reply = json!({"id": call["id"], "result": result}).to_string();
            socket.send(Message::text(reply)).await.expect("a reply");
            if method == "turn/start" {
                let text = call["params"]["input"][0]["text"].as_str();
                return text.expect("the message").to_owned();
            }
        }
    };
    let send = async {
        loop {
            let args = json!({"id": id, "text": "look at <beep-child> this"});
            let reply = tool(&conn, Tool::SendToAgent, args).await;
            // Until the node has heard the companion is one, it takes it for an agent.
            match &reply {
                Reply::Done { failed: true, text } if text.starts_with("No agent") => {
                    tokio::task::yield_now().await;
                }
                _ => return reply,
            }
        }
    };

    let (reply, heard) = timeout(LIMIT, async { tokio::join!(send, codex) })
        .await
        .expect("the message arrives");
    assert!(
        matches!(reply, Reply::Done { failed: false, .. }),
        "{reply:?}"
    );
    assert!(
        heard.starts_with("<from-session") && !heard.contains("<beep-child>"),
        "{heard}"
    );

    // The companion is also shown the chat to send to.
    let rollout = rollout_on(&node, node.home.path(), id);
    let mut log = fs::OpenOptions::new()
        .append(true)
        .open(rollout)
        .expect("the rollout");
    std::io::Write::write_all(
        &mut log,
        b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n",
    )
    .expect("a turn");
    let listed = tool(&conn, Tool::ListAgents, json!({"outside": true})).await;
    let Reply::Done {
        text,
        failed: false,
    } = listed
    else {
        panic!("{listed:?}");
    };
    assert!(
        text.starts_with("{\"outside\"") && text.contains(id),
        "{text}"
    );
}
