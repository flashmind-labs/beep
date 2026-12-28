//! An app with its node, for the tests of chats read step by step.

use beep_app::{
    App, Body, Call, Capabilities, Channel, Dirs, HostFacts, Parts, Ran, Reply, Running, Sink,
    View, fleet::Fleet, run, start,
};
use beep_proto::node::desktop::Permissions;
use serde_json::{Map, Value};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::timeout};

pub const LIMIT: Duration = Duration::from_secs(4);

/// Sets what a node reads from the environment, with `path` for its programs.
///
/// Each test of these is the only one of its binary, so nothing else reads
/// the environment meanwhile.
pub fn environment(path: &str) {
    // SAFETY: the only test of its binary, before its runtime.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("BEEP_TEST_BIND", "127.0.0.1:0");
        std::env::set_var("BEEP_TEST_NO_INSTALLS", "1");
        std::env::set_var("BEEP_NODE_TEST", "1");
    }
}

/// The app over folders in `root`, its mesh ready, and a window of it.
pub async fn started(root: &Path) -> (App, Arc<Fleet>, View, Running) {
    let dirs = Dirs {
        data: root.join("data"),
        cache: root.join("cache"),
        home: root.join("home"),
    };
    let facts = HostFacts {
        version: "0.0.0".into(),
        name: Arc::new(|| "build-box".to_owned()),
        autostart: Box::new(|| false),
        permissions: Permissions::default,
        downloads: Box::new(|| None),
        looking_at: Box::new(Vec::new),
    };
    let app = App::new(dirs, facts, mpsc::unbounded_channel().0);
    let parts = Parts {
        version: "0.0.0",
        capabilities: Capabilities {
            local_host: true,
            metrics_recording: false,
            autostart: false,
            image_clipboard: false,
            desktop_control: false,
            option_taps: false,
            native_files: false,
            syncthing: false,
            plugins: false,
            forwards: false,
            app_window: false,
            voice: false,
            reports: false,
            login_sessions: false,
            auto_projects: false,
        },
        preview_origin: "https://beep.example.com/preview/".into(),
        extra: Vec::new(),
        always_lent: true,
        logs: None,
    };
    let running = start(&app, parts).await.expect("the app starts");
    let fleet = app.state::<Arc<Fleet>>();
    timeout(LIMIT, fleet.ready())
        .await
        .expect("a mesh in time")
        .expect("a mesh");
    let view = app.open_view(
        "a",
        Sink {
            emit: Box::new(|_, _| true),
            visible: Box::new(|| true),
        },
    );
    let fleet = fleet.inner().clone();

    (app, fleet, view, running)
}

/// Runs command `name` of `view`; its channel feeds `sent`.
pub async fn answer(
    app: &App,
    view: &View,
    sent: &mpsc::UnboundedSender<Body>,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    let sent = sent.clone();
    let call = Call {
        app: app.clone(),
        view: view.clone(),
        args: match args {
            Value::Object(args) => args,
            _ => Map::new(),
        },
        channels: Arc::new(move |_| {
            let sent = sent.clone();
            Some(Channel::new(move |body| {
                let _ = sent.send(body);
                Ok(())
            }))
        }),
    };
    let reply = match run(name, call) {
        Ran::Now(reply) => reply,
        Ran::Later(reply) => reply.await,
    };

    match reply {
        Ok(Reply::Json(json)) => Ok(serde_json::from_str(json.get()).expect("JSON")),
        Ok(Reply::Raw(_)) => panic!("{name} answered bytes"),
        Err(e) => Err(e.to_string()),
    }
}

/// As `answer`, for a command that succeeds.
pub async fn call(
    app: &App,
    view: &View,
    sent: &mpsc::UnboundedSender<Body>,
    name: &str,
    args: Value,
) -> Value {
    answer(app, view, sent, name, args)
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The page a follow holds, joined from its updates as the window joins them.
pub struct Followed {
    pub updates: mpsc::UnboundedReceiver<Body>,
    pub earlier: u64,
    pub entries: Vec<Value>,
    pub cursor: Value,
}

impl Followed {
    /// The next update, joined to the page.
    pub async fn next(&mut self) -> Value {
        let Ok(Some(Body::Json(update))) = timeout(LIMIT, self.updates.recv()).await else {
            panic!("no update came: {:#?}", self.entries);
        };
        let update: Value = serde_json::from_str(update.get()).expect("JSON");
        let page = &update["page"];
        let earlier = page["earlier"].as_u64().expect("a position");
        let entries = page["entries"].as_array().expect("entries");
        let append = update["kind"] == "delta" || update["resumed"] == true;

        if self.entries.is_empty() || !append {
            self.earlier = earlier;
            self.entries.clone_from(entries);
        } else {
            self.entries
                .truncate(usize::try_from(earlier - self.earlier).expect("in the page"));
            self.entries.extend(entries.iter().cloned());
        }

        self.cursor = update["cursor"].clone();
        assert_eq!(
            self.earlier + self.entries.len() as u64,
            self.cursor["next"].as_u64().expect("an end"),
            "one entry a position"
        );

        update
    }

    pub async fn until(&mut self, what: &str, done: impl Fn(&[Value], &str) -> bool) {
        let waited = timeout(LIMIT, async {
            loop {
                let update = self.next().await;
                let status = update["page"]["session"]["status"].as_str().unwrap_or("");

                if done(&self.entries, status) {
                    break;
                }
            }
        })
        .await;
        assert!(waited.is_ok(), "{what} did not come: {:#?}", self.entries);
    }

    /// The position of the row that says `text`.
    pub fn row(&self, what: &str) -> usize {
        self.entries
            .iter()
            .position(|row| text(row).contains(what))
            .unwrap_or_else(|| panic!("no {what}: {:#?}", self.entries))
    }
}

pub fn text(row: &Value) -> &str {
    row["text"].as_str().unwrap_or("")
}
