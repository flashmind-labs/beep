//! A chat read as turns, steps and calls, from the node of this computer with a scripted agent.

#![cfg(all(unix, not(any(target_os = "android", target_os = "ios"))))]

#[path = "../src/tests/scratch_home.rs"]
mod scratch_home;

use beep_app::{
    App, Body, Call, Capabilities, Channel, Dirs, HostFacts, Parts, Ran, Reply, Sink, View,
    fleet::Fleet, run, start,
};
use beep_proto::node::desktop::Permissions;
use serde_json::{Map, Value, json};
use std::{os::unix::fs::PermissionsExt, path::Path, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::timeout};
use uuid::Uuid;

const LIMIT: Duration = Duration::from_secs(4);

/// An ACP adapter whose turn says a word, runs two commands, says another and
/// runs two more around a third, which go on until a line comes on the pipe.
const AGENT: &str = r#"#!/bin/sh
[ "$1" = acp ] || exit 0
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
update() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":%s}}\n' "$1"; }
say() { update '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"'"$1"'"}}'; }
call() { update '{"sessionUpdate":"tool_call","toolCallId":"'"$1"'","title":"make '"$1"'","kind":"execute","status":"'"$2"'","rawInput":{"command":"make '"$1"'"},"content":[{"type":"content","content":{"type":"text","text":"'"$1"'-mark"}}]}'; }
while read -r line; do
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s"}' ;;
    *'"session/prompt"'*retry-now*)
      say retrying
      call five in_progress
      read -r _ < "$GATE"
      call six failed
      read -r _ < "$GATE"
      reply '{"stopReason":"end_turn"}' ;;
    *'"session/prompt"'*)
      say looking
      call one completed
      call two completed
      say halfway
      call three in_progress
      say and
      call four in_progress
      read -r _ < "$GATE"
      update '{"sessionUpdate":"tool_call_update","toolCallId":"three","status":"completed"}'
      update '{"sessionUpdate":"tool_call_update","toolCallId":"four","status":"completed"}'
      say finished
      reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;

/// Runs command `name` of `view`; its channel feeds `sent`.
async fn answer(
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
async fn call(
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
struct Followed {
    updates: mpsc::UnboundedReceiver<Body>,
    earlier: u64,
    entries: Vec<Value>,
    cursor: Value,
}

impl Followed {
    /// The next update, joined to the page.
    async fn next(&mut self) -> Value {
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

    async fn until(&mut self, what: &str, done: impl Fn(&[Value], &str) -> bool) {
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
    fn row(&self, what: &str) -> usize {
        self.entries
            .iter()
            .position(|row| text(row).contains(what))
            .unwrap_or_else(|| panic!("no {what}: {:#?}", self.entries))
    }
}

fn text(row: &Value) -> &str {
    row["text"].as_str().unwrap_or("")
}

fn kinds(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .map(|row| row["kind"].as_str().unwrap_or(""))
        .collect()
}

/// The bin folder with the agent, and the pipe that lets its turn end.
fn scripted(dir: &Path) -> std::path::PathBuf {
    let gate = dir.join("gate");
    let made = std::process::Command::new("mkfifo").arg(&gate).status();
    assert!(made.expect("mkfifo runs").success());
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("made");
    let agent = bin.join("flsh");
    std::fs::write(&agent, AGENT).expect("written");
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o700)).expect("runnable");

    // SAFETY: the only test of its binary, before its runtime.
    unsafe {
        std::env::set_var("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        std::env::set_var("GATE", &gate);
        std::env::set_var("BEEP_TEST_BIND", "127.0.0.1:0");
        std::env::set_var("BEEP_TEST_NO_INSTALLS", "1");
        std::env::set_var("BEEP_NODE_TEST", "1");
    }

    gate
}

#[test]
fn a_chat_opens_turn_by_turn() {
    let root = tempfile::tempdir().expect("a folder");
    let gate = scripted(root.path());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime");

    runtime.block_on(async {
        let dirs = Dirs {
            data: root.path().join("data"),
            cache: root.path().join("cache"),
            home: root.path().join("home"),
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
        let quiet = mpsc::unbounded_channel().0;
        let machine = fleet.me.to_string();
        let started = call(
            &app,
            &view,
            &quiet,
            "agent_start",
            json!({ "machineId": machine, "agent": "flsh", "cwd": root.path(), "prompt": "go" }),
        )
        .await;
        let at =
            json!({ "machineId": machine, "agent": "flsh", "session": started["session"]["id"] });
        let args = |more: Value| {
            let mut args = at.clone();
            args.as_object_mut()
                .expect("an object")
                .extend(more.as_object().expect("an object").clone());
            args
        };
        let follow = |id: Uuid| {
            let (sent, updates) = mpsc::unbounded_channel();
            let task = tokio::spawn({
                let (app, view) = (app.clone(), view.clone());
                let args = args(json!({ "id": id, "last": 50, "onEvent": "__CHANNEL__:1" }));
                async move { call(&app, &view, &sent, "agent_follow", args).await }
            });
            let followed = Followed {
                updates,
                earlier: 0,
                entries: Vec::new(),
                cursor: Value::Null,
            };
            (task, followed)
        };

        // While it runs, the command shown open gets its output.
        let id = Uuid::new_v4();
        let (task, mut live) = follow(id);
        live.until("the running commands", |rows, _| {
            rows.iter().any(|row| text(row).contains("make four"))
        })
        .await;
        call(
            &app,
            &view,
            &quiet,
            "agent_follow_show",
            json!({ "id": id }),
        )
        .await;
        let third = live
            .entries
            .iter()
            .position(|row| text(row).contains("make three"))
            .expect("the command");
        assert!(!text(&live.entries[third]).contains("three-mark"));
        // Opened while it runs, a call shows what it has so far; it is not kept.
        let fourth = live.entries.len() - 1;
        let running_row = json!({ "kind": "call", "call": live.entries[fourth]["tool"]["call"] });
        let opening = args(json!({ "at": fourth, "row": running_row }));
        let so_far = call(&app, &view, &quiet, "agent_open", opening).await;
        assert!(text(&so_far["entries"][0]).contains("four-mark"));
        call(
            &app,
            &view,
            &quiet,
            "agent_open_running",
            json!({ "id": id, "at": [third] }),
        )
        .await;
        live.until("its output", |rows, _| {
            text(&rows[third]).contains("three-mark")
        })
        .await;
        let go = || {
            let gate = gate.clone();
            async move {
                tokio::task::spawn_blocking(move || std::fs::write(gate, "go\n").expect("written"))
                    .await
                    .expect("the turn goes on");
            }
        };
        go().await;
        live.until("the answer", |rows, status| {
            status == "idle" && rows.iter().any(|row| text(row).contains("finished"))
        })
        .await;
        call(&app, &view, &quiet, "agent_unfollow", json!({ "id": id })).await;
        task.await.expect("the follow ends");

        // Read again, the finished turn is one fold over its positions.
        let id = Uuid::new_v4();
        let (task, mut chat) = follow(id);
        chat.until("the chat", |rows, _| !rows.is_empty()).await;
        call(
            &app,
            &view,
            &quiet,
            "agent_follow_show",
            json!({ "id": id }),
        )
        .await;
        let mut expected = vec!["folded"; 9];
        (expected[0], expected[8]) = ("user", "agent");
        assert_eq!(kinds(&chat.entries), expected);
        assert_eq!(chat.entries[1]["fold"]["kind"], "Turn");
        assert_eq!(chat.entries[1]["fold"]["len"], 7);
        assert_eq!(chat.entries[2], json!({ "kind": "folded", "text": "" }));

        // A row says what it shows, so the same row opens the same again.
        let row = |shown: &Value| {
            if shown["fold"].is_object() {
                json!({ "kind": "fold", "fold": shown["fold"] })
            } else {
                json!({ "kind": "call", "call": shown["tool"]["call"] })
            }
        };
        let open = async |at: u64, row: Value| {
            let args = args(json!({ "at": at, "row": row }));
            let page = call(&app, &view, &quiet, "agent_open", args).await;
            assert_eq!(page["at"], at);
            page["entries"].as_array().expect("entries").clone()
        };
        let folded = row(&chat.entries[1]);
        let turn = open(1, folded.clone()).await;
        assert_eq!(
            kinds(&turn),
            [
                "agent", "folded", "folded", "agent", "tool", "agent", "tool"
            ]
        );
        assert_eq!(turn[1]["fold"]["len"], 2);
        // The call shown open while it ran still is.
        assert!(text(&turn[4]).contains("three-mark"));
        // The body from while the last one ran was not kept.
        assert_eq!(turn[6]["tool"]["omitted"], true);
        assert!(!text(&turn[6]).contains("four-mark"));
        assert_eq!(open(1, folded).await, turn);

        let steps = open(2, row(&turn[1])).await;
        assert_eq!(kinds(&steps), ["tool", "tool"]);
        assert_eq!(steps[0]["tool"]["omitted"], true);
        assert!(!text(&steps[0]).contains("one-mark"));

        // The node answers with the call that is there, which is another.
        let other = steps[0]["tool"]["call"].as_u64().expect("a hash") ^ 1;
        let moved = args(json!({ "at": 2, "row": { "kind": "call", "call": other } }));
        let refused = answer(&app, &view, &quiet, "agent_open", moved).await;
        assert!(refused.is_err_and(|e| e.contains("moved")));

        let body = open(2, row(&steps[0])).await;
        assert_eq!(body.len(), 1);
        assert!(text(&body[0]).contains("one-mark"));

        // The disk copy has what was opened.
        let kept = timeout(LIMIT, async {
            loop {
                let kept = call(&app, &view, &quiet, "transcript_kept", at.clone()).await;

                if kept["page"]["entries"][2]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("one-mark"))
                {
                    break kept;
                }

                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("kept in time");
        assert!(text(&kept["page"]["entries"][5]).contains("three-mark"));
        assert_eq!(kept["whole"], false);
        call(&app, &view, &quiet, "agent_unfollow", json!({ "id": id })).await;
        task.await.expect("the follow ends");

        // A reader of whole entries does not go on from a page that is not.
        let id = Uuid::new_v4();
        let (sent, updates) = mpsc::unbounded_channel();
        let whole = args(json!({
            "id": id, "last": 50, "after": kept["cursor"], "full": true,
            "onEvent": "__CHANNEL__:1",
        }));
        let task = tokio::spawn({
            let (app, view) = (app.clone(), view.clone());
            async move { call(&app, &view, &sent, "agent_follow", whole).await }
        });
        let mut all = Followed {
            updates,
            earlier: 0,
            entries: Vec::new(),
            cursor: Value::Null,
        };
        all.until("every entry", |rows, _| !rows.is_empty()).await;
        assert_eq!(all.earlier, 0);
        assert!(text(&all.entries[3]).contains("two-mark"));
        call(&app, &view, &quiet, "agent_unfollow", json!({ "id": id })).await;
        task.await.expect("the follow ends");

        // A follow resumed after a running call, or a failed step, sends it
        // from before where it starts.
        let steer = args(json!({ "steer": { "prompt": { "text": "retry-now" } } }));
        // The message can wait in the outbox first, which then sends it.
        let _ = answer(&app, &view, &quiet, "agent_steer", steer).await;

        for step in ["five", "six"] {
            let id = Uuid::new_v4();
            let (task, mut before) = follow(id);
            before
                .until("the step", |rows, _| {
                    rows.iter()
                        .any(|row| text(row).contains(&format!("make {step}")))
                })
                .await;
            call(&app, &view, &quiet, "agent_unfollow", json!({ "id": id })).await;
            task.await.expect("the follow ends");

            let at = before.row(&format!("make {step}"));
            let id = Uuid::new_v4();
            let (sent, updates) = mpsc::unbounded_channel();
            let resume = args(json!({
                "id": id, "last": 50, "after": before.cursor, "onEvent": "__CHANNEL__:1",
            }));
            let task = tokio::spawn({
                let (app, view) = (app.clone(), view.clone());
                async move { call(&app, &view, &sent, "agent_follow", resume).await }
            });
            let mut back = Followed { updates, ..before };
            let first = back.next().await;
            assert_eq!(first["resumed"], true);
            assert!(first["page"]["earlier"].as_u64() > Some(back.earlier + at as u64));

            // The failed step comes unasked, the running one once shown open.
            if step == "five" {
                let open = json!({ "id": id, "at": [back.earlier + at as u64] });
                call(&app, &view, &quiet, "agent_open_running", open).await;
            }

            back.until("its output", |rows, _| {
                text(&rows[at]).contains(&format!("{step}-mark"))
            })
            .await;
            // A follow that failed would have ended by now.
            call(
                &app,
                &view,
                &quiet,
                "agent_follow_show",
                json!({ "id": id }),
            )
            .await;
            call(&app, &view, &quiet, "agent_unfollow", json!({ "id": id })).await;
            task.await.expect("the follow ends");
            go().await;
        }

        running.stop(Duration::from_secs(5)).await;
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
}
