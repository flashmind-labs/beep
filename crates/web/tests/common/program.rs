//! `beep-web` run as its own program, on a home and a data folder of its own, and a browser
//! logged in to it. Everything is on loopback: a test build of the
//! program binds `BEEP_TEST_BIND` with no relay and no discovery.
#![allow(dead_code)]

use crate::common::{Browser, Page};
use beep_mesh::{Mesh, transport_config};
use beep_proto::watched;
use iroh::{Endpoint, SecretKey, address_lookup::memory::MemoryLookup, endpoint::presets};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    net::{SocketAddr, UdpSocket},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{sync::mpsc, time::timeout};

pub const LIMIT: Duration = Duration::from_secs(40);
pub const NAME: &str = "web-box";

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

/// The folders of a `beep-web`, kept over its restarts, and the port its mesh is on.
pub struct Folders {
    pub root: TempDir,
    pub udp: SocketAddr,
    /// What else the program is run with.
    pub env: Vec<(&'static str, String)>,
}

impl Folders {
    pub fn new() -> Self {
        let root = tempfile::tempdir().expect("a folder");

        for folder in ["home", "bin", "tmp", "assets"] {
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
        let udp = UdpSocket::bind("127.0.0.1:0")
            .and_then(|socket| socket.local_addr())
            .expect("a port");

        Self {
            root,
            udp,
            env: Vec::new(),
        }
    }

    /// On Linux longer than a Unix socket's address holds. Elsewhere such a folder is not
    /// served.
    pub fn data(&self) -> PathBuf {
        let name = if cfg!(target_os = "linux") {
            "data-".repeat(24)
        } else {
            "data".to_owned()
        };

        self.root.path().join(name)
    }
}

/// A running `beep-web` and a browser logged in to it.
pub struct Web {
    child: Child,
    pub folders: Folders,
    pub browser: Browser,
    pub cookie: String,
    page: Page,
    calls: u64,
    log: Arc<Mutex<String>>,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();

        if std::thread::panicking() {
            eprintln!("--- beep-web ---\n{}", self.log.lock().expect("the log"));
        }
    }
}

/// The program, listening, with the setup code when it has no password.
async fn run(folders: &Folders) -> (Child, SocketAddr, Option<String>, Arc<Mutex<String>>) {
    let root = folders.root.path();
    let mut child = Command::new(env!("CARGO_BIN_EXE_beep-web"))
        .env_clear()
        .env("HOME", root.join("home"))
        .env("TMPDIR", root.join("tmp"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("BEEP_WEB_DATA", folders.data())
        .env("BEEP_WEB_LISTEN", "127.0.0.1:0")
        .env("BEEP_WEB_ASSETS", root.join("assets"))
        .env("BEEP_WEB_NAME", NAME)
        .env("BEEP_TEST_BIND", folders.udp.to_string())
        .envs(folders.env.iter().map(|(name, value)| (name, value)))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("beep-web starts");
    let stderr = child.stderr.take().expect("piped");
    let log = Arc::new(Mutex::new(String::new()));
    let kept = log.clone();
    let (lines, mut read) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let mut log = kept.lock().expect("the log");
            log.push_str(&line);
            log.push('\n');
            let _ = lines.send(line);
        }
    });

    let has_password = folders.data().join("login.sqlite").exists();
    let (mut address, mut code) = (None, None);
    timeout(LIMIT, async {
        while address.is_none() || (code.is_none() && !has_password) {
            let line = read.recv().await.unwrap_or_else(|| {
                panic!("beep-web ended:\n{}", log.lock().expect("the log"));
            });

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

    (child, address.expect("an address"), code, log)
}

impl Web {
    pub async fn start() -> Self {
        Self::start_in(Folders::new()).await
    }

    pub async fn start_in(folders: Folders) -> Self {
        let (child, address, code, log) = run(&folders).await;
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
            log,
        }
    }

    /// SIGTERM, then the same folders again.
    pub async fn restart(&mut self) {
        let asked = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .expect("kill runs");
        assert!(asked.success());
        let ended = timeout(LIMIT, async {
            loop {
                if let Some(status) = self.child.try_wait().expect("waited") {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("it stops");
        assert!(ended.success(), "{ended}");

        let (child, address, _, log) = run(&self.folders).await;
        self.child = child;
        self.log = log;
        self.browser = Browser::new(address);
        self.page = self.browser.page(&self.cookie).await;
        self.calls = 0;
    }

    /// The page runs a command.
    pub async fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        self.calls += 1;
        self.page.call(self.calls, name, args).await;
        let (ok, value) = self.page.answer(self.calls).await;

        if ok {
            Ok(value.json())
        } else {
            Err(value.json().to_string())
        }
    }

    pub async fn join(&mut self, ticket: &str) -> Result<Value, String> {
        self.call("mesh_join", json!({ "ticket": ticket })).await
    }
}

pub async fn bind(lookup: Option<MemoryLookup>) -> Endpoint {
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

pub async fn until(mesh: &Mesh, ok: impl Fn(&Mesh) -> bool) {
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
