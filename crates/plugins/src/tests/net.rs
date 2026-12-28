use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::*;
use crate::host::{Handler, Host};
use crate::ident::Permission;
use crate::instance::{ComposerContext, Instance, InstanceBatch, InstanceKey, SlotContext};
use crate::managed::{Origin, Policy};
use crate::state::PluginState;
use crate::topic::Topic;
use crate::ui::{Node, Placement};

#[test]
fn matches_enforces_scheme_host_and_port() {
    let api: NetHost = "api.example.com".parse().unwrap();
    assert!(api.matches(&Url::parse("https://api.example.com/v1").unwrap()));
    assert!(api.matches(&Url::parse("https://api.example.com:443/v1").unwrap()));
    assert!(!api.matches(&Url::parse("http://api.example.com/v1").unwrap()));
    assert!(!api.matches(&Url::parse("https://api.example.com:8443/v1").unwrap()));
    assert!(!api.matches(&Url::parse("https://sub.api.example.com/v1").unwrap()));
    assert!(!api.matches(&Url::parse("https://user:pass@api.example.com/v1").unwrap()));

    let local: NetHost = "127.0.0.1:8080".parse().unwrap();
    assert!(local.matches(&Url::parse("http://127.0.0.1:8080/ok").unwrap()));
    assert!(local.matches(&Url::parse("https://127.0.0.1:8080/ok").unwrap()));
    assert!(!local.matches(&Url::parse("http://127.0.0.1:8081/no").unwrap()));
    assert!(!local.matches(&Url::parse("http://localhost:8080/no").unwrap()));
}

struct Capture(mpsc::Sender<Vec<Placement>>);

impl Handler for Capture {
    fn shown(&self, placements: &[Placement]) {
        let _ = self.0.send(placements.to_vec());
    }

    fn wanted(&self, _: &[Topic]) {}
}

fn wait_for_text(rx: &mpsc::Receiver<Vec<Placement>>, expected_prefix: &str) -> String {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while let Ok(placements) =
        rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
    {
        if let Some(Placement {
            node: Node::Text { text, .. },
            ..
        }) = placements.first()
            && text.starts_with(expected_prefix)
        {
            return text.clone();
        }
    }
    panic!("timed out waiting for placement starting with {expected_prefix:?}");
}

fn spawn_http_once(response: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(response.as_bytes());
        }
    });
    port
}

fn composer() -> Instance {
    Instance {
        key: InstanceKey::try_from("composer".to_owned()).unwrap(),
        context: SlotContext::Composer(ComposerContext {
            machine: "build-box".to_owned(),
            session: "s1".to_owned(),
        }),
    }
}

#[test]
fn host_fetches_allowlisted_loopback_and_blocks_disallowed_hosts() {
    let port = spawn_http_once(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 14\r\nConnection: close\r\n\r\n{\"price\":9500}",
    );
    let redirect_port = spawn_http_once(
        "HTTP/1.1 302 Found\r\nLocation: https://evil.example.com/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );

    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("net-test");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("beep-plugin.json"),
        format!(
            r#"{{
              "id": "net-test",
              "name": "Net Test",
              "version": "0.1.0",
              "api": 3,
              "permissions": ["ui.add", "net"],
              "net": ["127.0.0.1:{port}", "127.0.0.1:{redirect_port}"]
            }}"#
        ),
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        format!(
            r#"
            const out = beep.state("loading");
            async function run() {{
              const okRes = await beep.fetch("http://127.0.0.1:{port}/price");
              const data = okRes.json();
              let blocked = "";
              try {{
                await beep.fetch("https://blocked.example.com/x");
              }} catch (err) {{
                blocked = String(err.message || err);
              }}
              let redirectBlocked = "";
              try {{
                await beep.fetch("http://127.0.0.1:{redirect_port}/jump");
              }} catch (err) {{
                redirectBlocked = String(err.message || err);
              }}
              out.set(`done:${{data.price}}|${{blocked.includes("allowlist")}}|${{redirectBlocked.includes("fetch failed")}}`);
            }}
            run();
            beep.place({{ slot: "composer" }}, () => beep.text(out.get()));
            "#
        ),
    )
    .unwrap();

    let (tx, rx) = mpsc::channel();
    let host = Host::start(
        root.path().to_path_buf(),
        Capture(tx),
        Policy::Dev,
        &[],
        Reach::Any,
    )
    .unwrap();
    host.set_visible("main", true);
    host.set_instances(
        "main",
        InstanceBatch {
            reset: true,
            shown: vec![composer()],
            gone: Vec::new(),
        },
    )
    .unwrap();

    let rendered = wait_for_text(&rx, "done:");
    assert_eq!(rendered, "done:9500|true|true");
}

#[test]
fn adding_a_new_net_host_requires_reapproval_and_shows_in_preview() {
    let root = tempfile::tempdir().unwrap();
    let staged = tempfile::tempdir().unwrap();

    let write_pkg = |dir: &std::path::Path, hosts: &str, version: &str| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("beep-plugin.json"),
            format!(
                r#"{{
                  "id": "ticker",
                  "name": "Ticker",
                  "version": "{version}",
                  "api": 3,
                  "permissions": ["ui.add", "net"],
                  "net": [{hosts}]
                }}"#
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("main.js"),
            r#"beep.place({ slot: "composer" }, () => beep.text("hi"));"#,
        )
        .unwrap();
    };

    let (tx, _rx) = mpsc::channel();
    let host = Host::start(
        root.path().to_path_buf(),
        Capture(tx),
        Policy::Managed,
        &[],
        Reach::Any,
    )
    .unwrap();

    write_pkg(staged.path(), r#""api.one.example""#, "0.1.0");
    let first = host.preview_install(staged.path(), &Origin::Local).unwrap();
    assert_eq!(first.net, vec!["api.one.example".parse().unwrap()]);
    assert_eq!(first.added_net, vec!["api.one.example".parse().unwrap()]);
    assert!(first.removed_net.is_empty());

    host.install(staged.path(), Origin::Local).unwrap();

    write_pkg(
        staged.path(),
        r#""api.one.example", "api.two.example""#,
        "0.2.0",
    );
    let update = host.preview_install(staged.path(), &Origin::Local).unwrap();
    assert_eq!(update.added_net, vec!["api.two.example".parse().unwrap()]);
    assert!(update.removed_net.is_empty());

    // Simulate an out-of-band manifest edit adding a host without re-approving.
    write_pkg(
        &root.path().join("ticker"),
        r#""api.one.example", "api.two.example""#,
        "0.2.0",
    );
    let preview = host.preview_allow(&"ticker".parse().unwrap()).unwrap();
    assert_eq!(preview.added_net, vec!["api.two.example".parse().unwrap()]);

    host.set_enabled(&"ticker".parse().unwrap(), true).unwrap();
    let status = host
        .status()
        .into_iter()
        .find(|s| s.id.to_string() == "ticker")
        .unwrap();
    assert_eq!(
        status.state,
        PluginState::NeedsApproval {
            missing: vec![Permission::Net]
        }
    );

    host.approve(&"ticker".parse().unwrap()).unwrap();
    let approved = host
        .status()
        .into_iter()
        .find(|s| s.id.to_string() == "ticker")
        .unwrap();
    assert_ne!(
        approved.state,
        PluginState::NeedsApproval {
            missing: vec![Permission::Net]
        }
    );
}
