use super::*;
use serde_json::json;
use std::fs;

#[test]
fn a_flsh_session_reads_its_prompts_replies_and_calls() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    fs::write(&path, include_str!("../logs/found/fixtures/flsh.jsonl")).expect("a session file");
    let read: Vec<(EntryKind, String)> = flsh(&path)
        .expect("the session reads")
        .into_iter()
        .map(|entry| (entry.kind, entry.text))
        .collect();
    assert_eq!(
        read,
        [
            (EntryKind::User, "Run the tests in /srv/laptop/app".into()),
            (EntryKind::Thought, "The user wants the tests run.".into()),
            (EntryKind::Agent, "Running them.".into()),
            (EntryKind::Tool, "exec: cargo test".into()),
            (EntryKind::Agent, "All tests pass.".into()),
        ]
    );
}

/// The user entries the file of `lines` gives `read`.
fn users(lines: &[Value], read: fn(&Path) -> io::Result<Vec<Entry>>) -> Vec<String> {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    fs::write(&path, text.join("\n") + "\n").expect("a session file");
    read(&path)
        .expect("the session reads")
        .into_iter()
        .filter(|entry| entry.kind == EntryKind::User)
        .map(|entry| entry.text)
        .collect()
}

#[test]
fn a_pi_prompt_keeps_the_brief_apart() {
    let brief = crate::tags::tests::BARE_BRIEF;
    let line = json!({"type": "message", "message": {"role": "user", "content": [
        {"type": "text", "text": brief},
        {"type": "text", "text": "ok, let's keep going"}
    ]}});
    let shown = users(&[line], pi);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        tags::parts(&shown[0]),
        [
            tags::Part::Context(brief),
            tags::Part::User("ok, let's keep going")
        ]
    );
}

#[test]
fn a_codex_prompt_keeps_the_brief_apart() {
    let brief = crate::tags::tests::BARE_BRIEF;
    let glued = json!({"type": "event_msg", "payload": {"type": "user_message",
        "message": format!("{brief}\nok, let's keep going")}});
    let item = json!({"type": "event_msg", "payload": {"type": "item_completed",
    "item": {"type": "UserMessage", "content": [
        {"type": "text", "text": brief},
        {"type": "text", "text": "and then?"}
    ]}}});
    let shown = users(&[glued, item], codex);
    let said: Vec<String> = shown.iter().map(|text| tags::said(text)).collect();
    assert_eq!(said, ["ok, let's keep going", "and then?"]);
}

#[test]
fn saved_flsh_delegations_show_as_agent_cards() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    let line = json!({"type": "assistant", "message": {"content": "", "toolCalls": [{
        "id": "call-1", "name": "delegate", "arguments": {
            "task": "Check files", "name": "worker", "model": "provider:model"
        }
    }]}});
    fs::write(&path, format!("{line}\n")).expect("a session file");
    let entries = flsh(&path).expect("the session reads");
    assert_eq!(entries.len(), 1);
    assert!(entries[0].text.contains("[steps] 0"));
    assert!(entries[0].text.contains("[agent] worker"));
    assert!(entries[0].text.contains("[model] provider:model"));
}

#[test]
fn saved_flsh_and_pi_beep_calls_use_beep_titles() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let flsh_path = dir.path().join("flsh.jsonl");
    let flsh_line = json!({"type": "assistant", "message": {"content": "", "toolCalls": [{
        "id": "call-1", "name": "mcp__beep__start_agent",
        "arguments": {"harness": "pi", "machine": "build-box", "prompt": "Fix the tests"}
    }]}});
    fs::write(&flsh_path, format!("{flsh_line}\n")).expect("a flsh file");
    let flsh_entries = flsh(&flsh_path).expect("flsh reads");
    assert_eq!(
        flsh_entries[0].text,
        "Beep: Start pi agent on build-box: Fix the tests"
    );

    let pi_path = dir.path().join("pi.jsonl");
    let pi_line = json!({"type": "message", "message": {"role": "assistant", "content": [{
        "type": "toolCall", "id": "call-1", "name": "mcp__beep__remote_run",
        "arguments": {"machine": "build-box", "command": "cargo test"}
    }]}});
    fs::write(&pi_path, format!("{pi_line}\n")).expect("a pi file");
    let pi_entries = pi(&pi_path).expect("pi reads");
    assert_eq!(pi_entries[0].text, "Beep: Run on build-box: cargo test");
}

#[test]
fn saved_pi_subagent_calls_show_as_agent_cards() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    let line = json!({"type": "message", "message": {"role": "assistant", "content": [
        {"type": "toolCall", "id": "call-1", "name": "subagent",
         "arguments": {"agent": "scout", "task": "Find the config"}},
        {"type": "toolCall", "id": "call-2", "name": "subagent",
         "arguments": {"action": "status", "id": "run-1"}}
    ]}});
    fs::write(&path, format!("{line}\n")).expect("a session file");
    let entries = pi(&path).expect("the session reads");
    assert_eq!(entries.len(), 2);
    assert!(
        entries[0].text.contains("[agent] scout"),
        "{}",
        entries[0].text
    );
    assert_eq!(entries[1].kind, EntryKind::Tool);
}

#[test]
fn saved_pi_provider_errors_appear_in_transcript_and_custom_messages_stay_hidden() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    let lines = [
        json!({"type": "message", "message": {
            "role": "assistant",
            "content": [{"type": "toolCall", "id": "call-1", "name": "bash", "arguments": {"command": "echo hi"}}],
            "stopReason": "error",
            "errorMessage": "Provider finish_reason: content_filter"
        }}),
        json!({"type": "custom_message", "customType": "beep-error-recovery", "content": "hidden", "display": false}),
        json!({"type": "message", "message": {
            "role": "assistant",
            "content": [],
            "stopReason": "error",
            "errorMessage": "Upstream 502"
        }}),
    ];
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    fs::write(&path, text.join("\n") + "\n").expect("a session file");
    let entries: Vec<(EntryKind, String)> = pi(&path)
        .expect("the session reads")
        .into_iter()
        .map(|entry| (entry.kind, entry.text))
        .collect();
    assert_eq!(
        entries,
        [
            (EntryKind::Tool, "bash: echo hi".into()),
            (
                EntryKind::Other,
                "Provider finish_reason: content_filter".into()
            ),
            (EntryKind::Other, "Upstream 502".into()),
        ]
    );
}

#[test]
fn a_flsh_rewind_drops_the_lines_it_undid() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    fs::write(
        &path,
        include_str!("../logs/found/fixtures/flsh_rewind.jsonl"),
    )
    .expect("a session file");
    let entries = flsh(&path).expect("the session reads");
    let read: Vec<(EntryKind, &str)> = entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            // A compaction hides the lines from the window, not the chat.
            (EntryKind::User, "first question"),
            (EntryKind::Agent, "first answer"),
            // The clear undid the second question, the reply and the summary.
            (EntryKind::User, "after the clear"),
            (EntryKind::Agent, "clear answer one"),
            (EntryKind::Agent, "clear answer two"),
        ]
    );
}

#[test]
fn a_flsh_continued_reply_is_shown_once() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    let fixture = include_str!("../logs/found/fixtures/flsh_rewind.jsonl");
    // Up to the continued reply, before the summary and the clear.
    let head: Vec<&str> = fixture.lines().take(9).collect();
    fs::write(&path, head.join("\n") + "\n").expect("a session file");
    let entries = flsh(&path).expect("the session reads");
    let read: Vec<&str> = entries.iter().map(|entry| entry.text.as_str()).collect();
    assert_eq!(
        read,
        [
            "first question",
            "first answer",
            "second question",
            "Half of the reply and the rest"
        ]
    );
    // The replay of its tail still lines up with the file.
    let replay = &entries[1..];
    assert_eq!(
        crate::logs::claude::transcript::prefix_len(&entries, replay),
        Some(1)
    );
}

/// What a flsh file of these `(type, content, tag, dropped)` lines shows.
fn flsh_shown(lines: &[(&str, &str, Option<&str>, Option<u64>)]) -> Vec<String> {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    let text: Vec<String> = lines
        .iter()
        .map(|(kind, content, tag, dropped)| {
            let mut message = json!({"role": kind, "content": content});
            if let Some(tag) = tag {
                message["tag"] = json!(tag);
            }
            if let Some(dropped) = dropped {
                message["metadata"] = json!({"dropped": dropped});
            }
            json!({"type": kind, "message": message}).to_string()
        })
        .collect();
    fs::write(&path, text.join("\n") + "\n").expect("a session file");
    flsh(&path)
        .expect("the session reads")
        .into_iter()
        .map(|entry| entry.text)
        .collect()
}

#[test]
fn a_flsh_rewind_counts_saved_lines_and_shows_what_is_left() {
    let rewind = |n| ("developer", "", Some("rewind"), Some(n));
    let plain = |kind, text| (kind, text, None, None);

    // A continued reply: the half is undone and the whole saved.
    assert_eq!(
        flsh_shown(&[
            ("system", "sys", None, None),
            plain("user", "Hi"),
            plain("assistant", "Hel"),
            rewind(1),
            plain("assistant", "Hello"),
        ]),
        ["Hi", "Hello"]
    );
    // An undo: the instructions line and a rebuilt memory do not count.
    assert_eq!(
        flsh_shown(&[
            plain("user", "one"),
            plain("assistant", "answer"),
            ("developer", "rules", Some("acp_system_instructions"), None),
            plain("user", "two"),
            ("developer", "mem", Some("memory"), None),
            rewind(1),
        ]),
        ["one", "answer"]
    );
    // A clear undoes every saved line.
    assert_eq!(
        flsh_shown(&[
            plain("user", "one"),
            plain("assistant", "answer"),
            rewind(2),
            plain("user", "fresh"),
        ]),
        ["fresh"]
    );
}

const FLSH_PARENT: &str = "session_0b1c2d3e00004000800001234567890a";

/// A flsh session file with these delegations, each named by its call, the
/// short id its result gave and the notice that it finished (its whole id).
fn flsh_delegations(delegations: &[(&str, &str, &str)]) -> Vec<String> {
    let line = |kind: &str, message: Value| {
        json!({"type": kind, "sessionId": FLSH_PARENT, "message": message}).to_string()
    };
    let mut lines = vec![
        json!({"type": "system", "subtype": "session_metadata", "sessionId": FLSH_PARENT,
            "metadata": {"working_dir": "/srv/laptop/app"}})
        .to_string(),
    ];

    for (call, name, uuid) in delegations {
        lines.push(line(
            "assistant",
            json!({"role": "assistant", "content": "", "toolCalls": [{
                "id": call, "name": "delegate", "arguments": {"task": "Task", "name": name}}]}),
        ));
        lines.push(line(
            "tool",
            json!({"role": "tool", "toolCallId": call,
                "content": format!("Agent spawned: {name} ({})", &uuid.replace('-', "")[..8])}),
        ));
    }

    for (_, name, uuid) in delegations.iter().rev() {
        lines.push(line(
            "developer",
            json!({"role": "developer", "content": format!("Subagent {name} ({uuid}) completed:\nDone.")}),
        ));
    }

    lines
}

const WORKER_A: &str = "5f1c8a2e-7b3d-4e6f-9a0b-1c2d3e4f5a6b";
const WORKER_B: &str = "9e8d7c6b-5a49-4382-8170-6f5e4d3c2b1a";

#[test]
fn flsh_delegations_show_the_conversations_flsh_saved_even_when_they_share_a_name() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("session.jsonl");
    let lines = flsh_delegations(&[
        ("call-a", "worker", WORKER_A),
        ("call-b", "worker", WORKER_B),
    ]);
    fs::write(&path, lines.join("\n") + "\n").expect("a session file");

    let shown = |entries: &[Entry]| -> Vec<Option<String>> {
        entries
            .iter()
            .map(|entry| {
                entry
                    .text
                    .lines()
                    .find_map(|line| line.strip_prefix("[session] "))
                    .map(str::to_owned)
            })
            .collect()
    };
    // Released flsh saves no file for its agents: no link to open.
    assert_eq!(shown(&flsh(&path).expect("reads")), [None, None]);

    // Only the second one's file exists, and the notices come in reverse.
    let key = |uuid: &str| crate::logs::subagent::flsh_agent_key(uuid).expect("a key");
    fs::write(
        dir.path()
            .join(crate::logs::found::flsh::file_name(&key(WORKER_B))),
        "{}\n",
    )
    .expect("a child");
    let linked = shown(&flsh(&path).expect("reads"));
    assert_eq!(linked[0], None);
    assert_eq!(
        linked[1].as_deref(),
        Some(format!("subagent:flsh:{FLSH_PARENT}:{}", key(WORKER_B)).as_str())
    );

    fs::write(
        dir.path()
            .join(crate::logs::found::flsh::file_name(&key(WORKER_A))),
        "{}\n",
    )
    .expect("a child");
    let linked = shown(&flsh(&path).expect("reads"));
    assert!(
        linked[0]
            .as_deref()
            .is_some_and(|id| id.ends_with(&key(WORKER_A)))
    );
}

#[test]
fn flsh_delegations_link_unfinished_children_and_read_child_steps() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let parent_path = dir.path().join("parent.jsonl");
    let key = crate::logs::subagent::flsh_agent_key(WORKER_A).expect("a key");
    let child_path = dir.path().join(crate::logs::found::flsh::file_name(&key));

    // Parent spawned the subagent, with no completion notice yet.
    let parent_lines = [
        json!({"type": "system", "subtype": "session_metadata", "sessionId": FLSH_PARENT,
            "metadata": {"working_dir": "/srv/laptop/app"}}),
        json!({"type": "assistant", "sessionId": FLSH_PARENT, "message": {"role": "assistant", "content": "", "toolCalls": [{
            "id": "call-a", "name": "delegate",
            "arguments": {"task": "Audit parser", "name": "worker-a", "model": "provider:model"}
        }]}}),
        json!({"type": "tool", "sessionId": FLSH_PARENT, "message": {
            "role": "tool", "toolCallId": "call-a",
            "content": format!("Agent spawned: worker-a ({})", &WORKER_A.replace('-', "")[..8])
        }}),
    ];
    fs::write(
        &parent_path,
        parent_lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .expect("parent");

    let child_lines = [
        json!({"type": "system", "subtype": "session_metadata", "sessionId": key,
            "metadata": {"parent": FLSH_PARENT, "working_dir": "/srv/laptop/app"}}),
        json!({"type": "user", "message": {"role": "user", "content": "Audit parser"}}),
        json!({"type": "assistant", "message": {"role": "assistant", "content": "", "toolCalls": [{
            "id": "c1", "name": "exec", "arguments": {"command": "cargo test"}
        }]}}),
        json!({"type": "tool", "message": {"role": "tool", "toolCallId": "c1", "content": "ok"}}),
        json!({"type": "assistant", "message": {"role": "assistant", "content": "All green.", "toolCalls": []}}),
    ];
    fs::write(
        &child_path,
        child_lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .expect("child");

    let entries = flsh(&parent_path).expect("reads");
    assert_eq!(entries.len(), 1);
    let card = &entries[0].text;
    assert!(card.contains("[steps] 1"), "{card}");
    assert!(card.contains("[step completed] exec: cargo test"), "{card}");
    assert!(card.contains("[agent] worker-a"), "{card}");
    assert!(
        card.contains(&format!("[session] subagent:flsh:{FLSH_PARENT}:{key}")),
        "{card}"
    );
    assert!(card.contains("All green."), "{card}");
}

#[test]
fn a_finished_notice_gives_the_id_of_its_subagent() {
    assert_eq!(
        flsh_finished("Subagent unnamed (a-b) failed:\nboom"),
        Some("a-b")
    );
    assert_eq!(
        flsh_finished("Subagent code (review) (a-b) was cancelled."),
        Some("a-b")
    );
    assert_eq!(
        flsh_finished("Subagent worker (a-b) is still running."),
        None
    );
    assert_eq!(
        flsh_spawned("Agent spawned: worker (5f1c8a2e)"),
        Some((Some("worker"), "5f1c8a2e", ""))
    );
    assert_eq!(
        flsh_spawned("Agent spawned: 5f1c8a2e"),
        Some((None, "5f1c8a2e", ""))
    );
    assert_eq!(flsh_spawned("Agent spawned: worker (5f1c)"), None);
}

/// A pi session file at `path` that forks `parent` and starts with a line
/// copied from it.
fn pi_fork(path: &Path, parent: &Path) -> Vec<String> {
    let user = |at: &str, text: &str| {
        json!({"type": "message", "timestamp": at,
            "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
        .to_string()
    };
    let lines = [
        json!({"type": "session", "id": "child-1", "timestamp": "2026-08-27T23:05:00.000Z",
            "cwd": "/home/user/proj", "parentSession": parent})
        .to_string(),
        user("2026-08-27T23:01:00.000Z", "copied from the parent"),
        user("2026-08-27T23:05:01.000Z", "the new task"),
    ];
    fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
    fs::write(path, lines.join("\n") + "\n").expect("a fork");
    pi(path)
        .expect("the fork reads")
        .into_iter()
        .map(|entry| entry.text)
        .collect()
}

#[test]
fn a_pi_subagent_shows_only_what_came_after_it_was_forked() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let parent = dir.path().join("2026-08-27T23-01-39-077Z_parent-1.jsonl");
    let child = parent
        .with_extension("")
        .join("forks/2026-08-27T23-05-00-000Z_child-1.jsonl");
    assert_eq!(pi_fork(&child, &parent), ["the new task"]);
}

#[test]
fn a_pi_session_the_user_forked_keeps_the_history_it_copied() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let parent = dir.path().join("2026-08-27T23-01-39-077Z_parent-1.jsonl");
    let fork = dir.path().join("2026-08-27T23-05-00-000Z_child-1.jsonl");
    assert_eq!(
        pi_fork(&fork, &parent),
        ["copied from the parent", "the new task"]
    );
}

#[test]
fn a_saved_pi_subagent_card_shows_its_conversation() {
    let root = tempfile::tempdir().expect("a temp folder");
    let parent = root.path().join("2026-08-27T23-01-39-077Z_parent-1.jsonl");
    let child = parent.with_extension("").join("run-a/run-0/session.jsonl");
    fs::create_dir_all(child.parent().expect("a folder")).expect("folders");
    fs::write(
        &child,
        json!({"type": "session", "id": "child-1", "timestamp": "2026-08-27T23:05:00.000Z",
            "cwd": "/home/user/proj"})
        .to_string()
            + "\n",
    )
    .expect("the child");
    let lines = [
        json!({"type": "session", "id": "parent-1", "timestamp": "2026-08-27T23:01:39.077Z",
            "cwd": "/home/user/proj"}),
        json!({"type": "message", "message": {"role": "assistant", "content": [
            {"type": "toolCall", "id": "call-1", "name": "subagent",
             "arguments": {"agent": "scout", "task": "Find the config"}},
            {"type": "toolCall", "id": "call-2", "name": "subagent",
             "arguments": {"agent": "scout", "task": "Never started"}}]}}),
        json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "call-1",
            "toolName": "subagent", "content": [],
            "details": {"mode": "single", "runId": "run-a", "results": []}}}),
    ];
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    fs::write(&parent, text.join("\n") + "\n").expect("the parent");

    let entries = pi(&parent).expect("the session reads");
    assert!(
        entries[0]
            .text
            .contains("[session] subagent:pi:parent-1:child-1"),
        "{}",
        entries[0].text
    );
    assert!(
        !entries[1].text.contains("[session]"),
        "{}",
        entries[1].text
    );
}

#[test]
fn saved_codex_pi_and_flsh_start_agent_calls_keep_their_child_json() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let child_json = r#"{"id":"kid-1@build-box","key":"kid-1","harness":"agy","machine":"build-box","state":"working","title":"Run audit","last_message":"","files_changed":0,"question":null,"turns":0,"tokens":0,"cost_usd":null,"error":null}"#;

    let codex_path = dir.path().join("codex.jsonl");
    let codex_lines = [
        json!({"type": "response_item", "payload": {
            "type": "function_call", "call_id": "c1", "name": "mcp__beep__start_agent",
            "arguments": serde_json::to_string(&json!({"harness": "agy", "machine": "build-box", "prompt": "Run audit"})).unwrap()
        }}),
        json!({"type": "response_item", "payload": {
            "type": "function_call_output", "call_id": "c1", "output": child_json
        }}),
    ];
    fs::write(
        &codex_path,
        codex_lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .expect("codex");
    assert_eq!(
        codex(&codex_path).expect("codex reads")[0].text,
        format!("Beep: Start agy agent on build-box: Run audit\n{child_json}")
    );

    let pi_path = dir.path().join("pi.jsonl");
    let pi_lines = [
        json!({"type": "message", "message": {"role": "assistant", "content": [{
            "type": "toolCall", "id": "p1", "name": "mcp__beep__start_agent",
            "arguments": {"harness": "agy", "machine": "build-box", "prompt": "Run audit"}
        }]}}),
        json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "p1",
            "content": [{"type": "text", "text": child_json}]}}),
    ];
    fs::write(
        &pi_path,
        pi_lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .expect("pi");
    assert_eq!(
        pi(&pi_path).expect("pi reads")[0].text,
        format!("Beep: Start agy agent on build-box: Run audit\n{child_json}")
    );

    let flsh_path = dir.path().join("flsh.jsonl");
    let flsh_lines = [
        json!({"type": "assistant", "message": {"role": "assistant", "content": "", "toolCalls": [{
            "id": "f1", "name": "mcp__beep__start_agent",
            "arguments": {"harness": "agy", "machine": "build-box", "prompt": "Run audit"}
        }]}}),
        json!({"type": "tool", "message": {"role": "tool", "toolCallId": "f1", "content": child_json}}),
    ];
    fs::write(
        &flsh_path,
        flsh_lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .expect("flsh");
    assert_eq!(
        flsh(&flsh_path).expect("flsh reads")[0].text,
        format!("Beep: Start agy agent on build-box: Run audit\n{child_json}")
    );
}

#[test]
fn codex_rollout_past_thirty_two_mib_keeps_early_turns_and_appends_incrementally() {
    use std::io::Write;

    let dir = tempfile::tempdir().expect("a temp folder");
    let path = dir.path().join("rollout.jsonl");
    let mut file = fs::File::create(&path).expect("create rollout");
    writeln!(
        file,
        "{}",
        json!({"type": "session_meta", "payload": {"id": "01900000-0000-7000-8000-000000000001", "source": "vscode"}})
    )
    .unwrap();
    writeln!(
        file,
        "{}",
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "first prompt"}})
    )
    .unwrap();
    writeln!(
        file,
        "{}",
        json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "first reply"}]}})
    )
    .unwrap();

    // Write 34 MiB of bulky tool event lines to exceed the old 32 MiB tail window.
    let chunk = "A".repeat(256 * 1024);
    let noise = json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {"type": "CommandExecution", "aggregated_output": chunk}}}).to_string();
    for _ in 0..136 {
        writeln!(file, "{noise}").unwrap();
    }
    writeln!(
        file,
        "{}",
        json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "after bulk output"}]}})
    )
    .unwrap();
    file.flush().unwrap();

    let first = codex_since(&path, None).expect("initial full parse");
    let texts: Vec<&str> = first.entries.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(texts, ["first prompt", "first reply", "after bulk output"]);

    writeln!(
        file,
        "{}",
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "follow-up prompt"}})
    )
    .unwrap();
    file.flush().unwrap();

    let second = codex_since(&path, Some(first)).expect("incremental append parse");
    let texts: Vec<&str> = second.entries.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "first prompt",
            "first reply",
            "after bulk output",
            "follow-up prompt",
        ]
    );
}
