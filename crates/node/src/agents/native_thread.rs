//! Detect native sessions on their own machine.
//! No resume, fork, new server, or retry on an ambiguous send.
use super::Agents;
use crate::{
    logs::found::{Agent, agy},
    occupancy::{Holding, Occupancy},
};
use anyhow::{Context, bail, ensure};
use beep_proto::SessionId;
use beep_proto::node::agent::{NativeChoice, NativeControls, NativeModel, SessionsReply};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    os::unix::fs::{FileTypeExt, MetadataExt},
};
use std::{path::PathBuf, time::Duration};
use tokio::{net::UnixStream, time::timeout};
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

pub(crate) async fn request(
    occupancy: &Occupancy,
    agent: &str,
    session: &SessionId,
    prompt: Option<&str>,
    choice: Option<&NativeChoice>,
) -> anyhow::Result<SessionsReply> {
    let id: &str = session.as_ref();
    let unavailable = SessionsReply::NativeThread { available: false };
    let ready = SessionsReply::NativeThread { available: true };
    if !matches!(agent, "claude" | "codex" | "agy")
        || !uuid::Uuid::try_parse(id).is_ok_and(|v| v.to_string() == id)
    {
        return Ok(unavailable);
    }
    ensure!(
        agent == "codex" || prompt.is_none(),
        "Open the native terminal to reply"
    );
    let pid = match agent {
        "codex" => {
            // A Codex app server can have the same session loaded as a live
            // Herdr terminal. Prefer the verified foreground owner.
            if prompt.is_none() && crate::machine::env::locate::probed("hc").is_some() {
                let stores = occupancy.stores().clone();
                let key = session.clone();
                if let Some(file) =
                    tokio::task::spawn_blocking(move || stores.file(Some(Agent::Codex), &key))
                        .await?
                    && let Some(pid) = holder(occupancy, session, file).await.pid()
                    && let Some(pane @ SessionsReply::NativeHerdr { .. }) =
                        foreground(agent, pid).await
                {
                    return Ok(pane);
                }
            }
            if codex(
                id,
                prompt.map_or(Action::Check, |text| Action::Send(text, choice)),
            )
            .await?
            {
                return Ok(ready);
            }
            if prompt.is_some() {
                return Ok(unavailable);
            }
            let stores = occupancy.stores().clone();
            let key = session.clone();
            let Some(file) =
                tokio::task::spawn_blocking(move || stores.file(Some(Agent::Codex), &key)).await?
            else {
                return Ok(unavailable);
            };
            holder(occupancy, session, file).await.pid()
        }
        "claude" => {
            let Some(data) = probe(agent, &["agents", "--json"]).await? else {
                return Ok(unavailable);
            };
            let rows: Vec<Value> = serde_json::from_slice(&data)?;
            // A stale background bridge may have the same id as an interactive owner.
            let interactive = rows
                .iter()
                .find(|row| row["kind"] == "interactive" && row["sessionId"] == id);
            if interactive.is_none()
                && rows.iter().any(|row| {
                    row["kind"] == "background"
                        && row["sessionId"] == id
                        && row["id"].as_str() == Some(&id[..8])
                })
            {
                return Ok(ready);
            }
            interactive
                .and_then(|row| row["pid"].as_u64())
                .and_then(|n| u32::try_from(n).ok())
        }
        "agy" => {
            let Some(file) = agy::conversations_dir()
                .map(|d| agy::database(&d, session))
                .filter(|p| p.is_file())
            else {
                return Ok(unavailable);
            };
            let file = agy::presence_file(file);
            let (held, status) = tokio::join!(
                holder(occupancy, session, file),
                probe(agent, &["server", "status"])
            );
            let data = status?.unwrap_or_default();
            let status = String::from_utf8_lossy(&data);
            let server = status
                .lines()
                .find_map(|l| l.trim().strip_prefix("PID: ")?.parse::<u32>().ok());
            // A running server can coexist with an independent owner of this database.
            if status.lines().any(|l| l.trim() == "Status: running")
                && (held == Holding::Closed || held.pid().is_some_and(|pid| Some(pid) == server))
            {
                return Ok(ready);
            }
            held.pid()
        }
        _ => return Ok(unavailable),
    };
    if let Some(pid) = pid {
        return Ok(timeout(Duration::from_secs(3), foreground(agent, pid))
            .await
            .ok()
            .flatten()
            .unwrap_or(SessionsReply::NativeBusy {}));
    }
    Ok(unavailable)
}

/// The chats Codex's app server has loaded, which are those `send` can reach.
pub(crate) async fn loaded() -> anyhow::Result<Vec<SessionId>> {
    let mut found = Vec::new();
    codex("", Action::List(&mut found)).await?;

    Ok(found)
}

/// Hands `text` to a Codex chat started outside Beep, through Codex's app server, which takes
/// it only while the chat is idle. Typing into a terminal instead could answer a permission
/// prompt.
pub(crate) async fn send(agents: &Agents, session: &SessionId, text: &str) -> anyhow::Result<()> {
    let reply = request(&agents.occupancy, "codex", session, Some(text), None).await?;
    ensure!(
        matches!(reply, SessionsReply::NativeThread { available: true }),
        "Only a Beep session, or a Codex chat that Codex's app server has loaded, takes a message."
    );

    Ok(())
}

/// Do not send keys to a shell, a replacement terminal or an approval dialog.
/// Herdr handles draft arbitration. Never force delivery or retry a send.
pub(crate) async fn terminal_turn(
    occupancy: &Occupancy,
    agent: &str,
    session: &SessionId,
    terminal: u32,
    pid: u32,
    prompt: &str,
) -> anyhow::Result<SessionsReply> {
    ensure!(
        !prompt.trim().is_empty()
            && !prompt
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
        "Enter a message without terminal control characters"
    );
    let owner = request(occupancy, agent, session, None, None).await?;
    ensure!(
        matches!(owner, SessionsReply::NativeHerdr { terminal: t, pid: p } if t == terminal && p == pid),
        "The live session changed. Reopen it before sending."
    );
    let address = format!("t{terminal}");
    let bytes = probe("hc", &["get", &address, "--json"])
        .await?
        .context("Terminal unavailable")?;
    let detail: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        detail["address"] == address
            && detail["state"] == "live"
            && detail["foreground"]["pid"] == pid
            && detail["foreground"]["name"] == agent
            && detail["pid"] == pid
            && detail["keep"] == false,
        "Open the original terminal to reply. Its owner changed or it can return to a shell."
    );
    // Working agents can accept another message. Leave input arbitration
    // and approval dialogs to Herdr.
    let params = json!({"terminal": address, "text": prompt});
    let response = timeout(Duration::from_secs(75), deliver(params)).await;
    let Ok(Ok(reply)) = response else {
        bail!("Delivery is uncertain. Check the original session before sending again.");
    };
    ensure!(
        reply["result"]["turn"].is_u64(),
        "Herdr did not confirm delivery. Check the original session before sending again."
    );
    Ok(SessionsReply::NativeThread { available: true })
}

/// Pass message content through stdin so it never appears in the process list.
async fn deliver(params: Value) -> anyhow::Result<Value> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let hc = crate::machine::env::locate::probed("hc").context("Herdr unavailable")?;
    let mut child = crate::process::command(hc)
        .arg("connect")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut bytes = serde_json::to_vec(
        &json!({"jsonrpc":"2.0","id":1,"method":"terminal.send","params":params}),
    )?;
    bytes.push(b'\n');
    let mut stdin = child.stdin.take().context("Herdr input unavailable")?;
    stdin.write_all(&bytes).await?;
    let mut reply = String::new();
    BufReader::new(child.stdout.take().context("Herdr output unavailable")?)
        .read_line(&mut reply)
        .await?;
    drop(stdin);
    let value: Value = serde_json::from_str(&reply)?;
    ensure!(value["id"] == 1, "Unexpected Herdr response");
    Ok(value)
}

async fn holder(occupancy: &Occupancy, session: &SessionId, path: PathBuf) -> Holding {
    occupancy
        .held_files(HashMap::from([(path, session.clone())]))
        .await
        .get(session)
        .copied()
        .unwrap_or(Holding::Unknown)
}

async fn probe(agent: &str, args: &[&str]) -> anyhow::Result<Option<Vec<u8>>> {
    let Some(exe) = crate::machine::env::locate::probed(agent) else {
        return Ok(None);
    };
    let output = timeout(
        Duration::from_secs(5),
        crate::process::command(exe)
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    Ok(output.status.success().then_some(output.stdout))
}

/// Match an identified owner to the foreground process group and its actual tty.
/// Never select a pane by project, title, or the most recent activity.
async fn foreground(agent: &str, pid: u32) -> Option<SessionsReply> {
    let ps = crate::process::command("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "tty=,tpgid=,pgid=,comm="])
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    let mut fields = std::str::from_utf8(&ps.stdout).ok()?.split_whitespace();
    let tty = fields.next()?;
    let group = fields.next()?.parse::<u32>().ok()?;
    if group == 0
        || group != fields.next()?.parse::<u32>().ok()?
        || fields.next()?.rsplit('/').next()? != agent
    {
        return None;
    }
    if let Some(terminal) = herdr(agent, pid).await {
        return Some(SessionsReply::NativeHerdr { terminal, pid });
    }
    let tmux = crate::machine::env::locate::probed("tmux")?;
    let uid = rustix::process::getuid().as_raw();
    let root = std::env::var_os("TMUX_TMPDIR")
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
        .join(format!("tmux-{uid}"));
    let directory = tokio::fs::symlink_metadata(&root).await.ok()?;
    if !directory.is_dir() || directory.uid() != uid || directory.mode() & 0o077 != 0 {
        return None;
    }
    let mut entries = tokio::fs::read_dir(root).await.ok()?;
    while let Some(entry) = entries.next_entry().await.ok()? {
        let Ok(socket) = entry.file_name().into_string() else {
            continue;
        };
        if !socket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            || !entry.file_type().await.ok()?.is_socket()
        {
            continue;
        }
        let Ok(output) = crate::process::command(&tmux)
            .args([
                "-L",
                &socket,
                "list-panes",
                "-a",
                "-F",
                "#{pane_tty} #{pane_current_command} #{pane_id}",
            ])
            .kill_on_drop(true)
            .output()
            .await
        else {
            continue;
        };
        let prefix = format!("/dev/{tty} {agent} %");
        if let Some(pane) = String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|l| l.strip_prefix(&prefix)?.parse::<u32>().ok())
        {
            return Some(SessionsReply::NativePane { socket, pane, pid });
        }
    }
    None
}

/// Herdr owns a separate PTY even when its client is attached from tmux.
/// Only consider local terminal numbers, and require the exact foreground PID.
async fn herdr(agent: &str, pid: u32) -> Option<u32> {
    let kind = match agent {
        "claude" => "claude-code",
        "agy" => "antigravity",
        "codex" => "codex",
        _ => return None,
    };
    let bytes = probe("hc", &["ls", "--json"]).await.ok()??;
    let entries: Value = serde_json::from_slice(&bytes).ok()?;
    for row in entries["terminals"].as_array()? {
        if row["state"] != "live" || row["agent"] != kind {
            continue;
        }
        let Some(address) = row["address"].as_str() else {
            continue;
        };
        let Some(terminal) = address
            .strip_prefix('t')
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if format!("t{terminal}") != address {
            continue;
        }
        let Ok(Some(data)) = probe("hc", &["get", address, "--json"]).await else {
            continue;
        };
        let Ok(detail) = serde_json::from_slice::<Value>(&data) else {
            continue;
        };
        if detail["address"] == address
            && detail["state"] == "live"
            && detail["foreground"]["pid"] == pid
            && detail["foreground"]["name"] == agent
        {
            return Some(terminal);
        }
    }
    None
}

pub(super) async fn controls(
    occupancy: &Occupancy,
    agent: &str,
    session: &SessionId,
) -> anyhow::Result<SessionsReply> {
    let id: &str = session.as_ref();
    ensure!(
        matches!(agent, "claude" | "codex" | "agy")
            && uuid::Uuid::try_parse(id).is_ok_and(|v| v.to_string() == id),
        "Invalid session"
    );
    let claude = if agent == "claude" {
        occupancy.claude().file(session).await?
    } else {
        None
    };
    let stores = occupancy.stores().clone();
    let key = session.clone();
    let kind = agent.to_owned();
    let mut controls = tokio::task::spawn_blocking(move || {
        let mut out = NativeControls::default();
        let file = match kind.as_str() {
            "codex" => stores.file(Some(Agent::Codex), &key),
            "claude" => claude,
            "agy" => {
                if let Some((model, used)) = agy::conversations_dir()
                    .and_then(|d| crate::logs::spend::agy::last_input(&agy::database(&d, &key)))
                {
                    out.model = Some(model);
                    out.used = Some(used);
                }
                None
            }
            _ => None,
        };
        if let Some(lines) = file
            .as_deref()
            .and_then(|p| crate::logs::window::tail_lines(p, 2 * 1024 * 1024).ok())
        {
            for line in lines {
                if !line.contains("token_count")
                    && !line.contains("turn_context")
                    && !line.contains("usage")
                {
                    continue;
                }
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let p = &event["payload"];
                match (kind.as_str(), event["type"].as_str()) {
                    ("codex", Some("turn_context")) => {
                        out.model = p["model"].as_str().map(str::to_owned);
                        out.effort = p["effort"].as_str().map(str::to_owned);
                    }
                    ("codex", Some("event_msg")) if p["type"] == "token_count" => {
                        let info = &p["info"];
                        if let Some(used) = info["last_token_usage"]["total_tokens"].as_u64() {
                            out.used = Some(used);
                            out.size = info["model_context_window"].as_u64();
                        }
                    }
                    ("claude", Some("assistant")) => {
                        let m = &event["message"];
                        let u = &m["usage"];
                        let input = [
                            "input_tokens",
                            "cache_read_input_tokens",
                            "cache_creation_input_tokens",
                        ]
                        .into_iter()
                        .filter_map(|k| u[k].as_u64())
                        .fold(0u64, u64::saturating_add);
                        if input > 0 && m["model"] != "<synthetic>" {
                            out.model = m["model"].as_str().map(str::to_owned);
                            out.used = Some(input);
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    })
    .await?;
    if agent == "codex" {
        // Keep recorded context available even after the daemon disconnects.
        let _ = codex(id, Action::Inspect(&mut controls)).await;
    }
    Ok(SessionsReply::NativeControls { controls })
}

enum Action<'a> {
    Check,
    Inspect(&'a mut NativeControls),
    Send(&'a str, Option<&'a NativeChoice>),
    List(&'a mut Vec<SessionId>),
}

async fn codex(id: &str, action: Action<'_>) -> anyhow::Result<bool> {
    let home = std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))
        .context("No local Codex home")?;
    let path = home.join("app-server-control/app-server-control.sock");
    let request = async {
        let socket = match UnixStream::connect(path).await {
            Ok(socket) => socket,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(false);
            }
            Err(e) => return Err(e.into()),
        };
        exchange(socket, id, action).await
    };
    timeout(Duration::from_secs(10), request)
        .await
        .context("Codex didn’t respond. Check the original chat before retrying.")?
}

async fn exchange(socket: UnixStream, id: &str, action: Action<'_>) -> anyhow::Result<bool> {
    let (mut ws, _) = client_async("ws://localhost/", socket).await?;
    call(
        &mut ws,
        1,
        "initialize",
        json!({"clientInfo":{"name":"beep","version":env!("CARGO_PKG_VERSION")}}),
    )
    .await?;
    ws.send(Message::text(
        json!({"method":"initialized","params":{}}).to_string(),
    ))
    .await?;
    let loaded = call(&mut ws, 2, "thread/loaded/list", json!({})).await?;
    let ids = loaded["data"]
        .as_array()
        .context("Invalid Codex thread list")?;
    let action = match action {
        Action::List(found) => {
            found.extend(ids.iter().filter_map(Value::as_str).map(SessionId::from));
            return Ok(true);
        }
        action => action,
    };
    if !ids.iter().any(|value| value.as_str() == Some(id)) {
        ensure!(
            loaded["nextCursor"].is_null(),
            "Codex returned an incomplete thread list"
        );
        return Ok(false);
    }
    if matches!(action, Action::Check) {
        return Ok(true);
    }
    let details = call(
        &mut ws,
        3,
        "thread/read",
        json!({"threadId":id,"includeTurns":false}),
    )
    .await?;
    let thread = &details["thread"];
    ensure!(
        thread["id"] == id && thread["source"].get("subAgent").is_none(),
        "Select the original Codex conversation"
    );
    let (text, choice) = match action {
        Action::Inspect(out) => {
            if let Some(model) = thread["model"].as_str() {
                out.model = Some(model.to_owned());
            }
            if let Some(effort) = thread["reasoningEffort"].as_str() {
                out.effort = Some(effort.to_owned());
            }
            out.fast = thread["serviceTier"].as_str().map(|v| v == "priority");
            let catalog = call(&mut ws, 4, "model/list", json!({})).await?;
            for model in catalog["data"].as_array().context("Invalid model list")? {
                if model["hidden"] == true {
                    continue;
                }
                let Some(id) = model["model"].as_str() else {
                    continue;
                };
                out.models.push(NativeModel {
                    id: id.to_owned(),
                    label: model["displayName"].as_str().unwrap_or(id).to_owned(),
                    efforts: model["supportedReasoningEfforts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
                        .collect(),
                    default_effort: model["defaultReasoningEffort"].as_str().map(str::to_owned),
                    fast: model["serviceTiers"]
                        .as_array()
                        .is_some_and(|ts| ts.iter().any(|t| t["id"] == "priority")),
                });
            }
            return Ok(true);
        }
        Action::Send(text, choice) => (text, choice),
        Action::Check | Action::List(_) => unreachable!(),
    };
    ensure!(!text.trim().is_empty(), "Enter a message");
    ensure!(
        thread["status"]["type"] == "idle",
        "Codex is busy or disconnected. Wait for the current turn to finish."
    );
    let mut params = json!({"threadId": id, "input": [{"type":"text","text":text}]});
    if let Some(choice) = choice {
        if let Some(model) = &choice.model {
            params["model"] = json!(model);
        }
        if let Some(effort) = &choice.effort {
            params["effort"] = json!(effort);
        }
        if let Some(fast) = choice.fast {
            params["serviceTier"] = if fast { json!("priority") } else { Value::Null };
        }
    }
    let reply = call(&mut ws, 4, "turn/start", params)
        .await
        .context("Check the original chat before sending again")?;
    ensure!(
        reply["turn"]["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty()),
        "No turn confirmation. Check the original chat before retrying."
    );
    Ok(true)
}

async fn call(
    ws: &mut WebSocketStream<UnixStream>,
    id: u8,
    method: &str,
    params: Value,
) -> anyhow::Result<Value> {
    ws.send(Message::text(
        json!({"id":id,"method":method,"params":params}).to_string(),
    ))
    .await?;
    while let Some(frame) = ws.next().await {
        let Message::Text(text) = frame? else {
            continue;
        };
        let mut reply: Value = serde_json::from_str(&text)?;
        if reply["id"] != id || reply.get("method").is_some() {
            continue;
        }
        if let Some(err) = reply["error"]["message"].as_str() {
            bail!("Codex: {err}")
        }
        ensure!(reply.get("result").is_some(), "Invalid Codex response");
        return Ok(reply["result"].take());
    }
    bail!("The local Codex connection closed")
}

#[cfg(test)]
#[path = "../tests/agents_codex_live.rs"]
mod tests;
