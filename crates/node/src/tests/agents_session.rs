// The fake agents are sh scripts, so most tests run on Unix only.
#![cfg_attr(windows, allow(dead_code, unused_imports))]

use super::orders::choose;
use super::*;
use crate::agents::continuation::write_history;
use crate::agents::tests::script;
use crate::logs::claude::transcript::Digest;
use crate::logs::found::agy::{self, Call, Reply, ReplyStep};
use crate::logs::found::{Agent, Memos, Stores};
use beep_proto::ModelId;
use beep_proto::Upload;
use beep_proto::node::agent::AnswerOption;
use beep_proto::node::agent::{Entry, OptionKind, TaskState};
use beep_proto::watched;
use prost::Message;
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

fn options() -> Vec<AnswerOption> {
    let option = |id: &str, name: &str, kind| AnswerOption {
        id: id.into(),
        name: name.into(),
        kind,
    };
    vec![
        option("allow", "Allow", OptionKind::AllowOnce),
        option("always", "Always Allow", OptionKind::AllowAlways),
        option("reject", "Reject", OptionKind::RejectOnce),
    ]
}

/// An adapter that puts a choice to the user on its first prompt, as a
/// pi extension's select does, and waits.
const ASKING_ADAPTER: &str = r#"
handshake "$1"
read -r line; log "$1"
echo '{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"pi-ui-1","title":"Which file?"},"options":[{"optionId":"choice-0","name":"notes.txt","kind":"allow_once"},{"optionId":"choice-1","name":"other.txt","kind":"allow_once"}]}}'
cat > /dev/null
"#;

async fn settle(session: &Session) {
    let mut live = session.live.clone();
    tokio::time::timeout(
        Duration::from_secs(10),
        watched::wait_for(&mut live, |live| {
            live.info.turns >= 1 || matches!(live.status(), Status::Ended | Status::Asking)
        }),
    )
    .await
    .expect("the session settles")
    .unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_choice_is_still_asked() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let log = dir.join("sent.jsonl");
    let session = Session::start(start_on(&script("pi", ASKING_ADAPTER, &log), dir, None)).unwrap();
    settle(&session).await;
    let info = session.info();
    assert_eq!(info.state.status, Status::Asking);
    let question = info.question.expect("a question");
    assert_eq!(question.text, "Which file?");
    assert_eq!(question.options.len(), 2);
    let sent = std::fs::read_to_string(&log).unwrap();
    assert!(!sent.contains("session/set_mode"));
}

/// An adapter that puts a choice to the user, then ends its turn without
/// waiting for it, logs the answer the node gives and exits.
const ABANDONING_ADAPTER: &str = r#"
read -r line; reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line; reply '{"sessionId":"s"}'
read -r line
prompt=$(id)
echo '{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"pi-ui-1","title":"Which file?"},"options":[{"optionId":"choice-0","name":"notes.txt","kind":"allow_once"}]}}'
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt"
read -r line; log "$1"
"#;

#[cfg(unix)]
#[tokio::test]
async fn a_question_left_open_by_a_turn_is_answered_cancelled() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let log = dir.join("sent.jsonl");
    let session =
        Session::start(start_on(&script("pi", ABANDONING_ADAPTER, &log), dir, None)).unwrap();
    let mut live = session.live.clone();
    // The adapter exits once it hears the answer; without one it waits.
    tokio::time::timeout(
        Duration::from_secs(10),
        watched::wait_for(&mut live, |live| live.status() == Status::Ended),
    )
    .await
    .expect("the question was never answered")
    .unwrap();
    let sent = std::fs::read_to_string(&log).unwrap();
    let answer: Value = serde_json::from_str(sent.trim()).unwrap();
    assert_eq!(answer["id"], "p1");
    assert_eq!(answer["result"]["outcome"]["outcome"], "cancelled");
}

/// `started`, giving the agent `within` to end a turn after Stop.
fn started_within(dir: &Path, body: &str, within: Duration) -> Session {
    let handshake = r#"
read -r line; reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line; reply '{"sessionId":"s"}'
read -r line
"#;
    Session::start_within(
        start_on(
            &script("codex", &format!("{handshake}{body}"), &dir.join("log")),
            dir,
            None,
        ),
        within,
    )
    .unwrap()
}

/// Waits until `done` holds. The timeout only bounds a failure.
async fn until(session: &Session, done: impl FnMut(&Live) -> bool) {
    let mut live = session.live.clone();
    tokio::time::timeout(Duration::from_secs(60), watched::wait_for(&mut live, done))
        .await
        .expect("the session got there")
        .unwrap();
}

const UPDATE: &str =
    r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":"#;

fn shot() -> Prompt {
    Prompt {
        text: "The button overlaps".into(),
        images: vec![Upload {
            name: "shot.png".into(),
            mime: "image/png".into(),
            data: b"\x89PNG\r\n\x1a\n".to_vec(),
        }],
        context: None,
    }
}

#[test]
fn a_reply_picks_an_option_by_id_number_name_or_word() {
    let options = options();
    let pick = |reply| choose(&options, reply).map(|option| option.id.as_str());
    assert_eq!(pick("reject"), Some("reject"));
    assert_eq!(pick("2"), Some("always"));
    assert_eq!(pick("Always Allow"), Some("always"));
    assert_eq!(pick("allow_once"), Some("allow"));
    assert_eq!(pick("yes"), Some("allow"));
    assert_eq!(pick("no"), Some("reject"));
    assert_eq!(pick("4"), None);
    assert_eq!(pick("use the other folder instead"), None);
}

fn sent(log: &Path) -> Vec<Value> {
    std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// What a test session begins with: the prompt "go", on `model`.
fn begun(model: Option<&str>) -> Begin {
    Begin {
        prompt: Some("go".into()),
        model: model.map(ModelId::new),
        ..Begin::default()
    }
}

fn start_on<'a>(kind: &'a AgentKind, dir: &'a Path, model: Option<&str>) -> Start<'a> {
    Start {
        id: "c0ffee".into(),
        kind,
        cwd: dir,
        begin: begun(model),
        instructions: None,
        rule: None,
        skills: None,
        mcp: None,
        context: crate::agents::brief::Context::default(),
        images: Arc::default(),
        usage: Arc::default(),
        timeline: Arc::default(),
        alerts: Arc::default(),
        checkouts: Arc::default(),
        claude: claude::Store::default(),
        stopping: Arc::default(),
        running: None,
        docker: None,
        models: None,
    }
}

/// The text of each prompt the adapter got.
fn prompts(log: &Path) -> Vec<String> {
    sent(log)
        .iter()
        .filter(|line| line["method"] == "session/prompt")
        .map(|line| {
            line["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

/// An adapter whose first turn leaves a server running while another tool
/// finishes once the test writes to the fifo in `$2`. It answers the node's
/// `session/cancel` by ending the turn cancelled, and ends each later
/// turn at once. It logs every line it reads.
const STEERING_ADAPTER: &str = r#"
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{"promptCapabilities":{"image":true}}}'
read -r line; log "$1"
reply '{"sessionId":"s"}'
read -r line; log "$1"
prompt=$(id)
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"server","title":"Development server","status":"in_progress"}}}'
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Running tests","status":"in_progress"}}}'
read -r go < "$2"
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed"}}}'
read -r line; log "$1"
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt"
while read -r line; do log "$1"; reply '{"stopReason":"end_turn"}'; done
"#;

/// The hash each harness's file reader gives a made-up call `id`, as each
/// harness writes a call in its file. Codex's is a plain `function_call`:
/// this says nothing about the calls its code mode nests in `exec`.
fn read_from_files(root: &Path, id: &str) -> Vec<(&'static str, Option<u32>)> {
    let call = |entries: &[Entry]| {
        entries
            .iter()
            .find_map(|entry| Some(entry.tool.as_ref()?.call))
    };
    let claude = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "ls"}}]}});
    let mut read = vec![("claude", call(&Digest::read(&claude.to_string()).entries))];

    let lines = [
        (
            Agent::Codex,
            json!({"type": "response_item", "payload": {"type": "function_call",
                "name": "exec_command", "arguments": r#"{"cmd":"ls"}"#, "call_id": id}}),
        ),
        (
            Agent::Pi,
            json!({"type": "message", "message": {"role": "assistant", "content": [
                {"type": "toolCall", "id": id, "name": "bash", "arguments": {"command": "ls"}}]}}),
        ),
        (
            Agent::Flsh,
            json!({"type": "assistant", "message": {"content": "", "toolCalls": [
                {"id": id, "name": "bash", "arguments": {"command": "ls"}}]}}),
        ),
    ];
    let said = [Entry::new(EntryKind::User, "go".into())];
    let [codex, pi, flsh] = ["codex", "pi", "flsh"].map(|name| root.join(name));
    let stores = Stores::at(Some(&codex), Some(&pi), Some(&flsh));

    for ((agent, line), folder) in lines.into_iter().zip([&codex, &pi, &flsh]) {
        let (session, file) = write_history(agent, folder, root, &said).unwrap();
        let mut out = std::fs::File::options().append(true).open(&file).unwrap();
        writeln!(out, "{line}").unwrap();
        let entries = stores
            .transcript(&session, 10, None)
            .unwrap()
            .unwrap()
            .entries;
        read.push((agent.into(), call(&entries)));
    }

    let database = root.join("agy.db");
    let step = ReplyStep {
        reply: Some(Reply {
            calls: vec![Call {
                id: id.to_owned(),
                name: "run_command".to_owned(),
                args: r#"{"CommandLine":"ls"}"#.to_owned(),
            }],
            ..Reply::default()
        }),
    };
    let conn = rusqlite::Connection::open(&database).unwrap();
    conn.execute_batch(
        "CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, status INTEGER,
         step_payload BLOB);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO steps VALUES (0, 15, 3, ?1)",
        [step.encode_to_vec()],
    )
    .unwrap();
    let log = agy::transcript(&database, &Memos::default()).unwrap();
    read.push(("agy", call(&log.entries)));

    read
}

/// A made-up Codex code mode turn: two messages with an `exec` call between
/// them, and the items that call ran. The last command starts before the second
/// message and ends after it. A paginated rollout is read as the chat showed
/// it, with what a call told the user and the call that still runs, any other
/// by its `response_item` calls.
fn read_code_mode(root: &Path) {
    let at = |second: u64| format!("2026-01-01T00:00:{second:02}.000Z");
    let ms = |second: u64| 1_767_225_600_000 + second * 1000;
    let response = |second: u64, payload: Value| json!({"timestamp": at(second), "type": "response_item", "payload": payload});
    let item = |started: u64, completed: u64, item: Value| {
        json!({"timestamp": at(completed), "type": "event_msg", "payload": {"type": "item_completed",
            "started_at_ms": ms(started), "completed_at_ms": ms(completed), "item": item}})
    };
    let said = |second: u64, text: &str| {
        response(
            second,
            json!({"type": "message", "role": "assistant",
            "content": [{"type": "output_text", "text": text}]}),
        )
    };
    let command = |id: &str, script: &str, parsed: Value, output: &str, status: &str| {
        json!({"type": "CommandExecution", "id": id, "command": ["/bin/bash", "-lc", script],
            "cwd": "file:///srv/project", "parsed_cmd": [parsed], "status": status,
            "exit_code": i32::from(status == "failed"), "aggregated_output": output})
    };
    let thread = "0f3c2a9e-1111-4222-8333-944455556666";
    let activity = |id: &str, kind: &str| {
        json!({"type": "SubAgentActivity", "id": id, "kind": kind,
            "agent_thread_id": thread, "agent_path": "/root/check_docs"})
    };
    let shell = |cmd: &str| json!({"type": "unknown", "cmd": cmd});
    // A command's output that reads like a subagent's card.
    let quoted = format!("a.txt\n[session] subagent:codex:{thread}");
    let lines = [
        item(
            1,
            1,
            json!({"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "go"}]}),
        ),
        said(2, "first"),
        response(
            3,
            json!({"type": "custom_tool_call", "name": "exec", "call_id": "call_1", "input": "run()"}),
        ),
        item(
            4,
            5,
            command("exec-1", "ls", shell("ls"), &quoted, "completed"),
        ),
        item(
            6,
            7,
            command(
                "exec-2",
                "cat a.txt",
                json!({"type": "read", "cmd": "cat a.txt",
            "name": "a.txt", "path": "a.txt"}),
                "no such file",
                "failed",
            ),
        ),
        item(
            8,
            9,
            json!({"type": "McpToolCall", "id": "exec-3", "server": "beep", "tool": "list_machines",
            "arguments": {}, "status": "completed", "result": {"content": [{"type": "text", "text": "none"}]}}),
        ),
        item(
            9,
            10,
            json!({"type": "Extension", "id": "call_2", "kind": "clock.sleep"}),
        ),
        item(
            11,
            12,
            json!({"type": "FileChange", "id": "exec-4", "status": "completed",
            "changes": {"/srv/project/a.txt": {"type": "add", "content": "one"}}}),
        ),
        item(13, 13, activity("call_3", "started")),
        item(14, 14, activity("call_4", "interacted")),
        response(
            17,
            json!({"type": "custom_tool_call_output", "call_id": "call_1", "output": "done"}),
        ),
        item(16, 16, json!({"type": "ContextCompaction", "id": "c1"})),
        json!({"timestamp": at(16), "type": "compacted", "payload": {"message": ""}}),
        said(18, "second"),
        item(
            15,
            19,
            command("exec-5", "sleep 3", shell("sleep 3"), "", "completed"),
        ),
        response(
            20,
            json!({"type": "function_call", "name": "wait", "call_id": "call_5", "arguments": "{}"}),
        ),
    ];
    let told = [
        item(
            20,
            20,
            json!({"type": "AgentMessage", "id": "call_6", "delivery": "async",
            "content": [{"type": "Text", "text": "Which branch?"}]}),
        ),
        // Saved as a message of its own as well.
        item(
            20,
            20,
            json!({"type": "AgentMessage", "id": "m1", "delivery": null,
            "content": [{"type": "Text", "text": "second"}]}),
        ),
    ];
    // Nine calls start after `slow` does, one too many to move when it ends.
    let mut late: Vec<Value> = (21..30)
        .map(|at| {
            let id = format!("exec-{at}");
            item(at, at, command(&id, "pwd", shell("pwd"), "", "completed"))
        })
        .collect();
    late.push(item(
        20,
        30,
        command(
            "exec-slow",
            "export TOKEN=fabricated123 && sleep 9",
            shell("export TOKEN=fabricated123 && sleep 9"),
            "",
            "completed",
        ),
    ));
    late.push(item(
        31,
        31,
        command("exec-after", "id", shell("id"), "", "completed"),
    ));
    let hash = crate::logs::tool_details::call_hash;
    let read = |paginated: bool| {
        let folder = root.join(if paginated { "paginated" } else { "older" });
        let stores = Stores::at(Some(&folder), None, None);
        let (session, file) = write_history(Agent::Codex, &folder, root, &[]).unwrap();
        let mut meta: Value = serde_json::from_str(
            std::fs::read_to_string(&file)
                .unwrap()
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        if paginated {
            meta["payload"]["history_mode"] = json!("paginated");
        }
        std::fs::write(&file, format!("{meta}\n")).unwrap();
        // The subagent's own rollout, beside its parent's.
        let child = [
            json!({"type": "session_meta", "payload": {"id": thread, "agent_path": "/root/check_docs",
                "source": {"subagent": {"thread_spawn": {"parent_thread_id": session.as_ref()}}}}}),
            said(16, "checked"),
        ];
        let name = format!("rollout-2026-01-01T00-00-00-{thread}.jsonl");
        let child: String = child.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(file.parent().unwrap().join(name), child).unwrap();
        // In two parts, as a rollout is read while it grows.
        let mut entries: Vec<Entry> = Vec::new();
        let parts: &[&[Value]] = if paginated {
            &[&lines[..12], &lines[12..], &told, &late]
        } else {
            &[&lines[..12], &lines[12..]]
        };
        for &part in parts {
            let mut out = std::fs::File::options().append(true).open(&file).unwrap();
            for line in part {
                writeln!(out, "{line}").unwrap();
            }
            entries = stores
                .transcript(&session, 100, None)
                .unwrap()
                .unwrap()
                .entries;
        }
        entries
            .into_iter()
            .map(|entry| (entry.kind, entry.text, entry.tool.map(|tool| tool.call)))
            .collect::<Vec<_>>()
    };
    let text = |kind, text: &str| (kind, text.to_owned(), None);
    let call = |text: &str, id: &str| (EntryKind::Tool, text.to_owned(), Some(hash(id)));

    let card =
        format!("check_docs [completed]\n[steps] 0\n[session] subagent:codex:{thread}\nchecked");
    let ls = format!("ls [completed]\n{quoted}");
    let mut expected = vec![
        text(EntryKind::User, "go"),
        text(EntryKind::Agent, "first"),
        call(&ls, "exec-1"),
        call(
            "Read file '/srv/project/a.txt' [failed]\nno such file",
            "exec-2",
        ),
        call("Beep: List machines [completed]\nnone", "exec-3"),
        call(
            "Editing files [completed]\n[diff] /srv/project/a.txt +1 -0\n+one",
            "exec-4",
        ),
        call(&card, "call_3"),
        call("sleep 3 [completed]", "exec-5"),
        text(EntryKind::Compacted, "[conversation compacted]"),
        text(EntryKind::Agent, "second"),
        text(EntryKind::Agent, "Which branch?"),
    ];
    expected.extend((21..30).map(|at| call("pwd [completed]", &format!("exec-{at}"))));
    expected.push(call(
        "export TOKEN=[REDACTED_SECRET] && sleep 9 [completed]",
        "exec-slow",
    ));
    expected.push(call("id [completed]", "exec-after"));
    // Its output is not there yet; the `exec` before it has ended.
    expected.push(call("wait [in_progress]", "call_5"));
    assert_eq!(read(true), expected);
    assert_eq!(
        read(false),
        [
            text(EntryKind::User, "go"),
            text(EntryKind::Agent, "first"),
            call("exec: run()", "call_1"),
            text(EntryKind::Compacted, "[conversation compacted]"),
            text(EntryKind::Agent, "second"),
            call("wait", "call_5"),
            (EntryKind::Tool, card.clone(), None),
        ]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_steer_goes_after_one_tool_finishes_despite_a_background_server() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let log = dir.join("sent.jsonl");
    let fifo = dir.join("go");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let mut kind = script("codex", STEERING_ADAPTER, &log);
    kind.args.push(fifo.display().to_string());
    let session = Session::start(start_on(&kind, dir, None)).unwrap();
    until(&session, |live| {
        live.info.state.summary == "Running tests" || live.status() == Status::Ended
    })
    .await;
    session
        .order(Command::Prompt(Prompt::from("later".to_owned())))
        .await
        .unwrap();
    let mut steer = shot();
    steer.text = "Use the fixture @.beep/uploads/build.log".into();
    session.order(Command::Steer(steer)).await.unwrap();
    assert_eq!(session.info().state.queued, 2);
    assert_eq!(
        session.info().state.queued_messages,
        [
            "Use the fixture @.beep/uploads/build.log\n[Image: shot.png]",
            "later"
        ]
    );
    // A live call carries the same hash its file is read with.
    let (entries, _) = beep_proto::watched::read(&session.live, |live| {
        live.transcript_before(usize::MAX, None)
    });
    let calls: Vec<u32> = entries
        .iter()
        .filter_map(|entry| Some(entry.tool.as_ref()?.call))
        .collect();
    assert_eq!(
        calls,
        ["server", "t1"].map(crate::logs::tool_details::call_hash)
    );

    for (harness, call) in read_from_files(&dir.join("stores"), "t1") {
        assert_eq!(call, Some(calls[1]), "{harness}");
    }
    read_code_mode(&dir.join("code-mode"));

    // Nothing goes while the tool call runs.
    let methods = |log: &Path| -> Vec<String> {
        sent(log)
            .iter()
            .map(|line| line["method"].as_str().unwrap_or("").to_owned())
            .collect()
    };
    assert_eq!(
        methods(&log),
        ["initialize", "session/new", "session/prompt"]
    );
    // The tool call finishes.
    tokio::task::spawn_blocking(move || std::fs::write(fifo, "go\n"))
        .await
        .unwrap()
        .unwrap();
    until(&session, |live| {
        live.info.turns >= 3 || live.status() == Status::Ended
    })
    .await;
    assert_eq!(
        methods(&log),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "session/cancel",
            "session/prompt",
            "session/prompt"
        ]
    );
    assert_eq!(
        prompts(&log),
        ["go", "Use the fixture @.beep/uploads/build.log", "later"]
    );
    let steered = &sent(&log)[4];
    assert_eq!(steered["params"]["prompt"][1]["type"], "image");
    let info = session.info();
    assert_eq!(info.state.status, Status::Idle);
    assert_eq!(info.state.queued, 0);
}

#[cfg(unix)]
#[tokio::test]
async fn stop_shows_at_once_and_an_agent_that_ignores_it_is_stopped() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let body = format!(
        r#"
echo '{UPDATE}{{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Building","status":"in_progress"}}}}}}'
while read -r line; do log "$1"; done
"#
    );
    let session = started_within(dir, &body, Duration::from_millis(200));
    until(&session, |live| {
        live.info.state.summary == "Building" || live.status() == Status::Ended
    })
    .await;
    session
        .order(Command::Cancel { by_user: true })
        .await
        .unwrap();
    // Before the agent says anything, the turn reads as stopping.
    let info = session.info();
    assert_eq!(info.state.summary, "Stopping");
    assert_eq!(info.state.status, Status::Working);
    until(&session, |live| live.status() == Status::Ended).await;
    let error = session.info().state.error.unwrap_or_default();
    assert!(error.contains("did not stop within"), "{error}");
    let cancels = sent(&dir.join("log"))
        .iter()
        .filter(|line| line["method"] == "session/cancel")
        .count();
    assert_eq!(cancels, 1);
}

/// Claude Code with session modes: a turn in plan mode asks to run a command,
/// which the node allows, then asks to go ahead with its plan. Keep planning
/// ends the turn. Approval takes it to the mode the option names, `default`,
/// and the session is switched from there.
const PLAN_ADAPTER: &str = r#"
exit_plan='{"sessionId":"s","toolCall":{"toolCallId":"exit","title":"Ready to code?","rawInput":{"plan":"1. Add a flag"}},"options":[{"optionId":"exit-plan-clear-bypass","name":"Clear","kind":"allow_always"},{"optionId":"exit-plan-default","name":"Manual","kind":"allow_once"},{"optionId":"reject","name":"No","kind":"reject_once"}]}'
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line; log "$1"
reply '{"sessionId":"s","modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Manual"},{"id":"acceptEdits","name":"Accept edits"},{"id":"plan","name":"Plan"},{"id":"bypassPermissions","name":"Bypass permissions"}]}}'
read -r line; log "$1"
reply '{}'
read -r line; log "$1"
reply '{}'
read -r line; log "$1"
prompt=$(id)
echo '{"jsonrpc":"2.0","id":"run","method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"t1","title":"Run ls"},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"reject","name":"Reject","kind":"reject_once"}]}}'
read -r line; log "$1"
printf '{"jsonrpc":"2.0","id":"no","method":"session/request_permission","params":%s}\n' "$exit_plan"
read -r line; log "$1"
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt"
read -r line; log "$1"
prompt=$(id)
printf '{"jsonrpc":"2.0","id":"yes","method":"session/request_permission","params":%s}\n' "$exit_plan"
read -r line; log "$1"
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"current_mode_update","currentModeId":"default"}}}'
read -r line; log "$1"
reply '{}'
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt"
cat > /dev/null
"#;

#[cfg(unix)]
#[tokio::test]
async fn plan_mode_waits_for_approval_and_goes_back_to_the_mode_before_it() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let log = dir.join("sent.jsonl");
    let kind = script("claude", PLAN_ADAPTER, &log);
    let session = Session::start(Start {
        begin: Begin {
            prompt: None,
            ..begun(None)
        },
        ..start_on(&kind, dir, None)
    })
    .unwrap();
    until(&session, |live| live.status() == Status::Idle).await;
    let info = session.info();
    assert_eq!(info.mode.as_deref(), Some("bypassPermissions"));
    let names: Vec<&str> = info.modes.iter().map(|mode| mode.name.as_str()).collect();
    assert_eq!(names, ["Full access", "Plan", "Manual", "Accept edits"]);

    let refused = session.order(Command::SetMode("yolo".into())).await;
    assert!(refused.unwrap_err().contains("no mode yolo"));
    session
        .order(Command::SetMode("plan".into()))
        .await
        .unwrap();
    assert_eq!(session.info().mode.as_deref(), Some("plan"));

    // The command is allowed as ever; the plan waits for the user.
    let prompt = |text: &str| Command::Prompt(Prompt::from(text.to_owned()));
    let plan_ready = |live: &Live| live.info.question.is_some();
    session.order(prompt("plan it")).await.unwrap();
    until(&session, plan_ready).await;
    let info = session.info();
    assert_eq!(info.plan_ready.as_deref(), Some("1. Add a flag"));
    let question = info.question.unwrap();
    let names: Vec<&str> = question.options.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["Approve and start", "Keep planning"]);
    let (entries, _) = watched::read(&session.live, |live| live.transcript(10));
    assert!(entries.iter().any(|entry| entry.text == "Allowed: Run ls"));

    // Keep planning: the turn ends, still in plan mode.
    let answer = |id, reply: &str| Command::Answer {
        question: id,
        reply: reply.to_owned(),
    };
    session
        .order(answer(question.id, &question.options[1].id))
        .await
        .unwrap();
    until(&session, |live| live.info.turns == 1).await;
    let info = session.info();
    assert_eq!(info.mode.as_deref(), Some("plan"));
    assert_eq!(info.plan_ready, None);

    // Approve and start: back to Full access, the mode before plan mode.
    session.order(prompt("again")).await.unwrap();
    until(&session, plan_ready).await;
    let question = session.info().question.unwrap();
    session
        .order(answer(question.id, &question.options[0].id))
        .await
        .unwrap();
    until(&session, |live| live.info.turns == 2).await;
    assert_eq!(session.info().mode.as_deref(), Some("bypassPermissions"));

    let sent = sent(&log);
    let answered = |id: &str| {
        let answer = sent.iter().find(|line| line["id"] == id).unwrap();
        answer["result"]["outcome"]["optionId"].clone()
    };
    assert_eq!(answered("run"), "allow");
    assert_eq!(answered("no"), "reject");
    assert_eq!(answered("yes"), "exit-plan-default");
    let modes: Vec<&Value> = sent
        .iter()
        .filter(|line| line["method"] == "session/set_mode")
        .map(|line| &line["params"]["modeId"])
        .collect();
    assert_eq!(modes, ["bypassPermissions", "plan", "bypassPermissions"]);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn closing_a_session_stops_a_child_that_left_its_group() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("sent");
    let kind = script(
        "test",
        r#"
setsid sh -c 'echo $$ > "$1.pid"; trap "" TERM; exec sleep 300' worker "$1" </dev/null >/dev/null 2>&1 &
sleep 301 </dev/null >/dev/null 2>&1 &
echo $! > "$1.group"
handshake "$1"
read -r line
reply '{"stopReason":"end_turn"}'
cat >/dev/null
"#,
        &log,
    );
    let session = Session::start(start_on(&kind, temp.path(), None)).unwrap();
    settle(&session).await;
    let escaped = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(pid) = std::fs::read_to_string(log.with_extension("pid"))
                && let Ok(pid) = pid.trim().parse::<u32>()
                && let Some(row) = session
                    .processes
                    .list()
                    .await
                    .unwrap()
                    .processes
                    .into_iter()
                    .find(|p| p.pid == pid && p.command.contains("sleep 300"))
            {
                break row;
            }

            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the escaped child is listed");
    assert!(escaped.left_group);
    assert!(escaped.command.contains("sleep 300"));
    assert!(escaped.started_at > 0);
    let group_pid = std::fs::read_to_string(log.with_extension("group"))
        .unwrap()
        .trim()
        .parse::<u32>()
        .unwrap();
    let rows = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let rows = session.processes.list().await.unwrap().processes;

            if rows.iter().any(|p| p.pid == group_pid) {
                break rows;
            }

            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the child in the group is listed");
    assert!(rows.iter().any(|p| p.pid == group_pid && !p.left_group));
    assert!(rows.iter().all(|p| p.pid != session.processes.root()));
    session.processes.stop(group_pid).await.unwrap();
    assert!(
        session
            .processes
            .list()
            .await
            .unwrap()
            .processes
            .iter()
            .all(|p| p.pid != group_pid)
    );
    assert!(session.processes.stop(std::process::id()).await.is_err());
    assert!(
        session
            .processes
            .stop(session.processes.root())
            .await
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(10), session.close())
        .await
        .expect("close finishes");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let stat = std::fs::read_to_string(format!("/proc/{}/stat", escaped.pid));

            if stat.is_err()
                || stat.is_ok_and(|s| s.rsplit_once(") ").is_some_and(|(_, f)| f.starts_with('Z')))
            {
                break;
            }

            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the escaped child stopped, including one ignoring TERM");
}

/// Holds the tool completion and original turn's end on separate FIFO reads.
/// Immediate modes leave the tool running while accepting steering.
const INJECTING_ADAPTER: &str = r#"
read -r line; log "$1"
steering='{"supported":true}'
case "$2" in gives-back|too-late) steering='{"supported":true,"cancel":true}' ;; esac
reply '{"protocolVersion":1,"agentInfo":{"name":"@agentclientprotocol/codex-acp","version":"2.4.0"},"agentCapabilities":{"promptCapabilities":{"image":true}},"_meta":{"steering":'"$steering"'}}'
read -r line; log "$1"; reply '{"sessionId":"s"}'
read -r line; log "$1"; prompt=$(id)
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Running tests","status":"in_progress"}}}'
case "$2" in immediate|multiple|held|gives-back|too-late) ;; *)
    read -r go < "$3"
    echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed"}}}'
esac
read -r line; log "$1"
if [ "$2" = multiple ]; then read -r go < "$3"; fi
case "$2" in
    injected|immediate|multiple)
        echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"make it blue"}}}}'
        echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Adjusted."}}}}'
        reply '{"outcome":"injected"}'
        if [ "$2" = multiple ]; then
            read -r line; log "$1"
            reply '{"outcome":"injected"}'
        fi
        read -r go < "$3"
        ;;
    idle-first)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt"
        reply '{"outcome":"promptRequired","reason":"noRunningTurn"}'
        ;;
    idle-last)
        reply '{"outcome":"promptRequired","reason":"noRunningTurn"}'
        echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"session_info_update","title":"Settling"}}}'
        read -r go < "$3"
        ;;
    held)
        steer=$(id)
        read -r line; log "$1"
        printf '{"jsonrpc":"2.0","id":%s,"result":{"outcome":"promptRequired"}}\n' "$steer"
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt"
        ;;
    gives-back|too-late)
        steer=$(id)
        read -r line; log "$1"
        outcome=promptRequired
        if [ "$2" = too-late ]; then outcome=injected; fi
        printf '{"jsonrpc":"2.0","id":%s,"result":{"outcome":"%s"}}\n' "$steer" "$outcome"
        read -r go < "$3"
        ;;
    rejected)
        printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$(id)"
        read -r line; log "$1"
        ;;
esac
if [ "$2" != idle-first ] && [ "$2" != held ]; then
    printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt"
fi
while read -r line; do log "$1"; reply '{"stopReason":"end_turn"}'; done
"#;

#[cfg(unix)]
fn injecting(dir: &Path, outcome: &str) -> (AgentKind, PathBuf, PathBuf) {
    let log = dir.join("sent.jsonl");
    let fifo = dir.join("go");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let mut kind = script("codex", INJECTING_ADAPTER, &log);
    kind.args
        .extend([outcome.to_owned(), fifo.display().to_string()]);
    (kind, log, fifo)
}

#[cfg(unix)]
async fn release(fifo: &Path) {
    let fifo = fifo.to_owned();
    tokio::task::spawn_blocking(move || std::fs::write(fifo, "go\n"))
        .await
        .unwrap()
        .unwrap();
}

#[cfg(unix)]
async fn drop_steers(session: &Session, waiting: &[&str]) -> Result<(), String> {
    let waiting = waiting.iter().map(|&text| text.to_owned()).collect();
    session.order(Command::DropSteers { waiting }).await
}

#[cfg(unix)]
fn said_by_user(session: &Session, text: &str) -> bool {
    let (entries, _) = watched::read(&session.live, |live| live.transcript(20));
    entries
        .iter()
        .any(|entry| entry.kind == EntryKind::User && entry.text == text)
}

#[cfg(unix)]
#[tokio::test]
async fn taking_back_a_steer_asks_the_agent_that_holds_it() {
    let temp = tempfile::tempdir().unwrap();
    let (kind, log, fifo) = injecting(temp.path(), "gives-back");
    let session = Session::start(start_on(&kind, temp.path(), None)).unwrap();
    until(&session, |live| live.info.state.summary == "Running tests").await;
    for text in ["held", "behind it"] {
        session
            .order(Command::Steer(text.to_owned().into()))
            .await
            .unwrap();
    }

    // One the user still saw went meanwhile: the others stay.
    assert!(drop_steers(&session, &["gone", "held"]).await.is_err());
    assert_eq!(session.info().state.queued_messages, ["held", "behind it"]);

    drop_steers(&session, &["behind it", "held"]).await.unwrap();

    let requests = sent(&log);
    assert_eq!(requests.last().unwrap()["method"], "$/cancel_request");
    assert_eq!(
        requests.last().unwrap()["params"]["requestId"],
        requests[requests.len() - 2]["id"]
    );
    assert_eq!(session.info().state.queued, 0);
    release(&fifo).await;
    settle(&session).await;
    assert_eq!(prompts(&log), ["go"]);
    assert!(!said_by_user(&session, "held"));
    session.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn an_idle_injection_is_sent_once_as_a_prompt_in_either_reply_order() {
    for outcome in ["idle-first", "idle-last", "rejected"] {
        let temp = tempfile::tempdir().unwrap();
        let (kind, log, fifo) = injecting(temp.path(), outcome);
        let session = Session::start(start_on(&kind, temp.path(), None)).unwrap();
        until(&session, |live| live.info.state.summary == "Running tests").await;
        session
            .order(Command::Steer("correction".to_owned().into()))
            .await
            .unwrap();
        session
            .order(Command::Prompt("later".to_owned().into()))
            .await
            .unwrap();
        release(&fifo).await;

        if outcome == "idle-last" {
            until(&session, |live| {
                live.info.title.as_deref() == Some("Settling")
            })
            .await;
            assert_eq!(session.info().state.queued, 2);
            assert_eq!(sent(&log).len(), 4, "wait for the original prompt to end");
            release(&fifo).await;
        }

        until(&session, |live| live.info.turns >= 3).await;
        assert_eq!(prompts(&log), ["go", "correction", "later"], "{outcome}");
        let requests = sent(&log);
        assert_eq!(
            requests
                .iter()
                .filter(|r| r["method"] == "_session/steering")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|r| r["method"] == "session/cancel")
                .count(),
            usize::from(outcome == "rejected")
        );
        assert_eq!(session.info().state.queued, 0);
    }
}

/// Claude Code with steering and `asyncTasks`: the prompt launches a
/// background subagent (its `Agent` call completes at once, launched
/// `isAsync`), starts a background command, and runs a foreground command
/// that does not finish. `session/cancel` ends the turn and spares the
/// subagent, as Claude Code does when the client stops tasks one by one.
/// With `$2` set to `ended`, the subagent reports at once and Claude Code's
/// own turn after it ends.
const BACKGROUND_SUBAGENT_ADAPTER: &str = r#"
read -r line; log "$1"
reply '{"protocolVersion":1,"agentInfo":{"name":"@agentclientprotocol/claude-agent-acp","version":"0.101.0"},"agentCapabilities":{},"_meta":{"steering":{"supported":true}}}'
update() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":%s}}\n' "$1"; }
while read -r line; do
    log "$1"
    case "$line" in
    *'"session/new"'*) reply '{"sessionId":"s"}' ;;
    *'"session/prompt"'*)
        prompt=$(id)
        update '{"sessionUpdate":"tool_call","toolCallId":"agent1","title":"Task","kind":"think","status":"pending","rawInput":{"subagent_type":"Explore","prompt":"Look around","run_in_background":true}}'
        update '{"sessionUpdate":"tool_call_update","toolCallId":"agent1","_meta":{"claudeCode":{"toolResponse":{"status":"async_launched","isAsync":true}}}}'
        update '{"sessionUpdate":"tool_call_update","toolCallId":"agent1","status":"completed"}'
        update '{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Run make watch","kind":"execute","status":"in_progress"}'
        update '{"sessionUpdate":"async_task_spawned","asyncTaskId":"bg1","name":"make watch","taskType":"local_bash","description":"Run make watch","showInTranscript":true,"canStop":true,"toolCallId":"t1"}'
        update '{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","_meta":{"jetbrains":{"air":{"version":1,"asyncTasks":{"backgrounded":true}}}}}'
        if [ "$2" = ended ]; then
            update '{"sessionUpdate":"async_task_spawned","asyncTaskId":"turn1","name":"Claude is working","taskType":"turn","description":"","showInTranscript":false,"canStop":true}'
            update '{"sessionUpdate":"async_task_state_update","asyncTaskId":"turn1","state":"completed"}'
        fi
        update '{"sessionUpdate":"tool_call","toolCallId":"t2","title":"Run cargo test","kind":"execute","status":"in_progress"}'
        ;;
    *'"session/cancel"'*)
        update '{"sessionUpdate":"tool_call_update","toolCallId":"t2","status":"failed"}'
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt"
        ;;
    *'"_session/steering"'*)
        update '{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"use the other port"}}'
        reply '{"outcome":"injected"}'
        ;;
    *'"_session/async_task/stop"'*)
        reply '{"stopped":true}'
        update '{"sessionUpdate":"async_task_state_update","asyncTaskId":"bg1","state":"stopped"}'
        ;;
    *) reply '{}' ;;
    esac
done
"#;

#[cfg(unix)]
async fn with_a_background_subagent(dir: &Path, ended: bool) -> (Session, PathBuf) {
    let log = dir.join("sent.jsonl");
    let mut kind = script("claude", BACKGROUND_SUBAGENT_ADAPTER, &log);
    kind.args
        .push(if ended { "ended" } else { "runs" }.to_owned());
    let session = Session::start(start_on(&kind, dir, None)).unwrap();
    until(&session, |live| {
        live.info.state.summary == "Run cargo test" || live.status() == Status::Ended
    })
    .await;
    let state = session.info().state;
    assert_eq!(state.status, Status::Working);
    assert_eq!(state.subagents, u32::from(!ended), "the launched subagent");
    assert_eq!(state.tasks.len(), 1, "the command runs");
    (session, log)
}

/// Claude Code whose first prompt launches two background subagents. Each
/// turn ends at once, as its adapter ends one when the next prompt comes,
/// but the prompt "report": a turn of Claude Code's own ends during it.
const TURNS_BESIDE_SUBAGENTS_ADAPTER: &str = r#"
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{}}'
update() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":%s}}\n' "$1"; }
launch() {
    update '{"sessionUpdate":"tool_call","toolCallId":"'"$1"'","title":"Task","kind":"think","status":"pending","rawInput":{"subagent_type":"Explore","prompt":"Look around","run_in_background":true}}'
    update '{"sessionUpdate":"tool_call_update","toolCallId":"'"$1"'","status":"completed","_meta":{"claudeCode":{"toolResponse":{"status":"async_launched","isAsync":true}}}}'
}
while read -r line; do
    log "$1"
    case "$line" in
    *'"session/new"'*) reply '{"sessionId":"0a1b2c3d-0000-4000-8000-000000000001"}' ;;
    *'"session/prompt"'*report*)
        update '{"sessionUpdate":"async_task_spawned","asyncTaskId":"turn1","name":"Claude is working","taskType":"turn"}'
        update '{"sessionUpdate":"async_task_state_update","asyncTaskId":"turn1","state":"completed"}'
        ;;
    *'"session/prompt"'*)
        if [ -z "$launched" ]; then launch agent1; launch agent2; launched=1; fi
        reply '{"stopReason":"end_turn"}'
        ;;
    *) reply '{}' ;;
    esac
done
"#;

/// A turn's end leaves the background subagents that still run counted, so
/// the session shows work until the files of each say it finished.
#[cfg(unix)]
#[tokio::test]
async fn a_session_shows_work_until_its_background_subagents_finish() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let project = dir.join("claude/projects/-srv-project");
    let conversation = project.join("0a1b2c3d-0000-4000-8000-000000000001");
    let subagents = conversation.join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    std::fs::write(conversation.with_extension("jsonl"), "").unwrap();
    let wrote = |call: &str, finished: bool| {
        let meta = json!({"toolUseId": call, "finished": finished}).to_string();
        std::fs::write(subagents.join(format!("agent-{call}.jsonl")), "").unwrap();
        std::fs::write(subagents.join(format!("agent-{call}.meta.json")), meta).unwrap();
    };
    wrote("agent1", false);
    wrote("agent2", true);

    let log = dir.join("sent.jsonl");
    let kind = script("claude", TURNS_BESIDE_SUBAGENTS_ADAPTER, &log);
    let session = Session::start(Start {
        claude: claude::Store::at(&dir.join("claude")),
        ..start_on(&kind, dir, None)
    })
    .unwrap();
    let prompt = |text: &str| Command::Prompt(Prompt::from(text.to_owned()));
    until(&session, |live| {
        live.info.turns == 1 && live.info.state.subagents == 1
    })
    .await;
    assert_eq!(session.info().state.status, Status::Idle);
    assert!(session.info().state.runs(), "one subagent still runs");

    session.order(prompt("ok")).await.unwrap();
    until(&session, |live| live.info.turns == 2).await;
    assert_eq!(session.info().state.subagents, 1, "a later turn spares it");

    wrote("agent1", true);
    session.order(prompt("report")).await.unwrap();
    until(&session, |live| live.info.state.subagents == 0).await;
    session.close().await;
}

#[cfg(unix)]
fn methods(log: &Path) -> Vec<String> {
    sent(log)
        .iter()
        .filter_map(|line| line["method"].as_str().map(str::to_owned))
        .collect()
}

/// Stop ends the main turn only: the subagent and the background command
/// keep running and the session keeps showing work (#565).
#[cfg(unix)]
#[tokio::test]
async fn stop_ends_the_main_turn_and_leaves_subagents_running() {
    let temp = tempfile::tempdir().unwrap();
    let (session, log) = with_a_background_subagent(temp.path(), false).await;
    session
        .order(Command::Cancel { by_user: true })
        .await
        .unwrap();
    until(&session, |live| live.info.turns == 1).await;

    let info = session.info();
    assert_eq!(info.state.status, Status::Idle);
    assert_eq!(info.state.subagents, 1, "the subagent still runs");
    assert!(info.state.runs(), "the session still shows work");
    assert_eq!(info.state.tasks[0].state, TaskState::Running);
    let methods = methods(&log);
    assert_eq!(methods.iter().filter(|m| *m == "session/cancel").count(), 1);
    assert!(!methods.contains(&"_session/async_task/stop".to_owned()));
    session.close().await;
}

/// Grok makes no session until the client calls `authenticate`, with the
/// method its `initialize` answer names.
#[cfg(unix)]
#[tokio::test]
async fn an_agent_that_needs_authenticate_gets_it_before_the_session() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let log = dir.join("sent.jsonl");
    let body = r#"
read -r line; log "$1"
reply '{"protocolVersion":1,"agentCapabilities":{},"_meta":{"defaultAuthMethodId":"cached_token"}}'
while read -r line; do
    log "$1"
    case "$line" in
    *'"session/new"'*) reply '{"sessionId":"s"}' ;;
    *) reply '{"stopReason":"end_turn"}' ;;
    esac
done
"#;
    let kind = script("grok", body, &log);
    let session = Session::start(start_on(&kind, dir, None)).unwrap();
    until(&session, |live| {
        live.info.turns == 1 || live.status() == Status::Ended
    })
    .await;
    let requests = sent(&log);
    assert_eq!(requests[1]["method"], "authenticate");
    assert_eq!(requests[1]["params"]["methodId"], "cached_token");
    assert_eq!(requests[2]["method"], "session/new");
}

#[cfg(unix)]
#[tokio::test]
async fn failed_prompt_strips_json_error_data_and_echoed_message() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let log = dir.join("sent.jsonl");
    let limit = "You have hit your 5-hour limit · resets 4:40pm (UTC)";
    let body = format!(
        r#"
handshake "$1"
read -r line; log "$1"
echo '{UPDATE}{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"First answer."}}}}}}}}'
reply '{{"stopReason":"end_turn"}}'
read -r line; log "$1"
prompt=$(id)
echo '{UPDATE}{{"sessionUpdate":"agent_message_chunk","messageId":"syn1","content":{{"type":"text","text":"{limit}"}}}}}}}}'
printf '{{"jsonrpc":"2.0","id":%s,"error":{{"code":-32003,"message":"{limit}","data":{{"poolId":"plan","meterId":"five_hour","errorKind":"rate_limit"}}}}}}\n' "$prompt"
read -r line; log "$1"
prompt=$(id)
printf '{{"jsonrpc":"2.0","id":%s,"error":{{"code":-32603,"message":"Internal error","data":{{"details":"Upstream gateway reset"}}}}}}\n' "$prompt"
cat > /dev/null
"#
    );
    let kind = script("fake", &body, &log);
    let session = Session::start(start_on(&kind, dir, None)).unwrap();
    until(&session, |live| live.info.turns == 1).await;

    session
        .order(Command::Prompt("again".to_owned().into()))
        .await
        .unwrap();
    until(&session, |live| live.info.turns == 2).await;

    let info = session.info();
    assert_eq!(info.state.error.as_deref(), Some(limit));
    assert_eq!(info.last_message, "First answer.");
    let (entries, _) = watched::read(&session.live, |live| {
        live.transcript_before(usize::MAX, None)
    });
    let summary: Vec<(EntryKind, &str)> = entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect();
    assert_eq!(
        summary,
        [
            (EntryKind::User, "go"),
            (EntryKind::Agent, "First answer."),
            (EntryKind::User, "again"),
        ]
    );

    session
        .order(Command::Prompt("third".to_owned().into()))
        .await
        .unwrap();
    until(&session, |live| live.info.turns == 3).await;
    assert_eq!(
        session.info().state.error.as_deref(),
        Some("Upstream gateway reset")
    );
    session.close().await;
}
