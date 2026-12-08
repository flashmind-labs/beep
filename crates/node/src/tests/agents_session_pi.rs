use super::RPC_BRIDGE_SOURCE;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    net::UnixListener,
    process::{ChildStdout, Command},
};

/// A pi that queues steers and, as pi does, writes the queued ones into
/// the run it aborts.
const FAKE_PI: &str = r#"import * as readline from "node:readline";
let queue = [];
const out = (o) => process.stdout.write(`${JSON.stringify(o)}\n`);
readline.createInterface({ input: process.stdin }).on("line", (line) => {
    const msg = JSON.parse(line);
    switch (msg.type) {
        case "prompt":
            out({ id: msg.id, type: "response", command: "prompt", success: true });
            out({ type: "agent_start" });
            break;
        case "steer":
            queue.push(msg.message);
            out({ type: "queue_update", steering: queue });
            out({ id: msg.id, type: "response", command: "steer", success: true, data: { disposition: "queued" } });
            break;
        case "clear_queue":
            queue = [];
            out({ type: "queue_update", steering: queue });
            out({ id: msg.id, type: "response", command: "clear_queue", success: true });
            break;
        case "abort":
            while (queue.length > 0) {
                queue.shift();
                out({ type: "queue_update", steering: queue });
                out({ type: "message_start", message: { role: "user" } });
            }
            out({ type: "agent_end" });
            out({ id: msg.id, type: "response", command: "abort", success: true });
            out({ type: "agent_settled" });
            break;
    }
});
"#;

async fn until(
    lines: &mut Lines<BufReader<ChildStdout>>,
    seen: &mut Vec<Value>,
    done: impl Fn(&Value) -> bool,
) {
    while let Some(line) = lines.next_line().await.unwrap() {
        let msg: Value = serde_json::from_str(&line).unwrap();
        let found = done(&msg);
        seen.push(msg);
        if found {
            return;
        }
    }
    panic!("the bridge ended first");
}

#[tokio::test]
async fn a_stop_hands_queued_steers_back_instead_of_into_the_aborted_run() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: no node");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let bridge = dir.path().join("rpc-bridge.mjs");
    std::fs::write(&bridge, RPC_BRIDGE_SOURCE).unwrap();
    let fake = dir.path().join("fake-pi.mjs");
    std::fs::write(&fake, FAKE_PI).unwrap();
    let pi = dir.path().join("pi");
    std::fs::write(&pi, format!("#!/bin/sh\nexec node {}\n", fake.display())).unwrap();
    std::fs::set_permissions(&pi, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let sock = dir.path().join("b.sock");
    let listener = UnixListener::bind(&sock).unwrap();

    let mut child = Command::new("node")
        .arg(&bridge)
        .args(["--mode", "rpc"])
        .env("BEEP_PI_COMMAND", &pi)
        .env("BEEP_PI_BRIDGE_SOCK", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    let (ipc, _) = listener.accept().await.unwrap();
    let (ipc_read, mut ipc_write) = ipc.into_split();
    let mut ipc_lines = BufReader::new(ipc_read).lines();
    let mut seen = Vec::new();

    let test = async {
        stdin
            .write_all(b"{\"id\":\"p1\",\"type\":\"prompt\",\"message\":\"work\"}\n")
            .await
            .unwrap();
        until(&mut out, &mut seen, |m| m["type"] == "agent_start").await;

        let steer = json!({ "type": "steer", "reqId": "r1", "message": "dont sleep" });
        ipc_write
            .write_all(format!("{steer}\n").as_bytes())
            .await
            .unwrap();
        until(&mut out, &mut seen, |m| {
            m["type"] == "queue_update" && m["steering"].as_array().is_some_and(|q| q.len() == 1)
        })
        .await;

        stdin
            .write_all(b"{\"id\":\"a1\",\"type\":\"abort\"}\n")
            .await
            .unwrap();
        let result: Value =
            serde_json::from_str(&ipc_lines.next_line().await.unwrap().unwrap()).unwrap();
        until(&mut out, &mut seen, |m| m["type"] == "agent_settled").await;
        result
    };
    let result = tokio::time::timeout(Duration::from_secs(20), test)
        .await
        .expect("the steer came back");

    assert_eq!(
        result,
        json!({ "type": "steerResult", "reqId": "r1", "outcome": "promptRequired" })
    );
    assert!(
        !seen.iter().any(|m| m["notifyType"] == "__beep_steer:r1"),
        "the steer was not reported as delivered"
    );
}
