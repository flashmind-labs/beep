//! Plugins on a `beep-web`, run as its own program: one installed from a folder on the server
//! shows in every page, its requests do not reach the server or its network, and plugins
//! rest while no page is looked at.
#![cfg(unix)]

mod common;
#[path = "common/program.rs"]
mod program;
#[path = "../../app/src/tests/scratch_home.rs"]
mod scratch_home;

use common::{Item, Page};
use program::{Folders, LIMIT, Web};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Read, net::TcpListener, path::Path, time::Duration};
use tokio::time::timeout;

/// A page, and the placements and statuses it was last told of.
struct Tab {
    page: Page,
    calls: u64,
    placed: Value,
    statuses: Value,
}

impl Tab {
    fn new(page: Page) -> Self {
        Self {
            page,
            calls: 0,
            placed: json!([]),
            statuses: json!([]),
        }
    }

    /// The next frame, with what it tells of the plugins noted.
    async fn next(&mut self) -> Vec<Item> {
        let frame = self.page.next().await;
        if frame[0].number() == 4 {
            match frame[2].text() {
                "plugins-changed" => self.placed = frame[3].json(),
                "plugins-status" => self.statuses = frame[3].json(),
                _ => {}
            }
        }

        frame
    }

    async fn call(&mut self, name: &str, args: Value) -> Value {
        self.answer(name, args).await.json()
    }

    /// What a command answered, as it came.
    async fn answer(&mut self, name: &str, args: Value) -> Item {
        self.calls += 1;
        self.page.call(self.calls, name, args).await;
        loop {
            let mut frame = self.next().await;
            let kind = frame[0].number();
            if kind <= 1 && frame[2].number() == self.calls {
                assert_eq!(kind, 0, "{name}: {frame:?}");
                return frame.remove(3);
            }
        }
    }

    /// Reads until `ready` holds of the placements the page was told of.
    async fn told(&mut self, ready: impl Fn(&[Value]) -> bool) {
        let told = timeout(LIMIT, async {
            while !ready(self.placed.as_array().expect("placements")) {
                self.next().await;
            }
        })
        .await;

        assert!(told.is_ok(), "never told: {}", self.placed);
    }

    /// Reads until the page is told that plugin `id` is in `state`.
    async fn told_state(&mut self, id: &str, state: &str) {
        let is = |statuses: &Value| {
            let rows = statuses.as_array().expect("statuses");
            rows.iter()
                .any(|row| row["id"] == id && row["state"] == state)
        };
        let told = timeout(LIMIT, async {
            while !is(&self.statuses) {
                self.next().await;
            }
        })
        .await;

        assert!(told.is_ok(), "never {state}: {}", self.statuses);
    }

    /// Reports the slots on the page as one that started over does.
    async fn shows(&mut self, instances: Value) {
        let batch = json!({ "reset": true, "shown": instances, "gone": [] });
        self.call("plugins_instances", json!({ "batch": batch }))
            .await;
    }

    async fn install(&mut self, folder: &Path) {
        let staged = self
            .call("plugins_stage_folder", json!({ "folder": folder }))
            .await;
        self.call("plugins_confirm", json!({ "stage": staged["stage"] }))
            .await;
    }
}

fn header(session: &str) -> Value {
    json!({
        "key": session,
        "slot": "session.header",
        "context": { "machine": "m", "session": session },
    })
}

/// The instances of the session header that have something placed.
fn headers(placed: &[Value]) -> BTreeSet<&str> {
    placed
        .iter()
        .filter(|placement| placement["slot"] == "session.header")
        .filter_map(|placement| placement["instance"].as_str())
        .collect()
}

fn write_plugin(folder: &Path, id: &str, net: &[String], main: &str) {
    std::fs::create_dir_all(folder).expect("made");
    let permissions = if net.is_empty() {
        json!(["ui.add"])
    } else {
        json!(["ui.add", "net"])
    };
    let manifest = json!({
        "id": id, "name": id, "version": "0.1.0", "permissions": permissions, "net": net,
    });
    std::fs::write(folder.join("beep-plugin.json"), manifest.to_string()).expect("written");
    std::fs::write(folder.join("main.js"), main).expect("written");
}

#[tokio::test]
async fn a_plugin_installed_on_the_server_shows_in_every_page_and_reaches_no_local_address() {
    let folders = Folders::new();
    let development = folders.root.path().join("dev-plugins/unasked");
    write_plugin(&development, "unasked", &[], "");
    let local = TcpListener::bind("127.0.0.1:0").expect("a listener");
    local.set_nonblocking(true).expect("nonblocking");
    let port = local.local_addr().expect("an address").port();
    let probe = folders.root.path().join("home/probe");
    write_plugin(
        &probe,
        "probe",
        &[format!("127.0.0.1:{port}"), format!("localhost:{port}")],
        &format!(
            r#"const said = beep.state("asking");
            const ask = url => beep.fetch(url).then(() => "reached", e => String(e.message || e));
            Promise.all([ask("http://127.0.0.1:{port}/probe"), ask("http://localhost:{port}/probe")])
              .then(answers => said.set(answers.join("\n")));
            beep.place({{ slot: "composer" }}, () => beep.text(said.get()));"#
        ),
    );
    let mut web = Web::start_in(folders).await;
    let mut first = Tab::new(web.browser.page(&web.cookie).await);
    let mut second = Tab::new(web.browser.page(&web.cookie).await);
    let listed = first.call("plugins_status", json!({})).await;
    assert!(!listed.to_string().contains("unasked"), "{listed}");

    let composer = json!({
        "key": "composer",
        "slot": "composer",
        "context": { "machine": "m", "session": "a" },
    });
    first.shows(json!([header("a"), composer])).await;
    second.shows(json!([header("b")])).await;
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples");
    let notes = examples
        .join("session-notes")
        .canonicalize()
        .expect("there");
    first.install(&notes).await;

    let both = BTreeSet::from(["a", "b"]);
    first.told(|placed| headers(placed) == both).await;
    second.told(|placed| headers(placed) == both).await;

    // The second page loads again with no session open: the first keeps its own.
    second.shows(json!([])).await;
    let kept = BTreeSet::from(["a"]);
    first.told(|placed| headers(placed) == kept).await;
    second.told(|placed| headers(placed) == kept).await;

    first.install(&probe).await;
    let refused = "a plugin on a server reaches public addresses only";
    first
        .told(|placed| {
            let said = placed
                .iter()
                .find(|placement| placement["plugin"] == "probe")
                .and_then(|placement| placement["node"]["text"].as_str());

            said.is_some_and(|said| said.matches(refused).count() == 2)
        })
        .await;
    // Other programs of the machine ask new ports what they serve: only the plugin's own
    // request counts.
    let asked: Vec<String> = local
        .incoming()
        .map_while(Result::ok)
        .map(|mut stream| {
            stream.set_nonblocking(false).expect("blocking");
            stream
                .set_read_timeout(Some(Duration::from_millis(500)))
                .expect("a limit");
            let mut request = [0; 512];
            let read = stream.read(&mut request).unwrap_or(0);

            String::from_utf8_lossy(&request[..read]).into_owned()
        })
        .collect();
    assert!(
        !asked.iter().any(|request| request.contains("/probe")),
        "{asked:?}"
    );

    // A built-in shows too, and the page gets its pictures.
    first
        .call(
            "plugins_enable",
            json!({ "id": "composer-cat", "enabled": true }),
        )
        .await;
    first
        .told(|placed| placed.iter().any(|p| p["plugin"] == "composer-cat"))
        .await;
    let cat = first
        .placed
        .as_array()
        .and_then(|placed| placed.iter().find(|p| p["plugin"] == "composer-cat"))
        .expect("the cat");
    let hash = cat["node"]["frames"][0]["hash"].clone();
    let picture = first.answer("plugins_asset", json!({ "hash": hash })).await;
    let Item::Bytes(picture) = picture else {
        panic!("a picture comes as bytes: {picture:?}");
    };
    assert!(picture.starts_with(b"\x89PNG"));

    // With every page hidden the plugins rest.
    for socket in [
        &mut web.page.socket,
        &mut first.page.socket,
        &mut second.page.socket,
    ] {
        common::send(socket, &(1, false)).await;
    }
    first.told_state("composer-cat", "paused").await;

    web.stop().await;
}
