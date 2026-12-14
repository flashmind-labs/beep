//! Stdio JSON-RPC 2.0 MCP server for `beep-companion mcp`.

use crate::client::Companion;
use crate::error::CompanionError;
use crate::types::{DeviceAction, DeviceResult, RemoteRun, StartAgent};
use base64::{Engine, engine::general_purpose::STANDARD};
use beep_proto::node::device::{Button, DeviceId, Key};
use futures::{StreamExt, stream::FuturesUnordered};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    time::Duration,
};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::task::AbortHandle;

/// Server name advertised in MCP `initialize`.
pub const SERVER_NAME: &str = "beep-companion";
/// Supported MCP protocol versions, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// Maximum concurrent tool calls per stdio connection.
const MAX_RUNNING: usize = 8;
/// Maximum queued requests waiting for an execution slot (while notifications/cancelled still read).
const MAX_PENDING: usize = 64;
/// Maximum line length accepted from stdin (1 MiB).
const MAX_LINE: usize = 1024 * 1024;
/// Default wait timeout for `wait_for_session` in seconds.
const DEFAULT_WAIT_SECS: u64 = 300;

enum LineRead {
    Eof,
    Line(String),
    InvalidUtf8,
    TooLong,
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> std::io::Result<LineRead> {
    let mut buf = Vec::new();
    let mut too_long = false;

    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if buf.is_empty() && !too_long {
                Ok(LineRead::Eof)
            } else if too_long {
                Ok(LineRead::TooLong)
            } else {
                Ok(match String::from_utf8(buf) {
                    Ok(line) => LineRead::Line(line),
                    Err(_) => LineRead::InvalidUtf8,
                })
            };
        }

        if let Some(pos) = available.iter().position(|&byte| byte == b'\n') {
            if !too_long {
                if buf.len() + pos <= limit {
                    buf.extend_from_slice(&available[..pos]);
                } else {
                    too_long = true;
                }
            }
            reader.consume(pos + 1);
            return if too_long {
                Ok(LineRead::TooLong)
            } else {
                Ok(match String::from_utf8(buf) {
                    Ok(line) => LineRead::Line(line),
                    Err(_) => LineRead::InvalidUtf8,
                })
            };
        }

        let len = available.len();
        if !too_long {
            if buf.len() + len <= limit {
                buf.extend_from_slice(available);
            } else {
                buf.clear();
                too_long = true;
            }
        }
        reader.consume(len);
    }
}

fn id_key(id: &Value) -> String {
    id.to_string()
}

/// Serves MCP JSON-RPC over process stdin/stdout until EOF.
pub async fn serve_stdio(companion: Companion) -> anyhow::Result<()> {
    let stdin = BufReader::new(tokio::io::stdin());
    let stdout = tokio::io::stdout();
    serve(companion, stdin, stdout).await
}

struct InflightGuard(HashMap<String, Vec<AbortHandle>>);

impl InflightGuard {
    fn new() -> Self {
        Self(HashMap::new())
    }

    fn insert(&mut self, key: String, handle: AbortHandle) {
        self.0.entry(key).or_default().push(handle);
    }

    fn cancel(&mut self, key: &str) {
        if let Some(handles) = self.0.remove(key) {
            for handle in handles {
                handle.abort();
            }
        }
    }

    fn finish(&mut self, key: &str) {
        if let Some(handles) = self.0.get_mut(key) {
            handles.retain(|handle| !handle.is_finished());
            if handles.is_empty() {
                self.0.remove(key);
            }
        }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        for (_, handles) in self.0.drain() {
            for handle in handles {
                handle.abort();
            }
        }
    }
}

fn valid_id(id: &Value) -> bool {
    matches!(id, Value::String(_) | Value::Number(_) | Value::Null)
}

/// Serves MCP JSON-RPC over any async reader/writer pair (also used by tests).
pub async fn serve<R, W>(companion: Companion, mut reader: R, mut writer: W) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut running = FuturesUnordered::new();
    let mut inflight = InflightGuard::new();
    let mut pending = VecDeque::<(String, Value)>::new();
    let mut open = true;

    loop {
        while running.len() < MAX_RUNNING
            && let Some((key, message)) = pending.pop_front()
        {
            let client = companion.clone();
            let id_value = message.get("id").cloned().unwrap_or(Value::Null);
            let handle = tokio::spawn(async move { handle_message(&client, message).await });
            inflight.insert(key.clone(), handle.abort_handle());
            running.push(async move { (key, id_value, handle.await) });
        }

        tokio::select! {
            read = read_bounded_line(&mut reader, MAX_LINE), if open => {
                match read? {
                    LineRead::Eof => open = false,
                    LineRead::InvalidUtf8 => {
                        let msg = failure(Value::Null, -32700, "parse error: invalid UTF-8");
                        write_line(&mut writer, &msg).await?;
                    }
                    LineRead::TooLong => {
                        let msg = failure(Value::Null, -32600, "message exceeds 1 MiB limit");
                        write_line(&mut writer, &msg).await?;
                    }
                    LineRead::Line(line) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<Value>(trimmed) {
                            Ok(message) => {
                                let Some(obj) = message.as_object() else {
                                    let msg = failure(Value::Null, -32600, "invalid JSON-RPC request");
                                    write_line(&mut writer, &msg).await?;
                                    continue;
                                };
                                let reply_id = obj
                                    .get("id")
                                    .filter(|id| valid_id(id))
                                    .cloned()
                                    .unwrap_or(Value::Null);
                                if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
                                    let msg = failure(reply_id, -32600, "jsonrpc must be \"2.0\"");
                                    write_line(&mut writer, &msg).await?;
                                    continue;
                                }
                                let Some(method) = obj
                                    .get("method")
                                    .and_then(Value::as_str)
                                    .filter(|m| !m.is_empty())
                                else {
                                    let msg = failure(reply_id, -32600, "missing or invalid method");
                                    write_line(&mut writer, &msg).await?;
                                    continue;
                                };
                                if method == "notifications/cancelled" {
                                    if let Some(req_id) = obj
                                        .get("params")
                                        .and_then(|params| params.get("requestId"))
                                    {
                                        let key = id_key(req_id);
                                        inflight.cancel(&key);
                                        pending.retain(|(queued, _)| queued != &key);
                                    }
                                    continue;
                                }
                                let Some(id) = obj.get("id") else {
                                    // JSON-RPC notifications (no id) take no response.
                                    continue;
                                };
                                if !valid_id(id) {
                                    let msg = failure(Value::Null, -32600, "invalid request id");
                                    write_line(&mut writer, &msg).await?;
                                    continue;
                                }
                                if pending.len() >= MAX_PENDING {
                                    let msg = failure(id.clone(), -32000, "too many pending requests");
                                    write_line(&mut writer, &msg).await?;
                                    continue;
                                }
                                pending.push_back((id_key(id), message));
                            }
                            Err(err) => {
                                let msg = failure(Value::Null, -32700, &format!("parse error: {err}"));
                                write_line(&mut writer, &msg).await?;
                            }
                        }
                    }
                }
            }
            Some((key, id_value, done)) = running.next() => {
                inflight.finish(&key);
                match done {
                    Ok(Some(reply)) => write_line(&mut writer, &reply).await?,
                    Ok(None) => {}
                    Err(err) if err.is_cancelled() => {}
                    Err(err) => {
                        let msg = failure(id_value, -32603, &format!("internal error: {err}"));
                        write_line(&mut writer, &msg).await?;
                    }
                }
            }
            else => return Ok(()),
        }
    }
}

async fn write_line<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> anyhow::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

fn success(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn failure(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

async fn handle_message(companion: &Companion, message: Value) -> Option<Value> {
    let method = message.get("method")?.as_str()?.to_owned();
    let id = message.get("id")?.clone();
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    Some(match method.as_str() {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|asked| VERSIONS.contains(asked))
                .unwrap_or(VERSIONS[0]);
            success(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": "Beep mesh companion. Use list_machines and list_projects first, then start or inspect coding agent sessions, run commands, sync projects, send files, or drive mobile simulators across your paired Beep machines.",
                }),
            )
        }
        "ping" => success(id, json!({})),
        "tools/list" => success(id, json!({ "tools": tool_catalog() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(failure(id, -32602, "missing tool name"));
            };
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(value @ Value::Object(_)) => value.clone(),
                Some(_) => return Some(failure(id, -32602, "arguments must be an object")),
            };
            success(id, call_tool(companion, name, args).await)
        }
        _ => failure(id, -32601, &format!("unknown method {method:?}")),
    })
}

fn text_result(text: String, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    })
}

fn json_result<T: serde::Serialize>(value: &T) -> Value {
    match serde_json::to_string_pretty(value) {
        Ok(text) => text_result(text, false),
        Err(err) => text_result(format!("serialization error: {err}"), true),
    }
}

fn err_result(err: CompanionError) -> Value {
    text_result(err.to_string(), true)
}

fn parse_args<T: for<'de> Deserialize<'de>>(args: Value) -> Result<T, Value> {
    serde_json::from_value(args)
        .map_err(|err| text_result(format!("invalid arguments: {err}"), true))
}

async fn call_tool(companion: &Companion, name: &str, args: Value) -> Value {
    match name {
        "list_machines" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {}
            if let Err(reply) = parse_args::<Args>(args) {
                return reply;
            }
            if !companion.code_hosts().is_empty()
                && !companion.code_hosts().iter().any(|host| host.online)
            {
                let _ = companion.wait_online(Duration::from_secs(5)).await;
            }
            json_result(&companion.machines())
        }
        "machine_status" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
            }
            let Args { machine } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion.machine_status(&machine).await {
                Ok(detail) => json_result(&detail),
                Err(err) => err_result(err),
            }
        }
        "list_projects" => {
            #[derive(Deserialize, Default)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: Option<String>,
                project: Option<String>,
            }
            let args: Args = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            if companion.projects().is_empty() && !companion.code_hosts().is_empty() {
                let _ = companion.wait_online(Duration::from_secs(5)).await;
            }
            let mut projects = companion.projects();
            if let Some(wanted) = args.project.as_deref() {
                let wanted = wanted.trim();
                projects.retain(|item| {
                    item.name.eq_ignore_ascii_case(wanted)
                        || item
                            .display_name
                            .as_deref()
                            .is_some_and(|label| label.eq_ignore_ascii_case(wanted))
                });
            }
            if let Some(machine) = args.machine.as_deref() {
                let target = match companion.resolve_machine(machine) {
                    Ok(host) => host.id,
                    Err(err) => return err_result(err),
                };
                for project in &mut projects {
                    project
                        .checkouts
                        .retain(|checkout| checkout.machine_id == target);
                }
                projects.retain(|project| !project.checkouts.is_empty());
            }
            json_result(&projects)
        }
        "harness_info" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                harness: String,
            }
            let Args { machine, harness } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion.harness_info(&machine, &harness).await {
                Ok(info) => json_result(&info),
                Err(err) => err_result(err),
            }
        }
        "list_sessions" => {
            #[derive(Deserialize, Default)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: Option<String>,
                project: Option<String>,
            }
            let Args { machine, project } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion
                .list_sessions(machine.as_deref(), project.as_deref())
                .await
            {
                Ok(sessions) => json_result(&sessions),
                Err(err) => err_result(err),
            }
        }
        "start_agent" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                harness: String,
                prompt: String,
                project: Option<String>,
                cwd: Option<String>,
                worktree: Option<String>,
                model: Option<String>,
                title: Option<String>,
            }
            let parsed: Args = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            let start = StartAgent {
                machine: parsed.machine,
                harness: parsed.harness,
                prompt: parsed.prompt,
                project: parsed.project,
                cwd: parsed.cwd,
                worktree: parsed.worktree,
                model: parsed.model,
                title: parsed.title,
            };
            match companion.start_agent(start).await {
                Ok(view) => json_result(&view),
                Err(err) => err_result(err),
            }
        }
        "agent_status" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                session: String,
            }
            let Args { machine, session } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion.agent_status(&machine, &session).await {
                Ok(view) => json_result(&view),
                Err(err) => err_result(err),
            }
        }
        "send_to_agent" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                session: String,
                text: String,
            }
            let Args {
                machine,
                session,
                text,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion.send_to_agent(&machine, &session, &text).await {
                Ok(reply) => text_result(reply, false),
                Err(err) => err_result(err),
            }
        }
        "stop_agent" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                session: String,
                #[serde(default)]
                turn_only: bool,
                #[serde(default)]
                stop_all: bool,
            }
            let Args {
                machine,
                session,
                turn_only,
                stop_all,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion
                .stop_agent(&machine, &session, turn_only, stop_all)
                .await
            {
                Ok(reply) => text_result(reply, false),
                Err(err) => err_result(err),
            }
        }
        "wait_for_session" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                session: String,
                timeout_secs: Option<u64>,
            }
            let Args {
                machine,
                session,
                timeout_secs,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            if timeout_secs == Some(0) {
                return text_result(
                    "invalid arguments: timeout_secs must be at least 1".into(),
                    true,
                );
            }
            let wait = Duration::from_secs(timeout_secs.unwrap_or(DEFAULT_WAIT_SECS));
            match companion.wait_for_session(&machine, &session, wait).await {
                Ok(summary) => json_result(&summary),
                Err(err) => err_result(err),
            }
        }
        "read_session_transcript" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                session: String,
                last: Option<u32>,
                before: Option<u64>,
            }
            let Args {
                machine,
                session,
                last,
                before,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion
                .read_transcript(&machine, &session, last.unwrap_or(20), before)
                .await
            {
                Ok(page) => json_result(&page),
                Err(err) => err_result(err),
            }
        }
        "remote_run" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                command: String,
                cwd: Option<String>,
                #[serde(default)]
                background: bool,
                timeout_secs: Option<u64>,
            }
            let parsed: Args = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            let run = RemoteRun {
                machine: parsed.machine,
                command: parsed.command,
                cwd: parsed.cwd,
                background: parsed.background,
                timeout_secs: parsed.timeout_secs,
            };
            match companion.remote_run(run).await {
                Ok(output) => text_result(output, false),
                Err(err) => err_result(err),
            }
        }
        "remote_run_status" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                id: String,
            }
            let Args { machine, id } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion.remote_run_status(&machine, &id).await {
                Ok(output) => text_result(output, false),
                Err(err) => err_result(err),
            }
        }
        "remote_run_cancel" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                id: String,
            }
            let Args { machine, id } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion.remote_run_cancel(&machine, &id).await {
                Ok(output) => text_result(output, false),
                Err(err) => err_result(err),
            }
        }
        "sync_project" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                project: String,
            }
            let Args { machine, project } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion.sync_project(&machine, &project).await {
                Ok(output) => text_result(output, false),
                Err(err) => err_result(err),
            }
        }
        "send_files" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                paths: Vec<PathBuf>,
                dest: Option<String>,
            }
            let Args {
                machine,
                paths,
                dest,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            match companion
                .send_files(&machine, &paths, dest.as_deref())
                .await
            {
                Ok(results) => text_result(results.join("\n"), false),
                Err(err) => err_result(err),
            }
        }
        "device_list" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
            }
            let Args { machine } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(companion.device(&machine, DeviceAction::List).await)
        }
        "device_boot" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
            }
            let Args { machine, device } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Boot {
                            id: DeviceId(device),
                        },
                    )
                    .await,
            )
        }
        "device_shutdown" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
            }
            let Args { machine, device } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Shutdown {
                            id: DeviceId(device),
                        },
                    )
                    .await,
            )
        }
        "device_screenshot" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                max_side: Option<u32>,
            }
            let Args {
                machine,
                device,
                max_side,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Screenshot {
                            id: DeviceId(device),
                            max_side,
                        },
                    )
                    .await,
            )
        }
        "device_tap" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                x: f32,
                y: f32,
            }
            let Args {
                machine,
                device,
                x,
                y,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Tap {
                            id: DeviceId(device),
                            x,
                            y,
                        },
                    )
                    .await,
            )
        }
        "device_swipe" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                x1: f32,
                y1: f32,
                x2: f32,
                y2: f32,
            }
            let Args {
                machine,
                device,
                x1,
                y1,
                x2,
                y2,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Swipe {
                            id: DeviceId(device),
                            x1,
                            y1,
                            x2,
                            y2,
                        },
                    )
                    .await,
            )
        }
        "device_type" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                text: String,
            }
            let Args {
                machine,
                device,
                text,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Type {
                            id: DeviceId(device),
                            text,
                        },
                    )
                    .await,
            )
        }
        "device_press" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                key: Option<String>,
                button: Option<String>,
            }
            let Args {
                machine,
                device,
                key,
                button,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            // Accept hardware button names passed under `key` (matching Beep's device_press tool)
            // when `button` is omitted.
            let (parsed_key, parsed_button) = match (key.as_deref(), button.as_deref()) {
                (Some(raw), None) => match parse_key(raw) {
                    Ok(parsed) => (Some(parsed), None),
                    Err(key_err) => match parse_button(raw) {
                        Ok(parsed) => (None, Some(parsed)),
                        Err(_) => return text_result(key_err, true),
                    },
                },
                (None, Some(raw)) => match parse_button(raw) {
                    Ok(parsed) => (None, Some(parsed)),
                    Err(err) => return text_result(err, true),
                },
                _ => {
                    return text_result("give either key or button".into(), true);
                }
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Press {
                            id: DeviceId(device),
                            key: parsed_key,
                            button: parsed_button,
                        },
                    )
                    .await,
            )
        }
        "device_logs" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                lines: Option<u32>,
                filter: Option<String>,
            }
            let Args {
                machine,
                device,
                lines,
                filter,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Logs {
                            id: DeviceId(device),
                            lines,
                            filter,
                        },
                    )
                    .await,
            )
        }
        "device_ui" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
            }
            let Args { machine, device } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Ui {
                            id: DeviceId(device),
                        },
                    )
                    .await,
            )
        }
        "device_install" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                path: String,
            }
            let Args {
                machine,
                device,
                path,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Install {
                            id: DeviceId(device),
                            path,
                        },
                    )
                    .await,
            )
        }
        "device_launch" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                target: String,
            }
            let Args {
                machine,
                device,
                target,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Launch {
                            id: DeviceId(device),
                            target,
                        },
                    )
                    .await,
            )
        }
        "device_reset" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                machine: String,
                device: String,
                app: String,
            }
            let Args {
                machine,
                device,
                app,
            } = match parse_args(args) {
                Ok(parsed) => parsed,
                Err(reply) => return reply,
            };
            device_reply(
                companion
                    .device(
                        &machine,
                        DeviceAction::Reset {
                            id: DeviceId(device),
                            app,
                        },
                    )
                    .await,
            )
        }
        _ => text_result(format!("unknown tool {name:?}"), true),
    }
}

fn device_reply(result: crate::Result<DeviceResult>) -> Value {
    match result {
        Ok(DeviceResult::Screenshot {
            width,
            height,
            jpeg,
        }) => json!({
            "content": [
                {
                    "type": "image",
                    "data": STANDARD.encode(&jpeg),
                    "mimeType": "image/jpeg",
                },
                {
                    "type": "text",
                    "text": format!("Screenshot {width}x{height}"),
                }
            ],
            "isError": false,
        }),
        Ok(DeviceResult::Logs { text }) => text_result(text, false),
        Ok(DeviceResult::Done) => text_result("Done.".to_owned(), false),
        Ok(other) => json_result(&other),
        Err(err) => err_result(err),
    }
}

fn parse_key(raw: &str) -> Result<Key, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "return" | "enter" => Ok(Key::Return),
        "delete" | "backspace" => Ok(Key::Delete),
        "tab" => Ok(Key::Tab),
        "escape" | "esc" => Ok(Key::Escape),
        "left" => Ok(Key::Left),
        "right" => Ok(Key::Right),
        "up" => Ok(Key::Up),
        "down" => Ok(Key::Down),
        other => Err(format!("unknown key {other:?}")),
    }
}

fn parse_button(raw: &str) -> Result<Button, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "home" => Ok(Button::Home),
        "back" => Ok(Button::Back),
        "app_switch" | "recents" => Ok(Button::AppSwitch),
        "power" => Ok(Button::Power),
        "volume_up" => Ok(Button::VolumeUp),
        "volume_down" => Ok(Button::VolumeDown),
        "rotate" => Ok(Button::Rotate),
        other => Err(format!("unknown button {other:?}")),
    }
}

/// Tool schemas returned by `tools/list`.
pub fn tool_catalog() -> Vec<Value> {
    vec![
        tool(
            "list_machines",
            "List all devices in the Beep mesh with online status and hosting capability.",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        ),
        tool(
            "machine_status",
            "Fetch live OS, hardware, tools, agents, and resource stats for one online machine.",
            json!({
                "type": "object",
                "required": ["machine"],
                "properties": { "machine": { "type": "string", "description": "Machine name or endpoint id" } },
                "additionalProperties": false
            }),
        ),
        tool(
            "list_projects",
            "List projects in the Beep mesh and their checkout folders per machine.",
            json!({
                "type": "object",
                "properties": {
                    "machine": { "type": "string", "description": "Optional machine filter" },
                    "project": { "type": "string", "description": "Optional project filter" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "harness_info",
            "Inspect available models and thinking levels for a coding harness on a machine.",
            json!({
                "type": "object",
                "required": ["machine", "harness"],
                "properties": {
                    "machine": { "type": "string" },
                    "harness": { "type": "string", "description": "Coding harness name (e.g. claude, codex, agy, pi, flsh)" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "list_sessions",
            "List coding agent sessions across one machine or all online machines.",
            json!({
                "type": "object",
                "properties": {
                    "machine": { "type": "string" },
                    "project": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "start_agent",
            "Start a standalone coding agent session on a mesh machine.",
            json!({
                "type": "object",
                "required": ["machine", "harness", "prompt"],
                "properties": {
                    "machine": { "type": "string" },
                    "harness": { "type": "string" },
                    "prompt": { "type": "string" },
                    "project": { "type": "string", "description": "Mesh project name (mutually exclusive with cwd)" },
                    "cwd": { "type": "string", "description": "Working directory on target machine (mutually exclusive with project)" },
                    "worktree": { "type": "string", "description": "Optional branch name for a new git worktree" },
                    "model": { "type": "string" },
                    "title": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "agent_status",
            "Read status, last message, open question, and error for a coding agent session.",
            json!({
                "type": "object",
                "required": ["machine", "session"],
                "properties": {
                    "machine": { "type": "string" },
                    "session": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "send_to_agent",
            "Send a follow-up message to a coding agent session.",
            json!({
                "type": "object",
                "required": ["machine", "session", "text"],
                "properties": {
                    "machine": { "type": "string" },
                    "session": { "type": "string" },
                    "text": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "stop_agent",
            "Stop a coding agent session started by this companion, or cancel its current turn.",
            json!({
                "type": "object",
                "required": ["machine", "session"],
                "properties": {
                    "machine": { "type": "string" },
                    "session": { "type": "string" },
                    "turn_only": { "type": "boolean" },
                    "stop_all": { "type": "boolean" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "wait_for_session",
            "Wait via push updates until a coding agent session becomes idle, asks a question, or ends.",
            json!({
                "type": "object",
                "required": ["machine", "session"],
                "properties": {
                    "machine": { "type": "string" },
                    "session": { "type": "string" },
                    "timeout_secs": { "type": "integer", "minimum": 1 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "read_session_transcript",
            "Read a bounded page of messages from any session on a machine.",
            json!({
                "type": "object",
                "required": ["machine", "session"],
                "properties": {
                    "machine": { "type": "string" },
                    "session": { "type": "string" },
                    "last": { "type": "integer", "minimum": 1, "maximum": 50 },
                    "before": { "type": "integer", "minimum": 0 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "remote_run",
            "Run a shell command on a mesh machine, foreground or background.",
            json!({
                "type": "object",
                "required": ["machine", "command"],
                "properties": {
                    "machine": { "type": "string" },
                    "command": { "type": "string" },
                    "cwd": { "type": "string" },
                    "background": { "type": "boolean" },
                    "timeout_secs": { "type": "integer", "minimum": 1 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "remote_run_status",
            "Read status and output of a background remote_run job.",
            json!({
                "type": "object",
                "required": ["machine", "id"],
                "properties": {
                    "machine": { "type": "string" },
                    "id": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "remote_run_cancel",
            "Cancel a background remote_run job.",
            json!({
                "type": "object",
                "required": ["machine", "id"],
                "properties": {
                    "machine": { "type": "string" },
                    "id": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "sync_project",
            "Scan and sync a mesh project on a machine.",
            json!({
                "type": "object",
                "required": ["machine", "project"],
                "properties": {
                    "machine": { "type": "string" },
                    "project": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "send_files",
            "Transfer one or more local files to a mesh machine over iroh-blobs.",
            json!({
                "type": "object",
                "required": ["machine", "paths"],
                "properties": {
                    "machine": { "type": "string" },
                    "paths": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "dest": { "type": "string", "description": "Optional destination folder on the target machine" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_list",
            "List Android emulators/phones and iOS simulators on a machine.",
            json!({
                "type": "object",
                "required": ["machine"],
                "properties": { "machine": { "type": "string" } },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_boot",
            "Boot an emulator or simulator on a machine.",
            json!({
                "type": "object",
                "required": ["machine", "device"],
                "properties": { "machine": { "type": "string" }, "device": { "type": "string" } },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_shutdown",
            "Shut down an emulator or simulator on a machine.",
            json!({
                "type": "object",
                "required": ["machine", "device"],
                "properties": { "machine": { "type": "string" }, "device": { "type": "string" } },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_screenshot",
            "Capture a screenshot from a booted device on a machine.",
            json!({
                "type": "object",
                "required": ["machine", "device"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "max_side": { "type": "integer", "minimum": 128, "maximum": 2048 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_tap",
            "Tap a normalized coordinate (0..1) on a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device", "x", "y"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "x": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "y": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_swipe",
            "Swipe between normalized coordinates (0..1) on a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device", "x1", "y1", "x2", "y2"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "x1": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "y1": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "x2": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "y2": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_type",
            "Type text into a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device", "text"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "text": { "type": "string", "minLength": 1, "maxLength": 4096 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_press",
            "Press a key or hardware button on a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "key": {
                        "type": "string",
                        "enum": ["return", "enter", "delete", "backspace", "tab", "escape", "esc", "left", "right", "up", "down", "home", "back", "app_switch", "recents", "power", "volume_up", "volume_down", "rotate"]
                    },
                    "button": {
                        "type": "string",
                        "enum": ["home", "back", "app_switch", "recents", "power", "volume_up", "volume_down", "rotate"]
                    }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_logs",
            "Read recent logs from a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "lines": { "type": "integer", "minimum": 1, "maximum": 1000 },
                    "filter": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_ui",
            "Read the accessibility UI tree of a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device"],
                "properties": { "machine": { "type": "string" }, "device": { "type": "string" } },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_install",
            "Install an APK or .app bundle on a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device", "path"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "path": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_launch",
            "Launch an app package/bundle id or URL on a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device", "target"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "target": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "device_reset",
            "Stop an Android app and clear its data on a booted device.",
            json!({
                "type": "object",
                "required": ["machine", "device", "app"],
                "properties": {
                    "machine": { "type": "string" },
                    "device": { "type": "string" },
                    "app": { "type": "string" }
                },
                "additionalProperties": false
            }),
        ),
    ]
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}
