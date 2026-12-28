//! `beep-web` run as its own program, on a home and a data folder of its own, and a browser
//! logged in to it. Everything is on loopback: a test build of the program binds
//! `BEEP_TEST_BIND` with no relay and no discovery, and with `BEEP_TEST_NO_INSTALLS` it
//! fetches no tool from the network.
#![allow(dead_code)]

use crate::common::{
    Browser, PASSWORD, Page,
    oauth::{asking, returned, token_of, with},
};
use beep_mesh::{Mesh, transport_config};
use beep_proto::watched;
use iroh::{Endpoint, SecretKey, address_lookup::memory::MemoryLookup, endpoint::presets};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::AsyncBufReadExt,
    sync::{mpsc, watch},
    time::timeout,
};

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

/// The folders of a `beep-web`, kept over its restarts, and the address its mesh is on: any
/// port at first, the one it said from then on.
pub struct Folders {
    pub root: TempDir,
    pub udp: SocketAddr,
    /// Where its problem reports go.
    pub reports: Option<String>,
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
        let udp = SocketAddr::from(([127, 0, 0, 1], 0));

        Self {
            root,
            udp,
            reports: None,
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
    pub child: tokio::process::Child,
    pub folders: Folders,
    pub browser: Browser,
    pub cookie: String,
    pub page: Page,
    pub calls: u64,
    /// The call that has the page told of changes to the machines, once one does.
    watch: Option<u64>,
    pub log: Arc<watch::Sender<String>>,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.start_kill();

        if std::thread::panicking() {
            let said = watched::read_sent(&self.log, String::clone);
            eprintln!("--- beep-web ---\n{said}");
        }
    }
}

/// `beep-web` on `folders`, with its mesh bound to `udp`.
pub fn program(folders: &Folders, udp: SocketAddr) -> Command {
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
        .env("BEEP_WEB_PROJECTS", root.join("home"))
        // A server does not read it: plugins of this folder would run unasked.
        .env("BEEP_PLUGINS_DIR", root.join("dev-plugins"))
        .env("BEEP_TEST_BIND", udp.to_string())
        .env("BEEP_TEST_NO_INSTALLS", "1")
        // Its node waits little and downloads nothing.
        .env("BEEP_NODE_TEST", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(reports) = &folders.reports {
        command.env("BEEP_REPORT_URL", reports);
    }

    command
}

/// The program, listening, with the setup code when it has no password.
async fn run(
    folders: &mut Folders,
) -> (
    tokio::process::Child,
    SocketAddr,
    Option<String>,
    Arc<watch::Sender<String>>,
) {
    let mut child = tokio::process::Command::from(program(folders, folders.udp))
        .kill_on_drop(true)
        .spawn()
        .expect("beep-web starts");
    let stderr = child.stderr.take().expect("piped");
    let log = Arc::new(watch::Sender::new(String::new()));
    let kept = log.clone();
    let (lines, mut read) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut said = tokio::io::BufReader::new(stderr).lines();
        while let Ok(Some(line)) = said.next_line().await {
            kept.send_modify(|log| {
                log.push_str(&line);
                log.push('\n');
            });
            let _ = lines.send(line);
        }
    });

    let has_password = folders.data().join("login.sqlite").exists();
    let (mut address, mut code, mut udp) = (None, None, None);
    timeout(LIMIT, async {
        while address.is_none() || udp.is_none() || (code.is_none() && !has_password) {
            let line = read.recv().await.unwrap_or_else(|| {
                let said = watched::read_sent(&log, String::clone);
                panic!("beep-web ended:\n{said}");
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
    pub async fn start() -> Self {
        Self::start_in(Folders::new()).await
    }

    pub async fn start_in(mut folders: Folders) -> Self {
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

    /// SIGTERM, and waits for the program to end.
    pub async fn stop(&mut self) {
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
    }

    /// The program again on the same folders, after `stop`; its address.
    pub async fn spawn(&mut self) -> SocketAddr {
        let (child, address, _, log) = run(&mut self.folders).await;
        self.child = child;
        self.log = log;
        address
    }

    /// `stop`, then the same folders again.
    pub async fn restart(&mut self) {
        self.stop().await;
        let address = self.spawn().await;
        self.browser = Browser::new(address);
        self.page = self.browser.page(&self.cookie).await;
        self.calls = 0;
        self.watch = None;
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

    /// The page runs a command that saves, and downloads the file it is offered.
    pub async fn download(&mut self, name: &str, args: Value) -> (String, Vec<u8>) {
        self.calls += 1;
        self.page.call(self.calls, name, args).await;
        let mut offered = None;
        loop {
            let frame = self.page.next().await;
            match frame[0].number() {
                4 if frame[2].text() == "web-download" => offered = Some(frame[3].json()),
                kind @ (0 | 1) if frame[2].number() == self.calls => {
                    assert_eq!(kind, 0, "{frame:?}");
                    break;
                }
                _ => {}
            }
        }
        let offered = offered.expect("a download is offered");
        let path = offered["url"].as_str().expect("an address");
        let bytes = self
            .browser
            .client
            .get(format!("http://{}{path}", self.browser.address))
            .header("cookie", &self.cookie)
            .send()
            .await
            .expect("an answer")
            .error_for_status()
            .expect("the file")
            .bytes()
            .await
            .expect("whole");

        (
            offered["name"].as_str().expect("a name").to_owned(),
            bytes.to_vec(),
        )
    }

    /// The machines the page lists, once `ready` holds of them: listed again each time the
    /// page is told they changed.
    pub async fn machines(&mut self, ready: impl Fn(&[Value]) -> bool) -> Vec<Value> {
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

    pub async fn join(&mut self, ticket: &str) -> Result<Value, String> {
        self.call("mesh_join", json!({ "ticket": ticket })).await
    }

    /// Waits until the program logged `line`.
    pub async fn said(&self, line: &str) {
        let mut log = self.log.subscribe();
        timeout(LIMIT, watched::wait_for(&mut log, |log| log.contains(line)))
            .await
            .unwrap_or_else(|_| panic!("never said {line:?}"))
            .expect("the log goes on");
    }

    /// The access token of an assistant the owner allowed `access`.
    pub async fn assistant(&self, access: &str) -> String {
        let at = self.browser.local();
        let client = self.browser.register(&at).await;
        let allow = with(
            &asking(&client),
            json!({ "allow": true, "access": access, "password": PASSWORD }),
        );
        let answer = self.browser.consent(&at, &self.cookie, &allow).await;
        let code = returned(&answer, "code").unwrap_or_else(|| panic!("no code: {answer:?}"));
        let tokens = self.browser.exchange(&at, &client, &code).await;

        token_of(&tokens, "access_token").to_owned()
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
